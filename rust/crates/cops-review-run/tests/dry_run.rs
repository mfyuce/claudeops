//! D4 kuru koşu: GERÇEK `Runner::run_job` + `RealReviewEnv` (gerçek `/bin/sh -c _DETACH_SH`, `setsid`, `killpg`) SAHTE ikililerle.
//! Gerçek claude/codex/copilot/agy/ucli/bwrap ÇALIŞMAZ: PATH yalnız geçici `bin/` dizinidir (`parity/fake_cli.py` kopyaları).
//! Kehanet `parity/dryrun_golden.py` (GERÇEK Python `run_job`/`_execute`) -> `fixtures/dryrun.json`: çağrı günlüğü (argv + ortam
//! ADLARI + anahtar UZUNLUĞU), `review_history.json`, `findings.json`, rapor/hata günlüğü/usage/ders/agy HOME/claude_cfg ağacı,
//! `.io.jsonl`, `log_event` çağrıları, süreç sızıntısı. Süreç başlatan her test `SERIAL` altında (ETXTBSY: sahte ikili yazılıp
//! kapatılıp fsync'lenir, sonra çalıştırılır). Canlı durum dizinine DOKUNMAZ; `/proc/<pid>/fd` bağları izlenmez.
use cops_review_core::prompts::LensRegistry;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_core::targets::{ReviewConfig, ReviewTarget};
use cops_review_run::argv::AgyEffort;
use cops_review_run::env::{RealPaths, RealReviewEnv, ReviewSettings, Timing};
use cops_review_run::evren_scale::{Quota, QuotaFetch};
use cops_review_run::job::BudgetCfg;
use cops_review_run::runner::{RunCfg, RunOpts, RunResult, Runner};
use cops_state::json::Json;
use cops_state::{Backend, StateDir, StateDocs};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

static SERIAL: Mutex<()> = Mutex::new(());
const FAKE: &str = include_str!("../parity/fake_cli.py");
const AGY_MODELS: [&str; 2] = ["gemini-3-pro-high", "gemini-3-flash"];
const SK: &str = "sk-DRYRUN-Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2";
const EFFORT_OK: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/dryrun.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/dryrun.json")).unwrap()
}

struct NoQuota;
impl QuotaFetch for NoQuota {
    fn fetch(&self) -> Option<Quota> {
        None
    }
}

struct FakeAgy;
impl AgyEffort for FakeAgy {
    fn model_effort_levels(&self, m: &str) -> Vec<String> {
        if m.ends_with("-high") {
            vec!["high".into()]
        } else {
            vec![]
        }
    }
    fn resolve_effort(&self, _m: &str, req: &str) -> String {
        req.to_string()
    }
}

/// Ayar kancaları: ikili çözümü `bin/` dizinine, `log_event` belleğe, `before_spawn` kapıya bağlı.
struct TestSettings {
    bin: PathBuf,
    base_env: Vec<(String, String)>,
    flags: HashSet<String>,
    bwrap: bool,
    gate: (Mutex<bool>, Condvar),
    events: Mutex<Vec<(String, Json)>>,
    lenses: LensRegistry,
}

impl TestSettings {
    fn arm(&self) {
        *self.gate.0.lock().unwrap() = false;
    }
    fn open(&self) {
        *self.gate.0.lock().unwrap() = true;
        self.gate.1.notify_all();
    }
}

