//! `watch.py` InputSender / HistoryClient / ActionRunner: Rust <-> Python GERÇEK sınıf PARİTE (sahte HTTP/kilit/eylem, gerçek iş parçacıkları).
use cops_cli::watch::clients::*;
use cops_cli::watch::input::{ActResult, Actions, History, Sender};
use cops_cli::watch::size::NetErr;
use cops_cli::watch::transport::{HttpGet, TransportError};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

fn oracle(spec: &Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_clients_oracle.py")
            .to_str()
            .unwrap(),
    ])
    .env_clear()
    .env("PYTHONPATH", root.join("py"))
    .env("PYTHONHASHSEED", "0")
    .env("HOME", std::env::var("HOME").unwrap_or_default())
    .env("PATH", "/usr/bin:/bin")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Ok(u) = std::env::var("PYTHONUSERBASE") {
        c.env("PYTHONUSERBASE", u);
    }
    let mut ch = c.spawn().unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "oracle: {}{}",
        String::from_utf8_lossy(&o.stderr),
        String::from_utf8_lossy(&o.stdout)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "zaman aşımı: {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
}
impl Gate {
    fn wait(&self) {
        let mut o = self.open.lock().unwrap();
        let t0 = Instant::now();
        while !*o && t0.elapsed() < Duration::from_secs(10) {
            o = self
                .cv
                .wait_timeout(o, Duration::from_millis(50))
                .unwrap()
                .0;
        }
    }
    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

struct FakeHttp {
    log: Arc<Mutex<Vec<Value>>>,
    replies: Mutex<VecDeque<Value>>,
    gate: Arc<Gate>,
    calls: Arc<AtomicU64>,
}
impl FakeHttp {
    fn reply(&self) -> Result<Vec<u8>, NetErr> {
        self.gate.wait();
        let r = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| json!({"body": "{\"ok\": true}"}));
        if let Some(c) = r.get("http") {
            return Err(NetErr::Http(c.as_u64().unwrap() as u16));
        }
        if let Some(m) = r.get("urlerr").or(r.get("oserr")) {
            return Err(NetErr::Other(m.as_str().unwrap().into()));
        }
        Ok(r["body"].as_str().unwrap().as_bytes().to_vec())
    }
}
impl HttpPost for FakeHttp {
    fn post(&self, url: &str, token: &str, body: &[u8], timeout: f64) -> Result<Vec<u8>, NetErr> {
        self.log.lock().unwrap().push(json!([
            "call",
            url,
            format!("Bearer {token}"),
            POST_CONTENT_TYPE,
            String::from_utf8_lossy(body),
            timeout as i64,
            "POST"
        ]));
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.reply()
    }
}
impl HttpGet for FakeHttp {
    fn get(&self, url: &str, token: &str, timeout: f64) -> Result<Vec<u8>, NetErr> {
        self.log.lock().unwrap().push(json!([
            "call",
            url,
            format!("Bearer {token}"),
            Value::Null,
            Value::Null,
            timeout,
            "GET"
        ]));
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.reply()
    }
}

struct Env {
    http: Arc<FakeHttp>,
    log: Arc<Mutex<Vec<Value>>>,
    gate: Arc<Gate>,
    calls: Arc<AtomicU64>,
    token: TokenFn,
}
fn env(spec: &Value) -> Env {
    let log = Arc::new(Mutex::new(vec![]));
    let gate = Arc::new(Gate::default());
    if !spec.get("gate").and_then(Value::as_bool).unwrap_or(false) {
        gate.release();
    }
    let calls = Arc::new(AtomicU64::new(0));
    let http = Arc::new(FakeHttp {
        log: log.clone(),
        replies: Mutex::new(
            spec.get("replies")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .into(),
        ),
        gate: gate.clone(),
        calls: calls.clone(),
    });
    let tokv: Option<String> = match spec.get("token") {
        Some(Value::Null) => None,
        Some(v) => v.as_str().map(String::from),
        None => Some("tok".into()),
    };
    let token: TokenFn = Arc::new(move || {
        tokv.clone().ok_or(TransportError {
            detail: "tokensiz".into(),
            auth: true,
        })
    });
    Env {
        http,
        log,
        gate,
        calls,
        token,
    }
}

