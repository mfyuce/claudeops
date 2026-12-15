//! `watch.py` `watch_loop`/`_wait_with_ticks`/`_DiagLogHandler`: Rust <-> Python (GERÇEK işlevler; sahte taşıyıcı, saat, uyku, tuş).
use cops_cli::watch::runner::*;
use cops_cli::watch::text::Backoff;
use cops_cli::watch::transport::TransportError;
use cops_cli::watch::view::{Screen, Viewer};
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
        root.join("rust/crates/cops-cli/tests/py_watch_loop_oracle.py")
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

#[derive(Clone, Default)]
struct Buf(Rc<RefCell<Vec<u8>>>);
impl Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Fake {
    name: &'static str,
    calls: RefCell<VecDeque<Vec<Value>>>,
    now: Rc<Cell<f64>>,
    log: Rc<RefCell<Vec<Value>>>,
    stop: Stop,
}

impl FrameSource for Fake {
    fn name(&self) -> &'static str {
        self.name
    }
    fn run(
        &self,
        stop: &dyn Fn() -> bool,
        tick: &dyn Fn() -> f64,
        on_item: &mut dyn FnMut(Option<Value>),
    ) -> Result<(), TransportError> {
        self.log
            .borrow_mut()
            .push(json!(["run", self.name, tick()]));
        let Some(script) = self.calls.borrow_mut().pop_front() else {
            self.stop.set();
            return Ok(());
        };
        for ev in script {
            if stop() {
                return Ok(());
            }
            self.now
                .set(self.now.get() + ev.get("dt").and_then(Value::as_f64).unwrap_or(0.0));
            match ev["k"].as_str().unwrap() {
                "frame" => on_item(Some(ev["frame"].clone())),
                "none" => on_item(None),
                "raise" => {
                    return Err(TransportError::new(
                        ev["detail"].as_str().unwrap(),
                        ev.get("auth").and_then(Value::as_bool).unwrap_or(false),
                    ))
                }
                k => panic!("{k}"),
            }
        }
        Ok(())
    }
}

fn rust(spec: &Value) -> Value {
    let buf = Buf::default();
    let now = Rc::new(Cell::new(0.0f64));
    let log: Rc<RefCell<Vec<Value>>> = Rc::default();
    let stop = Stop::new();
    let nw = now.clone();
    let clock = move || nw.get();
    let screen = Screen::new(buf.clone(), "t", Some(Box::new(|| (80, 24))), false);
    let mut v = Viewer::new(screen, false, &clock);
    if spec.get("popup").is_some_and(|p| p == true) {
        v.apply_failure(&"x".repeat(30), true);
    }
    let mk = |name: &'static str, key: &str| Fake {
        name,
        calls: RefCell::new(
            spec[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_array().unwrap().clone())
                .collect(),
        ),
        now: now.clone(),
        log: log.clone(),
        stop: stop.clone(),
    };
    let ws = mk("ws", "ws");
    let rest = mk("rest", "rest");
    let sleeps = Cell::new(0u64);
    let max = spec["max_sleeps"].as_u64().unwrap();
    let (nw2, lg, st2) = (now.clone(), log.clone(), stop.clone());
    let sleep = move |s: f64| {
        lg.borrow_mut().push(json!(["sleep", s]));
        nw2.set(nw2.get() + s);
        sleeps.set(sleeps.get() + 1);
        if sleeps.get() >= max {
            st2.set();
        }
    };
    let mut chunks: VecDeque<String> = spec
        .get("keys")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
        .unwrap_or_default();
    let has_keys = spec.get("keys").is_some_and(|k| !k.is_null());
    let mut poll = move || chunks.pop_front().unwrap_or_default();
    let rand = || 0.5;
    let mut backoff = Backoff::new(1.0, 15.0, &rand);
    let diag = |_: &str, _: &[(&str, Value)]| {};
    {
        let mut io = Io::new(
            &mut v,
            if has_keys { Some(&mut poll) } else { None },
            None,
            &stop,
        );
        let wsd: Option<&dyn FrameSource> = if spec["has_ws"].as_bool().unwrap() {
            Some(&ws)
        } else {
            None
        };
        watch_loop(
            &mut io,
            wsd,
            &rest,
            Mode::parse(spec["mode"].as_str().unwrap()).unwrap(),
            "h:s",
            &mut backoff,
            &clock,
            &sleep,
            &diag,
        );
    }
    let out = String::from_utf8(buf.0.borrow().clone()).unwrap();
    json!({"out": out, "log": *log.borrow(),
        "state": [v.state, v.detail, v.severe, v.transport_name, v.retry_in], "stopped": stop.is_set()})
}

fn frame(n: i64) -> Value {
    json!({"ok": true, "text": format!("satir {n}\nikinci"), "cols": 20, "rows": 5, "lite": false})
}

fn same(name: &str, spec: Value) {
    assert_eq!(rust(&spec), oracle(&spec), "{name}");
}

