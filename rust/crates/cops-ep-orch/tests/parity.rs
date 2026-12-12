//! Kehanet: gerçek `web_orch.http_*` (dosya kipi, geçici CLAUDEOPS_DIR); yanıt baytları + süreç içi durum.

use cops_ep_orch::*;
use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;

const PROBE: &str = r#"
import json, sys, threading
from claudeops import orch_store
from claudeops.commands import web_orch as w
sc = json.loads(sys.argv[2])
for r in sc["runs"]:
    orch_store.save_run(r)
for k in sc["waiting"]:
    w._WAITING.add(tuple(k))
evs = {}
for i in sc["cancels"]:
    evs[i] = threading.Event()
    w._CANCEL_EVENTS[i] = evs[i]
res = []
for kind, arg in sc["ops"]:
    if kind == "runs": r = w.http_runs()
    elif kind == "run": r = w.http_run(arg)
    elif kind == "draft": r = w.http_draft(arg)
    elif kind == "cancel": r = w.http_cancel(arg)
    elif kind == "result": r = w.http_result(arg)
    res.append(json.dumps(r))
out = {"res": res,
       "pushed": sorted([list(k) + [v] for k, v in w._PUSHED.items()]),
       "set": sorted(i for i, e in evs.items() if e.is_set()),
       "draft": orch_store.load_draft()}
print(json.dumps(out))
"#;

fn py(dir: &Path, sc: &Value) -> Value {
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
        .arg(sc.to_string())
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_DIR", dir)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

#[test]
fn orch_http_matches_python() {
    let t = std::env::temp_dir().join(format!("orch-http-parity-{}", std::process::id()));
    let (dpy, drs) = (t.join("py"), t.join("rs"));
    for d in [&dpy, &drs] {
        std::fs::create_dir_all(d.join("orchestration/runs")).unwrap();
    }
    let runs = vec![
        json!({"id":"r20261201_000001_aa","status":"done","task":"görev ş"}),
        json!({"id":"r20261203_000003_cc","status":"working"}),
    ];
    let waiting = json!([
        ["r1", "local", "a"],
        ["r1", "h2", "b"],
        ["r1", "local", "dup"],
        ["r1", "h2", "dup"],
        ["r2", "local", "c"]
    ]);
    let ops = json!([
        ["runs", null], ["run", "r20261201_000001_aa"], ["run", "nope"], ["run", ""], ["run", "../x"],
        ["draft", {"participants":[{"name":"ş"}]}], ["draft", {"participants":"x"}], ["draft", {}],
        ["cancel", {"run_id":"c1"}], ["cancel", {"run_id":"c1"}], ["cancel", {"run_id":"zz"}], ["cancel", {}], ["cancel", {"run_id":0}], ["cancel", {"run_id":5}],
        ["result", {}], ["result", {"run_id":"r1","name":"a"}], ["result", {"run_id":"r1","name":"a","verdict":"  "}],
        ["result", {"run_id":"r1","name":"a","verdict":" Evet ","text":"  uzun yanıt "}],
        ["result", {"run_id":"r1","name":"b","verdict":"V","host":"h2"}],
        ["result", {"run_id":"r1","name":"b","verdict":"V","host":"yok"}],
        ["result", {"run_id":"r1","name":"dup","verdict":"V"}],
        ["result", {"run_id":"r1","name":"dup","verdict":"V","host":"local","text":"t"}],
        ["result", {"run_id":"r2","name":"c","verdict":"ş","host":""}],
        ["result", {"run_id":"r9","name":"ğ'\"","verdict":"V"}],
        ["result", {"run_id":"r1","name":"a","verdict":"ikinci","text":""}],
        ["result", {"run_id":7,"name":"a","verdict":"V"}],
    ]);
    let sc = json!({"runs": runs, "waiting": waiting, "cancels": ["c1"], "ops": ops});
    let want = py(&dpy, &sc);

    let dir = StateDir::at(&drs);
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    for r in &runs {
        store.save_run(&jv(r)).unwrap();
    }
    let state = OrchState::default();
    for k in waiting.as_array().unwrap() {
        let k: Vec<String> = k
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        state.begin_wait((k[0].clone(), k[1].clone(), k[2].clone()));
    }
    let ev = state.register_cancel("c1");
    for (i, op) in ops.as_array().unwrap().iter().enumerate() {
        let (kind, arg) = (op[0].as_str().unwrap(), &op[1]);
        let o = match kind {
            "runs" => http_runs(&store),
            "run" => http_run(&store, arg.as_str().unwrap()),
            "draft" => http_draft(&store, &jv(arg)),
            "cancel" => http_cancel(&state, &jv(arg)),
            _ => http_result(&state, &jv(arg)),
        };
        assert_eq!(o.reply.status, 200);
        let got = String::from_utf8(o.reply.body_bytes()).unwrap();
        assert_eq!(json!(got), want["res"][i], "op {i} {op}");
        let want_notify = matches!(kind, "draft" | "cancel");
        assert_eq!(o.notify, want_notify, "notify {i}");
    }
    assert_eq!(
        ev.load(Ordering::SeqCst),
        want["set"].as_array().unwrap().contains(&json!("c1"))
    );
    let mut pushed: Vec<Value> = waiting
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|k| {
            let key = (
                k[0].as_str().unwrap().to_string(),
                k[1].as_str().unwrap().to_string(),
                k[2].as_str().unwrap().to_string(),
            );
            state.pushed(&key).map(|v| json!([key.0, key.1, key.2, v]))
        })
        .collect();
    pushed.sort_by_key(|v| v.to_string());
    let mut wp: Vec<Value> = want["pushed"].as_array().unwrap().clone();
    wp.sort_by_key(|v| v.to_string());
    assert_eq!(pushed, wp);
    assert_eq!(
        json!(store
            .load_draft()
            .iter()
            .map(|j| serde_json::from_str::<Value>(&j.to_compact()).unwrap())
            .collect::<Vec<_>>()),
        want["draft"]
    );
    let _ = std::fs::remove_dir_all(&t);
}
