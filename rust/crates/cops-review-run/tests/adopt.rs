//! D5 sahiplenme: GERÇEK `Runner::recover_on_start` + `AdoptedProc` + `RealReviewEnv` SAHTE ikililerle (Python `parity/adopt_golden.py`).
//! Gerçek claude/codex/copilot/agy/ucli ÇALIŞMAZ: PATH yalnız geçici `bin/` dizini. Süreç başlatan her test `SERIAL` altında.
//! Süreçli vektörler İKİ yönde sınanır:
//!   (a) Python'un yazdığı kayıt (fixture `pre`) + testin kendi başlattığı sahte süreç -> Rust sahiplenir -> Python `post`.
//!   (b) Rust `run_job` + `abandon_all` (servis çöktü) -> başlangıç anlık görüntüsü Python `pre` ile aynı (Python bu kaydı
//!       sahiplenebilir) -> ikinci bir `Runner` sahiplenir -> Python `post`.
//! Süreç öldürme: YALNIZ kendi başlattığımız (henüz biçilmemiş) çocuğun grubu; `pkill`/PID taraması yok; `/proc/*/fd` okunmaz.
mod common;
use common::*;
use cops_review_core::targets::{ReviewConfig, ReviewTarget};
use cops_review_run::env::ReviewEnv;
use cops_review_run::job::BudgetCfg;
use cops_review_run::runner::{RunCfg, RunOpts, Runner};
use cops_review_run::secret::EnvPairs;
use regex::Regex;
use serde_json::{json, Value};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Child;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/adopt.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/adopt.json")).unwrap()
}

fn run_cfg(fx: &Value, inp: &Value) -> RunCfg {
    let c = &fx["cfg"];
    let i = |k: &str| c[k].as_i64().unwrap();
    RunCfg {
        review: ReviewConfig {
            review_claude_auth: s(&inp["claude_auth"]).into(),
            review_claude_effort: s(&c["review_claude_effort"]).into(),
            review_codex_effort: s(&c["review_codex_effort"]).into(),
            review_copilot_effort: s(&c["review_copilot_effort"]).into(),
            ..ReviewConfig::default()
        },
        budget: BudgetCfg {
            review_max_context_kib: i("review_max_context_kib"),
            review_max_read_kib: i("review_max_read_kib"),
            review_evren_script: s(&c["review_evren_script"]).into(),
            review_max_compactions: i("review_max_compactions"),
            review_max_tool_calls: i("review_max_tool_calls"),
            review_max_wall_secs: Some(i("review_max_wall_secs")),
            review_request_timeout_secs: Some(i("review_request_timeout_secs")),
            review_timeout_minutes: inp["timeout_minutes"].as_f64().unwrap(),
            review_max_output_tokens: Some(i("review_max_output_tokens")),
            review_evren_effort: s(&c["review_evren_effort"]).into(),
        },
        review_agy_allow: s(&inp["agy_allow"]).into(),
        review_agy_jail: inp["agy_jail"].as_bool().unwrap(),
        review_slots: s(&inp["review_slots"]).into(),
        review_evren_autoscale: "off".into(),
    }
}

