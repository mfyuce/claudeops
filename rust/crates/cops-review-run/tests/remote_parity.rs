//! D9 parite: uzak kol (kapılar, `RemoteReviewDriver`, `RemoteReviewProc`, `remote_verify`, `run_job` uzak kolu), Python kehanetiyle
//! (`parity/remote_golden.py` -> `fixtures/remote.json`) bire bir. Gerçek ağ/claude/agy YOK: sahte uzak host bir BELİRTİMDİR (JSON);
//! Python ve Rust aynı belirtimi kendi sahte `RemoteReviewIo`suyla yorumlar (sanal saat, zamana göre durum önbelleği, yola göre kural
//! listesi). Karşılaştırılan: işlem dönüşleri, uzak çağrı günlüğü (yol + gövde/sorgu + zaman aşımı), olaylar, tanılama, `build` çağrıları,
//! sanal saatin son değeri; doğrulama/koşuda ayrıca `findings.json`, `review_history.json`, rapor ağacı, `.io.jsonl`.
//! Bilinçli fark etiketi `"bilinçli fark"` taşıyan vektör yok: belgelenen farklar yalnız Python'un fırlatma yollarında
//! (`_remote.get/post` istisnası, `RemoteVerifyIO.sessions` istisnası), Rust trait'i hata dönmez; bu yollar vektörlenmedi.
mod common;
use common::*;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_core::targets::{ReviewConfig, ReviewTarget};
use cops_review_run::argv::AgyEffort;
use cops_review_run::env::{RealPaths, RealReviewEnv, ReviewSettings, Timing};
use cops_review_run::evren_scale::QuotaFetch;
use cops_review_run::job::BudgetCfg;
use cops_review_run::remote::proc::default_report_ok;
use cops_review_run::remote::{
    derived_of, files_gate, folder_of, host_fresh, is_transport_error, read_full, remote_before,
    remote_denied, remote_post, running_row, wait_closed, DeniedLog, ProcTiming, ProxyVerifyIo,
    RemoteReviewDriver, RemoteReviewIo, RemoteReviewProc, RemoteVerifyCfg,
};
use cops_review_run::runner::{RunCfg, RunOpts};
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/remote.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/remote.json")).unwrap()
}

