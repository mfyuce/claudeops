//! Kehanet: gerçek `claudeops.orchestration` (saf çekirdek).

use cops_orch_core::*;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const PROBE: &str = r#"
import json, sys, dataclasses
from claudeops import orchestration as o
sc = json.loads(sys.stdin.read())
def rr(d):
    return o.RunResult(seq=d["seq"], kind="worker_result", role="worker", host=d["host"], name=d["name"], cli=d["cli"],
                       created_at=1.0, status=d["status"], verdict=d["verdict"], verdict_key=d["verdict_key"], text=d["text"])
out = {}
out["verdict"] = [o.parse_verdict(t) for t in sc["texts"]]
out["brief"] = [o.parse_brief(t) for t in sc["texts"]]
out["norm"] = [o.normalize_verdict(t) for t in sc["norms"]]
out["worker"] = [o.build_worker_prompt(t, h) for t, h in sc["prompts"]]
out["brief_prompt"] = [o.build_brief_prompt(t) for t, h in sc["prompts"]]
out["decider"] = [o.build_decider_prompt(t, h, "B") for t, h in sc["prompts"]]
res = []
for case in sc["cases"]:
    rs = [rr(d) for d in case]
    oc = o.resolve_outcome(rs)
    ocd = o.resolve_outcome(rs, has_decider=True)
    res.append([json.dumps(dataclasses.asdict(oc), ensure_ascii=False), json.dumps(dataclasses.asdict(ocd), ensure_ascii=False),
                o.format_worker_bundle(rs), o.build_handoff_message("  t  ", oc)])
out["res"] = res
print(json.dumps(out, ensure_ascii=False))
"#;

