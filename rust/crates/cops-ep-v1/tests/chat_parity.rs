//! Kehanet: gerçek `web._v1_chat_completion` (sahte çözüm/sağlayıcı/tmux/turns/kimlik/saat).

use cops_ep_state::pyjson::dumps;
use cops_ep_v1::chat::{chat_completion, Out, Sess, V1Host};
use cops_providers::pyjson::Py;
use cops_state::Json;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::io::Write;
use std::process::{Command, Stdio};

const PROBE: &str = r#"
import json, sys, types
from unittest import mock
from claudeops.commands import web
sc = json.loads(sys.stdin.read())
out = []
for c in sc:
    calls = []
    class P:
        def has_conversation(self): calls.append("has"); return c["has"]
        def last_exchange(self, cwd, sid): calls.append("base"); return {"a": 1} if c["base"] else None
        def snapshot_for_live_sid(self, cwd): calls.append("snap"); return "SNAP"
        def reply_marker(self, cwd, sid): calls.append("marker:%s:%s" % (cwd, sid)); return "M"
        def prepare_input(self, t): return "P:" + t
        def input_settle_delay(self): return 0.1
    s = types.SimpleNamespace(name="sess", cli="claude", cwd="/w", sid=c["sid"])
    def resolve(m, lang=None):
        calls.append("resolve:" + m + ":" + str(lang))
        return (None, {"error": c["err"]}) if c["err"] is not None else (s, None)
    def send(name, text, settle_delay=None):
        calls.append("send:%s:%s:%s" % (name, text, settle_delay)); return c["send"]
    def wait(s_, p, b, snap, baseline_marker=None, **extra):
        calls.append("wait:%s:%s:%s" % (b, snap, baseline_marker)); return c["reply"]
    with mock.patch.object(web, "_term_resolve", resolve), mock.patch.object(web, "get_provider", lambda cli: P()), \
         mock.patch.object(web, "tmux_send_keys", send), mock.patch.object(web, "open_dialog_reason", lambda *a, **k: c.get("blocked", "")), mock.patch.object(web.turns, "wait_for_reply", wait), \
         mock.patch.object(web, "diag_log", lambda ev, **k: calls.append("diag:%s:%s" % (ev, json.dumps(k)))), mock.patch.object(web.secrets, "token_hex", lambda n: "cd" * n), \
         mock.patch.object(web.time, "time", lambda: 1700000001.5):
        b, st = web._v1_chat_completion(c["data"])
    out.append({"b": json.dumps(b), "s": st, "calls": calls})
print(json.dumps(out))
"#;

struct H<'a> {
    c: &'a Value,
    calls: RefCell<Vec<String>>,
}

impl V1Host for H<'_> {
    type Exchange = ();
    type Snap = ();
    fn resolve(&self, m: &str) -> Result<Sess, String> {
        self.calls.borrow_mut().push(format!("resolve:{m}:en"));
        match self.c["err"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(Sess {
                name: "sess".into(),
                sid: self.c["sid"].as_str().map(String::from),
                cwd: "/w".into(),
                cli: "claude".into(),
            }),
        }
    }
    fn has_conversation(&self, _: &Sess) -> bool {
        self.calls.borrow_mut().push("has".into());
        self.c["has"].as_bool().unwrap()
    }
    fn baseline(&self, _: &Sess) -> Option<()> {
        self.calls.borrow_mut().push("base".into());
        self.c["base"].as_bool().unwrap().then_some(())
    }
    fn snapshot(&self, _: &Sess) {
        self.calls.borrow_mut().push("snap".into());
    }
    fn blocked(&self, _: &Sess) -> String {
        self.c["blocked"].as_str().unwrap_or_default().to_string()
    }
    fn reply_marker(&self, s: &Sess) -> Option<String> {
        let sid = s.sid.as_deref().unwrap_or("None");
        self.calls
            .borrow_mut()
            .push(format!("marker:{}:{sid}", s.cwd));
        Some("M".into())
    }
    fn send(&self, s: &Sess, text: &str) -> bool {
        self.calls
            .borrow_mut()
            .push(format!("send:{}:P:{text}:0.1", s.name));
        self.c["send"].as_bool().unwrap()
    }
    fn wait(&self, _: &Sess, _: &(), snap: Option<&()>, marker: Option<String>) -> Option<String> {
        self.calls.borrow_mut().push(format!(
            "wait:{{'a': 1}}:{}:{}",
            if snap.is_some() { "SNAP" } else { "None" },
            marker.as_deref().unwrap_or("None")
        ));
        self.c["reply"].as_str().map(String::from)
    }
    fn lock(&self, _: &str) -> Option<Box<dyn std::any::Any>> {
        (self.c["locked"] != true).then(|| Box::new(()) as Box<dyn std::any::Any>)
    }
    fn too_late(&self) -> bool {
        self.c["late"] == true
    }
    fn log(&self, event: &'static str, fields: Vec<(&'static str, Py)>) {
        let fields = fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        self.calls
            .borrow_mut()
            .push(format!("diag:{event}:{}", Py::Object(fields).dumps()));
    }
    fn new_id(&self) -> String {
        format!("chatcmpl-{}", "cd".repeat(12))
    }
    fn now(&self) -> i64 {
        1700000001
    }
}

