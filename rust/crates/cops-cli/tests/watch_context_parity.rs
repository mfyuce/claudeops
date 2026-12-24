//! `watch.py` `context_text_from_facts` + `ContextClient`: Rust <-> Python GERÇEK işlev/sınıf PARİTE (sahte HTTP/saat).
use cops_cli::watch::context::*;
use cops_cli::watch::size::NetErr;
use cops_cli::watch::transport::{HttpGet, TransportError};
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
        root.join("rust/crates/cops-cli/tests/py_watch_context_oracle.py")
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

fn s(tokens: Value, warn: Value) -> Value {
    json!({"sessions": {"a": {"context_tokens": tokens, "context_warn": warn}}})
}

#[test]
fn facts_text_matches_python() {
    let mut cases: Vec<(Value, &str)> = vec![
        (json!({}), "a"),
        (Value::Null, "a"),
        (json!([]), "a"),
        (json!("x"), "a"),
        (json!({"sessions": []}), "a"),
        (json!({"sessions": {}}), "a"),
        (json!({"sessions": {"a": null}}), "a"),
        (json!({"sessions": {"a": []}}), "a"),
        (json!({"sessions": {"a": "str"}}), "a"),
        (json!({"sessions": {"b": {"context_tokens": 5000}}}), "a"),
        (json!({"sessions": {"a": {}}}), "a"),
        (json!({"sessions": {"a": {"context_tokens": 5000}}}), "b"),
    ];
    let tokens = [
        json!(null),
        json!(true),
        json!(false),
        json!(0),
        json!(-5),
        json!(1),
        json!(499),
        json!(500),
        json!(1500),
        json!(2500),
        json!(120000),
        json!(120500),
        json!(121500),
        json!(300000),
        json!(1.5),
        json!(120000.0),
        json!("120000"),
        json!([1]),
        json!(9007199254740993_u64),
        json!(18446744073709551615_u64),
    ];
    let warns = [
        json!(null),
        json!(0),
        json!(false),
        json!(true),
        json!(-1),
        json!(""),
        json!("300000"),
        json!(300000.0),
        json!(300000),
        json!(1),
        json!(7),
        json!(150000),
        json!(2500),
        json!(1500),
        json!(120000),
        json!(99999),
    ];
    for t in &tokens {
        for w in &warns {
            cases.push((s(t.clone(), w.clone()), "a"));
        }
        // context_warn alanı hiç yok
        cases.push((json!({"sessions": {"a": {"context_tokens": t}}}), "a"));
    }
    // % yuvarlama: yarım çifte sınırlar
    for (t, w) in [(1, 8), (3, 8), (5, 8), (25, 1000), (35, 1000), (1235, 1000)] {
        cases.push((s(json!(t), json!(w)), "a"));
    }
    let py = oracle(
        &json!({"mode": "facts", "cases": cases.iter().map(|(d, n)| json!([d, n])).collect::<Vec<_>>()}),
    );
    let rs: Vec<Value> = cases
        .iter()
        .map(|(d, n)| json!(context_text_from_facts(d, n)))
        .collect();
    assert_eq!(Value::Array(rs), py);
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
        self.now.set(r["t"].as_f64().unwrap());
        if let Some(c) = r.get("http") {
            return Err(NetErr::Http(c.as_u64().unwrap() as u16));
        }
        if let Some(m) = r.get("oserr") {
            return Err(NetErr::Other(m.as_str().unwrap().into()));
        }
        Ok(r["body"].as_str().unwrap().as_bytes().to_vec())
    }
}

fn run_client(spec: &Value) -> Value {
    let now = Rc::new(Cell::new(0.0));
    let log = Rc::new(RefCell::new(vec![]));
    let http = FakeHttp {
        replies: RefCell::new(spec["replies"].as_array().unwrap().clone().into()),
        now: now.clone(),
        log: log.clone(),
    };
    let tokv: Option<String> = match spec.get("token") {
        Some(Value::Null) => None,
        Some(v) => v.as_str().map(String::from),
        None => Some("tok".into()),
    };
    let tok = move || {
        tokv.clone().ok_or(TransportError {
            detail: "tokensiz".into(),
            auth: true,
        })
    };
    let n2 = now.clone();
    let clock = move || n2.get();
    let c = ContextClient::new(
        8765,
        spec["host"].as_str().unwrap(),
        spec["session"].as_str().unwrap(),
        &http,
        &tok,
        &clock,
    );
    let mut text = spec
        .get("initial")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut outs = vec![];
    for _ in 0..spec["replies"].as_array().unwrap().len() {
        c.fetch_once(&mut text);
        outs.push(json!(text));
    }
    json!({"outs": outs, "log": log.borrow().clone()})
}