impl ReviewSettings for TestSettings {
    fn resolved_binary(&self, cli: &str) -> String {
        self.bin.join(cli).to_string_lossy().into_owned()
    }
    fn ucli_binary(&self) -> String {
        self.resolved_binary("ucli")
    }
    fn supports_flag(&self, _binary: &str, flag: &str) -> bool {
        self.flags.contains(flag)
    }
    fn reasoning_effort(&self, model: &str, level: &str) -> Option<String> {
        (EFFORT_OK.contains(&level) && model != "gemma-4-31b").then(|| level.to_string())
    }
    fn ucli_endpoint(&self) -> String {
        "http://evren.test/v1".into()
    }
    fn agy_models(&self) -> Vec<String> {
        AGY_MODELS.iter().map(|s| s.to_string()).collect()
    }
    fn agy_effort(&self) -> &dyn AgyEffort {
        &FakeAgy
    }
    fn bwrap(&self) -> Option<String> {
        self.bwrap.then(|| self.resolved_binary("bwrap"))
    }
    fn byok_ucli(&self, _name: &str) -> String {
        String::new()
    }
    fn build_prompt(&self, p: &str, cwd: &str, lang: &str, lens: &str) -> Result<String, String> {
        self.lenses
            .build_review_prompt(p, cwd, lang, lens)
            .map_err(|e| e.to_string())
    }
    fn copilot_reset(&self, _now: f64) -> Option<f64> {
        None
    }
    fn is_remote(&self, _project: &str) -> bool {
        false
    }
    fn quota(&self) -> &dyn QuotaFetch {
        &NoQuota
    }
    fn base_env(&self) -> Vec<(String, String)> {
        self.base_env.clone()
    }
    fn before_spawn(&self) {
        let mut g = self.gate.0.lock().unwrap();
        let end = Instant::now() + Duration::from_secs(30);
        while !*g && Instant::now() < end {
            g = self
                .gate
                .1
                .wait_timeout(g, Duration::from_millis(50))
                .unwrap()
                .0;
        }
    }
    fn log_event(&self, _root: &str, event: &str, fields: Vec<(String, Json)>) {
        let mut m = cops_state::json::Map::new();
        for (k, v) in fields {
            m.insert(k, v);
        }
        self.events
            .lock()
            .unwrap()
            .push((event.to_string(), Json::Object(m)));
    }
}

fn write_exec(path: &Path, body: &str) {
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(body.as_bytes()).unwrap();
    f.sync_all().unwrap();
    drop(f);
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn to_json(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

/// Sayı eşitliği (8 ile 8.0 aynı) ve dizi/nesne özyinelemesi (anahtar sırası önemsiz).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn norm(v: &Value, root: &str) -> Value {
    match v {
        Value::String(t) => Value::String(t.replace(root, "@ROOT@")),
        Value::Array(a) => Value::Array(a.iter().map(|x| norm(x, root)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), norm(x, root))).collect())
        }
        x => x.clone(),
    }
}

fn rd(p: &Path) -> Option<String> {
    std::fs::read(p)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn walk(
    base: &Path,
    dir: &Path,
    out: &mut serde_json::Map<String, Value>,
    io: &mut Option<String>,
) {
    let mut es: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let p = e.path();
        let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777
        };
        if e.file_type().unwrap().is_dir() {
            out.insert(format!("{rel}/"), json!(["dir", mode, null]));
            walk(base, &p, out, io);
        } else {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".io.jsonl") {
                *io = rd(&p);
                continue;
            }
            if name.ends_with(".lock") || name == "review_history.json" || name == "findings.json" {
                continue;
            }
            out.insert(rel, json!(["file", mode, rd(&p)]));
        }
    }
}