fn jp(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ── sahte uzak host (belirtim yorumlayıcısı; Python `World` ile AYNI anlam) ─────────────────────────────────────────

struct SpecIo {
    w: Value,
    now0: f64,
    mono0: f64,
    t: Mutex<f64>,
    calls: Mutex<Vec<Value>>,
    events: Mutex<Vec<Value>>,
    diag: Mutex<Vec<Value>>,
    builds: Mutex<Vec<Value>>,
    counters: Mutex<HashMap<String, usize>>,
    ref_n: Mutex<usize>,
    denied: DeniedLog,
    timing: Mutex<ProcTiming>,
}

fn matches(m: Option<&Value>, args: &Value) -> bool {
    m.and_then(Value::as_object)
        .is_none_or(|m| m.iter().all(|(k, v)| args.get(k) == Some(v)))
}

impl SpecIo {
    fn new(w: &Value, now0: f64, mono0: f64) -> Arc<SpecIo> {
        Arc::new(SpecIo {
            w: w.clone(),
            now0,
            mono0,
            t: Mutex::new(0.0),
            calls: Mutex::new(Vec::new()),
            events: Mutex::new(Vec::new()),
            diag: Mutex::new(Vec::new()),
            builds: Mutex::new(Vec::new()),
            counters: Mutex::new(HashMap::new()),
            ref_n: Mutex::new(0),
            denied: DeniedLog::new(),
            timing: Mutex::new(ProcTiming::default()),
        })
    }

    fn t(&self) -> f64 {
        *lock(&self.t)
    }

    fn pick(&self, kind: &str, path: &str, args: &Value) -> (Json, u16) {
        let rules = self
            .w
            .get(kind)
            .and_then(|k| k.get(path))
            .and_then(Value::as_array);
        for (i, rule) in rules.into_iter().flatten().enumerate() {
            if !matches(rule.get("match"), args) {
                continue;
            }
            let r: Value = if let Some(seq) = rule.get("seq").and_then(Value::as_array) {
                let key = format!("{kind}|{path}|{i}");
                let mut c = lock(&self.counters);
                let n = c.entry(key).or_insert(0);
                let item = seq[(*n).min(seq.len() - 1)].clone();
                *n += 1;
                item
            } else if let Some(bt) = rule.get("by_time").and_then(Value::as_array) {
                let t = self.t();
                let mut cur = None;
                for e in bt {
                    if e["from"].as_f64().unwrap() <= t {
                        cur = Some(e["resp"].clone());
                    }
                }
                cur.unwrap_or_else(|| bt[0]["resp"].clone())
            } else {
                rule["resp"].clone()
            };
            return (jp(&r[0]), r[1].as_u64().unwrap() as u16);
        }
        if kind == "post" {
            (jp(&json!({"ok": true})), 200)
        } else {
            (jp(&json!({"ok": false, "error": "no rule"})), 404)
        }
    }

    fn record(&self, m: &str, host: &str, path: &str, args: Value, timeout: f64) {
        lock(&self.calls)
            .push(json!({"m": m, "host": host, "path": path, "args": args, "timeout": timeout}));
    }
}

impl RemoteReviewIo for SpecIo {
    fn post(&self, host: &str, path: &str, body: Json, timeout: f64) -> (Json, u16) {
        let args = to_json(&body);
        self.record("post", host, path, args.clone(), timeout);
        self.pick("post", path, &args)
    }

    fn get(&self, host: &str, path: &str, params: &[(&str, &str)], timeout: f64) -> (Json, u16) {
        let args: serde_json::Map<String, Value> = params
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        let args = Value::Object(args);
        self.record("get", host, path, args.clone(), timeout);
        self.pick("get", path, &args)
    }

    fn status(&self, host: &str) -> Option<Json> {
        let sched = self.w.get("status")?.get(host)?.as_array()?;
        let t = self.t();
        let mut cur = None;
        for e in sched {
            if e["from"].as_f64().unwrap() <= t {
                cur = Some(e);
            }
        }
        let doc = &cur?["doc"];
        if doc.is_null() {
            return None;
        }
        let mut d = doc.as_object().unwrap().clone();
        let age = d
            .shift_remove("age")
            .and_then(|a| a.as_f64())
            .unwrap_or(0.0);
        d.entry("ok").or_insert(json!(true));
        if !d.contains_key("last_ok_at") {
            d.insert("last_ok_at".into(), json!(self.now0 + t - age));
        }
        Some(jp(&Value::Object(d)))
    }

    fn host_known(&self, host: &str) -> bool {
        match self.w.get("hosts").and_then(Value::as_array) {
            Some(h) => h.iter().any(|x| x == host),
            None => host == "h1",
        }
    }

    fn remote_actions(&self, sid: &str) -> bool {
        match self.w.get("remote_actions") {
            Some(Value::Object(o)) => o
                .get(sid)
                .or_else(|| o.get("*"))
                .map(|v| v.as_bool().unwrap_or(true))
                .unwrap_or(true),
            Some(v) => v.as_bool().unwrap_or(true),
            None => true,
        }
    }

    fn backing_off(&self, host: &str, now: f64) -> bool {
        self.w
            .get("backing_off")
            .and_then(|b| b.get(host))
            .and_then(Value::as_f64)
            .is_some_and(|u| self.now0 + u > now)
    }

    fn remote_ref(&self, _host: &str, _name: &str) -> (String, String) {
        let default = json!([["", ""]]);
        let seq = self
            .w
            .get("remote_ref")
            .unwrap_or(&default)
            .as_array()
            .unwrap();
        let mut n = lock(&self.ref_n);
        let r = &seq[(*n).min(seq.len() - 1)];
        *n += 1;
        (
            r[0].as_str().unwrap().to_string(),
            r[1].as_str().unwrap().to_string(),
        )
    }

    fn owner_of(&self, project: &str) -> String {
        self.w
            .get("owners")
            .and_then(|o| o.get(project))
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_string()
    }

    fn now(&self) -> f64 {
        self.now0 + self.t()
    }

    fn clock(&self) -> f64 {
        self.mono0 + self.t()
    }

    fn sleep(&self, secs: f64) {
        *lock(&self.t) += secs;
    }

    fn log_event(&self, sid: &str, event: &str, fields: Vec<(String, Json)>) {
        let f: serde_json::Map<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.clone(), to_json(v)))
            .collect();
        lock(&self.events).push(json!([event, sid, Value::Object(f)]));
    }

    fn diag(&self, event: &str, fields: Vec<(String, Json)>) {
        let f: serde_json::Map<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.clone(), to_json(v)))
            .collect();
        lock(&self.diag).push(json!([event, Value::Object(f)]));
    }

    fn denied_log(&self) -> &DeniedLog {
        &self.denied
    }

    fn proc_timing(&self) -> ProcTiming {
        *lock(&self.timing)
    }
}

