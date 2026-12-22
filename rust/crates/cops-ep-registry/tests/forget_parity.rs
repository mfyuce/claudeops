//! `POST /api/instances/forget` ↔ gerçek Python `web._instance_forget` (tarama yamalı): yanıt + `instances.json` eşit.
mod common;
use common::Env;
use cops_ep_registry::{instance_forget, Ctx};
use cops_state::{Backend, Json};

const ORACLE: &str = r#"
import sys
from types import SimpleNamespace as N
from claudeops.commands import web as w
spec = json.loads(sys.stdin.read())
w.find_sessions = lambda **kw: [N(name=n, base=n) for n in spec["running"]]
a = spec["body"]
name = str(a.get("name", "")).strip()
if not name:
    r = [400, w._err(spec["lang"], "name_required")]
else:
    r = [200, w._instance_forget(name, lang=spec["lang"])]
p = os.path.join(os.environ["CLAUDEOPS_DIR"], "instances.json")
print(json.dumps({"r": r, "inst": json.load(open(p)) if os.path.exists(p) else None}, ensure_ascii=False))
"#;

const INST: &str = r#"{"a":{"cwd":"/tmp","cli":"claude"},"gone":{"cwd":"/tmp","forgotten":true},"run":{"cwd":"/tmp"},"extra":{"cwd":"/x","future":[1,2]}}"#;

fn vectors() -> Vec<(&'static str, &'static str, &'static str, Vec<&'static str>)> {
    vec![
        ("ok", "tr", r#"{"name":"a"}"#, vec![]),
        ("ok-en", "en", r#"{"name":"extra"}"#, vec![]),
        ("bosluk", "tr", r#"{"name":"  a  "}"#, vec![]),
        ("bilinmeyen", "tr", r#"{"name":"yok"}"#, vec![]),
        ("zaten-unutulmus", "en", r#"{"name":"gone"}"#, vec![]),
        ("calisiyor", "tr", r#"{"name":"run"}"#, vec!["run"]),
        ("ad-yok", "tr", r#"{}"#, vec![]),
        ("ad-bos", "en", r#"{"name":"  "}"#, vec![]),
        ("baska-calisiyor", "tr", r#"{"name":"a"}"#, vec!["run"]),
    ]
}

fn norm(j: &Json) -> String {
    j.to_compact()
}

#[test]
fn forget_matches_python() {
    let mut bad = vec![];
    for (tag, lang, body, running) in vectors() {
        // Rust
        let e = Env::new();
        e.write("instances.json", INST);
        let docs = e.docs(Backend::Files);
        let run: Vec<(String, String)> = running
            .iter()
            .map(|n| (n.to_string(), n.to_string()))
            .collect();
        let dm = |_: &str| String::new();
        let hh = |_: &str, _: &str| false;
        let c = Ctx {
            docs: &docs,
            lang,
            running: &run,
            default_model: &dm,
            has_history: &hh,
        };
        let r = instance_forget(&c, &Json::parse(body).unwrap()).expect("Rust üstlenmeli");
        let inst =
            Json::parse(&std::fs::read_to_string(e.state.join("instances.json")).unwrap()).unwrap();
        let got = Json::parse(&format!(
            "{{\"r\":[{},{}],\"inst\":{}}}",
            r.status,
            norm(&r.body),
            norm(&inst)
        ))
        .unwrap();
        // Python
        let o = Env::new();
        o.write("instances.json", INST);
        let spec = format!(
            "{{\"lang\":\"{lang}\",\"body\":{body},\"running\":{}}}",
            Json::Array(running.iter().map(|n| Json::from(n.to_string())).collect()).to_compact()
        );
        let want = Json::parse(o.py_in("files", ORACLE, &spec).trim_end()).unwrap();
        if got.to_compact() != want.to_compact() {
            bad.push(format!(
                "{tag}:\n  rust   {}\n  python {}",
                got.to_compact(),
                want.to_compact()
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
