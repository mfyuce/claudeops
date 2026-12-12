//! Kehanet: gerçek `web_orch.http_start` (koşucu iş parçacığı ve WS bildirimi sahte; yanıt + kaydedilen koşu dosyası bayt eşit).

use cops_ep_orch::start::*;
use cops_ep_orch::OrchState;
use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

const PROBE: &str = r#"
import json, sys, os, glob
from unittest import mock
from claudeops import orch_store
from claudeops.commands import web_orch as w
sc = json.loads(sys.argv[2])
class S:
    def __init__(s, cli, cwd): s.cli, s.cwd = cli, cwd
index = {tuple(k): S(*v) for k, v in sc["index"]}
out = []
with mock.patch.object(w, "_eligible_index", lambda: index), mock.patch.object(w, "_run_thread", lambda *a, **k: None), \
     mock.patch.object(w.web_ws, "notify_status_changed", lambda: None), mock.patch.object(w, "_new_run_id", lambda: "rTEST_001"), \
     mock.patch.object(w.time, "time", lambda: 1700000000.25):
    for case in sc["cases"]:
        for f in glob.glob(os.path.join(orch_store.RUNS_DIR, "*")): os.remove(f)
        w._ACTIVE_RUN_ID = None; w._CANCEL_EVENTS.clear()
        for step in case:
            if step[0] == "start":
                try: r = json.dumps(w.http_start(step[1]))
                except Exception as e: r = "raised:" + type(e).__name__
                p = os.path.join(orch_store.RUNS_DIR, "rTEST_001.json")
                f = open(p).read() if os.path.exists(p) else None
                out.append([r, f])
            elif step[0] == "status":
                orch_store.save_run({**orch_store.load_run("rTEST_001"), "status": step[1]})
            elif step[0] == "rmfile":
                os.remove(os.path.join(orch_store.RUNS_DIR, "rTEST_001.json"))
print(json.dumps(out))
"#;