// ── işlemler ────────────────────────────────────────────────────────────────────────────────────────────────────────

struct Ctx {
    io: Arc<SpecIo>,
    drv: Option<Arc<RemoteReviewDriver>>,
    proc: Option<Arc<RemoteReviewProc>>,
}

fn maps(v: &Value) -> Vec<Map> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| match jp(r) {
            Json::Object(m) => m,
            _ => unreachable!("satır nesne"),
        })
        .collect()
}

fn opt_str(o: Option<String>) -> Value {
    o.map_or(Value::Null, Value::String)
}

fn do_op(c: &mut Ctx, op: &Value) -> Value {
    let io = c.io.clone();
    let s = |k: &str| op[k].as_str().unwrap_or("").to_string();
    let f = |k: &str| op[k].as_f64().unwrap();
    match s("op").as_str() {
        "advance" => {
            io.sleep(f("secs"));
            Value::Null
        }
        "denied" => remote_denied(
            &*io,
            &s("name"),
            &s("actor"),
            &s("kind"),
            &s("sid"),
            &s("want"),
            &s("proj_host"),
        )
        .map_or(Value::Null, |j| to_json(&j)),
        "files_gate" => json!(files_gate(&*io, &s("host"), &s("sid"))),
        "rows" => match io.cached_rows(&s("host")) {
            None => Value::Null,
            Some(rows) => Value::Array(
                rows.into_iter()
                    .map(|m| to_json(&Json::Object(m)))
                    .collect(),
            ),
        },
        "running_row" => {
            let (fresh, row) = running_row(&*io, &s("host"), &s("name"));
            json!([
                fresh,
                row.map_or(Value::Null, |m| to_json(&Json::Object(m)))
            ])
        }
        "wait_closed" => json!(wait_closed(&*io, &s("host"), &s("name"), f("timeout"))),
        "post" => to_json(&remote_post(
            &*io,
            &s("host"),
            &s("path"),
            jp(&op["body"]),
            f("timeout"),
        )),
        "read_full" => opt_str(read_full(
            &*io,
            &s("host"),
            &s("name"),
            &s("path"),
            f("budget"),
        )),
        "before" => {
            let (b, create) = remote_before(&*io, &s("host"), &s("name"), &s("path"), &s("fname"));
            json!([opt_str(b), create])
        }
        "derived_of" => json!(derived_of(&s("name"), &s("key"))),
        "folder_of" => {
            let rows = maps(&op["rows"]);
            let refs: Vec<&Map> = rows.iter().collect();
            json!(folder_of(&refs))
        }
        "host_fresh" => {
            let st = (!op["st"].is_null()).then(|| jp(&op["st"]));
            json!(host_fresh(st.as_ref(), f("now")))
        }
        "transport" => json!(is_transport_error(
            &s("host"),
            &jp(&op["parsed"]),
            op["status"].as_u64().unwrap() as u16
        )),
        "ready" => {
            let (ok, msg) = c.drv.as_ref().unwrap().ready();
            json!([ok, msg])
        }
        "cwd" => match c.drv.as_ref().unwrap().cwd() {
            Ok(v) => json!({"ok": v}),
            Err(e) => json!({"err": e}),
        },
        "start" => to_json(&c.drv.as_ref().unwrap().start(&s("model"), &s("effort"))),
        "send" => to_json(&c.drv.as_ref().unwrap().send(&s("text"))),
        "poll" => {
            let p = c.drv.as_ref().unwrap().poll();
            json!({"running": p.running, "busy": to_json(&p.busy), "user": p.user, "assistant": p.assistant})
        }
        "read_rel" => opt_str(c.drv.as_ref().unwrap().read_rel(&s("rel"))),
        "export" => {
            let b = op["build"].clone();
            let io2 = io.clone();
            let mut build = move |before: &str| -> (Option<String>, Vec<String>) {
                lock(&io2.builds).push(json!(before));
                let written: Vec<String> = b["written"]
                    .as_array()
                    .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
                    .unwrap_or_default();
                if b["mode"] == "none" {
                    (None, written)
                } else {
                    (
                        Some(format!("{before}{}", b["add"].as_str().unwrap_or(""))),
                        written,
                    )
                }
            };
            to_json(&c.drv.as_ref().unwrap().export_file(
                &s("fname"),
                &mut build,
                op["notify"].as_str().unwrap_or(""),
            ))
        }
        "sweep" => json!(c.drv.as_ref().unwrap().sweep()),
        "stop" => {
            c.drv.as_ref().unwrap().stop();
            Value::Null
        }
        "proc" => {
            let t = &op["timing"];
            *lock(&io.timing) = ProcTiming {
                poll_seconds: t["poll"].as_f64().unwrap_or(1.0),
                min_wait: t["min_wait"].as_f64().unwrap_or(3.0),
                start_grace: t["grace"].as_f64().unwrap_or(5.0),
            };
            c.proc = Some(Arc::new(RemoteReviewProc::new(
                c.drv.clone().unwrap(),
                &s("model"),
                &s("effort"),
                &s("prompt"),
                default_report_ok,
            )));
            Value::Null
        }
        "communicate" => {
            use cops_review_run::remote::CommOutcome;
            let p = c.proc.as_ref().unwrap();
            match p.communicate(op["timeout"].as_f64(), &mut || false) {
                CommOutcome::Done(r, e) => json!({"done": [r, e], "rc": p.poll()}),
                CommOutcome::TimedOut => json!({"timeout": true, "rc": p.poll()}),
                CommOutcome::Abandoned => panic!("kanca bırakma demedi"),
            }
        }
        "abort" => {
            let p = c.proc.as_ref().unwrap();
            p.abort();
            json!({"rc": p.poll()})
        }
        "terminate" => {
            let p = c.proc.as_ref().unwrap();
            p.terminate();
            json!({"rc": p.poll()})
        }
        "wait" => {
            let p = c.proc.as_ref().unwrap();
            let w = p.wait();
            json!({"wait": w, "rc": p.poll()})
        }
        "rc" => json!({"rc": c.proc.as_ref().unwrap().poll()}),
        other => panic!("bilinmeyen işlem {other}"),
    }
}

