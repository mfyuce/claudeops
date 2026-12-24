//! Kehanet: gerçek `web_orch.start_run` + `_run_thread` (tmux/proxy/bekleme sahte; iş parçacığı ve havuz satır içi).
//! Karşılaştırılan: nihai koşu dosyası (bayt), gönderim/bekleme/baseline/diag çağrı günlükleri, bildirim sayısı, durum temizliği.

use cops_ep_orch::runner::*;
use cops_ep_orch::start::{begin_run, parse_start, Eligible};
use cops_ep_orch::OrchState;
use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const PROBE: &str = r#"
import json, sys, os, glob, threading, concurrent.futures
from unittest import mock
from claudeops import orch_store
from claudeops.commands import web_orch as w
sc = json.loads(sys.argv[2])

class Sess:
    def __init__(s, name, d): s.name, s.cli, s.cwd, s.sid = name, d["cli"], d["cwd"], d.get("sid")

class Prov:
    def __init__(s, cli): s.cli = cli
    def reply_marker(s, cwd, sid): return "M:%s:%s" % (cwd, sid)
    def snapshot_for_live_sid(s, cwd): return "SNAP" if s.cli == "agy" else None

class Inline:
    def __init__(s, max_workers=None): pass
    def __enter__(s): return s
    def __exit__(s, *a): return False
    def submit(s, fn, *a, **k):
        f = concurrent.futures.Future()
        try: f.set_result(fn(*a, **k))
        except BaseException as e: f.set_exception(e)
        return f

class T:
    def __init__(s, target=None, args=(), daemon=None, name=None): s.t, s.a = target, args
    def start(s): s.t(*s.a)

def run_case(case):
    P = case["parts"]  # name -> spec
    calls = {"idx": 0}
    log = {"send": [], "wait": [], "fetch": [], "diag": [], "notify": 0}
    def mk_index(excl):
        return {(d.get("host", "local"), n): Sess(n, d) for n, d in P.items() if not (excl and d.get("gone"))}
    def eligible():
        calls["idx"] += 1
        return mk_index(calls["idx"] >= 3)
    def fetch(host, name, cwd, sid, provider):
        log["fetch"].append([host, name, cwd, sid])
        d = P[name]
        if d.get("raise") == "fetch": raise RuntimeError("boom")
        return d.get("baseline")
    def send(host, name, cli, prompt, session=None):
        log["send"].append([host, name, cli, prompt])
        d = P[name]
        if d.get("raise") == "send": raise RuntimeError("sendboom")
        return d.get("send_ok", True) if prompt.startswith("Team task finished") is False else d.get("handoff_ok", True)
    def waiter(kind):
        def f(*a, **kw):
            if kind == "local":
                s, provider, baseline, snap = a
                name, host = s.name, "local"
            else:
                host, name, provider, baseline = a
            d = P[name]
            log["wait"].append([kind, name, kw["timeout"], kw["poll"], kw["stable_polls"], kw["require_marker"], snap if kind == "local" else None, baseline, kw.get("baseline_marker")])
            if d.get("cancel_during_wait"): kw["cancel"].set()
            if d.get("push_text") is not None:
                key = [k for k in w._WAITING if k[2] == name][0]
                w._push_result(key[0], name, "PV", d["push_text"], key[1])
                r = kw["push_check"]()
                if r is not None: return r
            return d.get("reply")
        return f
    def diag(event, **f): log["diag"].append([event, f])
    def notify(): log["notify"] += 1
    for f in glob.glob(os.path.join(orch_store.RUNS_DIR, "**"), recursive=True):
        if os.path.isfile(f): os.remove(f)
    w._ACTIVE_RUN_ID = None; w._CANCEL_EVENTS.clear(); w._WAITING.clear(); w._PUSHED.clear()
    with mock.patch.object(w, "_eligible_index", eligible), mock.patch.object(w, "_fetch_exchange", fetch), \
         mock.patch.object(w, "_send_prompt", send), mock.patch.object(w, "get_provider", lambda cli: Prov(cli)), \
         mock.patch.object(w.turns, "wait_for_reply", waiter("local")), mock.patch.object(w, "_wait_for_reply_remote", waiter("remote")), \
         mock.patch.object(w, "diag_log", diag), mock.patch.object(w.web_ws, "notify_status_changed", notify), \
         mock.patch.object(w.threading, "Thread", T), mock.patch.object(w.concurrent.futures, "ThreadPoolExecutor", Inline), \
         mock.patch.object(w.concurrent.futures, "as_completed", lambda fs: list(fs)), \
         mock.patch.object(w, "_new_run_id", lambda: "rTEST_001"), mock.patch.object(w.time, "time", lambda: 1700000000.5), \
         mock.patch.object(w.time, "monotonic", lambda: 100.0):
        rid, err = w.start_run(case["participants"], case["task"], case["hint"], case.get("timeout", 900.0))
    p = os.path.join(orch_store.RUNS_DIR, "rTEST_001.json")
    files = {}
    d = os.path.join(orch_store.RUNS_DIR, "rTEST_001")
    if os.path.isdir(d):
        for f in sorted(os.listdir(d)): files[f] = open(os.path.join(d, f)).read()
    return {"rid": rid, "err": err, "file": open(p).read() if os.path.exists(p) else None, "log": log, "files": files,
            "active": w._ACTIVE_RUN_ID, "cancels": sorted(w._CANCEL_EVENTS), "waiting": sorted(w._WAITING), "pushed": sorted(w._PUSHED)}

