//! `watch.Screen`/`watch.Viewer`: Rust <-> Python (GERÇEK sınıflar, sahte yazıcı/saat/boyut) PARİTE; ağ ve tty yok.
use cops_cli::watch::view::{Screen, Viewer, HISTORY_LIMIT};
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
        root.join("rust/crates/cops-cli/tests/py_watch_view_oracle.py")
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

fn run(spec: &Value) -> Value {
    let buf = Buf::default();
    let size = Rc::new(Cell::new((
        spec["cols"].as_i64().unwrap(),
        spec["rows"].as_i64().unwrap(),
    )));
    let sz = size.clone();
    let now = Rc::new(Cell::new(0.0f64));
    let nw = now.clone();
    let clock = move || nw.get();
    let screen = Screen::new(
        buf.clone(),
        spec["title"].as_str().unwrap(),
        Some(Box::new(move || sz.get())),
        spec["bp"].as_bool().unwrap(),
    );
    let mut v = Viewer::new(screen, spec["resize"].as_bool().unwrap(), &clock);
    let calls: Rc<RefCell<Vec<Value>>> = Rc::default();
    if spec.get("follow").is_some_and(|f| f == true) {
        let c = calls.clone();
        v.follow = Some(Box::new(move |w, e| {
            c.borrow_mut().push(json!([[w.0, w.1], [e.0, e.1]]))
        }));
    }
    let mut res = vec![];
    let take = |b: &Buf| String::from_utf8(std::mem::take(&mut *b.0.borrow_mut())).unwrap();
    for op in spec["ops"].as_array().unwrap() {
        if let Some(t) = op.get("t") {
            now.set(t.as_f64().unwrap());
        }
        match op["op"].as_str().unwrap() {
            "frame" => v.apply_frame(&op["frame"]),
            "fresh" => v.confirm_fresh(),
            "fail" => v.apply_failure(
                op["detail"].as_str().unwrap(),
                op["severe"].as_bool().unwrap(),
            ),
            "dismiss" => v.dismiss_popup(),
            "retry" => v.set_retry_in(op["v"].as_f64()),
            "override" => {
                let l: Option<Vec<String>> = op["lines"]
                    .as_array()
                    .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect());
                v.set_body_override(l.as_deref());
            }
            "set" => {
                let val = &op["value"];
                match op["field"].as_str().unwrap() {
                    "transport_name" => v.transport_name = val.as_str().unwrap().into(),
                    "hint" => v.hint = val.as_str().unwrap().into(),
                    "context_text" => v.context_text = val.as_str().unwrap().into(),
                    "history_warn_at" => v.history_warn_at = val.as_i64().unwrap(),
                    f => panic!("alan {f}"),
                }
            }
            "overlay" => {
                v.overlay = op["v"].as_array().map(|a| {
                    let (t, s) = (
                        a[0].as_str().unwrap().to_string(),
                        a[1].as_str().unwrap().to_string(),
                    );
                    Box::new(move |_c: i64| Some((t.clone(), s.clone())))
                        as Box<dyn Fn(i64) -> Option<(String, String)>>
                })
            }
            "size" => size.set((op["cols"].as_i64().unwrap(), op["rows"].as_i64().unwrap())),
            "enter" => v.screen.enter(),
            "leave" => v.screen.leave(),
            "render" => v.render(),
            "status" => {
                let (t, s) = v.status();
                buf.0
                    .borrow_mut()
                    .extend_from_slice(format!("{t}\0{s}").as_bytes());
            }
            "popup_visible" => buf.0.borrow_mut().extend_from_slice(if v.popup_visible() {
                b"True"
            } else {
                b"False"
            }),
            o => panic!("op {o}"),
        }
        res.push(take(&buf));
    }
    json!({"out": res, "calls": calls.borrow().clone(), "hl": HISTORY_LIMIT})
}

fn live(text: &str, extra: Value) -> Value {
    let mut f = json!({"ok": true, "text": text, "cols": 40, "rows": 5});
    for (k, v) in extra.as_object().unwrap() {
        f[k] = v.clone();
    }
    f
}