fn run_sender(spec: &Value) -> Value {
    let e = env(spec);
    let n = Arc::new(AtomicU64::new(0));
    let new_id: Arc<dyn Fn() -> String + Send + Sync> =
        Arc::new(move || format!("id{:04}", n.fetch_add(1, Ordering::SeqCst) + 1));
    let mut s = InputSender::new(
        8765,
        spec["host"].as_str().unwrap(),
        spec["session"].as_str().unwrap(),
        e.token.clone(),
        e.http.clone(),
        new_id,
    );
    let mut out = vec![];
    for op in spec["ops"].as_array().unwrap() {
        let k = op[0].as_str().unwrap();
        out.push(match k {
            "submit" => match s.try_submit(op[1].as_str().unwrap(), op[2].as_str().unwrap()) {
                Ok(n) => json!(n),
                Err(_) => json!("ValueError"),
            },
            "wait_idle" => {
                wait_for("idle", || s.inflight() == 0);
                Value::Null
            }
            "take" => json!(s
                .take_results()
                .into_iter()
                .map(|(a, b, c, d)| json!([a, b, c, d]))
                .collect::<Vec<_>>()),
            "inflight" => json!(s.inflight()),
            "release" => {
                e.gate.release();
                Value::Null
            }
            "wait_calls" => {
                wait_for("calls", || {
                    e.calls.load(Ordering::SeqCst) >= op[1].as_u64().unwrap()
                });
                Value::Null
            }
            "close" => {
                s.close_wait(op[1].as_f64().unwrap());
                Value::Null
            }
            o => panic!("op {o}"),
        });
    }
    let log = e.log.lock().unwrap().clone();
    json!({"out": out, "log": log})
}

fn run_history(spec: &Value) -> Value {
    let e = env(spec);
    let mut h = HistoryClient::new(
        8765,
        spec["host"].as_str().unwrap(),
        spec["session"].as_str().unwrap(),
        e.token.clone(),
        e.http.clone(),
    );
    let mut out = vec![];
    for op in spec["ops"].as_array().unwrap() {
        out.push(match op[0].as_str().unwrap() {
            "request" => {
                h.request(op[1].as_i64().unwrap(), op[2].as_i64().unwrap());
                Value::Null
            }
            "wait_calls" => {
                wait_for("calls", || {
                    e.calls.load(Ordering::SeqCst) >= op[1].as_u64().unwrap()
                });
                Value::Null
            }
            "release" => {
                e.gate.release();
                Value::Null
            }
            "wait_idle" => {
                wait_for("idle", || !h.busy());
                Value::Null
            }
            "busy" => json!(h.busy()),
            "take" => json!(h
                .take_results()
                .into_iter()
                .map(|(a, b, p, er)| json!([a, b, p, er]))
                .collect::<Vec<_>>()),
            "close" => {
                h.close();
                Value::Null
            }
            o => panic!("op {o}"),
        });
    }
    let log = e.log.lock().unwrap().clone();
    json!({"out": out, "log": log})
}

struct FLock {
    b: String,
    log: Arc<Mutex<Vec<Value>>>,
}
impl ActionLockT for FLock {
    fn acquire(&mut self) -> Result<(), LockErr> {
        self.log.lock().unwrap().push(json!(["acquire", self.b]));
        match self.b.as_str() {
            "busy" => Err(LockErr::Busy(
                "bu oturumda başka bir pencere eylemi sürüyor".into(),
            )),
            "other" => Err(LockErr::Other("KeyError".into())),
            _ => Ok(()),
        }
    }
    fn release(&mut self) {
        self.log.lock().unwrap().push(json!(["release"]));
    }
}