/// Bir vektörü çalıştırır; paniklerse iletiyi (kısaltılmış) döner: tüm ayrışmalar tek koşuda görünsün.
fn catching(f: impl FnOnce()) -> Option<String> {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    std::panic::set_hook(prev);
    r.err().map(|e| {
        let m = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        m.chars().take(1500).collect()
    })
}

fn expect_same(name: &str, tag: &str, got: &Value, want: &Value) {
    assert!(
        same(got, want),
        "{name}: {tag}\n got {}\nwant {}",
        serde_json::to_string_pretty(got).unwrap(),
        serde_json::to_string_pretty(want).unwrap()
    );
}

fn run_units(fx: &Value, v: &Value) {
    let name = v["name"].as_str().unwrap();
    let spec = &v["in"];
    let io = SpecIo::new(
        spec,
        fx["now"].as_f64().unwrap(),
        fx["mono"].as_f64().unwrap(),
    );
    let drv = spec.get("project").map(|p| {
        Arc::new(RemoteReviewDriver::new(
            io.clone(),
            p.as_str().unwrap(),
            spec["host"].as_str().unwrap(),
        ))
    });
    let mut c = Ctx {
        io: io.clone(),
        drv,
        proc: None,
    };
    let mut results = Vec::new();
    for op in spec["ops"].as_array().unwrap() {
        results.push(do_op(&mut c, op));
    }
    let py = &v["py"];
    let want = py["results"].as_array().unwrap();
    for (i, (g, w)) in results.iter().zip(want).enumerate() {
        expect_same(name, &format!("işlem {i} ({})", spec["ops"][i]["op"]), g, w);
    }
    assert_eq!(results.len(), want.len(), "{name}: işlem sayısı");
    expect_same(
        name,
        "çağrılar",
        &json!(lock(&io.calls).clone()),
        &py["calls"],
    );
    expect_same(
        name,
        "olaylar",
        &json!(lock(&io.events).clone()),
        &py["events"],
    );
    expect_same(
        name,
        "tanılama",
        &json!(lock(&io.diag).clone()),
        &py["diag"],
    );
    expect_same(
        name,
        "build",
        &json!(lock(&io.builds).clone()),
        &py["builds"],
    );
    expect_same(name, "sanal saat", &json!(io.t()), &py["t"]);
}