fn flags(inp: &Value) -> Vec<String> {
    inp["flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| s(x).to_string())
        .collect()
}

fn canon(v: &Value) -> String {
    match v {
        Value::Object(o) => {
            let mut ks: Vec<&String> = o.keys().collect();
            ks.sort();
            let inner: Vec<String> = ks
                .iter()
                .map(|k| format!("{}:{}", Value::String((*k).clone()), canon(&o[*k])))
                .collect();
            format!("{{{}}}", inner.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(",")),
        Value::Number(n) => format!("{}", n.as_f64().unwrap_or(0.0)),
        x => x.to_string(),
    }
}

fn io_events(raw: &str, root: &str, volatile: bool) -> Value {
    let pid_re = Regex::new(r"pid \d+").unwrap();
    let (mut evs, mut hb) = (vec![], 0);
    for ln in raw.lines() {
        let Ok(e) = serde_json::from_str::<Value>(ln) else {
            evs.push(json!([0, "?", "?", ln]));
            continue;
        };
        let text = pid_re
            .replace_all(&s(&e["text"]).replace(root, "@ROOT@"), "pid @PID@")
            .into_owned();
        if text.starts_with("çalışıyor:") {
            hb += 1;
            continue;
        }
        evs.push(json!([
            if volatile { json!(0) } else { e["ts"].clone() },
            e["role"],
            e.get("kind").cloned().unwrap_or(Value::Null),
            text
        ]));
    }
    json!({"events": evs, "hb": if hb > 0 { 1 } else { 0 }})
}

/// Sahiplenme sonrası anlık görüntü (Python `snapshot`).
fn snapshot(l: &Lay, w: &World, n: usize, volatile: bool, pids: &[i64]) -> Value {
    let root = l.d.to_str().unwrap();
    let sd = l.steward();
    let hist = rd(&sd.join("review_history.json")).map(|t| history_norm(&t, root, volatile));
    let fnd = rd(&sd.join("findings.json"))
        .map(|t| norm(&find_norm(&serde_json::from_str(&t).unwrap()), root));
    let (mut tree, mut io) = (serde_json::Map::new(), None);
    if sd.is_dir() {
        walk(&sd, &sd, &mut tree, &mut io);
    }
    let ts_re = Regex::new(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} proje=").unwrap();
    for val in tree.values_mut() {
        if let Some(t) = val[2].as_str() {
            let n = ts_re
                .replace_all(&t.replace(root, "@ROOT@"), "@TS@ proje=")
                .into_owned();
            val[2] = Value::String(n);
        }
    }
    let mut evs: Vec<Value> = w
        .settings
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|(e, f)| {
            let mut fv = to_json(f);
            if let Some(o) = fv.as_object_mut() {
                if o.contains_key("pid") {
                    o.insert("pid".into(), json!("@PID@"));
                }
            }
            norm(&json!([e, fv]), root)
        })
        .collect();
    evs.sort_by_key(canon);
    let slots = w.runner.slots().active_slots();
    let calls = rd(&l.bin().join("calls.jsonl")).unwrap_or_default();
    let calls_n = calls.lines().filter(|x| !x.trim().is_empty()).count();
    let mut all = pids.to_vec();
    for ln in calls.lines().filter(|x| !x.trim().is_empty()) {
        all.push(
            serde_json::from_str::<Value>(ln).unwrap()["pid"]
                .as_i64()
                .unwrap(),
        );
    }
    all.sort_unstable();
    all.dedup();
    let end = Instant::now() + Duration::from_secs(25);
    let mut live: Vec<i64> = all.iter().copied().filter(|p| alive(*p)).collect();
    while !live.is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
        live.retain(|p| alive(*p));
    }
    json!({
        "n": n,
        "history": hist,
        "findings": fnd,
        "tree": tree,
        "io": io.map(|t| io_events(&t, root, volatile)),
        "events": evs,
        "after": {"jobs": w.runner.running_keys(), "slots": slots},
        "calls_n": calls_n,
        "leaks": live,
    })
}

/// Süreçli vektörde kendi başlattığımız süreç: grup yalnız HENÜZ BİÇİLMEMİŞ çocuk için öldürülür (pid yeniden kullanımı yok).
struct Owned {
    pid: u32,
    child: Option<Child>,
    orphan_of: Option<Arc<Runner>>,
    reaped: bool,
}

impl Owned {
    fn kill_group(&self, env: &dyn ReviewEnv) {
        if !self.reaped {
            env.killpg(self.pid, 9);
        }
    }
    fn reap(&mut self) {
        if self.reaped {
            return;
        }
        if let Some(c) = self.child.as_mut() {
            let _ = c.wait();
        }
        if let Some(r) = &self.orphan_of {
            assert_eq!(
                r.reap_orphans(Duration::from_secs(20)),
                0,
                "çocuk biçilemedi"
            );
        }
        self.reaped = true;
    }
}