print(json.dumps([run_case(c) for c in sc]))
"#;

type Log = Mutex<Vec<Value>>;

struct Fake<'a> {
    parts: &'a Value,
    state: &'a OrchState,
    gone_after_preflight: bool,
    send: Log,
    waitl: Log,
    fetch: Log,
    diag: Log,
    notify: AtomicUsize,
}

struct Idx<'a>(&'a Value);
impl Eligible for Idx<'_> {
    fn lookup(&self, host: &str, name: &str) -> Option<(String, String)> {
        let d = &self.0[name];
        (d.is_object() && d["host"].as_str().unwrap_or("local") == host).then(|| {
            (
                d["cli"].as_str().unwrap().into(),
                d["cwd"].as_str().unwrap().into(),
            )
        })
    }
}

fn target(d: &Value) -> Target {
    Target {
        cli: d["cli"].as_str().unwrap().into(),
        cwd: d["cwd"].as_str().unwrap().into(),
        sid: d["sid"].as_str().map(String::from),
    }
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

fn sv(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

impl OrchHost for Fake<'_> {
    type Snap = String;
    fn wall(&self) -> f64 {
        1700000000.5
    }
    fn monotonic(&self) -> f64 {
        100.0
    }
    fn eligible_index(&self) -> Result<Index, String> {
        let mut m: Index = HashMap::new();
        for (n, d) in self.parts.as_object().unwrap() {
            if self.gone_after_preflight && d["gone"].as_bool().unwrap_or(false) {
                continue;
            }
            m.insert(
                (d["host"].as_str().unwrap_or("local").into(), n.clone()),
                target(d),
            );
        }
        Ok(m)
    }
    fn fetch_exchange(&self, host: &str, name: &str, t: &Target) -> Result<Option<Json>, String> {
        self.fetch
            .lock()
            .unwrap()
            .push(json!([host, name, t.cwd, t.sid]));
        let d = &self.parts[name];
        if d["raise"] == "fetch" {
            return Err("boom".into());
        }
        Ok(d.get("baseline").filter(|b| !b.is_null()).map(jv))
    }
    fn live_snapshot(&self, t: &Target) -> Option<String> {
        (t.cli == "agy").then(|| "SNAP".to_string())
    }
    fn reply_marker(&self, t: &Target) -> Option<String> {
        Some(format!(
            "M:{}:{}",
            t.cwd,
            t.sid.as_deref().unwrap_or("None")
        ))
    }
    fn send_prompt(&self, host: &str, name: &str, cli: &str, prompt: &str) -> Result<bool, String> {
        self.send
            .lock()
            .unwrap()
            .push(json!([host, name, cli, prompt]));
        let d = &self.parts[name];
        if d["raise"] == "send" {
            return Err("sendboom".into());
        }
        let key = if prompt.starts_with("Team task finished") {
            "handoff_ok"
        } else {
            "send_ok"
        };
        Ok(d[key].as_bool().unwrap_or(true))
    }
    fn wait_reply(
        &self,
        host: &str,
        name: &str,
        t: &Target,
        baseline: &Json,
        snap: Option<&String>,
        c: &WaitCall,
        cancel: &AtomicBool,
        push: &dyn Fn() -> Option<String>,
    ) -> Result<Option<String>, String> {
        let kind = if host == "local" { "local" } else { "remote" };
        self.waitl.lock().unwrap().push(json!([
            kind,
            name,
            c.timeout,
            c.poll,
            c.stable_polls,
            c.require_marker,
            if kind == "local" {
                json!(snap)
            } else {
                Value::Null
            },
            sv(baseline),
            c.baseline_marker
        ]));
        let _ = t;
        let d = &self.parts[name];
        if d["cancel_during_wait"].as_bool().unwrap_or(false) {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Some(txt) = d["push_text"].as_str() {
            let key = self.state_key(name);
            self.state
                .push_result(&key.0, name, "PV", txt, Some(&key.1));
            if let Some(r) = push() {
                return Ok(Some(r));
            }
        }
        Ok(d["reply"].as_str().map(String::from))
    }
    fn notify(&self) {
        self.notify.fetch_add(1, Ordering::SeqCst);
    }
    fn diag(&self, event: &str, fields: Vec<(&str, Json)>) {
        let mut m = serde_json::Map::new();
        for (k, v) in fields {
            m.insert(k.into(), sv(&v));
        }
        self.diag.lock().unwrap().push(json!([event, m]));
    }
    fn max_parallel(&self) -> usize {
        1
    }
}

impl Fake<'_> {
    fn state_key(&self, name: &str) -> (String, String) {
        let d = &self.parts[name];
        (
            "rTEST_001".into(),
            d["host"].as_str().unwrap_or("local").into(),
        )
    }
}

fn sc(name: &str, cli: &str) -> Value {
    json!({"cli": cli, "cwd": format!("/w/{name}"), "baseline": {"user":"u","assistant":"eski"}})
}

fn with(mut v: Value, k: &str, x: Value) -> Value {
    v[k] = x;
    v
}

fn env(
    mut p: serde_json::Map<String, Value>,
    extra: Vec<(&str, Value)>,
) -> serde_json::Map<String, Value> {
    for (k, v) in extra {
        p.insert(k.into(), v);
    }
    p
}

fn verdict(v: &str) -> Value {
    json!(format!("analiz\nCOPS-VERDICT: {v}\nCOPS-END"))
}

#[test]
fn runner_matches_python() {
    let w = |n: &str| json!({"role":"worker","name":n});
    let parts = |l: Vec<(&str, Value)>| {
        Value::Object(l.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    };
    let base = |names: &[&str]| -> serde_json::Map<String, Value> {
        names
            .iter()
            .map(|n| (n.to_string(), sc(n, "claude")))
            .collect()
    };
    let mut cases: Vec<Value> = vec![];
    let mut add = |p: serde_json::Map<String, Value>, participants: Vec<Value>, task: &str| {
        cases.push(json!({"parts": p, "participants": participants, "task": task, "hint": "kısa"}));
    };
    let r = |mut p: serde_json::Map<String, Value>, n: &str, kv: Vec<(&str, Value)>| {
        for (k, v) in kv {
            p.get_mut(n).unwrap()[k] = v;
        }
        p
    };
    let _ = (&with, &env, &parts);
    // 1 oybirliği
    add(
        r(
            r(base(&["a", "b"]), "a", vec![("reply", verdict("Evet"))]),
            "b",
            vec![("reply", verdict("evet."))],
        ),
        vec![w("a"), w("b")],
        "görev",
    );
    // 2 çoğunluk + zaman aşımı (None) + no_envelope
    add(
        r(
            r(
                r(
                    r(
                        base(&["a", "b", "c", "d"]),
                        "a",
                        vec![("reply", verdict("X"))],
                    ),
                    "b",
                    vec![("reply", verdict("x"))],
                ),
                "c",
                vec![("reply", json!(null))],
            ),
            "d",
            vec![("reply", json!("zarfsız"))],
        ),
        vec![w("a"), w("b"), w("c"), w("d")],
        "görev",
    );
    // 3 uyuşmazlık (needs_human)
    add(
        r(
            r(base(&["a", "b"]), "a", vec![("reply", verdict("A"))]),
            "b",
            vec![("reply", verdict("B"))],
        ),
        vec![w("a"), w("b")],
        "g",
    );
    // 4 yürütmede uygun olmayan (unreachable) + tek yanıt
    add(
        r(
            r(base(&["a", "b"]), "a", vec![("reply", verdict("A"))]),
            "b",
            vec![("gone", json!(true))],
        ),
        vec![w("a"), w("b")],
        "g",
    );
    // 5 baseline yok
    add(
        r(
            r(base(&["a", "b"]), "a", vec![("reply", verdict("A"))]),
            "b",
            vec![("baseline", json!(null))],
        ),
        vec![w("a"), w("b")],
        "g",
    );
    // 6 gönderim başarısız
    add(
        r(
            r(base(&["a", "b"]), "a", vec![("reply", verdict("A"))]),
            "b",
            vec![("send_ok", json!(false))],
        ),
        vec![w("a"), w("b")],
        "g",
    );
    // 7 bekleme sırasında iptal
    add(
        r(
            r(
                base(&["a", "b"]),
                "a",
                vec![("reply", verdict("A")), ("cancel_during_wait", json!(true))],
            ),
            "b",
            vec![("reply", verdict("A"))],
        ),
        vec![w("a"), w("b")],
        "g",
    );
    // 8 controller brief ayrıştırıldı + devir
    add(
        r(
            r(base(&["a", "c"]), "a", vec![("reply", verdict("Z"))]),
            "c",
            vec![("reply", json!("net görev metni\nCOPS-BRIEF-END\nsonra"))],
        ),
        vec![w("a"), json!({"role":"controller","name":"c"})],
        "ham",
    );
    // 9 controller brief işaretsiz -> ham görev; devir gönderilemedi
    add(
        r(
            r(base(&["a", "c"]), "a", vec![("reply", verdict("Z"))]),
            "c",
            vec![("reply", json!("işaret yok")), ("handoff_ok", json!(false))],
        ),
        vec![w("a"), json!({"role":"controller","name":"c"})],
        "ham",
    );
    // 10 controller zaman aşımı
    add(
        r(
            r(base(&["a", "c"]), "a", vec![("reply", verdict("Z"))]),
            "c",
            vec![("reply", json!(null))],
        ),
        vec![w("a"), json!({"role":"controller","name":"c"})],
        "ham",
    );
    // 11 controller brief sırasında iptal
    add(
        r(
            r(base(&["a", "c"]), "a", vec![("reply", verdict("Z"))]),
            "c",
            vec![
                ("cancel_during_wait", json!(true)),
                ("reply", json!("x\nCOPS-BRIEF-END")),
            ],
        ),
        vec![w("a"), json!({"role":"controller","name":"c"})],
        "ham",
    );
    // 12 decider kararı
    add(
        r(
            r(
                r(base(&["a", "b", "d"]), "a", vec![("reply", verdict("A"))]),
                "b",
                vec![("reply", verdict("B"))],
            ),
            "d",
            vec![("reply", verdict("Karar"))],
        ),
        vec![w("a"), w("b"), json!({"role":"decider","name":"d"})],
        "g",
    );
    // 13 decider zarfsız -> konsensüse düş
    add(
        r(
            r(
                r(base(&["a", "b", "d"]), "a", vec![("reply", verdict("A"))]),
                "b",
                vec![("reply", verdict("A"))],
            ),
            "d",
            vec![("reply", json!("zarfsız"))],
        ),
        vec![w("a"), w("b"), json!({"role":"decider","name":"d"})],
        "g",
    );
    // 14 hepsi: controller + decider + 2 worker, decider zaman aşımı + no_consensus fallback
    add(
        r(
            r(
                r(
                    r(
                        base(&["a", "b", "c", "d"]),
                        "a",
                        vec![("reply", verdict("A"))],
                    ),
                    "b",
                    vec![("reply", verdict("B"))],
                ),
                "c",
                vec![("reply", json!("br\nCOPS-BRIEF-END"))],
            ),
            "d",
            vec![("reply", json!(null))],
        ),
        vec![
            w("a"),
            w("b"),
            json!({"role":"controller","name":"c"}),
            json!({"role":"decider","name":"d"}),
        ],
        "g",
    );
    // 15 istisna: fetch
    add(
        r(
            r(base(&["a", "b"]), "a", vec![("reply", verdict("A"))]),
            "b",
            vec![("raise", json!("fetch"))],
        ),
        vec![w("a"), w("b")],
        "g",
    );
    // 16 istisna: send
    add(
        r(base(&["a"]), "a", vec![("raise", json!("send"))]),
        vec![w("a")],
        "g",
    );
    // 17 uzun görev (>4000) -> dosya
    add(
        r(base(&["a"]), "a", vec![("reply", verdict("A"))]),
        vec![w("a")],
        &"ş".repeat(4500),
    );
    // 18 push yanıtı
    add(
        r(base(&["a"]), "a", vec![("push_text", json!("uzun yanıt"))]),
        vec![w("a")],
        "g",
    );
    // 19 uzak katılımcı + agy anlık görüntü (sid yok) + sid'li claude
    let mut p19 = base(&["a", "r1", "g1"]);
    p19.get_mut("r1").unwrap().as_object_mut().unwrap().extend([
        ("host".to_string(), json!("h2")),
        ("reply".into(), verdict("Ok")),
    ]);
    p19.get_mut("g1").unwrap().as_object_mut().unwrap().extend([
        ("cli".to_string(), json!("agy")),
        ("reply".into(), verdict("Ok")),
    ]);
    p19.get_mut("a").unwrap().as_object_mut().unwrap().extend([
        ("sid".to_string(), json!("S1")),
        ("reply".into(), verdict("Ok")),
    ]);
    add(
        p19,
        vec![
            w("a"),
            json!({"role":"worker","host":"h2","name":"r1"}),
            w("g1"),
        ],
        "g",
    );
    // 20 hepsi başarısız -> none
    add(
        r(
            r(base(&["a", "b"]), "a", vec![("reply", json!(null))]),
            "b",
            vec![("reply", json!(null))],
        ),
        vec![w("a"), w("b")],
        "g",
    );
    // 21 uzun görev: uzak claude tam metni alır, uzak codex reddedilir, yerel dosya işaretçisi alır
    let long = "soru ".repeat(2000);
    let remote = |role: &str, n: &str| json!({"role":role,"host":"h2","name":n});
    add(
        r(
            r(
                r(
                    base(&["a", "b", "l"]),
                    "a",
                    vec![("host", json!("h2")), ("reply", verdict("A"))],
                ),
                "b",
                vec![
                    ("host", json!("h2")),
                    ("cli", json!("codex")),
                    ("reply", verdict("A")),
                ],
            ),
            "l",
            vec![("reply", verdict("A"))],
        ),
        vec![remote("worker", "a"), remote("worker", "b"), w("l")],
        &long,
    );
    // 22 uzun görev, uzak codex controller: brief ve devir gönderilmez
    add(
        r(
            r(base(&["a", "c"]), "a", vec![("reply", verdict("Z"))]),
            "c",
            vec![("host", json!("h2")), ("cli", json!("codex"))],
        ),
        vec![w("a"), remote("controller", "c")],
        &long,
    );
    // 23 uzun görev, uzak claude controller: devir tam metin
    add(
        r(
            r(base(&["a", "c"]), "a", vec![("reply", verdict("Z"))]),
            "c",
            vec![
                ("host", json!("h2")),
                ("reply", json!("br\nCOPS-BRIEF-END")),
            ],
        ),
        vec![w("a"), remote("controller", "c")],
        &long,
    );
    // 24 uzun görev yerelde: `decider_prompt.md` yedeği + sınırlı devir (`handoff.md`)
    add(
        r(
            r(
                r(base(&["a", "c", "d"]), "a", vec![("reply", verdict("Z"))]),
                "c",
                vec![("reply", json!("br\nCOPS-BRIEF-END"))],
            ),
            "d",
            vec![("reply", verdict("Karar"))],
        ),
        vec![
            w("a"),
            json!({"role":"controller","name":"c"}),
            json!({"role":"decider","name":"d"}),
        ],
        &long,
    );

    let pyroot = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let t = std::env::temp_dir().join(format!("orch-runner-parity-{}", std::process::id()));
    let dpy = t.join("py");
    std::fs::create_dir_all(dpy.join("orchestration/runs")).unwrap();
    let o = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(&pyroot)
        .arg(Value::Array(cases.clone()).to_string())
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_DIR", &dpy)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let want: Vec<Value> = serde_json::from_slice(&o.stdout).unwrap();

    let drs = t.join("rs");
    let dir = StateDir::at(&drs);
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    let norm = |x: &str, root: &Path| x.replace(root.to_str().unwrap(), "<ROOT>");
    for (i, c) in cases.iter().enumerate() {
        let runs = drs.join("orchestration/runs");
        let _ = std::fs::remove_dir_all(&runs);
        std::fs::create_dir_all(&runs).unwrap();
        let state = OrchState::default();
        let fake = Fake {
            parts: &c["parts"],
            state: &state,
            gone_after_preflight: true,
            send: Mutex::default(),
            waitl: Mutex::default(),
            fetch: Mutex::default(),
            diag: Mutex::default(),
            notify: AtomicUsize::new(0),
        };
        let data = jv(
            &json!({"participants": c["participants"], "task": c["task"], "verdict_hint": c["hint"]}),
        );
        let req = parse_start(&data).ok().unwrap();
        // Python `start_run`: yalnız preflight için TÜM oturumlar uygun (gone yalnız yürütmede)
        let pre = Idx(&c["parts"]);
        let plan = begin_run(
            &state,
            &store,
            &pre,
            &req,
            &|| "rTEST_001".into(),
            1700000000.5,
        )
        .unwrap();
        fake.notify.fetch_add(1, Ordering::SeqCst); // start_run kaydı sonrası notify
        let spec = RunSpec {
            run_id: &plan.run_id,
            workers: &plan.workers,
            controller: plan.controller.as_ref(),
            decider: plan.decider.as_ref(),
            task: &plan.task,
            verdict_hint: &plan.verdict_hint,
            worker_timeout: plan.worker_timeout,
            cancel: &plan.cancel,
        };
        run_thread(&fake, &state, &store, &spec);
        let w = &want[i];
        let file = std::fs::read_to_string(runs.join("rTEST_001.json"))
            .ok()
            .map(|s| norm(&s, &drs));
        assert_eq!(
            json!(file),
            json!(w["file"].as_str().map(|s| norm(s, &dpy))),
            "dosya case {i}"
        );
        let lg = &w["log"];
        let nn = |v: &Mutex<Vec<Value>>| {
            norm(&Value::Array(v.lock().unwrap().clone()).to_string(), &drs)
        };
        let nw = |k: &str| norm(&lg[k].to_string(), &dpy);
        // Python `send`/`diag`/`fetch` şekilleri: [host,name,cli,prompt] / [event,{...}] / [host,name,cwd,sid]
        assert_eq!(nn(&fake.send), nw("send"), "send case {i}");
        assert_eq!(nn(&fake.waitl), nw("wait"), "wait case {i}");
        assert_eq!(nn(&fake.fetch), nw("fetch"), "fetch case {i}");
        let (mut gd, mut wd): (Vec<Value>, Vec<Value>) = (
            fake.diag.lock().unwrap().clone(),
            lg["diag"].as_array().unwrap().clone(),
        );
        let key = |v: &Value| v.to_string();
        gd.sort_by_key(key);
        wd.sort_by_key(key);
        assert_eq!(
            norm(&Value::Array(gd).to_string(), &drs),
            norm(&Value::Array(wd).to_string(), &dpy),
            "diag case {i}"
        );
        assert_eq!(
            fake.notify.load(Ordering::SeqCst) as i64,
            lg["notify"].as_i64().unwrap(),
            "notify case {i}"
        );
        assert_eq!(state.active_run(), None, "active {i}");
        assert!(
            w["active"].is_null()
                && w["cancels"].as_array().unwrap().is_empty()
                && w["waiting"].as_array().unwrap().is_empty()
                && w["pushed"].as_array().unwrap().is_empty(),
            "py state {i}"
        );
        let mut files = serde_json::Map::new();
        let d = runs.join("rTEST_001");
        if d.is_dir() {
            let mut ns: Vec<_> = std::fs::read_dir(&d)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            ns.sort();
            for f in ns {
                files.insert(
                    f.clone(),
                    json!(std::fs::read_to_string(d.join(&f)).unwrap()),
                );
            }
        }
        assert_eq!(Value::Object(files), w["files"], "ek dosyalar case {i}");
    }
    let _ = std::fs::remove_dir_all(&t);
}