#[test]
fn remote_units_match_python() {
    let fx = fixture();
    let mut n = 0;
    let mut ops = 0;
    let mut bad = Vec::new();
    for v in fx["vectors"].as_array().unwrap() {
        if v["kind"] == "units" {
            n += 1;
            ops += v["in"]["ops"].as_array().unwrap().len();
            if let Some(m) = catching(|| run_units(&fx, v)) {
                bad.push(m);
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n----\n")
    );
    assert!(n >= 100, "birim vektör sayısı {n}");
    assert!(ops >= 200, "işlem sayısı {ops}");
}

// ── remote_verify ────────────────────────────────────────────────────────────────────────────────────────────────────

fn verify_candidates(findings: &Value, project: &str) -> Vec<Map> {
    let mut rows: Vec<Value> = findings
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| v["project"] == project && v["state"] == "new")
        .map(|(k, v)| {
            let mut v = v.clone();
            v.as_object_mut().unwrap().insert("id".into(), json!(k));
            v
        })
        .collect();
    let key =
        |r: &Value, k: &str, d: &str| r.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
    rows.sort_by_key(|r| {
        (
            key(r, "severity", "P9"),
            key(r, "review_file", ""),
            key(r, "ref", ""),
        )
    });
    rows.truncate(20);
    maps(&Value::Array(rows))
}

fn run_verify(fx: &Value, v: &Value, d: &std::path::Path) {
    let name = v["name"].as_str().unwrap();
    let py = &v["py"];
    // yer tutucular `{0}`.. gerçek bulgu kimlikleriyle (Python aynısını yapar)
    let mut txt = v["in"].to_string();
    for (i, id) in py["ids"].as_array().unwrap().iter().enumerate() {
        txt = txt.replace(&format!("{{{i}}}"), id.as_str().unwrap());
    }
    let spec: Value = serde_json::from_str(&txt).unwrap();
    let l = Lay { d: d.to_path_buf() };
    let root = l.d.to_str().unwrap().to_string();
    reset(&l, &json!({}));
    let pre = serde_json::from_str::<Value>(
        &serde_json::to_string(&py["pre"])
            .unwrap()
            .replace("@ROOT@", &root),
    )
    .unwrap();
    std::fs::create_dir_all(l.steward()).unwrap();
    std::fs::write(
        l.steward().join("findings.json"),
        serde_json::to_string_pretty(&pre).unwrap(),
    )
    .unwrap();
    let w = world(&l, &[], 1.0, Some(1.0), None);
    let io = SpecIo::new(
        &spec,
        fx["now"].as_f64().unwrap(),
        fx["mono"].as_f64().unwrap(),
    );
    let findings_now = || -> Value {
        serde_json::from_str(&rd(&l.steward().join("findings.json")).unwrap()).unwrap()
    };
    let mut rows = if spec["rows_none"].as_bool().unwrap_or(false) {
        Vec::new()
    } else {
        verify_candidates(&findings_now(), "proj")
    };
    if let Some(n) = spec["rows_n"].as_u64() {
        rows.truncate(n as usize);
    }
    let cfg = RemoteVerifyCfg {
        sid: "default".into(),
        lang: spec["lang"].as_str().unwrap_or("tr").into(),
    };
    let project = spec["project"].as_str().unwrap_or("proj");
    let host = spec["host"].as_str().unwrap_or("h1");
    let pio = Arc::new(ProxyVerifyIo::new(io.clone()));
    let mut out = w.runner.remote_verify(
        &cfg,
        project,
        host,
        &rows,
        pio,
        spec["background"].as_bool().unwrap_or(false),
    );
    if let Some(h) = out.handle.take() {
        h.join().unwrap();
    }
    let ret = to_json(&out.json);
    let ret = json!({
        "ok": ret.get("ok").cloned().unwrap_or(Value::Null),
        "code": ret.get("code").cloned().unwrap_or(Value::Null),
        "error": ret.get("error").cloned().unwrap_or(Value::Null),
        "project": ret.get("project").cloned().unwrap_or(Value::Null),
        "host": ret.get("host").cloned().unwrap_or(Value::Null),
        "session": ret.get("session").cloned().unwrap_or(Value::Null),
        "findings": ret.get("findings").cloned().unwrap_or(Value::Null),
        "sessions": ret.get("sessions").cloned().unwrap_or(Value::Null),
    });
    expect_same(name, "dönüş", &ret, &py["ret"]);
    expect_same(
        name,
        "bulgular",
        &norm(&find_norm(&findings_now()), &root),
        &py["findings"],
    );
    let events: Vec<Value> = w
        .settings
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|(e, f)| norm(&json!([e, to_json(f)]), &root))
        .collect();
    expect_same(name, "olaylar", &json!(events), &py["events"]);
    expect_same(
        name,
        "çağrılar",
        &json!(lock(&io.calls).clone()),
        &py["calls"],
    );
    expect_same(name, "sanal saat", &json!(io.t()), &py["t"]);
    assert!(
        !w.runner.self_verify_running(""),
        "{name}: iş parçacığı kaldı"
    );
}