fn alive(pid: i64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

struct Lay {
    d: PathBuf,
}
impl Lay {
    fn bin(&self) -> PathBuf {
        self.d.join("bin")
    }
    fn home(&self) -> PathBuf {
        self.d.join("home")
    }
    fn state(&self) -> PathBuf {
        self.d.join("state")
    }
    fn steward(&self) -> PathBuf {
        self.d.join("state/steward")
    }
}

fn install(l: &Lay, v: &Value) {
    for sub in ["state", "proj", "bin", "home", "agylogs"] {
        let _ = std::fs::remove_dir_all(l.d.join(sub));
    }
    for sub in ["proj", "bin", "home"] {
        std::fs::create_dir_all(l.d.join(sub)).unwrap();
    }
    let inp = &v["in"];
    let mut names = vec!["claude", "codex", "copilot", "agy", "ucli"];
    if inp["bwrap"].as_bool().unwrap() {
        names.push("bwrap");
    }
    for n in names {
        write_exec(&l.bin().join(n), FAKE);
    }
    std::fs::write(l.bin().join("scn.json"), inp["fake"].to_string()).unwrap();
    let cdir = l.home().join(".claude/claudeops");
    std::fs::create_dir_all(&cdir).unwrap();
    let keys: Vec<&str> = inp["keys"].as_array().unwrap().iter().map(s).collect();
    for (k, fnm) in [
        ("ucli", "ucli_api_key"),
        ("anthropic", "anthropic_review_key"),
    ] {
        if keys.contains(&k) {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(cdir.join(fnm))
                .unwrap();
            f.write_all(format!("{SK}\n").as_bytes()).unwrap();
        }
    }
    if inp["agy_tokens"].as_bool().unwrap() {
        let td = l.home().join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&td).unwrap();
        for n in ["antigravity-oauth-token", "installation_id"] {
            std::fs::write(td.join(n), format!("tok-{n}")).unwrap();
        }
    }
    if inp["rustup"].as_bool().unwrap() {
        std::fs::create_dir_all(l.home().join(".rustup/toolchains")).unwrap();
    }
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

fn ret(r: &RunResult) -> Value {
    json!({"ok": r.ok, "busy": r.busy, "error": r.error})
}

fn history_norm(text: &str, root: &str) -> Value {
    let mut h: Value = serde_json::from_str(text).unwrap();
    if let Some(pairs) = h.get_mut("pairs").and_then(Value::as_object_mut) {
        for rec in pairs.values_mut().filter_map(Value::as_object_mut) {
            if rec.get("pid").is_some_and(Value::is_i64) {
                rec.insert("pid".into(), json!("@PID@"));
            }
            if rec.contains_key("proc_start") {
                rec.insert("proc_start".into(), json!("@PS@"));
            }
        }
    }
    if let Some(bl) = h.get_mut("blocks").and_then(Value::as_object_mut) {
        for b in bl.values_mut().filter_map(Value::as_object_mut) {
            b.remove("set_at");
        }
    }
    norm(&h, root)
}

fn find_norm(v: &Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    let nx = if k.ends_with("_at") && x.is_number() {
                        json!(0)
                    } else {
                        find_norm(x)
                    };
                    (k.clone(), nx)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(find_norm).collect()),
        x => x.clone(),
    }
}

struct Outcome {
    ret: Value,
    ret2: Value,
    res: Value,
    pids: Vec<i64>,
}