fn sub_root(v: &Value, root: &str) -> Value {
    match v {
        Value::String(t) => Value::String(t.replace("@ROOT@", root)),
        Value::Array(a) => Value::Array(a.iter().map(|x| sub_root(x, root)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), sub_root(x, root)))
                .collect(),
        ),
        x => x.clone(),
    }
}

fn running_pair(hist: &Value) -> (&str, &Value) {
    let (k, r) = hist["pairs"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, r)| r["status"] == "running")
        .expect("running kayıt");
    (k.as_str(), r)
}

fn write_history(l: &Lay, hist: &Value) {
    std::fs::create_dir_all(l.steward()).unwrap();
    std::fs::write(
        l.steward().join("review_history.json"),
        serde_json::to_string_pretty(hist).unwrap(),
    )
    .unwrap();
}

fn wait_for(p: &Path, secs: u64, what: &str) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !p.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(p.exists(), "{what}: {}", p.display());
}

/// Faz ayarı: `finished` (rc dosyası + biçilmiş), `killed` (grup SIGKILL + biçilmiş), `reused` (kayıtta başlangıç saati yanlış).
fn apply_phase(l: &Lay, phase: &str, rc_path: &str, env: &dyn ReviewEnv, o: &mut Owned) {
    // Python kehaneti sahte süreç `started` dosyasını bırakınca (ön çıktısını yazdıktan sonra) sahiplendi
    wait_for(&l.bin().join("started"), 20, "sahte süreç başlamadı");
    match phase {
        "finished" => {
            wait_for(Path::new(rc_path), 20, "süreç bitmedi");
            o.reap();
        }
        "killed" => {
            wait_for(&l.bin().join("started"), 20, "sahte süreç başlamadı");
            o.kill_group(env);
            o.reap();
        }
        _ => {}
    }
}

fn check_post(name: &str, got: &Value, want: &Value, tag: &str) {
    assert_eq!(got["leaks"], json!([]), "{name} [{tag}]: sızan süreç");
    for k in ["n", "history", "findings", "tree", "after", "calls_n", "io"] {
        if k == "io" {
            let (gi, wi) = (&got["io"], &want["io"]);
            assert_eq!(
                gi.is_null(),
                wi.is_null(),
                "{name} [{tag}]: .io.jsonl varlığı"
            );
            if gi.is_null() {
                continue;
            }
            assert_eq!(
                gi["hb"].as_i64().unwrap() > 0,
                wi["hb"].as_i64().unwrap() > 0,
                "{name} [{tag}]: kalp atışı"
            );
            let sorted = |v: &Value| {
                let mut a: Vec<String> = v.as_array().unwrap().iter().map(canon).collect();
                a.sort();
                a
            };
            // stdout ve stderr Python'da AYRI iş parçacığında izlenir: olay sırası yarışa bağlı olabilir (çoklu küme)
            assert_eq!(
                sorted(&gi["events"]),
                sorted(&wi["events"]),
                "{name} [{tag}]: io\n got {}\nwant {}",
                gi["events"],
                wi["events"]
            );
            continue;
        }
        assert!(
            same(&got[k], &want[k]),
            "{name} [{tag}]: {k}\n got {}\nwant {}",
            serde_json::to_string_pretty(&got[k]).unwrap(),
            serde_json::to_string_pretty(&want[k]).unwrap()
        );
    }
    let canon_events =
        |v: &Value| -> Vec<String> { v.as_array().unwrap().iter().map(canon).collect() };
    assert_eq!(
        canon_events(&got["events"]),
        canon_events(&want["events"]),
        "{name} [{tag}]: günlük olayları"
    );
}

fn join_all(r: cops_review_run::runner::Recovered) -> (usize, Vec<String>) {
    let (n, adopted) = (r.partial, r.adopted.clone());
    for h in r.handles {
        h.join().expect("sahiplenen iş parçacığı çöktü");
    }
    (n, adopted)
}