#[test]
fn chat_completion_matches_python() {
    let good = json!([{"role": "user", "content": " selam çş "}]);
    let mk = |data: Value,
              err: Value,
              has: bool,
              base: bool,
              sid: Value,
              send: bool,
              reply: Value| {
        json!({"data": data, "err": err, "has": has, "base": base, "sid": sid, "send": send, "reply": reply})
    };
    let d = |extra: Value| {
        let mut o = json!({"model": " sess ", "messages": good});
        for (k, v) in extra.as_object().unwrap() {
            o[k] = v.clone();
        }
        o
    };
    let mut blocked = mk(
        d(json!({})),
        json!(null),
        true,
        true,
        json!("S"),
        true,
        json!("r"),
    );
    blocked["blocked"] = json!("transcript");
    let sc = vec![
        blocked,
        mk(
            json!([1]),
            json!(null),
            true,
            true,
            json!("S"),
            true,
            json!("r"),
        ),
        mk(
            d(json!({})),
            json!(null),
            true,
            true,
            json!("S"),
            true,
            json!("yanıt çş"),
        ),
        mk(
            d(json!({"stream": true})),
            json!(null),
            true,
            true,
            json!("S"),
            true,
            json!("yanıt"),
        ),
        mk(
            d(json!({})),
            json!(null),
            true,
            true,
            json!(null),
            true,
            json!("yanıt"),
        ),
        mk(
            d(json!({})),
            json!("not found"),
            true,
            true,
            json!("S"),
            true,
            json!("r"),
        ),
        mk(
            d(json!({})),
            json!(""),
            true,
            true,
            json!("S"),
            true,
            json!("r"),
        ),
        mk(
            d(json!({})),
            json!(null),
            false,
            true,
            json!("S"),
            true,
            json!("r"),
        ),
        mk(
            d(json!({})),
            json!(null),
            true,
            false,
            json!("S"),
            true,
            json!("r"),
        ),
        mk(
            d(json!({})),
            json!(null),
            true,
            true,
            json!(null),
            false,
            json!("r"),
        ),
        mk(
            d(json!({})),
            json!(null),
            true,
            true,
            json!("S"),
            true,
            json!(null),
        ),
        mk(
            d(json!({"messages": []})),
            json!(null),
            true,
            true,
            json!("S"),
            true,
            json!("r"),
        ),
        mk(
            d(json!({"model": ""})),
            json!(null),
            true,
            true,
            json!("S"),
            true,
            json!("r"),
        ),
        mk(
            d(json!({})),
            json!(null),
            true,
            true,
            json!("S"),
            true,
            json!(""),
        ),
    ];
    let py = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let mut child = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(py)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env(
            "CLAUDEOPS_DIR",
            std::env::temp_dir().join("cops-ep-v1-chat-parity"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(Value::Array(sc.clone()).to_string().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let want: Vec<Value> = serde_json::from_slice(&o.stdout).unwrap();
    let mut bad = Vec::new();
    for (i, c) in sc.iter().enumerate() {
        let h = H {
            c,
            calls: RefCell::new(vec![]),
        };
        let data = Py::parse(&c["data"].to_string()).unwrap();
        let (body, status) = match chat_completion(&h, &data) {
            Out::Json(r) => (dumps(&r.body), r.status),
            Out::Stream(v) => (dumps(&Json::Array(v)), 200),
        };
        let got = json!({"b": body, "s": status, "calls": *h.calls.borrow()});
        if got != want[i] {
            bad.push(format!("#{i}:\n  rust   {got}\n  python {}", want[i]));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Kilit süresinde alınamazsa ya da istek geciktiyse 429 döner ve hiçbir şey gönderilmez (Rust'a özgü).
#[test]
fn a_late_request_is_refused_before_send() {
    for case in [
        json!({"has": true, "base": true, "sid": "s", "locked": true}),
        json!({"has": true, "base": true, "sid": "s", "late": true}),
    ] {
        let host = H {
            c: &case,
            calls: RefCell::new(Vec::new()),
        };
        let data =
            Py::parse(r#"{"model":"m","messages":[{"role":"user","content":"hi"}]}"#).unwrap();
        let Out::Json(reply) = chat_completion(&host, &data) else {
            panic!("akış beklenmiyordu")
        };
        assert_eq!(reply.status, 429, "{case}");
        let calls = host.calls.borrow();
        assert!(!calls.iter().any(|c| c.starts_with("send:")), "{calls:?}");
    }
}

/// Açık diyalogda (ya da denetlenemiyorsa) 409 döner ve hiçbir şey gönderilmez.
#[test]
fn open_dialog_refuses_before_send() {
    struct Blocked<'a>(H<'a>);
    impl V1Host for Blocked<'_> {
        type Exchange = ();
        type Snap = ();
        fn resolve(&self, m: &str) -> Result<Sess, String> {
            self.0.resolve(m)
        }
        fn has_conversation(&self, s: &Sess) -> bool {
            self.0.has_conversation(s)
        }
        fn baseline(&self, s: &Sess) -> Option<()> {
            self.0.baseline(s)
        }
        fn snapshot(&self, s: &Sess) {
            self.0.snapshot(s)
        }
        fn blocked(&self, _: &Sess) -> String {
            "transcript".into()
        }
        fn reply_marker(&self, s: &Sess) -> Option<String> {
            self.0.reply_marker(s)
        }
        fn send(&self, _: &Sess, _: &str) -> bool {
            panic!("açık diyaloğa gönderildi")
        }
        fn wait(&self, _: &Sess, _: &(), _: Option<&()>, _: Option<String>) -> Option<String> {
            panic!("gönderilmeden beklendi")
        }
        fn lock(&self, n: &str) -> Option<Box<dyn std::any::Any>> {
            self.0.lock(n)
        }
        fn log(&self, event: &'static str, fields: Vec<(&'static str, Py)>) {
            self.0.log(event, fields)
        }
        fn new_id(&self) -> String {
            self.0.new_id()
        }
        fn now(&self) -> i64 {
            self.0.now()
        }
    }
    let case = json!({"has": true, "base": true, "sid": "s"});
    let host = Blocked(H {
        c: &case,
        calls: RefCell::new(Vec::new()),
    });
    let data = cops_providers::pyjson::Py::parse(
        r#"{"model":"m","messages":[{"role":"user","content":"hi"}]}"#,
    )
    .unwrap();
    let cops_ep_v1::chat::Out::Json(reply) = cops_ep_v1::chat::chat_completion(&host, &data) else {
        panic!("akış beklenmiyordu")
    };
    assert_eq!(reply.status, 409);
}