fn run_one(fx: &Value, v: &Value, d: &Path) -> Outcome {
    let inp = &v["in"];
    let l = Lay { d: d.to_path_buf() };
    install(&l, v);
    let root = d.to_str().unwrap().to_string();
    let bin = l.bin();
    let base_env: Vec<(String, String)> = vec![
        ("PATH".into(), bin.to_string_lossy().into_owned()),
        ("LANG".into(), "C.UTF-8".into()),
        ("HOME".into(), l.home().to_string_lossy().into_owned()),
        ("TZ".into(), "UTC".into()),
        ("TMUX_TMPDIR".into(), format!("{root}/tmux")),
        (
            "CLAUDEOPS_DIR".into(),
            l.state().to_string_lossy().into_owned(),
        ),
        ("CLAUDEOPS_EXTENSIONS".into(), "0".into()),
        ("CLAUDEOPS_DIAG_LOG".into(), format!("{root}/diag.log")),
    ];
    let settings = Arc::new(TestSettings {
        bin: bin.clone(),
        base_env,
        flags: inp["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| s(x).to_string())
            .collect(),
        bwrap: inp["bwrap"].as_bool().unwrap(),
        gate: (Mutex::new(true), Condvar::new()),
        events: Mutex::new(Vec::new()),
        lenses: LensRegistry::default(),
    });
    let now = fx["now"].as_f64().unwrap();
    let home = l.home().to_string_lossy().into_owned();
    let env = RealReviewEnv::new(
        settings.clone(),
        RealPaths::under(&home, &format!("{home}/.claude/claudeops/ucli_api_key")),
    )
    .with_clock(Arc::new(move || now))
    .with_timing(Timing {
        step: Duration::from_millis(200),
        heartbeat: Duration::from_secs_f64(inp["heartbeat"].as_f64().unwrap()),
        kill_grace: Duration::from_secs_f64(inp["kill_grace"].as_f64().unwrap()),
        kill_wait: Duration::from_secs(5),
    });
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs, ReviewPaths::at(l.steward())));
    let runner = Runner::new(Arc::new(env), store, "default");
    let cfg = run_cfg(fx, inp);
    let mut target = ReviewTarget::new(s(&inp["mode"]), s(&inp["model"]), s(&inp["slug"]));
    target.effort = s(&inp["effort"]).into();
    target.lens = s(&inp["lens"]).into();
    let cwd = if inp["cwd_missing"].as_bool().unwrap() {
        format!("{root}/proj-yok")
    } else {
        format!("{root}/proj")
    };
    let action = s(&inp["action"]);
    if action == "cancel_before" {
        settings.arm();
    }
    let opts = |project: &'static str, target: &ReviewTarget| {
        // yalnız bu çağrı süresince ödünç alınır (`run_job` senkron döner)
        runner.run_job(
            &cfg,
            &RunOpts {
                project,
                cwd: &cwd,
                target,
                lang: "tr",
                manual: false,
            },
        )
    };
    let mut r = opts("proj", &target);
    let mut r2: Option<RunResult> = None;
    if r.ok {
        match action {
            "cancel_before" => {
                assert!(runner.cancel_key(&r.key));
                settings.open();
            }
            "cancel_during" => {
                let end = Instant::now() + Duration::from_secs(30);
                while !bin.join("started").exists() && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert!(bin.join("started").exists(), "sahte süreç başlamadı");
                assert!(runner.cancel_key(&r.key));
            }
            "busy_second" => {
                std::thread::sleep(Duration::from_millis(300));
                let mut t2 = target.clone();
                t2.slug = "m2".into();
                let same_proj = !s(&inp["review_slots"]).is_empty();
                r2 = Some(opts(if same_proj { "proj" } else { "proj2" }, &t2));
            }
            _ => {}
        }
        if let Some(h) = r.handle.take() {
            h.join().expect("koşu iş parçacığı çöktü");
        }
    }
    // çağrı günlüğü + sızıntı
    let mut calls = vec![];
    let mut pids = vec![];
    for ln in rd(&bin.join("calls.jsonl")).unwrap_or_default().lines() {
        let mut e: Value = serde_json::from_str(ln).unwrap();
        pids.push(
            e.as_object_mut()
                .unwrap()
                .remove("pid")
                .unwrap()
                .as_i64()
                .unwrap(),
        );
        calls.push(norm(&e, &root));
    }
    let end = Instant::now() + Duration::from_secs(20);
    let mut live: Vec<i64> = pids.iter().copied().filter(|p| alive(*p)).collect();
    while !live.is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
        live.retain(|p| alive(*p));
    }
    let sd = l.steward();
    let hist = rd(&sd.join("review_history.json")).map(|t| history_norm(&t, &root));
    let fnd = rd(&sd.join("findings.json"))
        .map(|t| norm(&find_norm(&serde_json::from_str(&t).unwrap()), &root));
    let (mut tree, mut io) = (serde_json::Map::new(), None);
    if sd.is_dir() {
        walk(&sd, &sd, &mut tree, &mut io);
    }
    let ts_re = Regex::new(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} proje=").unwrap();
    for val in tree.values_mut() {
        if let Some(t) = val[2].as_str() {
            let n = ts_re
                .replace_all(&t.replace(&root, "@ROOT@"), "@TS@ proje=")
                .into_owned();
            val[2] = Value::String(n);
        }
    }
    let pid_re = Regex::new(r"pid \d+").unwrap();
    let iores = io.map(|t| {
        let (mut evs, mut hb) = (vec![], 0);
        for ln in t.lines() {
            let e: Value = serde_json::from_str(ln).unwrap();
            let text = pid_re
                .replace_all(&s(&e["text"]).replace(&root, "@ROOT@"), "pid @PID@")
                .into_owned();
            if text.starts_with("çalışıyor:") {
                hb += 1;
                continue;
            }
            evs.push(json!([
                e["ts"],
                e["role"],
                e.get("kind").cloned().unwrap_or(Value::Null),
                text
            ]));
        }
        json!({"events": evs, "hb": hb})
    });
    let events: Vec<Value> = settings
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|(e, f)| norm(&json!([e, to_json(f)]), &root))
        .collect();
    let slots = runner.slots().active_slots();
    let res = json!({
        "ret": ret(&r), "ret2": r2.as_ref().map(ret),
        "calls": calls, "history": hist, "findings": fnd, "tree": tree,
        "io": iores, "events": events,
        "after": {"jobs": runner.running_keys(), "slots": slots, "locked": runner.review_locked()},
        "leaks": live,
    });
    let res = {
        // `ret` hata iletilerindeki kök normalize
        let mut r = res;
        r["ret"]["error"] = norm(&r["ret"]["error"], &root);
        if !r["ret2"].is_null() {
            r["ret2"]["error"] = norm(&r["ret2"]["error"], &root);
        }
        r
    };
    // anahtar sızıntı denetimi: durum ağacında ve çağrı günlüğünde ham sahte anahtar YOK
    let mut files = vec![];
    collect_files(&l.state(), &mut files);
    files.push(bin.join("calls.jsonl"));
    for f in files {
        assert!(
            !rd(&f).unwrap_or_default().contains(SK),
            "{}: anahtar sızıntısı {}",
            s(&v["name"]),
            f.display()
        );
    }
    assert!(!r.argv.join(" ").contains(SK), "argv anahtar taşımaz");
    assert!(!format!("{r:?}").contains(SK), "Debug anahtar basmaz");
    let (ret, ret2) = (res["ret"].clone(), res["ret2"].clone());
    Outcome {
        ret,
        ret2,
        res,
        pids,
    }
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_type().unwrap().is_dir() {
            collect_files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn check(fx: &Value, v: &Value, d: &Path) {
    let name = s(&v["name"]);
    let o = run_one(fx, v, d);
    assert!(
        o.res["leaks"].as_array().unwrap().is_empty(),
        "{name}: sızan süreç {:?}",
        o.res["leaks"]
    );
    let py = &v["py"];
    if let Some(rust) = v["in"]["rust"].as_object() {
        // BİLİNÇLİ FARK: Python'dan ayrışan Rust davranışı
        if let Some(b) = rust.get("busy") {
            assert_eq!(o.ret["busy"], json!(true), "{name}");
            assert_eq!(o.ret["error"], *b, "{name}");
            assert!(
                o.res["calls"].as_array().unwrap().is_empty(),
                "{name}: süreç açılmamalı"
            );
            assert!(o.res["history"].is_null(), "{name}: durum yazılmamalı");
            assert_eq!(
                o.res["after"]["locked"],
                json!(false),
                "{name}: tek-iş kilidi bırakılmalı"
            );
            assert!(
                o.res["after"]["slots"].as_object().unwrap().is_empty(),
                "{name}"
            );
        }
        if rust.get("left_to_python").is_some() {
            let rec = &o.res["history"]["pairs"]["proj|evren/m1"];
            assert_eq!(
                rec["status"],
                json!("running"),
                "{name}: kayıt running kalmalı (Python sahiplensin)"
            );
            assert_eq!(rec["detached"], json!(true), "{name}");
            let rt = d.join("state/steward/reviews");
            let mut all = vec![];
            collect_files(&rt, &mut all);
            let exts: Vec<String> = all
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            for e in [".stdout", ".stderr", ".rc"] {
                assert!(
                    exts.iter().any(|n| n.ends_with(e)),
                    "{name}: {e} akış dosyası yerinde kalmalı"
                );
            }
            assert!(
                !exts
                    .iter()
                    .any(|n| n.ends_with(".md") || n.ends_with(".error.txt")),
                "{name}: sonuç yazılmamalı: {exts:?}"
            );
            assert_eq!(o.res["after"]["jobs"], json!([]), "{name}");
            assert!(
                o.res["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e[0] == "review_left_to_python"),
                "{name}"
            );
        }
        return;
    }
    assert!(
        same(&o.ret, &py["ret"]),
        "{name}: ret\n got {}\nwant {}",
        o.ret,
        py["ret"]
    );
    assert!(
        same(&o.ret2, &py["ret2"]),
        "{name}: ret2\n got {}\nwant {}",
        o.ret2,
        py["ret2"]
    );
    for k in ["calls", "history", "findings", "tree", "events", "after"] {
        assert!(
            same(&o.res[k], &py[k]),
            "{name}: {k}\n got {}\nwant {}",
            serde_json::to_string_pretty(&o.res[k]).unwrap(),
            serde_json::to_string_pretty(&py[k]).unwrap()
        );
    }
    // `.io.jsonl`: kalp atışı SAYISI normalize (>0 olup olmadığı), olaylar sıralı
    let (gi, pi) = (&o.res["io"], &py["io"]);
    assert_eq!(gi.is_null(), pi.is_null(), "{name}: .io.jsonl varlığı");
    if !gi.is_null() {
        assert_eq!(
            gi["hb"].as_i64().unwrap() > 0,
            pi["hb"].as_i64().unwrap() > 0,
            "{name}: kalp atışı"
        );
        let sorted = |v: &Value| {
            let mut a: Vec<String> = v.as_array().unwrap().iter().map(Value::to_string).collect();
            a.sort();
            a
        };
        // stdout ve stderr AYRI iş parçacıklarında izlenir (Python): iki akış da doluysa olay SIRASI yarışa bağlıdır, çoklu küme eşit
        let fake = v["in"]["fake"].as_object().unwrap();
        let has = |keys: [&str; 2]| {
            fake.values().any(|b| {
                keys.iter()
                    .any(|k| b[*k].as_str().is_some_and(|t| !t.is_empty()))
            })
        };
        let exact = !(has(["stdout", "pre_stdout"]) && has(["stderr", "pre_stderr"]));
        if exact {
            assert!(
                same(&gi["events"], &pi["events"]),
                "{name}: io\n got {}\nwant {}",
                gi["events"],
                pi["events"]
            );
        } else {
            assert_eq!(
                sorted(&gi["events"]),
                sorted(&pi["events"]),
                "{name}: io (çoklu küme)"
            );
        }
    }
    let _ = o.pids;
}

#[test]
fn dry_runs_match_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let base = tempfile::tempdir().unwrap();
    let vs = fx["vectors"].as_array().unwrap();
    let only = std::env::var("DRYRUN_ONLY").ok();
    let mut n = 0;
    for v in vs {
        if only.as_deref().is_some_and(|o| !s(&v["name"]).contains(o)) {
            continue;
        }
        n += 1;
        check(&fx, v, base.path());
    }
    if only.is_none() {
        assert!(n >= 50, "kuru koşu sayısı: {n}");
    }
}

fn _assert_sync<T: Sync + Send>() {}
#[test]
fn runner_types_are_sync() {
    _assert_sync::<Runner>();
    _assert_sync::<cops_review_run::env::RealReviewEnv>();
    _assert_sync::<RunCfg>();
}

#[test]
fn secret_debug_never_prints_the_value() {
    let k = cops_review_run::secret::Secret::new("sk-DRYRUN-Hush");
    assert!(!format!("{k:?}").contains("Hush"));
    let pairs: cops_review_run::secret::EnvPairs = vec![("UCLI_API_KEY".into(), k)];
    assert!(!format!("{pairs:?}").contains("Hush"));
}