fn spawn_like_python(l: &Lay, w: &World, call: &Value, rc: &str, out: &str, err: &str) -> Owned {
    let root = l.d.to_str().unwrap();
    let call = sub_root(call, root);
    let bin = format!("{}/{}", l.bin().display(), s(&call["bin"]));
    let mut argv = vec![bin];
    argv.extend(
        call["argv"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| s(a).to_string()),
    );
    let open = |p: &str| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(p)
            .unwrap()
    };
    // sahte sürecin gördüğü izlenen ortam değerleri (agy: izole HOME/TMPDIR) Python'un başlattığı gibi
    let vals = call["vals"].as_object().cloned().unwrap_or_default();
    let mut envp: EnvPairs = Vec::new();
    for (k, v) in &w.settings.base_env {
        let v = vals.get(k).map_or(v.clone(), |x| s(x).to_string());
        envp.push((k.clone(), cops_review_run::secret::Secret::new(v)));
    }
    for (k, v) in &vals {
        if !w.settings.base_env.iter().any(|(b, _)| b == k) {
            envp.push((k.clone(), cops_review_run::secret::Secret::new(s(v))));
        }
    }
    let child = w
        .env
        .spawn_detached(
            &argv,
            &format!("{root}/proj"),
            &envp,
            open(out),
            open(err),
            rc,
        )
        .unwrap();
    Owned {
        pid: child.id(),
        child: Some(child),
        orphan_of: None,
        reaped: false,
    }
}

fn target_of(inp: &Value) -> ReviewTarget {
    let mut t = ReviewTarget::new(s(&inp["mode"]), s(&inp["model"]), s(&inp["slug"]));
    t.effort = String::new();
    t
}

