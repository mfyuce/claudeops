//! Kehanet: GERÇEK `claudeops.turns.wait_for_reply` (sahte saat/uyku/sağlayıcı). Senaryo betiklenmiş yanıt dizileri;
//! çıktı: sonuç + `last_exchange` çağrılarında kullanılan sid dizisi + uyku sayısı + iptal/push çağrı sayıları.

use cops_turns::{wait_for_reply, TurnIo, WaitOpts};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::process::{Command, Stdio};

const PROBE: &str = r#"
import json, sys, types
from unittest import mock
from claudeops import turns
sc = json.loads(sys.stdin.read())
out = []
for c in sc:
    clock = [0.0]
    sleeps = [0]
    calls = {"ex": [], "cancel": 0, "push": 0, "busy": 0, "mk": [], "diag": [], "dlg": [], "seq": []}
    dlg_seq = list(c.get("dlg") or [False])
    mk_seq = list(c.get("mk") or [None])
    ex_seq = list(c["ex"]); busy_seq = list(c.get("busy") or [False]); push_seq = list(c.get("push") or []); disc = list(c.get("disc") or [])
    class P:
        def busy_status_pattern(self): return c.get("pattern")
        def last_exchange(self, cwd, sid):
            calls["ex"].append(sid); calls["seq"].append("ex")
            return ex_seq.pop(0) if len(ex_seq) > 1 else ex_seq[0]
        def discover_live_sid(self, cwd, snap):
            return disc.pop(0) if disc else None
        def reply_marker(self, cwd, sid):
            calls["mk"].append(sid)
            return mk_seq.pop(0) if len(mk_seq) > 1 else mk_seq[0]
    class Cancel:
        def is_set(self):
            calls["cancel"] += 1
            return c.get("cancel_at") is not None and calls["cancel"] >= c["cancel_at"]
    def sleep(x):
        sleeps[0] += 1; clock[0] += x
    def busy(name, pat):
        calls["busy"] += 1; calls["seq"].append("busy")
        return busy_seq.pop(0) if len(busy_seq) > 1 else busy_seq[0]
    def dialog(cli, cwd, sid, pid):
        calls["dlg"].append(sid); calls["seq"].append("dlg")
        return "session:x" if (dlg_seq.pop(0) if len(dlg_seq) > 1 else dlg_seq[0]) else ""
    def push():
        calls["push"] += 1
        return push_seq.pop(0) if push_seq else None
    s = types.SimpleNamespace(name="n", cwd="/w", sid=c.get("sid"), cli="claude", pid=1)
    kw = dict(timeout=c.get("timeout", 10), poll=c.get("poll", 1.0), stable_polls=c.get("stable", 2), require_marker=c.get("marker"), baseline_marker=c.get("bm"))
    if "cancel_at" in c: kw["cancel"] = Cancel()
    if "push" in c: kw["push_check"] = push
    with mock.patch.object(turns.time, "sleep", sleep), mock.patch.object(turns.time, "monotonic", lambda: clock[0]), mock.patch.object(turns, "is_busy_now", busy), mock.patch.object(turns, "open_dialog_reason", dialog), mock.patch.object(turns, "diag_log", lambda e, **k: calls["diag"].append(e)):
        r = turns.wait_for_reply(s, P(), c["baseline"], {} if c.get("live") else None, **kw)
    out.append({"r": r, "sids": calls["ex"], "sleeps": sleeps[0], "cancel": calls["cancel"], "push": calls["push"], "busy": calls["busy"], "mk": calls["mk"], "diag": calls["diag"], "dlg": calls["dlg"], "seq": calls["seq"]})
print(json.dumps(out))
"#;

struct Fake {
    clock: Cell<f64>,
    sleeps: Cell<u32>,
    ex: RefCell<Vec<Option<Value>>>,
    busy: RefCell<Vec<bool>>,
    push: RefCell<Vec<Option<String>>>,
    disc: RefCell<Vec<Option<String>>>,
    sids: RefCell<Vec<Option<String>>>,
    diag: RefCell<Vec<&'static str>>,
    mk: RefCell<Vec<Option<String>>>,
    mk_sids: RefCell<Vec<Option<String>>>,
    cancel_calls: Cell<u32>,
    cancel_at: Option<u32>,
    push_calls: Cell<u32>,
    busy_calls: Cell<u32>,
    dlg: RefCell<Vec<bool>>,
    dlg_sids: RefCell<Vec<Option<String>>>,
    seq: RefCell<Vec<&'static str>>,
    has_push: bool,
}

fn pop_or_last<T: Clone>(v: &RefCell<Vec<T>>) -> T {
    let mut b = v.borrow_mut();
    if b.len() > 1 {
        b.remove(0)
    } else {
        b[0].clone()
    }
}