struct Idx(Vec<(String, String, String, String)>);
impl Eligible for Idx {
    fn lookup(&self, host: &str, name: &str) -> Option<(String, String)> {
        self.0
            .iter()
            .find(|e| e.0 == host && e.1 == name)
            .map(|e| (e.2.clone(), e.3.clone()))
    }
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

fn base(parts: Value) -> Value {
    json!({"participants": parts, "task": "  yap şunu  ", "verdict_hint": "kısa"})
}

#[test]
fn http_start_matches_python() {
    let w = |n: &str| json!({"role":"worker","name":n});
    let idx = json!([
        [["local", "a"], ["claude", "/w/a"]],
        [["local", "b"], ["codex", "/w/b"]],
        [["local", "c"], ["claude", "/w/c"]],
        [["local", "dupa"], ["claude", "/w/a"]],
        [["h2", "r1"], ["claude", "/w/a"]],
        [["local", "ş"], ["agy", "/w/ş"]],
    ]);
    let mut cases: Vec<Value> = vec![];
    let start = |d: Value| json!(["start", d]);
    // 1 başarılı: controller + decider + 2 worker (host varsayılanı, boşluklu ad)
    cases.push(json!([start(base(
        json!([w("a"), w(" b "), {"role":"controller","name":"c"}, {"role":"decider","name":"ş"}])
    ))]));
    // 2 yalnız worker, uzak host
    cases.push(json!([start(base(
        json!([w("a"), {"role":"worker","host":"h2","name":"r1"}])
    ))]));
    // hatalar
    for parts in [
        json!([]),
        json!("x"),
        json!([{"role":5,"name":"a"}]),
        json!([{"name":"a"}]),
        json!([{"role":"boss","name":"a"}]),
        json!([{"role":"controller","name":"c"}]),
        json!([w("a"), {"role":"controller","name":"b"}, {"role":"controller","name":"c"}]),
        json!([w("a"), {"role":"decider","name":"b"}, {"role":"decider","name":"c"}]),
        json!([{"role":"worker","name":"  "}]),
        json!([{"role":"worker"}]),
        json!([w("yok")]),
        json!([w("a"), w("dupa")]),
        json!([w("a"), {"role":"worker","host":"h2","name":"r1"}, {"role":"worker","host":"h2","name":"r1"}]),
        json!([w("a"), "x"]),
        json!(["x"]),
        json!([null]),
    ] {
        cases.push(json!([start(base(parts))]));
    }
    // task boş / yok / yalnız boşluk; participants yok
    cases.push(json!([start(
        json!({"participants":[{"role":"worker","name":"a"}], "task":"   "})
    )]));
    cases.push(json!([start(
        json!({"participants":[{"role":"worker","name":"a"}]})
    )]));
    cases.push(json!([start(json!({"task":"x"}))]));
    cases.push(json!([start(json!({"participants":["x"], "task":"   "}))]));
    // worker_timeout çeşitleri
    for wt in [
        json!("1e3"),
        json!(" 5 "),
        json!("x"),
        json!(0),
        json!(-1),
        json!("inf"),
        json!("nan"),
        json!(true),
        json!([1]),
        json!({"a":1}),
        json!(0.5),
        json!(null),
        json!(""),
        json!(7),
        json!("1_0"),
        json!(1e308),
        json!("-0"),
    ] {
        let mut d = base(json!([w("a")]));
        d["worker_timeout"] = wt;
        cases.push(json!([start(d)]));
    }
    // yinelenen başlatma: etkin koşu varken; bitince; diske yazılmamış (bekleyen) durum
    let ok = base(json!([w("a")]));
    cases.push(json!([start(ok.clone()), start(ok.clone())]));
    cases.push(json!([
        start(ok.clone()),
        ["status", "done"],
        start(ok.clone())
    ]));
    cases.push(json!([
        start(ok.clone()),
        ["status", "needs_human"],
        start(ok.clone())
    ]));
    cases.push(json!([
        start(ok.clone()),
        ["status", "deciding"],
        start(ok.clone())
    ]));
    cases.push(json!([start(ok.clone()), ["rmfile"], start(ok.clone())]));
    let sc = json!({"index": idx, "cases": cases});
    let pyroot = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let t = std::env::temp_dir().join(format!("orch-start-parity-{}", std::process::id()));
    std::fs::create_dir_all(t.join("py/orchestration/runs")).unwrap();
    let o = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(&pyroot)
        .arg(sc.to_string())
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_DIR", t.join("py"))
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let want: Vec<Value> = serde_json::from_slice(&o.stdout).unwrap();

    let index = Idx(idx
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let k = e[0].as_array().unwrap();
            let v = e[1].as_array().unwrap();
            (
                k[0].as_str().unwrap().into(),
                k[1].as_str().unwrap().into(),
                v[0].as_str().unwrap().into(),
                v[1].as_str().unwrap().into(),
            )
        })
        .collect());
    let rs = t.join("rs");
    let dir = StateDir::at(&rs);
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    let runs = rs.join("orchestration/runs");
    let run_file = runs.join("rTEST_001.json");
    let mut n = 0;
    for case in cases.iter().map(|c| c.as_array().unwrap()) {
        std::fs::create_dir_all(&runs).unwrap();
        for e in std::fs::read_dir(&runs).unwrap() {
            std::fs::remove_file(e.unwrap().path()).unwrap();
        }
        let state = OrchState::default();
        for step in case {
            match step[0].as_str().unwrap() {
                "start" => {
                    let (o, _plan) = http_start(
                        &state,
                        &store,
                        &index,
                        &jv(&step[1]),
                        &|| "rTEST_001".to_string(),
                        1700000000.25,
                    );
                    let f = std::fs::read_to_string(&run_file).ok();
                    let got = if o.reply.status == 500 {
                        json!("raised:AttributeError")
                    } else {
                        json!(String::from_utf8(o.reply.body_bytes()).unwrap())
                    };
                    let w = &want[n];
                    // yakalanmayan Python istisnası türü (AttributeError/OverflowError) yalnız "raised:" öneki olarak sınanır
                    if w[0].as_str().unwrap().starts_with("raised:") {
                        assert_eq!(o.reply.status, 500, "case {n}: {}", step[1]);
                    } else {
                        assert_eq!(got, w[0], "case {n}: {}", step[1]);
                    }
                    assert_eq!(json!(f), w[1], "dosya case {n}: {}", step[1]);
                    n += 1;
                }
                "status" => {
                    let mut r = store.load_run("rTEST_001").unwrap();
                    if let Json::Object(m) = &mut r {
                        m.insert("status".into(), Json::from(step[1].as_str().unwrap()));
                    }
                    store.save_run(&r).unwrap();
                }
                _ => std::fs::remove_file(&run_file).unwrap(),
            }
        }
    }
    assert_eq!(n, want.len());
    let _ = std::fs::remove_dir_all(&t);
}