/// (a) Python kaydı + test süreci -> Rust sahiplenir.
fn run_a(fx: &Value, v: &Value, d: &Path) {
    let name = s(&v["name"]);
    let inp = &v["in"];
    let l = Lay { d: d.to_path_buf() };
    reset(&l, &inp["fake"]);
    let root = l.d.to_str().unwrap().to_string();
    let volatile = inp["real_clock"].as_bool().unwrap();
    let now = fx["now"].as_f64().unwrap();
    let w = world(
        &l,
        &flags(inp),
        inp["kill_grace"].as_f64().unwrap(),
        (!volatile).then_some(now),
        None,
    );
    let cfg = run_cfg(fx, inp);
    let pre = &v["py"]["pre"];
    let mut owned: Option<Owned> = None;
    let mut pids: Vec<i64> = vec![];
    if inp["kind"] == "proc" {
        let mut hist = sub_root(&pre["history"], &root);
        let (key, rec) = {
            let (k, r) = running_pair(&hist);
            (k.to_string(), r.clone())
        };
        let report = s(&rec["report"]).to_string();
        // Python'un yazdığı sohbet kaydı (pid metni gerçek pidle)
        let io_path = s(&rec["io_file"]).to_string();
        std::fs::create_dir_all(Path::new(&io_path).parent().unwrap()).unwrap();
        let stem = report.strip_suffix(".md").unwrap();
        let (outp, errp, rcp) = (
            format!("{stem}.stdout"),
            format!("{stem}.stderr"),
            format!("{stem}.rc"),
        );
        let o = spawn_like_python(&l, &w, &pre["call"], &rcp, &outp, &errp);
        std::fs::write(
            &io_path,
            s(&pre["io_raw"])
                .replace("@ROOT@", &root)
                .replace("pid @PID@", &format!("pid {}", o.pid)),
        )
        .unwrap();
        let ps = w.env.proc_start(o.pid);
        let r = hist["pairs"][&key].as_object_mut().unwrap();
        r.insert("pid".into(), json!(o.pid));
        r.insert(
            "proc_start".into(),
            if inp["phase"] == "reused" {
                json!("1")
            } else {
                json!(ps)
            },
        );
        write_history(&l, &hist);
        pids.push(i64::from(o.pid));
        owned = Some(o);
        apply_phase(&l, s(&inp["phase"]), &rcp, &*w.env, owned.as_mut().unwrap());
    } else {
        for (rel, content) in pre["files"].as_object().unwrap() {
            let p = l.steward().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, s(content).replace("@ROOT@", &root)).unwrap();
        }
        let hist = sub_root(&pre["history"], &root);
        write_history(&l, &hist);
        if inp["busy"].as_bool().unwrap() {
            for k in hist["pairs"].as_object().unwrap().keys() {
                w.runner.insert_job_for_test(k);
            }
        }
    }
    let cfg_opt = (!inp["cfg_none"].as_bool().unwrap()).then_some(&cfg);
    let rec = w
        .runner
        .recover_on_start(cfg_opt)
        .expect("recover_on_start");
    let deferred = rec.deferred.clone();
    let (n, _adopted) = join_all(rec);
    if let Some(o) = owned.as_mut() {
        o.kill_group(&*w.env);
        o.reap();
    }
    let got = snapshot(&l, &w, n, volatile, &pids);
    if let Some(r) = inp["rust"].as_object() {
        // BİLİNÇLİ FARK: belirsiz Unicode: Rust HİÇBİR şey yazmaz, kayıt `running` kalır (Python sahiplenir)
        assert!(r.contains_key("deferred"));
        assert_eq!(deferred.len(), 1, "{name}: ertelenen çift");
        assert_eq!(got["n"], json!(0), "{name}");
        let h = &got["history"];
        let (_, rec) = running_pair(h);
        assert_eq!(rec["status"], json!("running"), "{name}");
        let has_md = got["tree"]
            .as_object()
            .unwrap()
            .keys()
            .any(|k| k.ends_with(".md") && !k.ends_with(".model.md"));
        assert!(!has_md, "{name}: rapor yazılmamalı");
        assert_eq!(got["leaks"], json!([]));
        return;
    }
    let mut want = v["py"]["post"].clone();
    if inp["kind"] == "proc" && inp["mode"] == "agy" {
        // Python kehanetinin `events`i ilk koşuyu da kapsar (kafessiz agy: `review_agy_unmasked`); [a] ilk koşu YAPMAZ.
        let evs = want["events"].as_array_mut().unwrap();
        let before = evs.len();
        evs.retain(|e| e[0] != "review_agy_unmasked");
        assert_eq!(before - evs.len(), 1, "{name}: ilk koşu olayı");
    }
    check_post(name, &got, &want, "a");
}