#[test]
fn loop_scenarios() {
    let f = |n: i64, dt: f64| json!({"k": "frame", "frame": frame(n), "dt": dt});
    let none = |dt: f64| json!({"k": "none", "dt": dt});
    let raise = |d: &str, auth: bool| json!({"k": "raise", "detail": d, "auth": auth});
    let base = |mode: &str, has_ws: bool, ws: Value, rest: Value| json!({"mode": mode, "has_ws": has_ws, "ws": ws, "rest": rest, "max_sleeps": 6, "keys": null});
    same(
        "ws biter",
        base("ws", true, json!([[f(1, 0.1), none(0.1)]]), json!([])),
    );
    same(
        "ws hata, kare yok, auto: REST'e düş",
        base(
            "auto",
            true,
            json!([[raise("ws kapali", false)]]),
            json!([[f(1, 0.2), none(0.3), f(7, 30.0), f(8, 40.0), f(2, 1.0)]]),
        ),
    );
    same(
        "auto: REST penceresi dolunca WS'e dön",
        base(
            "auto",
            true,
            json!([[raise("x", false)], [f(9, 0.1), none(0.1)]]),
            json!([[f(1, 0.2), none(61.0), f(2, 0.1)]]),
        ),
    );
    same(
        "auth hatası: REST'e düşmez, bekler",
        base("auto", true, json!([[raise("http 401", true)]]), json!([])),
    );
    same(
        "kare sonrası hata: geri çekilme",
        base(
            "auto",
            true,
            json!([[f(1, 0.1), raise("koptu", false)]]),
            json!([]),
        ),
    );
    same(
        "basari sonrasi iki hata: geri cekilme sifirlanir",
        base(
            "ws",
            true,
            json!([
                [f(1, 0.1), raise("a", false)],
                [f(2, 0.1), raise("b", false)],
                [raise("c", false)]
            ]),
            json!([]),
        ),
    );
    let mut k = base(
        "ws",
        true,
        json!([[none(4.0), none(0.1), none(0.1)]]),
        json!([]),
    );
    k["keys"] = json!(["", "x"]);
    k["popup"] = json!(true);
    same("x popup'i gizler", k);
    same(
        "yalnız rest",
        base(
            "rest",
            true,
            json!([]),
            json!([
                [none(0.1), f(1, 0.1), none(0.1)],
                [raise("http 500", false)]
            ]),
        ),
    );
    same(
        "ws yok",
        base("auto", false, json!([]), json!([[f(1, 0.1), none(0.1)]])),
    );
    same(
        "art arda hata: geri çekilme büyür",
        base(
            "ws",
            true,
            json!([
                [raise("a", false)],
                [raise("b", false)],
                [raise("c", false)]
            ]),
            json!([]),
        ),
    );
    let mut k = base(
        "ws",
        true,
        json!([[f(1, 0.1), f(2, 0.1), f(3, 0.1)]]),
        json!([]),
    );
    k["keys"] = json!(["", "q"]);
    same("q çıkış", k);
    let mut k = base(
        "ws",
        true,
        json!([[f(1, 0.1), none(0.1), f(3, 0.1)]]),
        json!([]),
    );
    k["keys"] = json!(["x", "\u{1b}OQ", "X"]);
    k["popup"] = json!(true);
    same("x gizle, F2 içindeki Q sayılmaz", k);
    let mut k = base("ws", true, json!([[raise("a", false)]]), json!([]));
    k["keys"] = json!(["", "", "q"]);
    same("bekleme sırasında q", k);
}

#[test]
fn diag_handler_parity() {
    let spec = json!({"kind": "diag", "target": "h:s", "records": [
        [0.0, "websockets", "ERROR", "bir", ["ValueError", "kotu"]],
        [1.0, "websockets", "ERROR", "iki", null],
        [4.9, "x", "WARNING", "uc", null],
        [5.0, "y", "WARNING", "dort", null],
        [20.0, "z", "ERROR", "a".repeat(300), ["Hata", "b".repeat(300)]]]});
    let py = oracle(&spec);
    let mut h = DiagLogHandler::new("h:s");
    let mut got: Vec<Value> = vec![];
    for r in spec["records"].as_array().unwrap() {
        let exc = r[4].as_array().map(|e| {
            (
                e[0].as_str().unwrap().to_string(),
                e[1].as_str().unwrap().to_string(),
            )
        });
        if let Some(f) = h.emit(
            r[0].as_f64().unwrap(),
            r[1].as_str().unwrap(),
            r[2].as_str().unwrap(),
            r[3].as_str().unwrap(),
            exc.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
        ) {
            let mut o = serde_json::Map::new();
            for (k, val) in f {
                o.insert(k.into(), json!(val));
            }
            got.push(json!(["watch_lib_log", o]));
        }
    }
    assert_eq!(Value::Array(got), py);
}

#[test]
fn quiet_terminal_routes_thread_panics_to_diag_and_restores_hook() {
    use std::sync::{Arc, Mutex};
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let s2 = seen.clone();
    {
        let _q = QuietTerminal::enter(
            "h:s",
            Arc::new(move |ev: &str, f: &[(&str, Value)]| {
                s2.lock().unwrap().push(format!(
                    "{ev} {}",
                    f.iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
            }),
        );
        let _ = std::thread::Builder::new()
            .name("isci".into())
            .spawn(|| panic!("patladi"))
            .unwrap()
            .join();
    }
    let v = seen.lock().unwrap().clone();
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(
        v[0].starts_with(
            "watch_thread_error target=\"h:s\" thread=\"isci\" error=\"panic: panicked at"
        ),
        "{}",
        v[0]
    );
    assert!(v[0].contains("patladi"));
}