fn run_action(spec: &Value) -> Value {
    let log = Arc::new(Mutex::new(vec![]));
    let calls = Arc::new(AtomicU64::new(0));
    let rgate = Arc::new(Gate::default());
    let runs: Arc<Mutex<VecDeque<Value>>> =
        Arc::new(Mutex::new(spec["runs"].as_array().unwrap().clone().into()));
    let locks: Arc<Mutex<VecDeque<Value>>> =
        Arc::new(Mutex::new(spec["locks"].as_array().unwrap().clone().into()));
    let (l1, c1, g1, r1) = (log.clone(), calls.clone(), rgate.clone(), runs.clone());
    let run: RunFn = Arc::new(move |id, host, session, on_step| {
        let r = r1.lock().unwrap().pop_front().unwrap();
        l1.lock().unwrap().push(json!(["run", id, host, session]));
        c1.fetch_add(1, Ordering::SeqCst);
        for st in r
            .get("steps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            on_step(st.as_str().unwrap());
        }
        if r.get("gate").and_then(Value::as_bool).unwrap_or(false) {
            g1.wait();
        }
        if let Some(t) = r.get("raise").and_then(Value::as_str) {
            return Err(t.to_string());
        }
        Ok(ActResult {
            ok: r["result"][0].as_bool().unwrap(),
            message: r["result"][1].as_str().unwrap().into(),
        })
    });
    let l2 = log.clone();
    let factory: LockFactory = Arc::new(move |host, name| {
        l2.lock().unwrap().push(json!(["lock", host, name]));
        let b = locks.lock().unwrap().pop_front().unwrap();
        Box::new(FLock {
            b: b.as_str().unwrap().into(),
            log: l2.clone(),
        })
    });
    let mut a = ActionRunner::new(
        spec["host"].as_str().unwrap(),
        spec["session"].as_str().unwrap(),
        run,
        factory,
    );
    let mut out = vec![];
    for op in spec["ops"].as_array().unwrap() {
        out.push(match op[0].as_str().unwrap() {
            "start" => json!(a.start(op[1].as_str().unwrap())),
            "wait_calls" => {
                wait_for("calls", || {
                    calls.load(Ordering::SeqCst) >= op[1].as_u64().unwrap()
                });
                Value::Null
            }
            "wait_steps" => {
                wait_for("step", || a.progress().1 == op[1].as_str().unwrap());
                Value::Null
            }
            "progress" => {
                let (l, s) = a.progress();
                json!([l, s])
            }
            "busy" => json!(a.busy()),
            "release" => {
                rgate.release();
                Value::Null
            }
            "wait_idle" => {
                wait_for("idle", || !a.busy());
                Value::Null
            }
            "take" => match a.take_result() {
                None => Value::Null,
                Some((i, r)) => json!([i, r.ok, r.message]),
            },
            "close" => {
                a.close_wait(op[1].as_f64().unwrap());
                Value::Null
            }
            o => panic!("op {o}"),
        });
    }
    let log = log.lock().unwrap().clone();
    json!({"out": out, "log": log})
}

fn check(name: &str, mode: &str, mut spec: Value) {
    spec["mode"] = json!(mode);
    spec["host"] = spec.get("host").cloned().unwrap_or(json!("node_b"));
    spec["session"] = spec.get("session").cloned().unwrap_or(json!("hc 54"));
    let py = oracle(&spec);
    let rs = match mode {
        "sender" => run_sender(&spec),
        "history" => run_history(&spec),
        _ => run_action(&spec),
    };
    assert_eq!(py, rs, "{name}");
}

fn body(v: Value) -> Value {
    json!({"body": v.to_string()})
}