/// (b) Rust `run_job` + terk -> başlangıç anlık görüntüsü Python `pre` ile aynı; ikinci Runner sahiplenir.
fn run_b(fx: &Value, v: &Value, d: &Path) {
    let name = s(&v["name"]);
    let inp = &v["in"];
    let l = Lay { d: d.to_path_buf() };
    reset(&l, &inp["fake"]);
    let root = l.d.to_str().unwrap().to_string();
    let volatile = inp["real_clock"].as_bool().unwrap();
    let now = fx["now"].as_f64().unwrap();
    let w1 = world(
        &l,
        &flags(inp),
        inp["kill_grace"].as_f64().unwrap(),
        Some(now),
        None,
    );
    let cfg = run_cfg(fx, inp);
    let target = target_of(inp);
    w1.runner.abandon_all(); // servis çöktü: döngü ilk adımda sonuç yazmadan çıkar, süreç ölmez
    let mut r = w1.runner.run_job(
        &cfg,
        &RunOpts {
            project: "proj",
            cwd: &format!("{root}/proj"),
            target: &target,
            lang: "tr",
            manual: false,
        },
    );
    assert!(r.ok, "{name}: {:?}", r.error);
    r.handle.take().unwrap().join().unwrap();
    let hist_text = rd(&l.steward().join("review_history.json")).unwrap();
    let hist = serde_json::from_str::<Value>(&hist_text).unwrap();
    let (_, rec) = running_pair(&hist);
    let pid = rec["pid"].as_u64().unwrap() as u32;
    let mut owned = Owned {
        pid,
        child: None,
        orphan_of: Some(w1.runner.clone()),
        reaped: false,
    };
    // başlangıç anlık görüntüsü (iki yönde kayıt biçimi)
    let mut tree = serde_json::Map::new();
    let mut io = None;
    walk(&l.steward(), &l.steward(), &mut tree, &mut io);
    let pre_hist = history_norm(&hist_text, &root, false);
    let pre = &v["py"]["pre"];
    assert!(
        same(&pre_hist, &pre["history"]),
        "{name}: başlangıç kaydı Python ile aynı değil\n got {}\nwant {}",
        serde_json::to_string_pretty(&pre_hist).unwrap(),
        serde_json::to_string_pretty(&pre["history"]).unwrap()
    );
    let got_io = io_events(&io.unwrap_or_default(), &root, false);
    assert_eq!(
        canon(&got_io["events"]),
        canon(&pre["io"]["events"]),
        "{name}: başlangıç sohbet kaydı"
    );
    let rc_path = rec["report"]
        .as_str()
        .map(|p| format!("{}.rc", p.strip_suffix(".md").unwrap()))
        .unwrap();
    // faz (Python kehaneti sahte süreç `started` dosyasını bırakınca sahiplendi)
    wait_for(&l.bin().join("started"), 20, "sahte süreç başlamadı");
    match s(&inp["phase"]) {
        "finished" => {
            wait_for(Path::new(&rc_path), 20, "süreç bitmedi");
            owned.reap();
        }
        "killed" => {
            wait_for(&l.bin().join("started"), 20, "sahte süreç başlamadı");
            owned.kill_group(&*w1.env);
            owned.reap();
        }
        "reused" => {
            let mut h = hist.clone();
            let key = running_pair(&h).0.to_string();
            h["pairs"][&key]
                .as_object_mut()
                .unwrap()
                .insert("proc_start".into(), json!("1"));
            write_history(&l, &h);
        }
        _ => {}
    }
    // ikinci sürüm sahiplenir
    let w2 = world(
        &l,
        &flags(inp),
        inp["kill_grace"].as_f64().unwrap(),
        (!volatile).then_some(now),
        None,
    );
    let rec = w2.runner.recover_on_start(Some(&cfg)).expect("recover");
    let (n, _) = join_all(rec);
    owned.kill_group(&*w2.env);
    owned.reap();
    let mut got = snapshot(&l, &w2, n, volatile, &[i64::from(pid)]);
    // ilk koşucunun olayları da (tek sahiplenme olayı ikinci Runner'da)
    let evs = got["events"].as_array_mut().unwrap();
    for (e, f) in w1.settings.events.lock().unwrap().iter() {
        evs.push(norm(&json!([e, to_json(f)]), &root));
    }
    evs.sort_by_key(canon);
    check_post(name, &got, &v["py"]["post"], "b");
}

#[test]
fn adoption_matches_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let base = tempfile::tempdir().unwrap();
    let only = std::env::var("ADOPT_ONLY").ok();
    let (mut n_proc, mut n_hand) = (0, 0);
    for v in fx["vectors"].as_array().unwrap() {
        if only.as_deref().is_some_and(|o| !s(&v["name"]).contains(o)) {
            continue;
        }
        run_a(&fx, v, base.path());
        if v["in"]["kind"] == "proc" {
            n_proc += 1;
            run_b(&fx, v, base.path());
        } else {
            n_hand += 1;
        }
    }
    if only.is_none() {
        assert!(
            n_proc >= 12 && n_hand >= 15,
            "vektör sayısı {n_proc}+{n_hand}"
        );
    }
}

fn _assert_sync<T: Sync + Send>() {}
#[test]
fn adoption_types_are_sync() {
    _assert_sync::<Runner>();
    _assert_sync::<cops_review_run::adopt::AdoptedProc>();
    _assert_sync::<cops_review_run::runner::Recovered>();
}