fn run_py(sc: &Value) -> Value {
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
            std::env::temp_dir().join("cops-orch-core-parity"),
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
        .write_all(sc.to_string().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn rr(d: &Value) -> RunResult {
    let s = |k: &str| d[k].as_str().unwrap().to_string();
    RunResult {
        seq: d["seq"].as_i64().unwrap(),
        kind: "worker_result".into(),
        role: "worker".into(),
        host: s("host"),
        name: s("name"),
        cli: s("cli"),
        created_at: 1.0,
        status: s("status"),
        verdict: s("verdict"),
        verdict_key: s("verdict_key"),
        text: s("text"),
        elapsed: 0.0,
    }
}

fn w(name: &str, status: &str, verdict: &str) -> Value {
    json!({"seq":1,"host":"local","name":name,"cli":"claude","status":status,"verdict":verdict,
           "verdict_key": if verdict.is_empty() { String::new() } else { normalize_verdict(verdict) },
           "text":format!("  yanıt {name}  ")})
}

fn on(host: &str, mut r: Value) -> Value {
    r["host"] = json!(host);
    r
}

#[test]
fn same_name_on_other_host_is_still_abstained() {
    let rs = [
        rr(&w("n", "ok", "A")),
        rr(&on("h2", w("n", "timeout", ""))),
    ];
    assert_eq!(
        resolve_outcome(&rs, false).abstained,
        vec![("n".to_string(), "timeout".to_string())]
    );
}

#[test]
fn orchestration_core_matches_python() {
    let texts = [
        "",
        "no markers",
        "COPS-VERDICT: a\nCOPS-END",
        "x\nCOPS-VERDICT:   Evet \nCOPS-END\n",
        "COPS-VERDICT: ilk\nsonra\nCOPS-VERDICT: ikinci\nCOPS-END",
        "  COPS-VERDICT:tight\r\nCOPS-END",
        "COPS-VERDICT: yarım",
        "COPS-END only",
        "a COPS-VERDICT: gömülü\nCOPS-END",
        "COPS-VERDICT: x\u{2028}COPS-VERDICT: y\u{85}COPS-END",
        "brief metni\nCOPS-BRIEF-END\nsonra",
        "COPS-BRIEF-END",
        "  \n COPS-BRIEF-END",
        "COPS-VERDICT:\nCOPS-END",
    ];
    let long = format!("COPS-VERDICT: {}\nCOPS-END", "ş".repeat(300));
    let mut texts: Vec<String> = texts.iter().map(|s| s.to_string()).collect();
    texts.push(long);
    let norms = [
        "",
        "The Answer",
        "  Sonuç:  EVET. ",
        "ANSWER:\t'quoted'",
        "Straße",
        "a   b\u{3000}c",
        "verdict: the x",
        "\"`x`;:,.",
        "İSTANBUL",
        "Cevap: Cevap: x",
    ];
    let prompts = [("  görev  ", ""), ("g", "  ipucu "), ("g", "   ")];
    let cases = vec![
        json!([]),
        json!([
            w("a", "ok", "Evet"),
            w("b", "ok", "evet."),
            w("c", "ok", "Hayır")
        ]),
        json!([
            w("a", "ok", "Evet"),
            w("b", "ok", "evet"),
            w("c", "timeout", "")
        ]),
        json!([w("a", "ok", "Evet")]),
        json!([w("a", "ok", "Evet"), w("b", "ok", "Hayır")]),
        json!([
            w("a", "ok", "A"),
            w("b", "ok", "B"),
            w("c", "ok", "B"),
            w("d", "ok", "A"),
            w("e", "ok", "C")
        ]),
        json!([w("a", "timeout", ""), w("b", "send_failed", "")]),
        json!([w("a", "ok", ""), w("b", "no_envelope", "")]),
        json!([w("a", "ok", "x"), w("a", "ok", "y"), w("b", "ok", "x")]),
        // aynı ad iki host'ta: yanıtlamayan yine çekimser
        json!([w("n", "ok", "A"), on("h2", w("n", "timeout", ""))]),
        json!([
            w("n", "ok", "A"),
            on("h2", w("n", "ok", "a")),
            on("h3", w("n", "no_envelope", ""))
        ]),
    ];
    let sc = json!({"texts": texts, "norms": norms, "prompts": prompts, "cases": cases});
    let want = run_py(&sc);
    for (i, t) in texts.iter().enumerate() {
        assert_eq!(json!(parse_verdict(t)), want["verdict"][i], "verdict {t:?}");
        assert_eq!(json!(parse_brief(t)), want["brief"][i], "brief {t:?}");
    }
    for (i, n) in norms.iter().enumerate() {
        assert_eq!(json!(normalize_verdict(n)), want["norm"][i], "norm {n:?}");
    }
    for (i, (t, h)) in prompts.iter().enumerate() {
        assert_eq!(json!(build_worker_prompt(t, h)), want["worker"][i]);
        assert_eq!(json!(build_brief_prompt(t)), want["brief_prompt"][i]);
        assert_eq!(json!(build_decider_prompt(t, h, "B")), want["decider"][i]);
    }
    for (i, c) in cases.iter().enumerate() {
        let rs: Vec<RunResult> = c.as_array().unwrap().iter().map(rr).collect();
        let oc = resolve_outcome(&rs, false);
        let ocd = resolve_outcome(&rs, true);
        let dump = |o: &Outcome| serde_json::to_string(&o.to_json()).unwrap();
        // Python `json.dumps(ensure_ascii=False)` ayırıcıları `, ` ve `: `; karşılaştırma değer düzeyinde
        let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let w = &want["res"][i];
        assert_eq!(parse(&dump(&oc)), parse(w[0].as_str().unwrap()), "case {i}");
        assert_eq!(
            parse(&dump(&ocd)),
            parse(w[1].as_str().unwrap()),
            "case {i} decider"
        );
        assert_eq!(json!(format_worker_bundle(&rs)), w[2], "bundle {i}");
        assert_eq!(
            json!(build_handoff_message("  t  ", &oc)),
            w[3],
            "handoff {i}"
        );
    }
}
