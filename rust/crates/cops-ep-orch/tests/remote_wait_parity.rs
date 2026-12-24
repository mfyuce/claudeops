//! Kehanet: gerçek `web_orch._wait_for_reply_remote` (sahte saat/uyku/`_remote_exchange`/`_remote_busy_now`/`_remote_dialog_open`).

use cops_ep_orch::remote_wait::*;
use cops_state::Json;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

const PROBE: &str = r#"
import json, sys, threading
from unittest import mock
from claudeops.commands import web_orch as w
sc = json.loads(sys.argv[2])
class Prov:
    def __init__(s, p): s.p = p
    def busy_status_pattern(s): return s.p
out = []
for c in sc:
    clock = [0.0]
    n = {"ex": 0, "busy": 0, "push": 0, "sleep": 0, "dlg": 0}
    cancel = threading.Event()
    log = []
    def exch(host, name):
        i = n["ex"]; n["ex"] += 1
        e = c["exchanges"][min(i, len(c["exchanges"]) - 1)]
        log.append(["ex", i])
        return (e[0], e[1])
    def busy(host, name, pattern):
        i = n["busy"]; n["busy"] += 1
        log.append(["busy", pattern])
        return c["busy"][min(i, len(c["busy"]) - 1)]
    def dialog(host, name):
        i = n["dlg"]; n["dlg"] += 1
        log.append(["dlg", i])
        l = c.get("dlg", [False])
        return l[min(i, len(l) - 1)]
    def sleep(s):
        clock[0] += s; n["sleep"] += 1
        if c.get("cancel_at_sleep") == n["sleep"]: cancel.set()
    def push():
        i = n["push"]; n["push"] += 1
        return c["push"][i] if i < len(c.get("push", [])) else None
    with mock.patch.object(w, "_remote_exchange", exch), mock.patch.object(w, "_remote_busy_now", busy), \
         mock.patch.object(w, "_remote_dialog_open", dialog), \
         mock.patch.object(w.time, "monotonic", lambda: clock[0]), mock.patch.object(w.time, "sleep", sleep):
        r = w._wait_for_reply_remote("h", "n", Prov(c["pattern"]), c["baseline"], timeout=c["timeout"], poll=c["poll"],
                                     stable_polls=c["stable"], require_marker=c["marker"], cancel=cancel,
                                     push_check=push if "push" in c else None)
    out.append([r, log, clock[0]])
print(json.dumps(out))
"#;

struct Io<'a> {
    c: &'a Value,
    clock: Cell<f64>,
    ex: Cell<usize>,
    busy: Cell<usize>,
    dlg: Cell<usize>,
    push: Cell<usize>,
    sleeps: Cell<usize>,
    log: RefCell<Vec<Value>>,
    cancel: &'a AtomicBool,
}

impl RemoteIo for Io<'_> {
    fn monotonic(&self) -> f64 {
        self.clock.get()
    }
    fn sleep(&self, secs: f64) {
        self.clock.set(self.clock.get() + secs);
        self.sleeps.set(self.sleeps.get() + 1);
        if self.c["cancel_at_sleep"].as_u64() == Some(self.sleeps.get() as u64) {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }
    fn exchange(&self) -> (Option<Json>, bool) {
        let i = self.ex.get();
        self.ex.set(i + 1);
        let l = self.c["exchanges"].as_array().unwrap();
        let e = &l[i.min(l.len() - 1)];
        self.log.borrow_mut().push(json!(["ex", i]));
        (
            (!e[0].is_null()).then(|| Json::parse(&e[0].to_string()).unwrap()),
            e[1].as_bool().unwrap(),
        )
    }
    fn busy_now(&self, pattern: &str) -> bool {
        let i = self.busy.get();
        self.busy.set(i + 1);
        let l = self.c["busy"].as_array().unwrap();
        self.log.borrow_mut().push(json!(["busy", pattern]));
        l[i.min(l.len() - 1)].as_bool().unwrap()
    }
    fn dialog_open(&self) -> bool {
        let i = self.dlg.get();
        self.dlg.set(i + 1);
        self.log.borrow_mut().push(json!(["dlg", i]));
        self.c["dlg"]
            .as_array()
            .is_some_and(|l| l[i.min(l.len() - 1)].as_bool().unwrap())
    }
    fn push_check(&self) -> Option<String> {
        let i = self.push.get();
        self.push.set(i + 1);
        self.c["push"]
            .as_array()
            .and_then(|l| l.get(i))
            .and_then(|v| v.as_str())
            .map(String::from)
    }
}

fn ex(a: &str) -> Value {
    json!({"user": "u", "assistant": a})
}