impl TurnIo for Fake {
    type Exchange = Value;
    fn now(&self) -> f64 {
        self.clock.get()
    }
    fn sleep(&self, secs: f64) {
        self.sleeps.set(self.sleeps.get() + 1);
        self.clock.set(self.clock.get() + secs);
    }
    fn cancelled(&self) -> bool {
        let Some(n) = self.cancel_at else {
            return false;
        };
        self.cancel_calls.set(self.cancel_calls.get() + 1);
        self.cancel_calls.get() >= n
    }
    fn push_check(&self) -> Option<String> {
        if !self.has_push {
            return None;
        }
        self.push_calls.set(self.push_calls.get() + 1);
        let mut p = self.push.borrow_mut();
        if p.is_empty() {
            None
        } else {
            p.remove(0)
        }
    }
    fn discover_live_sid(&self) -> Option<String> {
        let mut d = self.disc.borrow_mut();
        if d.is_empty() {
            None
        } else {
            d.remove(0)
        }
    }
    fn live_sid_discovered(&self, _sid: &str) {
        self.diag.borrow_mut().push("live_sid_discovered");
    }
    fn live_sid_unknown(&self, _shared: bool) {
        self.diag.borrow_mut().push("live_sid_unknown");
    }
    fn last_exchange(&self, sid: Option<&str>) -> Option<Value> {
        self.sids.borrow_mut().push(sid.map(String::from));
        self.seq.borrow_mut().push("ex");
        pop_or_last(&self.ex)
    }
    fn reply_marker(&self, sid: Option<&str>) -> Option<String> {
        self.mk_sids.borrow_mut().push(sid.map(String::from));
        pop_or_last(&self.mk)
    }
    fn busy_now(&self, _p: &str) -> bool {
        self.busy_calls.set(self.busy_calls.get() + 1);
        self.seq.borrow_mut().push("busy");
        pop_or_last(&self.busy)
    }
    fn dialog_open(&self, sid: Option<&str>) -> bool {
        self.dlg_sids.borrow_mut().push(sid.map(String::from));
        self.seq.borrow_mut().push("dlg");
        pop_or_last(&self.dlg)
    }
    fn assistant(ex: &Value) -> String {
        ex.get("assistant")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }
}

fn ex(a: &str) -> Value {
    json!({"user": "u", "assistant": a})
}