#[test]
fn sender_matches_python() {
    let ok = json!({"body": "{\"ok\": true}"});
    check(
        "basic",
        "sender",
        json!({"replies": [
            ok.clone(), ok.clone(), ok.clone(),
            body(json!({"ok": false, "error": "reddedildi"})), body(json!({"ok": false, "error": 5})),
            body(json!({"ok": false, "error": [1, "a", null, true]})), body(json!({"ok": false, "error": {}})),
            body(json!({"ok": false, "error": {"k": "ş"}})), body(json!({"ok": false})), body(json!({"ok": 0, "error": ""})),
            json!({"body": "çöp"}), json!({"body": "[]"}), json!({"body": "\"x\""}), body(json!({"ok": 1})),
            json!({"http": 401}), json!({"http": 403}), json!({"http": 500}),
        ], "ops": [
            ["submit", "text", "merhaba \"dünya\" \\ \n\t\u{7f} 😀 \u{1}"], ["submit", "key", "Enter"], ["submit", "raw", "ab\u{1b}[A"],
            ["submit", "text", "a"], ["submit", "text", "b"], ["submit", "text", "c"], ["submit", "text", "d"], ["submit", "text", "e"],
            ["submit", "text", "f"], ["submit", "text", "g"], ["submit", "text", "h"], ["submit", "text", "i"], ["submit", "text", "j"],
            ["submit", "text", "k"], ["submit", "key", "l"], ["submit", "key", "m"], ["submit", "raw", "n"],
            ["wait_idle"], ["inflight"], ["take"], ["take"], ["submit", "bilinmeyen", "x"],
        ]}),
    );
    check(
        "transport-retry",
        "sender",
        json!({"replies": [
        {"oserr": "Connection refused"}, {"oserr": "boom"}, {"urlerr": "timed out"},   // 3 deneme, aynı id
        {"urlerr": "x"}, {"oserr": "y"}, {"body": "{\"ok\": true}"},                   // 3. denemede başarı
        {"oserr": "z"}, {"body": "{\"ok\": false, \"error\": \"ret\"}"},               // ret: yeniden denenmez
        {"oserr": "p"}, {"http": 502},
    ], "ops": [["submit", "text", "bir"], ["submit", "key", "iki"], ["submit", "raw", "üç"], ["submit", "text", "dört"],
        ["wait_idle"], ["take"]]}),
    );
    check(
        "no-token",
        "sender",
        json!({"token": null, "ops": [["submit", "text", "x"], ["wait_idle"], ["take"]]}),
    );
    check(
        "order-gate",
        "sender",
        json!({"gate": true, "ops": [
            ["submit", "text", "1"], ["submit", "key", "Up"], ["submit", "raw", "3"], ["wait_calls", 1], ["inflight"], ["take"],
            ["release"], ["wait_idle"], ["take"], ["inflight"],
        ]}),
    );
    check(
        "close-waits",
        "sender",
        json!({"ops": [["submit", "text", "1"], ["submit", "text", "2"], ["submit", "text", "3"], ["close", 5.0], ["take"], ["inflight"]]}),
    );
    check(
        "close-timeout",
        "sender",
        json!({"gate": true, "ops": [
            ["submit", "text", "1"], ["wait_calls", 1], ["close", 0.05], ["take"], ["inflight"], ["release"], ["wait_idle"], ["take"],
        ]}),
    );
    check(
        "close-unused",
        "sender",
        json!({"ops": [["close", 0.1], ["inflight"]]}),
    );
}