#[test]
fn remote_wait_matches_python() {
    let base = ex("eski");
    let c = |pattern: Value, exchanges: Value, busy: Value, extra: Value| {
        let mut v = json!({"pattern": pattern, "baseline": base, "timeout": 12.0, "poll": 1.0, "stable": 3, "marker": "COPS-END", "exchanges": exchanges, "busy": busy});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    let done = ex("bitti COPS-END");
    let cases = vec![
        // desenli: meşgul -> boş; değişmiş + işaret
        c(
            json!("esc to"),
            json!([[done, false]]),
            json!([true, true, false]),
            json!({}),
        ),
        // desenli: işaret yok
        c(
            json!("esc to"),
            json!([[ex("x"), false]]),
            json!([false]),
            json!({}),
        ),
        // desenli: değişmemiş (baseline)
        c(
            json!("esc to"),
            json!([[base, false]]),
            json!([false]),
            json!({}),
        ),
        // desensiz: debounce 3
        c(
            json!(null),
            json!([[done, false]]),
            json!([false]),
            json!({}),
        ),
        // desensiz: değişen yanıt yeniden başlar
        c(
            json!(null),
            json!([
                [ex("a COPS-END"), false],
                [ex("b COPS-END"), false],
                [done, false]
            ]),
            json!([false]),
            json!({}),
        ),
        // boş desen = desensiz
        c(json!(""), json!([[done, false]]), json!([false]), json!({})),
        // 5 ardışık hata -> vazgeç; sonra başarı sayacı sıfırlar
        c(
            json!(null),
            json!([[null, false]]),
            json!([false]),
            json!({}),
        ),
        c(
            json!(null),
            json!([
                [null, false],
                [null, false],
                [null, false],
                [null, false],
                [done, false]
            ]),
            json!([false]),
            json!({}),
        ),
        c(
            json!(null),
            json!([
                [null, false],
                [null, false],
                [done, false],
                [null, false],
                [null, false],
                [null, false],
                [null, false],
                [done, false]
            ]),
            json!([false]),
            json!({}),
        ),
        // kalıcı hata hemen
        c(
            json!(null),
            json!([[null, true]]),
            json!([false]),
            json!({}),
        ),
        // push
        c(
            json!(null),
            json!([[base, false]]),
            json!([false]),
            json!({"push": [null, null, "itilen"]}),
        ),
        // iptal: ilk uykuda ve ikinci uykuda
        c(
            json!(null),
            json!([[done, false]]),
            json!([false]),
            json!({"cancel_at_sleep": 1}),
        ),
        c(
            json!("p"),
            json!([[done, false]]),
            json!([true]),
            json!({"cancel_at_sleep": 2}),
        ),
        // zaman aşımı
        c(
            json!("p"),
            json!([[done, false]]),
            json!([true]),
            json!({"timeout": 3.0}),
        ),
        // işaretsiz (marker None) + stable 1
        c(
            json!(null),
            json!([[ex("herhangi"), false]]),
            json!([false]),
            json!({"marker": null, "stable": 1}),
        ),
        // desenli: tur metin ile meşguliyet arasında biter, ara mesaj dönmez
        c(
            json!("p"),
            json!([[ex("ara"), false], [done, false]]),
            json!([true, false]),
            json!({"marker": null}),
        ),
        // desenli: gönderimden hemen sonra pane henüz boşta, sonra meşgul
        c(
            json!("p"),
            json!([[ex("ara"), false], [ex("ara"), false], [done, false]]),
            json!([false, true, true, false]),
            json!({"marker": null}),
        ),
        // desenli: diyalog açık kaldıkça bitmez
        c(
            json!("p"),
            json!([[done, false]]),
            json!([false]),
            json!({"dlg": [true], "timeout": 4.0}),
        ),
        // desenli: diyalog tam denetimden önce kapandı, tur sürüyor, sonra biter
        c(
            json!("p"),
            json!([[done, false]]),
            json!([false, false, true, false]),
            json!({"dlg": [true, false]}),
        ),
        // desensiz: kararlı metin + açık diyalog
        c(
            json!(null),
            json!([[done, false]]),
            json!([false]),
            json!({"dlg": [true, true, false]}),
        ),
    ];
    let pyroot = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let o = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(&pyroot)
        .arg(Value::Array(cases.clone()).to_string())
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env(
            "CLAUDEOPS_DIR",
            std::env::temp_dir().join("orch-remote-wait-parity"),
        )
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let want: Vec<Value> = serde_json::from_slice(&o.stdout).unwrap();
    for (i, c) in cases.iter().enumerate() {
        let cancel = AtomicBool::new(false);
        let io = Io {
            c,
            clock: Cell::new(0.0),
            ex: Cell::new(0),
            busy: Cell::new(0),
            dlg: Cell::new(0),
            push: Cell::new(0),
            sleeps: Cell::new(0),
            log: RefCell::default(),
            cancel: &cancel,
        };
        let r = wait_for_reply_remote(
            &io,
            c["pattern"].as_str(),
            &Json::parse(&c["baseline"].to_string()).unwrap(),
            c["timeout"].as_f64().unwrap(),
            c["poll"].as_f64().unwrap(),
            c["stable"].as_u64().unwrap() as u32,
            c["marker"].as_str(),
            &cancel,
        );
        assert_eq!(json!(r), want[i][0], "sonuç case {i}");
        assert_eq!(
            Value::Array(io.log.borrow().clone()),
            want[i][1],
            "çağrı sırası case {i}"
        );
        assert_eq!(json!(io.clock.get()), want[i][2], "saat case {i}");
    }
}