fn scenarios() -> Vec<(String, Value)> {
    let b = || ex("eski");
    let mut v: Vec<(&str, Value)> = vec![
        (
            "stable2",
            json!({"ex": [ex("eski"), ex("a"), ex("a"), ex("a")], "baseline": b()}),
        ),
        (
            "stable3",
            json!({"ex": [ex("a"), ex("a"), ex("a"), ex("a")], "baseline": b(), "stable": 3}),
        ),
        (
            "flapping",
            json!({"ex": [ex("a"), ex("b"), ex("a"), ex("b")], "baseline": b()}),
        ),
        (
            "never changes",
            json!({"ex": [ex("eski")], "baseline": b()}),
        ),
        (
            "timeout partial",
            json!({"ex": [ex("a"), ex("b"), ex("c")], "baseline": b(), "timeout": 5}),
        ),
        (
            "transient none",
            json!({"ex": [null, ex("a"), ex("a"), ex("a")], "baseline": b()}),
        ),
        ("none x5", json!({"ex": [null], "baseline": b()})),
        (
            "none x4 then ok",
            json!({"ex": [null, null, null, null, ex("a"), ex("a")], "baseline": b()}),
        ),
        (
            "none streak resets",
            json!({"ex": [null, null, null, null, ex("a"), null, null, null, null, ex("a"), ex("a")], "baseline": b()}),
        ),
        (
            "marker late",
            json!({"ex": [ex("a"), ex("a"), ex("a"), ex("a BİTTİ"), ex("a BİTTİ")], "baseline": b(), "marker": "BİTTİ"}),
        ),
        (
            "marker never",
            json!({"ex": [ex("a")], "baseline": b(), "marker": "BİTTİ", "timeout": 6}),
        ),
        (
            "pattern idle",
            json!({"pattern": "busy", "ex": [ex("a")], "baseline": b(), "busy": [true, true, false]}),
        ),
        (
            "pattern busy forever",
            json!({"pattern": "busy", "ex": [ex("a")], "baseline": b(), "busy": [true], "timeout": 4}),
        ),
        (
            "pattern unchanged",
            json!({"pattern": "busy", "ex": [ex("eski")], "baseline": b(), "busy": [false], "timeout": 4}),
        ),
        (
            "pattern marker",
            json!({"pattern": "busy", "ex": [ex("a"), ex("a x"), ex("a x")], "baseline": b(), "busy": [false], "marker": "x"}),
        ),
        (
            "empty pattern is none",
            json!({"pattern": "", "ex": [ex("a"), ex("a"), ex("a")], "baseline": b()}),
        ),
        (
            "cancel before",
            json!({"ex": [ex("a")], "baseline": b(), "cancel_at": 1}),
        ),
        (
            "cancel after sleep",
            json!({"ex": [ex("a")], "baseline": b(), "cancel_at": 2}),
        ),
        (
            "cancel later",
            json!({"ex": [ex("eski")], "baseline": b(), "cancel_at": 7}),
        ),
        (
            "no cancel obj",
            json!({"ex": [ex("a"), ex("a")], "baseline": b(), "timeout": 20}),
        ),
        (
            "push first",
            json!({"ex": [ex("a")], "baseline": b(), "push": ["pushed"]}),
        ),
        (
            "push later",
            json!({"ex": [ex("eski")], "baseline": b(), "push": [null, null, "p2"]}),
        ),
        (
            "push none",
            json!({"ex": [ex("a"), ex("a")], "baseline": b(), "push": []}),
        ),
        (
            "push empty string",
            json!({"ex": [ex("a")], "baseline": b(), "push": [""]}),
        ),
        (
            "live sid found",
            json!({"ex": [ex("a"), ex("a")], "baseline": b(), "live": true, "disc": [null, "S1"]}),
        ),
        (
            "live sid known",
            json!({"ex": [ex("a"), ex("a")], "baseline": b(), "live": true, "sid": "K", "disc": ["S1"]}),
        ),
        (
            "live sid empty",
            json!({"ex": [ex("a"), ex("a")], "baseline": b(), "live": true, "disc": ["", "S2"]}),
        ),
        (
            "live sid never found",
            json!({"ex": [ex("a")], "baseline": b(), "live": true, "timeout": 5}),
        ),
        (
            "live sid never found, cancelled",
            json!({"ex": [ex("a")], "baseline": b(), "live": true, "cancel_at": 5}),
        ),
        (
            "live sid never found, pushed",
            json!({"ex": [ex("a")], "baseline": b(), "live": true, "push": [null, "p"]}),
        ),
        (
            "no live",
            json!({"ex": [ex("a"), ex("a")], "baseline": b(), "disc": ["S1"]}),
        ),
        (
            "poll 0.5 timeout 3",
            json!({"ex": [ex("eski")], "baseline": b(), "poll": 0.5, "timeout": 3}),
        ),
        (
            "timeout 0",
            json!({"ex": [ex("a")], "baseline": b(), "timeout": 0}),
        ),
        (
            "stable 1",
            json!({"ex": [ex("a")], "baseline": b(), "stable": 1}),
        ),
        (
            "stable 0",
            json!({"ex": [ex("a")], "baseline": b(), "stable": 0}),
        ),
        (
            "missing assistant",
            json!({"ex": [{"user": "u"}, {"user": "u"}, {"user": "u"}], "baseline": b()}),
        ),
        (
            "baseline equals after change back",
            json!({"ex": [ex("a"), ex("eski"), ex("eski"), ex("eski")], "baseline": b()}),
        ),
        (
            "same answer, marker moved",
            json!({"ex": [ex("eski")], "baseline": b(), "bm": "m1", "mk": ["m1", "m1", "m2"]}),
        ),
        (
            "same answer, marker moved, pattern",
            json!({"pattern": "busy", "ex": [ex("eski")], "baseline": b(), "bm": "m1", "mk": ["m1", "m1", "m2"]}),
        ),
        (
            "same answer, marker still",
            json!({"ex": [ex("eski")], "baseline": b(), "bm": "m1", "mk": ["m1"], "timeout": 5}),
        ),
        (
            "same answer, no baseline marker",
            json!({"ex": [ex("eski")], "baseline": b(), "mk": ["m2"], "timeout": 5}),
        ),
        (
            "same answer, marker unknown",
            json!({"ex": [ex("eski")], "baseline": b(), "bm": "m1", "timeout": 5}),
        ),
        (
            "marker moves during read",
            json!({"ex": [ex("eski"), ex("yeni")], "baseline": b(), "bm": "m1", "mk": ["m1", "m2"], "pattern": "busy"}),
        ),
        (
            "marker moves every poll",
            json!({"ex": [ex("eski")], "baseline": b(), "bm": "m1", "timeout": 6,
                   "mk": ["m2", "m2", "m3", "m3", "m4", "m4", "m5", "m5"]}),
        ),
        (
            "marker with unreadable exchange",
            json!({"ex": [null, ex("eski")], "baseline": b(), "bm": "m1", "mk": ["m2"]}),
        ),
        (
            "same answer, empty text",
            json!({"ex": [ex("")], "baseline": ex(""), "bm": "m1", "mk": ["m2"], "timeout": 5}),
        ),
        (
            "turn ends between text and busy",
            json!({"pattern": "busy", "ex": [ex("ara"), ex("son")], "baseline": b(), "busy": [true, false]}),
        ),
        (
            "pane not yet busy after send",
            json!({"pattern": "busy", "ex": [ex("ara"), ex("ara"), ex("son")], "baseline": b(), "busy": [false, true, true, false]}),
        ),
        (
            "dialog stays open, pattern",
            json!({"pattern": "busy", "ex": [ex("ara")], "baseline": b(), "dlg": [true], "timeout": 4}),
        ),
        (
            "dialog closes before last busy check",
            json!({"pattern": "busy", "ex": [ex("ara"), ex("ara"), ex("son")], "baseline": b(), "dlg": [true, false], "busy": [false, false, true, false]}),
        ),
        (
            "dialog open, stable text",
            json!({"ex": [ex("ara")], "baseline": b(), "dlg": [true, true, false]}),
        ),
        (
            "dialog check uses live sid",
            json!({"pattern": "busy", "ex": [ex("a")], "baseline": b(), "live": true, "disc": ["S1"]}),
        ),
    ];
    v.drain(..).map(|(t, s)| (t.to_string(), s)).collect()
}