#[test]
fn history_matches_python() {
    let good = |s: i64| {
        body(json!({"ok": true, "start": s, "end": s + 2, "history_size": 500, "text": "a\nb\nc"}))
    };
    check(
        "replies",
        "history",
        json!({"replies": [
            good(-3), json!({"http": 404}), json!({"http": 401}), json!({"http": 500}), json!({"oserr": "kapalı"}),
            json!({"body": "çöp"}), body(json!({"ok": true, "start": 1, "history_size": 5, "text": 7})),
            body(json!({"ok": true, "start": 1.5, "history_size": 5, "text": ""})), body(json!({"ok": true, "start": true, "history_size": false, "text": ""})),
            body(json!({"ok": false, "error": {"a": 1}})), body(json!([1])), body(json!({"ok": true, "start": 1, "history_size": 5})),
        ], "ops": [
            ["request", -3, -1], ["wait_idle"], ["take"], ["request", 0, 1], ["wait_idle"], ["take"], ["request", 2, 3], ["wait_idle"], ["take"],
            ["request", 4, 5], ["wait_idle"], ["take"], ["request", 6, 7], ["wait_idle"], ["take"], ["request", 8, 9], ["wait_idle"], ["take"],
            ["request", 10, 11], ["wait_idle"], ["take"], ["request", 12, 13], ["wait_idle"], ["take"], ["request", 14, 15], ["wait_idle"], ["take"],
            ["request", 16, 17], ["wait_idle"], ["take"], ["request", 18, 19], ["wait_idle"], ["take"], ["request", 20, 21], ["wait_idle"], ["take"],
            ["busy"], ["take"],
        ]}),
    );
    check(
        "latest-wins",
        "history",
        json!({"gate": true, "replies": [good(1), good(5), good(9)], "ops": [
            ["request", 1, 2], ["wait_calls", 1], ["busy"], ["request", 3, 4], ["request", 5, 6], ["busy"], ["take"],
            ["release"], ["wait_idle"], ["busy"], ["take"], ["take"],
        ]}),
    );
    check(
        "close",
        "history",
        json!({"gate": true, "replies": [good(1)], "ops": [
            ["request", 1, 2], ["wait_calls", 1], ["request", 3, 4], ["close"], ["release"], ["wait_idle"], ["take"], ["request", 7, 8], ["busy"], ["take"],
        ]}),
    );
    check(
        "no-token",
        "history",
        json!({"token": null, "ops": [["request", 1, 2], ["wait_idle"], ["take"]]}),
    );
    check(
        "encoding",
        "history",
        json!({"host": "h:x", "session": "ş&=ü/~.-_ b", "ops": [["request", -500, 23], ["wait_idle"], ["take"]]}),
    );
}

#[test]
fn actions_match_python() {
    let rr = |steps: Value, gate: bool, ok: bool, msg: &str| json!({"steps": steps, "gate": gate, "result": [ok, msg]});
    check(
        "simple",
        "action",
        json!({"runs": [rr(json!(["a", "b"]), false, true, "✓ tamam")], "locks": ["ok"], "ops": [
            ["start", "stop"], ["wait_idle"], ["take"], ["take"], ["busy"], ["progress"],
        ]}),
    );
    check(
        "gated",
        "action",
        json!({"runs": [rr(json!(["adım1"]), true, false, "✗ olmadı\nsatır")], "locks": ["ok"], "ops": [
            ["busy"], ["progress"], ["start", "handover"], ["wait_calls", 1], ["wait_steps", "adım1"], ["progress"], ["busy"], ["start", "stop"],
            ["take"], ["release"], ["wait_idle"], ["take"], ["take"], ["progress"],
        ]}),
    );
    check(
        "lock-busy-other",
        "action",
        json!({"runs": [rr(json!([]), false, true, "x")], "locks": ["busy", "other", "ok"], "ops": [
            ["start", "reset"], ["wait_idle"], ["take"], ["start", "restart"], ["wait_idle"], ["take"], ["start", "newchat"], ["wait_idle"], ["take"],
        ]}),
    );
    check(
        "raise",
        "action",
        json!({"runs": [{"raise": "RuntimeError"}, rr(json!([]), false, true, "sonra")], "locks": ["ok", "ok"], "ops": [
            ["start", "stop"], ["wait_idle"], ["take"], ["start", "stop"], ["wait_idle"], ["take"],
        ]}),
    );
    check(
        "unknown-label",
        "action",
        json!({"runs": [rr(json!([]), true, true, "z")], "locks": ["ok"], "ops": [
            ["start", "zzz"], ["wait_calls", 1], ["progress"], ["release"], ["wait_idle"], ["take"],
        ]}),
    );
    check(
        "close-waits",
        "action",
        json!({"runs": [rr(json!(["s"]), true, true, "bitti")], "locks": ["ok"], "ops": [
            ["close", 0.1], ["start", "stop"], ["wait_calls", 1], ["close", 0.05], ["busy"], ["release"], ["close", 5.0], ["busy"], ["take"],
        ]}),
    );
}
