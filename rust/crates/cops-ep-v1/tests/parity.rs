//! Kehanet: gerçek `web._v1_*` işlevleri (kimlik/saat sabitlenir).

use cops_ep_state::pyjson::dumps;
use cops_ep_v1::*;
use cops_providers::pyjson::Py;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const PROBE: &str = r#"
import json, sys
from unittest import mock
from claudeops.commands import web
sc = json.loads(sys.stdin.read())
out = {}
out["texts"] = [[web._v1_message_text(c), None] for c in sc["contents"]]
out["last"] = [web._v1_last_user_text(m) for m in sc["messages"]]
reqs = []
for d in sc["requests"]:
    try:
        b, s = web._v1_chat_completion(d)
        reqs.append([json.dumps(b), s])
    except Exception as e:
        reqs.append(["raised:" + e.__class__.__name__, 0])
out["reqs"] = reqs
with mock.patch.object(web, "_v1_eligible_sessions", lambda: [type("S", (), {"name": n}) for n in sc["names"]]):
    out["models"] = json.dumps(web._v1_models())
with mock.patch.object(web.secrets, "token_hex", lambda n: "ab" * n), mock.patch.object(web.time, "time", lambda: 1700000000.9):
    out["chunks"] = json.dumps(web._v1_stream_chunks("m", "yanıt çş"))
print(json.dumps(out))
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
            std::env::temp_dir().join("cops-ep-v1-parity"),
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

fn py(v: &Value) -> Py {
    Py::parse(&v.to_string()).unwrap()
}

#[test]
fn v1_pure_parts_match_python() {
    let contents = vec![
        json!("düz"),
        json!([{"type": "text", "text": "a"}, {"type": "image_url"}, {"text": "b"}, "x", {"text": 5}]),
        json!([]),
        json!(null),
        json!(5),
        json!({"text": "t"}),
        json!(""),
    ];
    let um = |c: Value| json!({"role": "user", "content": c});
    let messages = vec![
        json!([um(json!("  ilk  ")), {"role": "assistant", "content": "a"}, um(json!("  son çş \n"))]),
        json!([um(json!("x")), um(json!("   "))]),
        json!([um(json!("x")), um(json!(null))]),
        json!(["str", 5, null, {"role": "user"}]),
        json!([{"role": "system", "content": "s"}]),
        json!([]),
        json!([{"role": "User", "content": "x"}]),
        json!([um(json!([{"text": " p1 "}, {"text": "p2"}]))]),
    ];
    let good = json!([um(json!("merhaba"))]);
    let requests = vec![
        json!([1]),
        json!("s"),
        json!(null),
        json!({}),
        json!({"model": ""}),
        json!({"model": null, "messages": good}),
        json!({"model": "  ", "messages": good}),
        json!({"model": "m"}),
        json!({"model": "m", "messages": []}),
        json!({"model": "m", "messages": "x"}),
        json!({"model": "m", "messages": [{"role": "assistant", "content": "x"}]}),
        json!({"model": "m", "messages": [um(json!("  "))]}),
        json!({"model": "m", "messages": [um(json!(""))], "stream": true}),
    ];
    let names = vec!["b", "a", "a", "çş", "B"];
    let sc =
        json!({"contents": contents, "messages": messages, "requests": requests, "names": names});
    let want = run_py(&sc);

    for (i, c) in contents.iter().enumerate() {
        assert_eq!(
            message_text(Some(&py(c))),
            want["texts"][i][0].as_str().unwrap(),
            "text {c}"
        );
    }
    for (i, m) in messages.iter().enumerate() {
        let Py::Array(a) = py(m) else { unreachable!() };
        assert_eq!(
            last_user_text(&a),
            want["last"][i].as_str().unwrap(),
            "last {m}"
        );
    }
    for (i, r) in requests.iter().enumerate() {
        let got = match parse_request(&py(r)) {
            Err(rep) => format!("{}|{}", dumps(&rep.body), rep.status),
            Ok(_) => "ok|0".to_string(),
        };
        let w = &want["reqs"][i];
        let w_str = w[0].as_str().unwrap();
        // Python bu girdilerin TÜMÜNDE oturum çözümünden önce reddeder (geçerli gövde yok); "raised" olmamalı
        assert_eq!(got, format!("{w_str}|{}", w[1]), "req {r}");
    }
    let names: Vec<String> = names.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        dumps(&models_body(&names)),
        want["models"].as_str().unwrap()
    );
    let id = format!("chatcmpl-{}", "ab".repeat(12));
    assert_eq!(
        dumps(&cops_state::Json::Array(stream_chunks(
            &id,
            1700000000,
            "m",
            "yanıt çş"
        ))),
        {
            let v: Value = serde_json::from_str(want["chunks"].as_str().unwrap()).unwrap();
            // Python liste dizisi `json.dumps(list)`; Rust aynı biçim
            let _ = v;
            want["chunks"].as_str().unwrap().to_string()
        }
    );
}

#[test]
fn error_messages_and_bodies() {
    assert_eq!(resolve_failed("", "m").status, 404);
    assert!(dumps(&resolve_failed("boom", "m").body).contains("boom. 'model' must name"));
    assert!(dumps(&resolve_failed("", "m").body).contains("m. 'model' must name"));
    assert!(dumps(&reply_timeout("m").body).contains("within 180s."));
    assert_eq!(unauthorized().status, 401);
    let b = sse_body(&stream_chunks("id", 1, "m", "x"));
    assert!(b.ends_with("data: [DONE]\n\n") && b.starts_with("data: {"));
    assert_eq!(
        dumps(&completion("i", 2, "m", "r").body),
        r#"{"id": "i", "object": "chat.completion", "created": 2, "model": "m", "choices": [{"index": 0, "message": {"role": "assistant", "content": "r"}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}}"#
    );
}
