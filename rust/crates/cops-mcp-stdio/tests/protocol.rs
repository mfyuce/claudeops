//! Protokol çekirdeği birim testleri (bayt düzeyi çıktı: anahtar sırası Python dict sırası). Steward davranış paritesi
//! `cops-steward-engine/tests/mcpsteward_parity.rs` altın dosyasındadır.
use cops_mcp_stdio::*;
use serde_json::{json, Map, Value};

fn srv() -> Server {
    Server::new(
        "demo",
        "9.9",
        json!([{"name": "echo", "inputSchema": {"type": "object"}}]),
    )
}

fn msg(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn echo(name: &str, args: &Value) -> CallOutcome {
    match name {
        "echo" => Some(Ok(json!({"ok": true, "got": args}))),
        "bad" => Some(Ok(json!({"ok": false}))),
        "apierr" => Some(Err(ToolErr::Api("panel down".into()))),
        "boom" => Some(Err(ToolErr::Internal("kaput".into()))),
        "list" => Some(Ok(json!([1]))),
        _ => None,
    }
}

fn h(v: Value) -> Result<Option<Value>, String> {
    srv().handle(&msg(v), &mut echo)
}

#[test]
fn initialize_ping_list_and_notifications() {
    let r = h(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}))
        .unwrap()
        .unwrap();
    assert_eq!(
        ascii_dumps(&r),
        r#"{"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}, "serverInfo": {"name": "demo", "version": "9.9"}}}"#
    );
    let r = h(json!({"id":2,"method":"initialize"})).unwrap().unwrap();
    assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSION_FALLBACK);
    assert_eq!(
        ascii_dumps(&h(json!({"id":"a","method":"ping"})).unwrap().unwrap()),
        r#"{"jsonrpc": "2.0", "id": "a", "result": {}}"#
    );
    let r = h(json!({"id":3,"method":"tools/list"})).unwrap().unwrap();
    assert_eq!(r["result"]["tools"][0]["name"], "echo");
    assert_eq!(
        h(json!({"method":"notifications/initialized"})).unwrap(),
        None
    );
    // bilinmeyen yöntem: id'li -> -32601, id'siz (notification) -> sessiz
    let r = h(json!({"id":4,"method":"nope"})).unwrap().unwrap();
    assert_eq!(r["error"]["code"], -32601);
    assert_eq!(r["error"]["message"], "method not found: nope");
    assert_eq!(h(json!({"method":"nope"})).unwrap(), None);
}

#[test]
fn tool_call_results_and_errors() {
    let call =
        |n: Value| json!({"id":7,"method":"tools/call","params":{"name":n,"arguments":{"x":"é"}}});
    let r = h(call(json!("echo"))).unwrap().unwrap();
    assert_eq!(r["result"]["isError"], false);
    // ASCII kaçışı
    assert_eq!(
        r["result"]["content"][0]["text"],
        r#"{"ok": true, "got": {"x": "\u00e9"}}"#
    );
    assert_eq!(
        h(call(json!("bad"))).unwrap().unwrap()["result"]["isError"],
        true
    );
    let r = h(call(json!("apierr"))).unwrap().unwrap();
    assert_eq!(r["result"]["content"][0]["text"], "panel down");
    assert_eq!(r["result"]["isError"], true);
    let r = h(call(json!("boom"))).unwrap().unwrap();
    assert_eq!(r["result"]["content"][0]["text"], "internal error: kaput");
    let r = h(call(json!("zzz"))).unwrap().unwrap();
    assert_eq!(r["result"]["content"][0]["text"], "unknown tool: 'zzz'");
    let r = h(call(json!(5))).unwrap().unwrap();
    assert_eq!(r["result"]["content"][0]["text"], "unknown tool: 5");
    // istisna yolları
    assert_eq!(h(call(json!([1]))).unwrap_err(), "unhashable type: 'list'");
    assert_eq!(
        h(call(json!("list"))).unwrap_err(),
        "'list' object has no attribute 'get'"
    );
    assert_eq!(
        h(json!({"id":1,"method":"tools/call","params":[1]})).unwrap_err(),
        "'list' object has no attribute 'get'"
    );
}

#[test]
fn step_and_finish_serve_async_callers() {
    let s = srv();
    let m = msg(json!({"id":9,"method":"tools/call","params":{"name":"echo","arguments":{"a":1}}}));
    let Step::Call { id, name, args } = s.step(&m).unwrap() else {
        panic!("Step::Call bekleniyordu");
    };
    assert_eq!(
        (id.clone(), name.as_str(), args.clone()),
        (json!(9), "echo", json!({"a":1}))
    );
    let r = s.finish_call(&id, &name, echo(&name, &args)).unwrap();
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(touch_kind(&m), Some("call"));
    assert_eq!(
        touch_kind(&msg(json!({"method":"initialize"}))),
        Some("connect")
    );
    assert_eq!(touch_kind(&msg(json!({"method":"ping"}))), None);
}

#[test]
fn parse_lines_skips_blank_and_bad() {
    let v = parse_lines("\n{\"id\":1}\r\n[1]\r{bad\n   \n");
    assert_eq!(v.len(), 6);
    assert!(matches!(&v[1], Line::Msg(m) if m["id"] == 1));
    assert!(matches!(&v[2], Line::Skip(Some(t)) if t.starts_with("non-object")));
    assert!(matches!(&v[3], Line::Skip(Some(t)) if t.starts_with("bad JSON-RPC line, skipped")));
}

#[test]
fn run_server_loop_end_to_end() {
    let input = concat!(
        "{\"id\":1,\"method\":\"initialize\"}\n",
        "not json\n",
        "{\"method\":\"notifications/initialized\"}\n",
        "{\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"list\"}}\n",
        "{\"id\":3,\"method\":\"ping\"}\n"
    );
    let mut out = Vec::new();
    let (mut touches, mut logs) = (vec![], vec![]);
    run_server(
        input.as_bytes(),
        &mut out,
        &srv(),
        &mut echo,
        &mut |k| touches.push(k.to_string()),
        &mut |l| logs.push(l.to_string()),
    )
    .unwrap();
    let lines: Vec<&str> = std::str::from_utf8(&out).unwrap().lines().collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[0]
        .starts_with(r#"{"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": "2025-06-18""#));
    // işleyici çöktü -> -32603, döngü sürer
    assert_eq!(
        lines[1],
        r#"{"jsonrpc": "2.0", "id": 2, "error": {"code": -32603, "message": "'list' object has no attribute 'get'"}}"#
    );
    assert_eq!(lines[2], r#"{"jsonrpc": "2.0", "id": 3, "result": {}}"#);
    assert_eq!(touches, ["connect", "call"]);
    assert_eq!(logs.len(), 2);
    assert!(logs[0].starts_with("bad JSON-RPC line, skipped"));
    assert!(logs[1].starts_with("handler crashed"));
}
