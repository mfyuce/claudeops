//! `watch.py` taşıyıcıları (Ws/Rest mantığı, read_token, sorgu, zarf, hata sınıflama): Rust <-> Python GERÇEK sınıflar PARİTE.
//! Sahte HTTP/WS/saat/uyku; ağ ve gerçek soket yok.
use cops_cli::watch::size::NetErr;
use cops_cli::watch::transport::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;

fn oracle(spec: &Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_transport_oracle.py")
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
        "oracle: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn te(e: &TransportError) -> Value {
    json!({"detail": e.detail, "auth": e.auth})
}

fn wsexc(e: &Value) -> WsExc {
    WsExc {
        status: e.get("status").and_then(Value::as_i64),
        type_name: e["type"].as_str().unwrap().into(),
        msg: e["msg"].as_str().unwrap().into(),
    }
}

#[test]
fn static_helpers_match_python() {
    let d = std::env::temp_dir().join(format!("wtp-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("ok"), " abc\n").unwrap();
    std::fs::write(d.join("empty"), "").unwrap();
    std::fs::write(d.join("ws"), " \n\t").unwrap();
    let paths: Vec<String> = ["ok", "empty", "ws", "yok", ""]
        .iter()
        .map(|p| {
            if p.is_empty() {
                d.display().to_string()
            } else {
                d.join(p).display().to_string()
            }
        })
        .collect();
    let names = [("local", "s1"), ("node_b", "hc 54"), ("h:x", "ş&=ü/~.-_")];
    let msgs = [
        "",
        "x",
        "[]",
        "{}",
        "{\"type\":\"term\",\"data\":{\"ok\":true}}",
        "{\"type\":\"term\",\"data\":[1]}",
        "{\"type\":\"other\",\"data\":{}}",
        "{\"type\":\"term\"}",
        "{\"type\":\"term\",\"data\":{}}",
        "{\"type\":1,\"data\":{}}",
        "null",
    ];
    let excs = vec![
        json!({"type": "InvalidStatus", "msg": "boom", "status": 401}),
        json!({"type": "InvalidStatus", "msg": "boom", "status": 403}),
        json!({"type": "InvalidStatus", "msg": "", "status": 502}),
        json!({"type": "ConnectionClosed", "msg": "no close frame"}),
        json!({"type": "OSError", "msg": ""}),
        json!({"type": "X", "msg": "m", "status": 0}),
    ];
    let spec =
        json!({"mode": "static", "paths": paths, "names": names, "msgs": msgs, "excs": excs});
    let py = oracle(&spec);
    let tok: Vec<Value> = paths
        .iter()
        .map(|p| match read_token(Path::new(p)) {
            Ok(t) => json!({"ok": t}),
            Err(e) => json!({"err": te(&e)}),
        })
        .collect();
    assert_eq!(Value::Array(tok), py["token"]);
    assert_eq!(
        json!(names.iter().map(|(h, n)| query(h, n)).collect::<Vec<_>>()),
        py["q"]
    );
    assert_eq!(
        json!(names
            .iter()
            .map(|(h, n)| ws_query(h, n))
            .collect::<Vec<_>>()),
        py["wq"]
    );
    let pm: Vec<Value> = msgs
        .iter()
        .map(|m| parse_term_message(m.as_bytes()).unwrap_or(Value::Null))
        .collect();
    assert_eq!(Value::Array(pm), py["parse"]);
    assert_eq!(
        Value::Array(excs.iter().map(|e| te(&ws_error(&wsexc(e)))).collect()),
        py["wserr"]
    );
    assert_eq!(
        py["consts"],
        json!([
            HTTP_TIMEOUT_SECONDS,
            REST_LIVE_INTERVAL_SECONDS,
            REST_WAITING_INTERVAL_SECONDS,
            WS_SILENCE_SECONDS,
            WS_MAX_MESSAGE_BYTES,
            WS_POLL_INTERVAL_SECONDS,
            WS_CLOSE_TIMEOUT_SECONDS
        ])
    );
    let _ = std::fs::remove_dir_all(&d);
}

struct FakeConn {
    script: VecDeque<Value>,
    now: Rc<Cell<f64>>,
    log: Rc<RefCell<Vec<Value>>>,
}
impl WsConn for FakeConn {
    fn recv(&mut self, timeout: f64) -> Recv {
        self.log.borrow_mut().push(json!(["recv", timeout]));
        let s = self.script.pop_front().unwrap();
        self.now
            .set(self.now.get() + s.get("dt").and_then(Value::as_f64).unwrap_or(0.0));
        if s.get("timeout").is_some() {
            return Recv::Timeout;
        }
        if let Some(e) = s.get("err") {
            return Recv::Err(wsexc(e));
        }
        Recv::Msg(s["msg"].as_str().unwrap().as_bytes().to_vec())
    }
    fn close(&mut self) {
        self.log.borrow_mut().push(json!(["close"]));
    }
}
struct FakeConnect {
    spec: Value,
    now: Rc<Cell<f64>>,
    log: Rc<RefCell<Vec<Value>>>,
}
impl WsConnect for FakeConnect {
    fn connect(&self, url: &str, auth: &str) -> Result<Box<dyn WsConn>, WsExc> {
        // Python kwargs sıralı (anahtar adına göre): additional_headers, close_timeout, max_size, open_timeout, ping_interval
        self.log.borrow_mut().push(json!(["connect", url, [
            ["additional_headers", {"Authorization": auth}], ["close_timeout", WS_CLOSE_TIMEOUT_SECONDS],
            ["max_size", WS_MAX_MESSAGE_BYTES], ["open_timeout", HTTP_TIMEOUT_SECONDS], ["ping_interval", Value::Null]]]));
        if let Some(e) = self.spec.get("connect_err") {
            return Err(wsexc(e));
        }
        Ok(Box::new(FakeConn {
            script: self.spec["script"].as_array().unwrap().clone().into(),
            now: self.now.clone(),
            log: self.log.clone(),
        }))
    }
}

fn token_fn(spec: &Value) -> impl Fn() -> Result<String, TransportError> {
    let t = match spec.get("token") {
        Some(Value::Null) => None,
        Some(v) => v.as_str().map(String::from),
        None => Some("tok".to_string()),
    };
    move || {
        t.clone().ok_or(TransportError {
            detail: "tokensiz".into(),
            auth: true,
        })
    }
}

fn run_ws(spec: &Value) -> Value {
    let now = Rc::new(Cell::new(
        spec.get("t0").and_then(Value::as_f64).unwrap_or(0.0),
    ));
    let log = Rc::new(RefCell::new(vec![]));
    let conn = FakeConnect {
        spec: spec.clone(),
        now: now.clone(),
        log: log.clone(),
    };
    let tok = token_fn(spec);
    let n2 = now.clone();
    let clock = move || n2.get();
    let t = WsTransport::new(
        8765,
        spec["host"].as_str().unwrap(),
        spec["session"].as_str().unwrap(),
        &conn,
        &tok,
        &clock,
    );
    let items = RefCell::new(vec![]);
    let limit = spec["stop_after"].as_u64().unwrap() as usize;
    let stopped = Cell::new(false);
    let r = t.run(
        &|| stopped.get(),
        &|| spec["tick"].as_f64().unwrap(),
        &mut |it| {
            items.borrow_mut().push(it.unwrap_or(Value::Null));
            if items.borrow().len() >= limit {
                stopped.set(true);
            }
        },
    );
    json!({"items": items.into_inner(), "log": log.borrow().clone(), "err": r.err().map(|e| te(&e)), "url": t.url})
}

struct FakeHttp {
    replies: RefCell<VecDeque<Value>>,
    now: Rc<Cell<f64>>,
    log: Rc<RefCell<Vec<Value>>>,
}
impl HttpGet for FakeHttp {
    fn get(&self, url: &str, token: &str, timeout: f64) -> Result<Vec<u8>, NetErr> {
        self.log
            .borrow_mut()
            .push(json!(["get", url, format!("Bearer {token}"), timeout]));
        let r = self.replies.borrow_mut().pop_front().unwrap();
        self.now
            .set(self.now.get() + r.get("dt").and_then(Value::as_f64).unwrap_or(0.0));
        if let Some(c) = r.get("http") {
            return Err(NetErr::Http(c.as_u64().unwrap() as u16));
        }
        if let Some(m) = r.get("urlerr").or(r.get("oserr")) {
            return Err(NetErr::Other(m.as_str().unwrap().into()));
        }
        Ok(r["body"].as_str().unwrap().as_bytes().to_vec())
    }
}

fn run_rest(spec: &Value) -> Value {
    let now = Rc::new(Cell::new(0.0));
    let log = Rc::new(RefCell::new(vec![]));
    let http = FakeHttp {
        replies: RefCell::new(spec["replies"].as_array().unwrap().clone().into()),
        now: now.clone(),
        log: log.clone(),
    };
    let tok = token_fn(spec);
    let n2 = now.clone();
    let clock = move || n2.get();
    let (n3, l3) = (now.clone(), log.clone());
    let sleep = move |s: f64| {
        l3.borrow_mut().push(json!(["sleep", s]));
        n3.set(n3.get() + s);
    };
    let t = RestTransport::new(
        8765,
        spec["host"].as_str().unwrap(),
        spec["session"].as_str().unwrap(),
        &http,
        &tok,
        &clock,
        &sleep,
    );
    let items = RefCell::new(vec![]);
    let limit = spec["stop_after"].as_u64().unwrap() as usize;
    let stopped = Cell::new(false);
    let r = t.run(
        &|| stopped.get(),
        &|| spec["tick"].as_f64().unwrap(),
        &mut |it| {
            items.borrow_mut().push(it.unwrap_or(Value::Null));
            if items.borrow().len() >= limit {
                stopped.set(true);
            }
        },
    );
    json!({"items": items.into_inner(), "log": log.borrow().clone(), "err": r.err().map(|e| te(&e)), "url": t.url})
}

#[test]
fn ws_transport_matches_python() {
    let frame = |t: &str| json!({"msg": format!("{{\"type\":\"term\",\"data\":{{\"ok\":true,\"text\":\"{t}\"}}}}")});
    let base = |script: Vec<Value>, n: u64| json!({"mode": "ws", "host": "node_b", "session": "hc 54", "tick": 0.25, "stop_after": n, "script": script});
    let cases = [
        base(
            vec![
                frame("a"),
                json!({"timeout": true}),
                frame("b"),
                json!({"msg": "çöp"}),
            ],
            4,
        ),
        base(
            vec![
                json!({"timeout": true, "dt": 30.0}),
                json!({"timeout": true, "dt": 46.0}),
                frame("x"),
            ],
            5,
        ),
        base(
            vec![
                json!({"timeout": true, "dt": 75.0}),
                json!({"timeout": true, "dt": 0.1}),
            ],
            5,
        ),
        base(
            vec![
                frame("a"),
                json!({"err": {"type": "ConnectionClosed", "msg": "no close frame", "status": null}}),
            ],
            5,
        ),
        base(vec![json!({"err": {"type": "OSError", "msg": ""}})], 5),
        {
            let mut c = base(vec![], 1);
            c["connect_err"] = json!({"type": "InvalidStatus", "msg": "x", "status": 403});
            c
        },
        {
            let mut c = base(vec![], 1);
            c["connect_err"] = json!({"type": "TimeoutError", "msg": "timed out"});
            c
        },
        {
            let mut c = base(vec![frame("a")], 1);
            c["token"] = Value::Null;
            c
        },
    ];
    for (i, c) in cases.iter().enumerate() {
        assert_eq!(run_ws(c), oracle(c), "ws vaka {i}");
    }
}

#[test]
fn rest_transport_matches_python() {
    let ok = |t: &str| json!({"body": format!("{{\"ok\": true, \"text\": \"{t}\"}}")});
    let base = |replies: Vec<Value>, n: u64| json!({"mode": "rest", "host": "local", "session": "s1", "tick": 0.25, "stop_after": n, "replies": replies});
    let cases = vec![
        base(vec![ok("a"), ok("b")], 10),
        base(
            vec![
                json!({"body": "{\"ok\": false, \"error\": \"x\"}"}),
                ok("c"),
            ],
            26,
        ),
        base(vec![json!({"http": 401})], 3),
        base(vec![json!({"http": 503})], 3),
        base(vec![json!({"urlerr": "Connection refused"})], 3),
        base(vec![json!({"oserr": "timed out"})], 3),
        base(vec![json!({"body": "<html>"})], 3),
        base(vec![json!({"body": "[1]"})], 3),
        base(vec![ok("a"), json!({"http": 403, "dt": 0.5})], 40),
        {
            let mut c = base(vec![ok("a")], 3);
            c["token"] = Value::Null;
            c
        },
    ];
    for (i, c) in cases.iter().enumerate() {
        assert_eq!(run_rest(c), oracle(c), "rest vaka {i}");
    }
}
