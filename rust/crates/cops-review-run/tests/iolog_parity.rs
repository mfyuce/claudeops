//! D3 paritesi (IoLog): `parity/iolog_golden.py` (Python `web_review.IoLog` kehaneti) -> `fixtures/iolog.json`.
//! Her olay dizisi Rust `IoLog` ile yeniden oynatılır: `.io.jsonl` BAYT eşitliği, `learned()`, `streamed_*`, saat çağrı sayısı.
//! `ambiguous` vektörlerde yalnız `redaction_matches_python` korumasının `false` döndüğü denetlenir.
use cops_review_run::iolog::{Clock, IoLog};
use cops_review_run::redact_guard::redaction_matches_python;
use cops_review_run::text::{
    claude_usage_event, codex_usage_event, error_text, extract_text, io_path_for,
    partial_turn_text, provider_failure, report_head, report_tail, stream_paths, tail,
    ucli_capacity_notices,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/iolog.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/iolog.json")).unwrap()
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64() || x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn all_text(v: &Value) -> String {
    v["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn iolog_matches_python() {
    let fx = fixture();
    let dir = tempfile::tempdir().unwrap();
    let mut n = 0;
    for v in fx["vectors"].as_array().unwrap() {
        let name = s(&v["name"]);
        if v.get("ambiguous").is_some() {
            assert!(
                !redaction_matches_python(&all_text(v)),
                "{name}: koruma true"
            );
            continue;
        }
        assert!(
            redaction_matches_python(&all_text(v)),
            "{name}: belirsiz metin"
        );
        n += 1;
        let o = &v["opts"];
        let vd = dir.path().join(format!("v{n}"));
        std::fs::create_dir_all(&vd).unwrap();
        let mut path = vd.join("r.io.jsonl");
        if o["bad_dir"].as_bool().unwrap() {
            std::fs::write(vd.join("blocker"), "").unwrap();
            path = vd.join("blocker").join("sub").join("r.io.jsonl");
        }
        if let Some(pre) = o["pre"].as_str() {
            std::fs::write(&path, pre).unwrap();
        }
        let (t0, step) = (o["t0"].as_f64().unwrap(), o["step"].as_f64().unwrap());
        let calls = Arc::new(AtomicU64::new(0));
        let c2 = calls.clone();
        let clock: Clock = Arc::new(move || t0 + c2.fetch_add(1, Ordering::SeqCst) as f64 * step);
        let mut io = IoLog::new(
            path.to_str().unwrap(),
            clock,
            o["err_as_delta"].as_bool().unwrap(),
            o["append"].as_bool().unwrap(),
        );
        if let Some(mb) = o["max_bytes"].as_u64() {
            let h = o["head"].as_u64().unwrap_or(1024 * 1024);
            let t = o["tail"].as_u64().unwrap_or(24 * 1024 * 1024);
            io = io.with_limits(mb, h, t);
        }
        if !o["hold_max"].is_null() || !o["delta_keep"].is_null() {
            io = io.with_memory_limits(
                o["hold_max"].as_u64().unwrap_or(65536) as usize,
                o["delta_keep"].as_u64().unwrap_or(2_000_000) as usize,
            );
        }
        for (i, op) in v["ops"].as_array().unwrap().iter().enumerate() {
            let want = &v["outs"][i];
            let t = op["text"].as_str().unwrap_or("");
            match s(&op["op"]) {
                "event" => io.event(s(&op["role"]), t, s(&op["kind"])),
                "system" => io.system(t),
                "out" => io.out(t, op["stream"].as_bool().unwrap()),
                "out_flush" => io.out_flush(),
                "feed_err" => io.feed_err(t),
                "close" => io.close(),
                "streamed_text" => assert_eq!(io.streamed_text(), s(want), "{name} op {i}"),
                "streamed_report" => assert_eq!(io.streamed_report(), s(want), "{name} op {i}"),
                "learned" => {
                    let got: Vec<Value> = io.learned().into_iter().map(Value::String).collect();
                    assert_eq!(Value::Array(got), *want, "{name} op {i}");
                }
                other => panic!("{other}"),
            }
        }
        assert_eq!(io.ok(), v["ok"].as_bool().unwrap(), "{name}: ok");
        let got = std::fs::read(&path)
            .ok()
            .map(|b| String::from_utf8(b).unwrap());
        assert_eq!(got.as_deref(), v["file"].as_str(), "{name}: dosya baytları");
        let learned: Vec<Value> = io.learned().into_iter().map(Value::String).collect();
        assert_eq!(Value::Array(learned), v["learned"], "{name}: learned");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            v["calls"].as_u64().unwrap(),
            "{name}: saat çağrı sayısı"
        );
    }
    assert!(n >= 55, "IoLog vektörü: {n}");
}

#[test]
fn path_and_tail_helpers_match_python() {
    let fx = fixture();
    let mut n = 0;
    for d in fx["direct"].as_array().unwrap() {
        n += 1;
        let inp = d["in"].as_str().unwrap_or("");
        match s(&d["fn"]) {
            "io_path_for" => assert_eq!(io_path_for(inp), s(&d["out"]), "{inp}"),
            "stream_paths" => {
                let (a, b, c) = stream_paths(inp);
                assert_eq!(serde_json::json!([a, b, c]), d["out"], "{inp}");
            }
            "report_tail" => assert_eq!(report_tail(inp), s(&d["out"]), "{inp:?}"),
            "claude_usage_event" => {
                let want = &d["out"];
                match claude_usage_event(inp) {
                    Ok(ev) => {
                        let got = ev.map_or(Value::Null, |j| {
                            serde_json::from_str(&j.to_compact()).unwrap()
                        });
                        assert!(same(&got, &want["ok"]), "{inp}: {got} != {}", want["ok"]);
                    }
                    Err(e) => assert_eq!(e.0.split(':').next().unwrap(), s(&want["exc"]), "{inp}"),
                }
            }
            "codex_usage_event" => {
                let got = codex_usage_event(inp).map_or(Value::Null, |j| {
                    serde_json::from_str(&j.to_compact()).unwrap()
                });
                assert!(same(&got, &d["out"]["ok"]), "{inp}: {got}");
            }
            "extract_text" => {
                let (m, t) = (s(&d["in"][0]), s(&d["in"][1]));
                let (a, b) = extract_text(m, t);
                assert_eq!(json!([a, b]), d["out"], "{m} {t}");
            }
            "partial_turn_text" => assert_eq!(partial_turn_text(inp), s(&d["out"]), "{inp}"),
            "tail" => {
                let l: Vec<String> = d["in"][1]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| s(x).to_string())
                    .collect();
                assert_eq!(tail(s(&d["in"][0]), &l), s(&d["out"]), "{}", d["in"]);
            }
            "error_text" => assert_eq!(
                error_text(s(&d["in"][0]), s(&d["in"][1])),
                s(&d["out"]),
                "{}",
                d["in"]
            ),
            "provider_failure" => {
                assert_eq!(
                    provider_failure(s(&d["in"][0]), s(&d["in"][1])),
                    d["out"].as_bool().unwrap(),
                    "{}",
                    d["in"]
                )
            }
            "ucli_capacity_notices" => {
                assert_eq!(json!(ucli_capacity_notices(inp)), d["out"], "{inp:?}")
            }
            "report_head" => assert_eq!(report_head(inp), d["out"].as_bool().unwrap(), "{inp:?}"),
            other => panic!("{other}"),
        }
    }
    assert!(n >= 250, "{n}");
}

fn _assert_sync<T: Sync + Send>() {}
#[test]
fn iolog_is_send_and_sync() {
    _assert_sync::<IoLog>();
}