#[test]
fn remote_verify_matches_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let base = tempfile::tempdir().unwrap();
    let only = std::env::var("REMOTE_ONLY").ok();
    let mut n = 0;
    for v in fx["vectors"].as_array().unwrap() {
        if v["kind"] != "verify" {
            continue;
        }
        if only
            .as_deref()
            .is_some_and(|o| !v["name"].as_str().unwrap().contains(o))
        {
            continue;
        }
        n += 1;
        run_verify(&fx, v, base.path());
    }
    if only.is_none() {
        assert!(n >= 20, "doğrulama vektör sayısı {n}");
    }
}

// ── run_job uzak kolu ───────────────────────────────────────────────────────────────────────────────────────────────

struct RemSettings {
    inner: Arc<TestSettings>,
    drv: Arc<RemoteReviewDriver>,
    io: Arc<SpecIo>,
}

impl ReviewSettings for RemSettings {
    fn resolved_binary(&self, cli: &str) -> String {
        self.inner.resolved_binary(cli)
    }
    fn ucli_binary(&self) -> String {
        self.inner.ucli_binary()
    }
    fn supports_flag(&self, b: &str, f: &str) -> bool {
        self.inner.supports_flag(b, f)
    }
    fn reasoning_effort(&self, m: &str, l: &str) -> Option<String> {
        self.inner.reasoning_effort(m, l)
    }
    fn ucli_endpoint(&self) -> String {
        self.inner.ucli_endpoint()
    }
    fn agy_models(&self) -> Vec<String> {
        self.inner.agy_models()
    }
    fn agy_effort(&self) -> &dyn AgyEffort {
        self.inner.agy_effort()
    }
    fn bwrap(&self) -> Option<String> {
        self.inner.bwrap()
    }
    fn byok_ucli(&self, n: &str) -> String {
        self.inner.byok_ucli(n)
    }
    fn build_prompt(&self, p: &str, cwd: &str, lang: &str, lens: &str) -> Result<String, String> {
        self.inner.build_prompt(p, cwd, lang, lens)
    }
    fn copilot_reset(&self, now: f64) -> Option<f64> {
        self.inner.copilot_reset(now)
    }
    fn is_remote(&self, project: &str) -> bool {
        project == "proj"
    }
    fn remote_driver(&self, project: &str) -> Option<Arc<RemoteReviewDriver>> {
        (project == "proj").then(|| self.drv.clone())
    }
    fn quota(&self) -> &dyn QuotaFetch {
        self.inner.quota()
    }
    fn base_env(&self) -> Vec<(String, String)> {
        self.inner.base_env()
    }
    fn before_spawn(&self) {
        self.inner.before_spawn()
    }
    fn log_event(&self, _root: &str, event: &str, fields: Vec<(String, Json)>) {
        // Python `sw.log_event(.., paths=<nesne>)` tek listeye düşer; kimlik dizgesi değil: ""
        let f: serde_json::Map<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.clone(), to_json(v)))
            .collect();
        lock(&self.io.events).push(json!([event, "", Value::Object(f)]));
    }
}