fn rust_run(sc: &Value) -> Value {
    let list = |k: &str| -> Vec<Value> { sc[k].as_array().cloned().unwrap_or_default() };
    let exs: Vec<Option<Value>> = list("ex")
        .into_iter()
        .map(|x| if x.is_null() { None } else { Some(x) })
        .collect();
    let bools = |k: &str| -> Vec<bool> {
        let b: Vec<bool> = list(k).iter().map(|x| x.as_bool().unwrap()).collect();
        if b.is_empty() {
            vec![false]
        } else {
            b
        }
    };
    let strs = |k: &str| -> Vec<Option<String>> {
        list(k)
            .iter()
            .map(|x| x.as_str().map(String::from))
            .collect()
    };
    let io = Fake {
        clock: Cell::new(0.0),
        sleeps: Cell::new(0),
        ex: RefCell::new(exs),
        busy: RefCell::new(bools("busy")),
        push: RefCell::new(strs("push")),
        disc: RefCell::new(strs("disc")),
        sids: RefCell::new(Vec::new()),
        diag: RefCell::new(Vec::new()),
        mk: RefCell::new(match strs("mk") {
            m if m.is_empty() => vec![None],
            m => m,
        }),
        mk_sids: RefCell::new(Vec::new()),
        cancel_calls: Cell::new(0),
        cancel_at: sc["cancel_at"].as_u64().map(|n| n as u32),
        push_calls: Cell::new(0),
        busy_calls: Cell::new(0),
        dlg: RefCell::new(bools("dlg")),
        dlg_sids: RefCell::new(Vec::new()),
        seq: RefCell::new(Vec::new()),
        has_push: sc.get("push").is_some(),
    };
    let opts = WaitOpts {
        pattern: sc["pattern"].as_str().map(String::from),
        sid: sc["sid"].as_str().map(String::from),
        has_live_snapshot: sc["live"].as_bool().unwrap_or(false),
        timeout: sc["timeout"].as_f64().unwrap_or(10.0),
        poll: sc["poll"].as_f64().unwrap_or(1.0),
        stable_polls: sc["stable"].as_u64().unwrap_or(2) as u32,
        require_marker: sc["marker"].as_str().map(String::from),
        baseline_marker: sc["bm"].as_str().map(String::from),
    };
    let r = wait_for_reply(&io, &sc["baseline"], &opts);
    json!({"r": r, "sids": *io.sids.borrow(), "sleeps": io.sleeps.get(),
           "cancel": io.cancel_calls.get(), "push": io.push_calls.get(), "busy": io.busy_calls.get(), "mk": *io.mk_sids.borrow(), "diag": *io.diag.borrow(),
           "dlg": *io.dlg_sids.borrow(), "seq": *io.seq.borrow()})
}

#[test]
fn wait_for_reply_matches_python() {
    let all = scenarios();
    let spec: Vec<Value> = all.iter().map(|(_, s)| s.clone()).collect();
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
            std::env::temp_dir().join("cops-turns-parity"),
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
        .write_all(Value::Array(spec).to_string().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let want: Vec<Value> = serde_json::from_slice(&o.stdout).unwrap();
    let mut bad = Vec::new();
    for ((tag, sc), w) in all.iter().zip(&want) {
        let g = rust_run(sc);
        if g != *w {
            bad.push(format!("{tag}:\n  rust   {g}\n  python {w}"));
        }
    }
    assert!(bad.is_empty(), "{} ayrıştı:\n{}", bad.len(), bad.join("\n"));
}
