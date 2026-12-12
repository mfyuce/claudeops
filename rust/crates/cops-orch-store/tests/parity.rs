//! Kehanet: gerçek `claudeops.orch_store` (dosya kipi); iki yönde bayt eşitliği ve okuma eşitliği.

use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const PROBE: &str = r#"
import json, sys
from claudeops import orch_store as s
cmd, sc = sys.argv[2], json.loads(sys.argv[3])
out = {}
if cmd == "write":
    s.save_draft(sc["draft"])
    for r in sc["runs"]:
        s.save_run(r)
elif cmd == "read":
    out["runs"] = {i: s.load_run(i) for i in sc["ids"]}
    out["list2"] = s.list_runs(2)
    out["list20"] = s.list_runs()
    out["draft"] = s.load_draft()
print(json.dumps(out, ensure_ascii=False))
"#;

fn py(dir: &Path, cmd: &str, sc: &Value) -> Value {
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
        .arg(cmd)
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

fn runs() -> Vec<Value> {
    vec![
        json!({"id":"r20261201_000001_aa","status":"done","task":"görev ş","results":[],"outcome":null}),
        json!({"id":"r20261203_000003_cc","status":"working","participants":[{"role":"worker","host":"local","name":"a"}]}),
        json!({"id":"r20261205_000005_ee","status":"failed","error":"hata ğ","n":1.5}),
    ]
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

fn to_serde(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

#[test]
fn orch_store_matches_python_both_ways() {
    let t = std::env::temp_dir().join(format!("orch-store-parity-{}", std::process::id()));
    let (dpy, drs) = (t.join("py"), t.join("rs"));
    for d in [&dpy, &drs] {
        std::fs::create_dir_all(d.join("orchestration/runs")).unwrap();
    }
    let draft = vec![
        json!({"role":"worker","host":"local","name":"ş1"}),
        json!({"role":"decider","host":"h","name":"d"}),
    ];
    let sc = json!({"draft": draft, "runs": runs()});

    // Python yazar, Rust okur
    py(&dpy, "write", &sc);
    let runs_dir = dpy.join("orchestration/runs");
    std::fs::write(runs_dir.join("r20261202_bad.json"), "{").unwrap();
    std::fs::write(runs_dir.join("r20261204_list.json"), "[1]").unwrap();
    std::fs::write(runs_dir.join("r20261206_x.txt"), "{}").unwrap();
    let ids = json!([
        "r20261201_000001_aa",
        "r20261202_bad",
        "r20261204_list",
        "nope",
        "../x",
        "a/b",
        "",
        "r20261205_000005_ee"
    ]);
    let want = py(&dpy, "read", &json!({"ids": ids}));
    let dir = StateDir::at(&dpy);
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let st = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    for id in ids.as_array().unwrap() {
        let id = id.as_str().unwrap();
        let got = st.load_run(id).map(|j| to_serde(&j)).unwrap_or(Value::Null);
        assert_eq!(got, want["runs"][id], "load_run {id:?}");
    }
    let lst = |n| st.list_runs(n).iter().map(to_serde).collect::<Vec<_>>();
    assert_eq!(json!(lst(2)), want["list2"]);
    assert_eq!(json!(lst(20)), want["list20"]);
    assert_eq!(
        json!(st.load_draft().iter().map(to_serde).collect::<Vec<_>>()),
        want["draft"]
    );
    assert!(
        runs_dir.join("r20261202_bad.json.corrupt").exists(),
        "bozuk kopya"
    );

    // Rust yazar, dosyalar Python yazımıyla BAYT eşit, izin 0600
    let dir2 = StateDir::at(&drs);
    let docs2 = StateDocs::isolated(dir2.clone(), Some(Backend::Files), "");
    let st2 = OrchStore {
        docs: &docs2,
        dir: &dir2,
    };
    let dr: Vec<Json> = draft.iter().map(jv).collect();
    st2.save_draft(&dr).unwrap();
    for r in runs() {
        st2.save_run(&jv(&r)).unwrap();
    }
    let rel = [
        "draft.json",
        "runs/r20261201_000001_aa.json",
        "runs/r20261203_000003_cc.json",
        "runs/r20261205_000005_ee.json",
    ];
    for f in rel {
        let a = std::fs::read(dpy.join("orchestration").join(f)).unwrap();
        let b = std::fs::read(drs.join("orchestration").join(f)).unwrap();
        assert_eq!(a, b, "bayt {f}");
        let mode = std::fs::metadata(drs.join("orchestration").join(f))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "izin {f}");
    }
    // geçersiz kimlik
    assert!(st2.save_run(&jv(&json!({"id":"a/b"}))).is_err());
    assert!(st2.save_run(&jv(&json!({"id":5}))).is_err());
    assert!(st2.save_run(&jv(&json!({}))).is_err());
    assert!(st2.run_dir("..").is_err());
    assert_eq!(
        st2.run_dir("r1").unwrap(),
        drs.join("orchestration/runs/r1")
    );
    let _ = std::fs::remove_dir_all(&t);
}