fn run_run(fx: &Value, v: &Value, d: &std::path::Path) {
    let name = v["name"].as_str().unwrap();
    let spec = &v["in"];
    let py = &v["py"];
    let run_now = fx["run_now"].as_f64().unwrap();
    let l = Lay { d: d.to_path_buf() };
    let root = l.d.to_str().unwrap().to_string();
    for sub in ["state", "proj", "bin", "home", "agylogs"] {
        let _ = std::fs::remove_dir_all(l.d.join(sub));
    }
    for sub in ["state", "proj", "bin", "home"] {
        std::fs::create_dir_all(l.d.join(sub)).unwrap();
    }
    let ts = Arc::new(TestSettings {
        bin: l.bin(),
        base_env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        flags: Default::default(),
        bwrap: false,
        gate: (Mutex::new(true), Condvar::new()),
        events: Mutex::new(Vec::new()),
        lenses: cops_review_core::prompts::LensRegistry::default(),
    });
    let io = SpecIo::new(
        spec,
        fx["now"].as_f64().unwrap(),
        fx["mono"].as_f64().unwrap(),
    );
    let t = &spec["timing"];
    *lock(&io.timing) = ProcTiming {
        poll_seconds: t["poll"].as_f64().unwrap_or(0.5),
        min_wait: t["min_wait"].as_f64().unwrap_or(1.0),
        start_grace: t["grace"].as_f64().unwrap_or(2.0),
    };
    let drv = Arc::new(RemoteReviewDriver::new(io.clone(), "proj", "h1"));
    let settings = Arc::new(RemSettings {
        inner: ts.clone(),
        drv,
        io: io.clone(),
    });
    let home = l.home().to_string_lossy().into_owned();
    let env = RealReviewEnv::new(
        settings,
        RealPaths::under(&home, &format!("{home}/.claude/claudeops/ucli_api_key")),
    )
    .with_timing(Timing {
        step: Duration::from_millis(200),
        heartbeat: Duration::from_secs(1000),
        kill_grace: Duration::from_millis(500),
        kill_wait: Duration::from_secs(5),
    })
    .with_clock(Arc::new(move || run_now));
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs, ReviewPaths::at(l.steward())));
    let runner = cops_review_run::runner::Runner::new(Arc::new(env), store, "default");
    let cfg = RunCfg {
        review: ReviewConfig::default(),
        budget: BudgetCfg {
            review_timeout_minutes: spec["timeout_minutes"].as_f64().unwrap_or(45.0),
            ..BudgetCfg::default()
        },
        review_slots: spec["slots"].as_str().unwrap_or("evren=1").into(),
        ..RunCfg::default()
    };
    let mode = spec["mode"].as_str().unwrap_or("evren");
    let mut target = ReviewTarget::new(mode, "glm-5.3", "glm-5.3");
    target.effort = spec["effort"].as_str().unwrap_or("").into();
    let cancel_before = spec["action"] == "cancel_before";
    if cancel_before {
        ts.arm();
    }
    let mut r = runner.run_job(
        &cfg,
        &RunOpts {
            project: "proj",
            cwd: "",
            target: &target,
            lang: "tr",
            manual: false,
        },
    );
    if cancel_before && r.ok {
        assert!(runner.cancel_key(&r.key), "{name}: iş kaydı yok");
        ts.open();
    }
    if let Some(h) = r.handle.take() {
        h.join().expect("koşu iş parçacığı çöktü");
    }
    // dönüş
    let ret = json!({
        "ok": r.ok, "busy": r.busy, "error": r.error.as_ref().map_or(Value::Null, |e| json!(norm(&json!(e), &root))),
        "key": if r.key.is_empty() { Value::Null } else { json!(r.key) },
        "argv": if r.argv.is_empty() { Value::Null } else { json!(r.argv) },
        "deferred": r.deferred,
    });
    // Temsil farkı (bilinçli): hata dönüşünde Python `key` koymaz, Rust çift anahtarını da döner (üst katman kullanmaz).
    let (mut ret, want_ret) = (ret, py["ret"].clone());
    if !r.ok {
        ret["key"] = Value::Null;
        assert_eq!(
            want_ret["key"],
            Value::Null,
            "{name}: Python hata dönüşünde key vermez"
        );
    }
    expect_same(name, "dönüş", &ret, &want_ret);
    // durum belgeleri
    let steward = l.steward();
    let hist = rd(&steward.join("review_history.json"));
    let got_hist = hist
        .as_deref()
        .map(|t| find_norm(&history_norm(t, &root, false)));
    match (&got_hist, &py["history"]) {
        (None, Value::Null) => {}
        (Some(g), w) => expect_same(name, "geçmiş", g, w),
        (None, w) => panic!("{name}: geçmiş yok, beklenen {w}"),
    }
    let fnd = rd(&steward.join("findings.json")).map(|t| {
        norm(
            &find_norm(&serde_json::from_str::<Value>(&t).unwrap()),
            &root,
        )
    });
    expect_same(
        name,
        "bulgular",
        &fnd.unwrap_or(Value::Null),
        &py["findings"],
    );
    // rapor ağacı (yalnız dosyalar) ve sohbet kaydı
    let mut tree = serde_json::Map::new();
    let mut io_text = None;
    if steward.exists() {
        walk(&steward, &steward, &mut tree, &mut io_text);
    }
    let files: serde_json::Map<String, Value> =
        tree.into_iter().filter(|(_, v)| !v[2].is_null()).collect();
    let ts_rx = regex::Regex::new(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} proje=").unwrap();
    let files: serde_json::Map<String, Value> = files
        .into_iter()
        .map(|(k, v)| {
            let mut v = v;
            if let Some(t) = v[2].as_str() {
                v[2] = json!(ts_rx.replace_all(t, "@TS@ proje="));
            }
            (k, v)
        })
        .collect();
    expect_same(
        name,
        "ağaç",
        &norm(&Value::Object(files), &root),
        &py["tree"],
    );
    let io_rows = io_text.map(|t| {
        let rx = regex::Regex::new(r"pid \d+").unwrap();
        Value::Array(
            t.lines()
                .map(|ln| {
                    let e: Value = serde_json::from_str(ln).unwrap();
                    let text = rx.replace_all(e["text"].as_str().unwrap(), "pid @PID@");
                    json!([
                        e["ts"],
                        e["role"],
                        e.get("kind").cloned().unwrap_or(Value::Null),
                        text.replace(&root, "@ROOT@")
                    ])
                })
                .collect(),
        )
    });
    expect_same(
        name,
        "sohbet kaydı",
        &io_rows.unwrap_or(Value::Null),
        &py["io"],
    );
    expect_same(
        name,
        "olaylar",
        &json!(lock(&io.events).clone()),
        &py["events"],
    );
    expect_same(
        name,
        "çağrılar",
        &json!(lock(&io.calls).clone()),
        &py["calls"],
    );
    expect_same(name, "sanal saat", &json!(io.t()), &py["t"]);
    assert!(runner.running_keys().is_empty(), "{name}: koşu kaydı kaldı");
    assert!(runner.busy_keys().is_empty(), "{name}: yuva kaldı");
    assert_eq!(py["after"]["jobs"], json!([]));
    assert_eq!(py["after"]["slots"], json!({}));
    assert_eq!(py["after"]["locked"], json!(false));
}