fn good(t: f64) -> Value {
    json!({"t": t, "body": json!({"sessions": {"a": {"running": true, "context_tokens": 120000, "context_warn": 300000}}}).to_string()})
}

#[test]
fn client_matches_python() {
    let null_tok = |t: f64| json!({"t": t, "body": json!({"sessions": {"a": {"running": true, "context_tokens": null}}}).to_string()});
    let closed = |t: f64| json!({"t": t, "body": json!({"sessions": {"a": {"running": false}}}).to_string()});
    let b = |replies: Vec<Value>| json!({"host": "node_b", "session": "a", "replies": replies});
    let mut cases = vec![
        // başarısızlık/boş okuma: son iyi değer kalır
        b(vec![
            good(0.0),
            json!({"t": 20.0, "body": "{\"ok\":false,\"error\":\"h\"}"}),
            json!({"t": 40.0, "oserr": "x"}),
            null_tok(60.0),
            json!({"t": 80.0, "http": 502}),
            json!({"t": 100.0, "body": "çöp"}),
            json!({"t": 120.0, "body": "[]"}),
        ]),
        // eşik: tam 600 sn silmez (>), 600.5 siler
        b(vec![
            good(0.0),
            json!({"t": 600.0, "body": "{}"}),
            json!({"t": 600.5, "body": "{}"}),
            good(601.0),
            json!({"t": 1201.0, "body": "{}"}),
            json!({"t": 1201.5, "body": "{}"}),
        ]),
        // oturum kapandı: hemen siler; sonra yeniden iyi
        b(vec![good(0.0), closed(20.0), good(40.0), null_tok(60.0)]),
        // hiç iyi okuma yok: boş sonuç (last_ok None) -> siler
        {
            let mut v = b(vec![null_tok(0.0), good(1.0)]);
            v["initial"] = json!("ctx eski");
            v
        },
        // belirteç okunamıyor: ağa hiç gidilmez
        {
            let mut v = b(vec![good(0.0), good(1.0)]);
            v["token"] = Value::Null;
            v["initial"] = json!("ctx eski");
            v
        },
        // kodlama: özel karakterli ad/host
        json!({"host": "h:x", "session": "ş&=ü/~.-_ b", "replies": [
            {"t": 0.0, "body": json!({"sessions": {"ş&=ü/~.-_ b": {"context_tokens": 2500, "context_warn": 0}}}).to_string()}]}),
    ];
    cases.push(json!({"host": "local", "session": "a", "replies": [
        {"t": 5.0, "body": json!({"sessions": {"a": {"running": false, "context_tokens": 3000, "context_warn": 3000}}}).to_string()},
        {"t": 6.0, "body": json!({"sessions": {"a": {"running": 0}}}).to_string()}], "initial": "x"}));
    for mut c in cases {
        c["mode"] = json!("client");
        let py = oracle(&c);
        assert_eq!(run_client(&c), py, "{c}");
    }
}

#[test]
fn run_loop_waits_interval() {
    let now = Rc::new(Cell::new(0.0));
    let log = Rc::new(RefCell::new(vec![]));
    let http = FakeHttp {
        replies: RefCell::new(vec![good(0.0), good(20.0)].into()),
        now: now.clone(),
        log: log.clone(),
    };
    let tok = || Ok::<_, TransportError>("t".to_string());
    let clock = || 0.0;
    let c = ContextClient::new(1, "h", "a", &http, &tok, &clock);
    let n = Cell::new(0);
    let waits = RefCell::new(vec![]);
    let mut text = String::new();
    c.run(
        &|| n.get() >= 2,
        &|d| {
            waits.borrow_mut().push(d);
            n.set(n.get() + 1);
        },
        &mut text,
    );
    assert_eq!(*waits.borrow(), vec![20.0, 20.0]);
    assert_eq!(text, "ctx 120K/300K %40");
}