#[test]
fn viewer_matches_python() {
    let big = "çok\x1b[31m uzun satır 日本語 ".repeat(6);
    let scenes: Vec<Value> = vec![
        // canlı akış: aynı metin yeniden çizilmez, değişince çizilir, boyut değişimi, çubuk değişimi
        json!({"cols": 60, "rows": 12, "title": "yu:hc\x1b9", "bp": true, "resize": true, "follow": true, "ops": [
            {"op":"enter"}, {"op":"render","t":0.0},
            {"op":"frame","t":1.0,"frame": live("a\nb\nc\n", json!({"history_size": 12, "lite": false}))},
            {"op":"render","t":1.0}, {"op":"render","t":1.5},
            {"op":"frame","t":2.0,"frame": live("a\nb\nc\n", json!({"history_size": 1950}))},
            {"op":"render","t":2.0}, {"op":"fresh","t":9.0}, {"op":"render","t":9.0},
            {"op":"frame","t":10.0,"frame": live(&big, json!({"lite": true, "history_size": 5, "alternate_screen": 1}))},
            {"op":"render","t":10.0},
            {"op":"size","cols":30,"rows":8}, {"op":"render","t":11.0}, {"op":"size","cols":41,"rows":6}, {"op":"render","t":12.0},
            {"op":"leave"}]}),
        // sorun: yeniden bağlanma, popup gecikmesi, gizleme, canlıya dönüş
        json!({"cols": 70, "rows": 14, "title": "t", "bp": false, "resize": false, "ops": [
            {"op":"frame","t":0.0,"frame": live("x", json!({}))}, {"op":"render","t":0.0},
            {"op":"fail","t":5.0,"detail":"Connection refused \x1b[2J errno 111","severe":false}, {"op":"render","t":5.0},
            {"op":"popup_visible","t":6.0}, {"op":"popup_visible","t":8.0}, {"op":"render","t":8.0}, {"op":"render","t":8.5}, {"op":"popup_visible","t":8.5},
            {"op":"retry","t":9.0,"v":2.2}, {"op":"render","t":9.0}, {"op":"status"},
            {"op":"dismiss"}, {"op":"render","t":9.5}, {"op":"popup_visible"},
            {"op":"fail","t":10.0,"detail":"401","severe":true}, {"op":"render","t":14.0},
            {"op":"frame","t":15.0,"frame": {"ok": false, "error": "hc: not running", "code": "not_running"}}, {"op":"render","t":19.0},
            {"op":"frame","t":20.0,"frame": {"ok": false, "error": "unknown host: zz"}}, {"op":"render","t":24.0},
            {"op":"frame","t":25.0,"frame": live("geri", json!({"cols": 70, "rows": 12}))}, {"op":"render","t":25.0},
            {"op":"dismiss"}, {"op":"popup_visible"}]}),
        // gövde geçersiz kılma, overlay, ek çubuk parçaları, bozuk kare alanları
        json!({"cols": 50, "rows": 6, "title": "o", "bp": true, "resize": true, "follow": true, "ops": [
            {"op":"frame","t":0.0,"frame": live("p\nq", json!({"cols": 49, "rows": 5, "history_size": 3}))},
            {"op":"set","field":"transport_name","value":"ws"}, {"op":"set","field":"hint","value":"i yaz · k tuş"},
            {"op":"set","field":"context_text","value":"ctx 1K/300K %0"}, {"op":"set","field":"history_warn_at","value":3},
            {"op":"render","t":0.0},
            {"op":"override","lines":["geçmiş 1","geçmiş \x1b[1m2\x1b[0m çok uzun bir satır burada hepsi sığmaz sağa taşar kes"]},
            {"op":"render","t":0.1},
            {"op":"overlay","v":[" yaz: merhaba","\x1b[0;48;5;54;38;5;255m"]}, {"op":"render","t":0.2},
            {"op":"override","lines":null}, {"op":"overlay","v":null}, {"op":"render","t":0.3},
            {"op":"frame","t":0.4,"frame": live("z", json!({"cols": true, "rows": 0, "history_size": -1}))}, {"op":"render","t":0.4},
            {"op":"frame","t":0.5,"frame": live("z", json!({"cols": 10, "rows": 4, "history_size": true}))}, {"op":"render","t":0.5},
            {"op":"frame","t":0.6,"frame": {"ok": true}}, {"op":"render","t":0.6},
            {"op":"frame","t":0.7,"frame": [1]}, {"op":"render","t":0.7}, {"op":"status"}]}),
    ];
    for (i, s) in scenes.iter().enumerate() {
        assert_eq!(run(s), oracle(s), "sahne {i}");
    }
}