#[test]
fn remote_run_matches_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let base = tempfile::tempdir().unwrap();
    let only = std::env::var("REMOTE_ONLY").ok();
    let mut n = 0;
    let mut bad = Vec::new();
    for v in fx["vectors"].as_array().unwrap() {
        if v["kind"] != "run" {
            continue;
        }
        if only
            .as_deref()
            .is_some_and(|o| !v["name"].as_str().unwrap().contains(o))
        {
            continue;
        }
        n += 1;
        if let Some(m) = catching(|| run_run(&fx, v, base.path())) {
            bad.push(m);
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n----\n")
    );
    if only.is_none() {
        assert!(n >= 12, "koşu vektör sayısı {n}");
    }
}

// ── adlandırma ve toplam ───────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn review_session_name_is_not_a_project_session() {
    // `rvw_<proje>` proje adıyla BAŞLAMAZ: değnekçi onu proje oturumu saymaz (kayıtsız/ad hoc)
    assert!(!derived_of("rvw_x", "x"));
    assert!(!derived_of("rvw_proj", "proj"));
    assert!(derived_of("x20261201_2", "x"));
    let drv = RemoteReviewDriver::new(SpecIo::new(&json!({}), 0.0, 0.0), "proj", "h1");
    assert_eq!(drv.session, "rvw_proj");
    // 48 karakter kesimi
    let long = "p".repeat(80);
    let d2 = RemoteReviewDriver::new(SpecIo::new(&json!({}), 0.0, 0.0), &long, "h1");
    assert_eq!(d2.session.chars().count(), 48);
    assert!(d2.session.starts_with("rvw_pppp"));
}

#[test]
fn fixture_has_enough_vectors_and_no_secret() {
    let fx = fixture();
    let vs = fx["vectors"].as_array().unwrap();
    assert!(vs.len() >= 60, "vektör sayısı {}", vs.len());
    let names: std::collections::HashSet<&str> =
        vs.iter().map(|v| v["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), vs.len(), "yinelenen ad");
    let all = serde_json::to_string(&fx).unwrap();
    assert!(
        !all.contains("sk-"),
        "fixture anahtar benzeri metin taşıyor"
    );
}
