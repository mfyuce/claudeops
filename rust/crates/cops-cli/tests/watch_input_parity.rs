//! `watch.InputController`: Rust <-> Python GERÇEK sınıf PARİTE (sahte gönderici/geçmiş/eylem/tty, enjekte saat/boyut).
use cops_cli::watch::input::*;
use cops_cli::watch::view::{Screen, Viewer};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;

fn oracle(spec: &Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_input_oracle.py")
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

type Log = Rc<RefCell<Vec<Value>>>;
type SendQ = Rc<RefCell<Vec<(u64, String, bool, String)>>>;
type HistQ = Rc<RefCell<Vec<(i64, i64, Option<Value>, String)>>>;
struct FSender {
    seq: u64,
    q: SendQ,
    log: Log,
}
impl Sender for FSender {
    fn submit(&mut self, kind: &str, payload: &str) -> u64 {
        self.seq += 1;
        self.log.borrow_mut().push(json!(["submit", kind, payload]));
        self.seq
    }
    fn take_results(&mut self) -> Vec<(u64, String, bool, String)> {
        std::mem::take(&mut *self.q.borrow_mut())
    }
    fn close(&mut self) {
        self.log.borrow_mut().push(json!(["s_close"]));
    }
}
struct FHist {
    q: HistQ,
    log: Log,
}
impl History for FHist {
    fn request(&mut self, a: i64, b: i64) {
        self.log.borrow_mut().push(json!(["h_req", a, b]));
    }
    fn take_results(&mut self) -> Vec<(i64, i64, Option<Value>, String)> {
        std::mem::take(&mut *self.q.borrow_mut())
    }
    fn close(&mut self) {
        self.log.borrow_mut().push(json!(["h_close"]));
    }
}
#[derive(Default)]
struct ActState {
    busy: bool,
    prog: (String, String),
    res: Option<(String, ActResult)>,
    start_ok: bool,
}
struct FActs {
    s: Rc<RefCell<ActState>>,
    log: Log,
}
impl Actions for FActs {
    fn busy(&self) -> bool {
        self.s.borrow().busy
    }
    fn progress(&self) -> (String, String) {
        self.s.borrow().prog.clone()
    }
    fn start(&mut self, id: &str) -> bool {
        self.log.borrow_mut().push(json!(["a_start", id]));
        self.s.borrow().start_ok
    }
    fn take_result(&mut self) -> Option<(String, ActResult)> {
        self.s.borrow_mut().res.take()
    }
    fn close(&mut self) {
        self.log.borrow_mut().push(json!(["a_close"]));
    }
}
struct FKeys {
    log: Log,
}
impl Keys for FKeys {
    fn set_passthrough(&mut self, on: bool) {
        self.log.borrow_mut().push(json!(["pass", on]));
    }
}

fn run(spec: &Value) -> Value {
    let now = Rc::new(Cell::new(0.0f64));
    let size = Rc::new(Cell::new((
        spec["cols"].as_i64().unwrap(),
        spec["rows"].as_i64().unwrap(),
    )));
    let log: Log = Rc::new(RefCell::new(vec![]));
    let sq = Rc::new(RefCell::new(vec![]));
    let hq = Rc::new(RefCell::new(vec![]));
    let ast = Rc::new(RefCell::new(ActState {
        start_ok: true,
        ..Default::default()
    }));
    let sz = size.clone();
    let screen = Screen::new(
        Vec::<u8>::new(),
        "t",
        Some(Box::new(move || sz.get())),
        false,
    );
    let n1 = now.clone();
    let clock = move || n1.get();
    let mut v = Viewer::new(screen, false, &clock);
    let flag = |k: &str| spec.get(k).and_then(Value::as_bool).unwrap_or(false);
    let mut c = InputController::new(
        spec["host"].as_str().unwrap(),
        spec["session"].as_str().unwrap(),
        Box::new(FSender {
            seq: 0,
            q: sq.clone(),
            log: log.clone(),
        }),
        flag("history").then(|| {
            Box::new(FHist {
                q: hq.clone(),
                log: log.clone(),
            }) as Box<dyn History>
        }),
        flag("keys").then(|| Box::new(FKeys { log: log.clone() }) as Box<dyn Keys>),
        flag("actions").then(|| {
            Box::new(FActs {
                s: ast.clone(),
                log: log.clone(),
            }) as Box<dyn Actions>
        }),
        &clock,
    );
    let mut res = vec![];
    for op in spec["ops"].as_array().unwrap() {
        if let Some(t) = op.get("t") {
            now.set(t.as_f64().unwrap());
        }
        let mut ret = Value::Null;
        match op["op"].as_str().unwrap() {
            "handle" => ret = json!(c.handle(&mut v, op["chunk"].as_str().unwrap())),
            "set" => match op["field"].as_str().unwrap() {
                "state" => v.state = op["value"].as_str().unwrap().into(),
                "frame" => {
                    v.frame = if op["value"].is_null() {
                        None
                    } else {
                        Some(op["value"].clone())
                    }
                }
                "trouble_since" => v.trouble_since = op["value"].as_f64(),
                f => panic!("alan {f}"),
            },
            "size" => size.set((op["cols"].as_i64().unwrap(), op["rows"].as_i64().unwrap())),
            "sres" => {
                for x in op["items"].as_array().unwrap() {
                    sq.borrow_mut().push((
                        x[0].as_u64().unwrap(),
                        x[1].as_str().unwrap().into(),
                        x[2].as_bool().unwrap(),
                        x[3].as_str().unwrap().into(),
                    ));
                }
            }
            "hres" => {
                for x in op["items"].as_array().unwrap() {
                    hq.borrow_mut().push((
                        x[0].as_i64().unwrap(),
                        x[1].as_i64().unwrap(),
                        if x[2].is_null() {
                            None
                        } else {
                            Some(x[2].clone())
                        },
                        x[3].as_str().unwrap().into(),
                    ));
                }
            }
            "ares" => {
                let mut a = ast.borrow_mut();
                if let Some(b) = op.get("busy") {
                    a.busy = b.as_bool().unwrap();
                }
                if let Some(p) = op.get("progress") {
                    a.prog = (p[0].as_str().unwrap().into(), p[1].as_str().unwrap().into());
                }
                if let Some(b) = op.get("start_ok") {
                    a.start_ok = b.as_bool().unwrap();
                }
                if let Some(r) = op.get("result").filter(|r| !r.is_null()) {
                    a.res = Some((
                        r[0].as_str().unwrap().into(),
                        ActResult {
                            ok: r[1].as_bool().unwrap(),
                            message: r[2].as_str().unwrap().into(),
                        },
                    ));
                }
            }
            "shutdown" => c.shutdown(&mut v),
            o => panic!("op {o}"),
        }
        let bar = c.bar(
            &v,
            spec.get("bar_cols").and_then(Value::as_i64).unwrap_or(80),
        );
        res.push(json!({
            "ret": ret, "mode": c.mode.name(), "buf": c.buf,
            "bar": bar.map(|(a, b)| json!([a, b])).unwrap_or(Value::Null),
            "tick": c.tick_seconds(),
            "body": v.body_override().map(|l| json!(l)).unwrap_or(Value::Null),
            "hidden": v.popup_hidden,
            "log": log.borrow().clone(),
        }));
        log.borrow_mut().clear();
    }
    Value::Array(res)
}

fn check(name: &str, mut spec: Value) {
    spec["host"] = spec.get("host").cloned().unwrap_or(json!("node_b"));
    spec["session"] = spec.get("session").cloned().unwrap_or(json!("hc 54"));
    spec["cols"] = spec.get("cols").cloned().unwrap_or(json!(100));
    spec["rows"] = spec.get("rows").cloned().unwrap_or(json!(25));
    let py = oracle(&spec);
    let rs = run(&spec);
    let (p, r) = (py.as_array().unwrap(), rs.as_array().unwrap());
    assert_eq!(p.len(), r.len(), "{name}");
    for (i, (a, b)) in p.iter().zip(r).enumerate() {
        assert_eq!(a, b, "{name}: adım {i} op={}", spec["ops"][i]);
    }
}

fn h(t: f64, chunk: &str) -> Value {
    json!({"op": "handle", "t": t, "chunk": chunk})
}
fn live() -> Value {
    json!({"op": "set", "field": "state", "value": "live"})
}
fn frame(v: Value) -> Value {
    json!({"op": "set", "field": "frame", "value": v})
}
fn lf() -> Value {
    frame(json!({"ok": true, "rows": 24, "history_size": 500, "text": ""}))
}
fn page(start: i64, end: i64, hist: i64, take: Option<usize>) -> Value {
    let n = (end - start + 1) as usize;
    let lines: Vec<String> = (0..take.unwrap_or(n))
        .map(|i| format!("L{}", start + i as i64))
        .collect();
    json!({"ok": true, "start": start, "end": end, "history_size": hist, "text": lines.join("\n")})
}

#[test]
fn table_and_constants_match_python() {
    let py = oracle(&json!({"mode": "table"}));
    let actions: Vec<Value> = ACTIONS
        .iter()
        .map(|a| json!([a.id, a.key, a.label, a.short, a.confirm, a.does]))
        .collect();
    assert_eq!(py["actions"], Value::Array(actions));
    assert_eq!(
        py["consts"],
        json!([
            TICK_SECONDS,
            INPUT_TICK_SECONDS,
            KEYS_MODE_SECONDS,
            ACTION_MODE_SECONDS,
            ACTION_CONFIRM_SECONDS,
            ACTION_RESULT_SECONDS,
            RAW_CONFIRM_SECONDS,
            RAW_IDLE_LOCK_SECONDS,
            RAW_COUNTDOWN_SECONDS,
            FLASH_OK_SECONDS,
            FLASH_ERR_SECONDS,
            COMPOSE_MAX_CHARS,
            HISTORY_MAX_REQUEST_LINES,
            HISTORY_SHRINK_GRACE_SECONDS,
            RAW_CHUNK_CHARS,
            20.0
        ])
    );
    assert_eq!(
        py["strs"],
        json!([
            RAW_EXIT_KEY,
            STYLE_INPUT,
            STYLE_RAW,
            STYLE_HISTORY,
            INPUT_HINT
        ])
    );
}

#[test]
fn normal_and_compose_match_python() {
    let long = "a".repeat(4100);
    check(
        "normal",
        json!({"actions": true, "ops": [
            h(1.0, ""), h(1.1, "z"), h(1.2, "\x1b[200~q\x1b[201~"), json!({"op":"set","field":"trouble_since","value":0.5}),
            h(1.3, "X"), h(1.4, "x"), h(1.5, "q"),
        ]}),
    );
    check(
        "compose",
        json!({"bar_cols": 60, "ops": [
            h(1.0, "i"), h(1.1, "héllo wörld"), h(1.2, "\x7f"), h(1.3, "\x17"), h(1.4, "ab cd"), h(1.5, "\x15"),
            h(1.6, "\x1b[A\x1b[3~\x01\x02"), h(1.7, "\x1b[200~satır1\nsatır2\tx\x01\x1b[201~"),
            h(2.0, "\r"),                       // canlı değil: hata, satır korunur
            live(), h(2.1, "\r"),               // kare yok: hâlâ gönderilmez
            lf(), h(2.2, "\r"),                 // gönderilir
            h(3.0, "i"), h(3.1, "x"), frame(json!({"rows":24,"history_size":0,"masked":true})), h(3.2, "\r"),
            h(3.3, "\u{a0}\u{a0}"), h(3.4, "\x1b"),
            h(4.0, "i"), h(4.1, "   "), h(4.2, "\r"), h(4.3, &long), h(4.4, "\x1b"),
            h(5.0, "i"), h(5.1, "日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語"),
            json!({"op":"size","cols":100,"rows":25}),
        ]}),
    );
    check(
        "compose-narrow",
        json!({"bar_cols": 30, "ops": [live(), lf(), h(1.0, "i"), h(1.1, "merhaba dünya nasılsın bugün"), h(1.2, "\r")]}),
    );
    check(
        "send-results",
        json!({"ops": [
            live(), lf(), h(1.0, "i"), h(1.1, "a"), h(1.2, "\r"),
            json!({"op":"sres","t":1.5,"items":[[1,"text",true,""]]}), h(1.6, ""),
            h(2.0, "i"), h(2.1, "b"), h(2.2, "\r"),
            json!({"op":"sres","t":2.5,"items":[[2,"text",false,"http 500\n\u{1b}[31m"]]}), h(2.6, ""), h(9.0, ""),
            json!({"op":"sres","t":9.5,"items":[[77,"raw",false,"yok"],[78,"raw",true,""]]}), h(9.6, ""),
            h(10.0, "k"), h(10.1, "\r"), json!({"op":"sres","t":10.2,"items":[[3,"key",true,""]]}), h(10.3, ""), h(13.0, ""),
        ]}),
    );
}

#[test]
fn keys_raw_and_actions_match_python() {
    check(
        "keys",
        json!({"keys": true, "ops": [
            h(1.0, "k"), h(1.1, "\x1b[A"), live(), lf(), h(2.0, "k"), h(2.1, "\x1b[A"), h(3.0, "k"), h(3.1, "\x1b[Z"),
            h(4.0, "k"), h(4.1, "\x1bOD"), h(5.0, "k"), h(5.1, "z"), h(6.0, "k"), h(6.1, "\x1b[200~\r\x1b[201~"),
            h(7.0, "k"), h(16.0, ""), h(17.0, "k"), h(25.0, ""), h(26.0, "k"), h(26.1, "k"), h(27.0, "k"), h(27.1, "\x1b"),
            frame(json!({"rows":24,"history_size":0,"masked":1})), h(28.0, "k"), h(28.1, "\r"),
            h(29.0, "k"), h(29.1, "\t"), h(30.0, "k"), h(30.1, "\n"), h(31.0, "k"), h(31.1, "\x1bOC"), h(32.0, "k"), h(32.1, "\x1b[B"),
        ]}),
    );
    let big = "b".repeat(9000);
    check(
        "raw",
        json!({"keys": true, "bar_cols": 100, "ops": [
            live(), lf(), h(1.0, "r"), h(1.1, "R"), h(1.2, "q"),                       // R sonrası başka tuş: vazgeç
            h(2.0, "R"), h(2.1, "\r"), h(2.2, "abc"), h(2.3, "\x03\x1b[A"), h(2.4, "\x1b[200~tek\x1b[201~"),
            h(2.5, "\x1b[200~iki\nsatır\x1b[201~"),
            json!({"op":"sres","t":2.6,"items":[[1,"raw",false,"boom"]]}), h(2.7, "x"),
            h(50.0, ""), h(53.0, "y"), h(70.0, ""), h(113.0, ""), h(114.0, ""),
            h(120.0, "R"), h(120.1, "\r"), h(120.2, &big), h(120.3, "\x1d"), h(121.0, "q"),
            h(130.0, "R"), h(139.0, ""), h(140.0, "R"), h(140.1, "\x1b[200~\r\x1b[201~"),
            h(150.0, "R"), h(150.1, "\n"), json!({"op":"set","field":"state","value":"waiting"}), h(150.2, "z"),
            live(), frame(json!({"rows":24,"history_size":0,"masked":true})), h(150.3, "w"), h(150.4, "\x1d"),
            h(160.0, "R"), h(160.1, "\r"), json!({"op":"shutdown","t":160.2}),
            h(170.0, "R"), h(170.1, "\r"), h(170.2, "q\x1d"),
        ]}),
    );
    check(
        "raw-no-keys",
        json!({"ops": [live(), lf(), h(1.0, "R"), h(1.1, "\r"), h(1.2, "k"), h(1.3, "\x1d")]}),
    );
    let acts = |extra: Vec<Value>| {
        let mut ops = vec![live(), lf()];
        ops.extend(extra);
        json!({"actions": true, "ops": ops})
    };
    check(
        "actions-menu",
        acts(vec![
            h(1.0, "a"),
            h(1.1, "h"),
            h(2.0, "a"),
            h(2.1, "n"),
            h(3.0, "a"),
            h(3.1, "y"),
            h(3.2, "x"),
            h(4.0, "a"),
            h(4.1, "y"),
            h(4.2, "y"),
            h(5.0, "a"),
            h(5.1, "D"),
            h(5.2, "Y"),
            h(6.0, "a"),
            h(6.1, "r"),
            h(6.2, "\r"),
            h(7.0, "a"),
            h(7.1, "d"),
            h(7.2, "\x1b[200~y\x1b[201~"),
            h(8.0, "a"),
            h(8.1, "z"),
            h(9.0, "a"),
            h(9.1, "\x1b[200~h\x1b[201~"),
            h(10.0, "a"),
            h(21.0, ""),
            h(22.0, "a"),
            h(22.1, "d"),
            h(31.0, ""),
        ]),
    );
    check(
        "actions-busy",
        acts(vec![
            h(1.0, "a"),
            h(1.1, "n"),
            json!({"op":"ares","busy":true,"progress":["Yeni chat aç","açılıyor"]}),
            h(2.0, "q"),
            h(2.1, "a"),
            h(2.2, "i"),
            json!({"op":"ares","t":3.0,"result":["newchat",true,"✓ yeni chat: x"]}),
            h(3.1, ""),
            h(3.2, "Q"),
            json!({"op":"ares","t":4.0,"busy":false,"start_ok":false}),
            h(4.1, "a"),
            h(4.2, "n"),
            h(4.3, "a"),
            h(4.4, "d"),
            h(4.5, "y"),
            json!({"op":"ares","t":5.0,"result":["stop",false,"✗ bitmedi\nçok"]}),
            h(5.1, ""),
            h(14.0, ""),
            json!({"op":"shutdown","t":15.0}),
        ]),
    );
    check(
        "actions-handover-gate",
        json!({"actions": true, "ops": [
            h(1.0, "a"), h(1.1, "h"), live(), lf(), frame(json!({"rows":24,"history_size":0,"masked":true})), h(2.0, "a"), h(2.1, "h"),
            lf(), h(3.0, "a"), h(3.1, "h"),
        ]}),
    );
    check(
        "actions-local-target",
        json!({"actions": true, "host": "local", "session": "cops", "ops": [live(), lf(), h(1.0, "a"), h(1.1, "y")]}),
    );
    check(
        "actions-off",
        json!({"ops": [live(), lf(), h(1.0, "a"), h(1.1, "h"), h(1.2, "q")]}),
    );
}

#[test]
fn history_matches_python() {
    let up = "\x1b[A";
    let mut ops = vec![
        live(),
        lf(),
        h(1.0, up),
        json!({"op":"hres","t":1.1,"items":[[-25,23,page(-25,23,500,None),""]]}),
        h(1.2, ""),
        h(1.3, "\x1b[5~"),
        h(1.4, "\x1b[B"),
        h(1.5, "\x1b[6~"),
        json!({"op":"hres","t":1.6,"items":[[-48,0,page(-48,0,500,Some(10)),""]]}),
        h(1.7, ""),
        h(1.8, "\x1b[H"),
        h(1.9, "g"),
        json!({"op":"hres","t":2.0,"items":[[-500,-477,page(-500,-477,500,None),""]]}),
        h(2.1, ""),
        h(2.2, "\x1b[4~"),
        h(3.0, "\x1b[5~"),
        h(3.1, "x"),
        h(3.2, "k"),
        h(3.3, "\x1b"),
        h(4.0, "\x1b[H"),
        h(4.1, "R"),
        h(4.2, "\x1b"),
        h(5.0, up),
        json!({"op":"hres","t":5.1,"items":[[0,0,Value::Null,"http 502\n\u{1b}x"]]}),
        h(5.2, ""),
        h(5.3, "z"),
        h(5.4, "q"),
        h(6.0, up),
        h(6.1, "\x1bOA"),
        h(6.2, "\x1bOB"),
        h(6.3, "\x1b[200~q\x1b[201~"),
        h(6.4, "G"),
        h(7.0, up),
        json!({"op":"set","field":"frame","value":{"ok":true,"rows":24,"history_size":510,"text":""}}),
        h(7.1, ""),
        json!({"op":"hres","t":7.2,"items":[[-25,23,page(-25,23,500,None),""],[-30,5,page(-30,5,510,None),""]]}),
        h(7.3, ""),
        json!({"op":"set","field":"frame","value":{"ok":true,"rows":24,"history_size":100,"text":""}}),
        h(8.0, ""),
        h(9.0, ""),
        h(11.0, ""),
        h(11.5, ""),
        h(12.0, up),
        json!({"op":"set","field":"frame","value":{"ok":true,"rows":24,"history_size":100,"text":""}}),
        h(12.1, ""),
        h(12.2, ""),
        json!({"op":"set","field":"frame","value":{"ok":true,"rows":24,"history_size":500,"text":""}}),
        h(12.3, ""),
        h(13.0, "q"),
        h(13.1, "i"),
        h(13.2, "\x1b"),
        h(14.0, up),
        json!({"op":"set","field":"state","value":"reconnecting"}),
        h(14.1, ""),
        h(14.2, "q"),
        json!({"op":"set","field":"state","value":"live"}),
        json!({"op":"set","field":"frame","value":null}),
        h(14.3, up),
        h(14.4, "\x1b[5~"),
        lf(),
        h(15.0, up),
        json!({"op":"set","field":"frame","value":null}),
        h(15.1, ""),
        lf(),
        h(16.0, up),
        json!({"op":"size","cols":100,"rows":10}),
        h(16.1, ""),
        json!({"op":"size","cols":100,"rows":25}),
        h(16.2, ""),
        h(17.0, up),
        json!({"op":"shutdown","t":17.1}),
        h(18.0, up),
        json!({"op":"hres","t":18.1,"items":[[-25,23,page(-25,23,500,None),""]]}),
        h(18.2, ""),
        h(18.3, "\x1b[5~"),
        h(18.4, "\x1b[5~"),
        h(18.5, "\x1b[5~"),
        h(18.6, "\x1b[6~"),
        h(18.7, "\x1b[6~"),
        h(18.8, "\x1b[6~"),
        h(18.9, "\x1b[6~"),
    ];
    check(
        "history",
        json!({"history": true, "keys": true, "actions": true, "bar_cols": 120, "ops": ops.clone()}),
    );
    ops.clear();
    check(
        "history-none-client",
        json!({"ops": [live(), lf(), h(1.0, up), h(1.1, "\x1b[5~"), h(1.2, "\x1b[H")]}),
    );
    check(
        "history-empty",
        json!({"history": true, "ops": [
            live(), frame(json!({"rows": 24, "history_size": 0})), h(1.0, up), h(1.1, "\x1b[5~"),
            frame(json!({"rows": 40, "history_size": 0})), h(2.0, up),
            frame(json!({"rows": 10, "history_size": 3})), h(3.0, up),
            frame(json!({"rows": 24.0, "history_size": 3})), h(4.0, up),
            frame(json!({"rows": true, "history_size": 3})), h(5.0, up),
            frame(json!({"rows": 0, "history_size": 3})), h(6.0, up),
            frame(json!({})), h(7.0, up),
            frame(json!({"rows": 24, "history_size": -5})), h(8.0, up),
        ]}),
    );
    // sayfa yanıtı sonrası kısa metin (boş doldurma), bool `end`, daha eski numaralama
    check(
        "history-merge",
        json!({"history": true, "ops": [
            live(), lf(), h(1.0, up),
            json!({"op":"hres","t":1.1,"items":[[-25,23,{"ok":true,"start":-25,"end":23,"history_size":500,"text":"a\nb\nc"},""]]}), h(1.2, ""),
            json!({"op":"hres","t":1.3,"items":[[-25,23,{"ok":true,"start":-25,"end":true,"history_size":495,"text":"d\ne"},""]]}), h(1.4, ""),
            json!({"op":"hres","t":1.5,"items":[[-25,23,{"ok":true,"start":-25,"history_size":500,"text":"f"},""]]}), h(1.6, ""),
            json!({"op":"hres","t":1.7,"items":[[-25,23,{"ok":true,"start":-25,"end":1.5,"history_size":500,"text":"g"},""]]}), h(1.8, ""),
        ]}),
    );
}
