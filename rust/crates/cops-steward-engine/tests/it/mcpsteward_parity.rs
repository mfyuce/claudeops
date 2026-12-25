//! C8d G8c: `mcpsteward` Python `mcp_steward` + `mcp_queue.run_server` ile aynı (`parity/mcpsteward_golden.py`): stdout baytları,
//! panele giden istek baytları (yöntem, yol+sorgu, `json.dumps(body)`), nabız çağrıları, `default_spec`, `touch_brain_mcp` dosyası.
use cops_steward_engine::brainws::touch_brain_mcp;
use cops_steward_engine::mcpsteward::*;
use serde_json::Value;

fn golden() -> Value {
    serde_json::from_str(include_str!("../../fixtures/mcpsteward_golden.json")).unwrap()
}

struct Fake {
    reply: Value,
    calls: Vec<Value>,
}

impl Panel for Fake {
    fn api(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<Value, String> {
        self.calls.push(serde_json::json!([method, path, body]));
        match self.reply["kind"].as_str().unwrap() {
            "err" => Err(self.reply["text"].as_str().unwrap().to_string()),
            "raw" | "dict" => Ok(self.reply["value"].clone()),
            _ => Ok(serde_json::json!({"ok": true, "path": path, "n": self.calls.len()})),
        }
    }
}

#[test]
fn server_matches_python() {
    let g = golden();
    let mut n = 0;
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let mut p = Fake {
            reply: c["reply"].clone(),
            calls: vec![],
        };
        let mut out = Vec::new();
        let mut touches: Vec<Value> = vec![];
        let steward = c["steward"].as_str().unwrap();
        let mut touch = |k: &str| touches.push(serde_json::json!([steward, k]));
        run_server(
            c["lines"].as_str().unwrap().as_bytes(),
            &mut out,
            steward,
            c["cops"].as_str(),
            &mut p,
            &mut touch,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            c["out"].as_str().unwrap(),
            "{name}: stdout"
        );
        assert_eq!(Value::Array(p.calls), c["calls"], "{name}: panel istekleri");
        assert_eq!(Value::Array(touches), c["touch"], "{name}: nabız");
        n += 1;
    }
    assert!(n > 500, "{n}");
}

#[test]
fn spec_matches_python() {
    let g = golden();
    let repo = g["repo_dir"].as_str().unwrap();
    for s in g["specs"].as_array().unwrap() {
        let sp = default_spec(s["sid"].as_str().unwrap(), repo);
        assert_eq!(sp.name, s["name"].as_str().unwrap());
        assert_eq!(sp.command, s["command"].as_str().unwrap());
        let strs = |v: &Value| -> Vec<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(sp.args, strs(&s["args"]));
        assert_eq!(sp.allowed_tools, strs(&s["allowed"]));
    }
    assert_eq!(default_spec("default", repo).allowed_tools.len(), 19);
}

#[test]
fn touch_matches_python() {
    let g = golden();
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("iso");
    let file = root.join("brain_mcp.json");
    for c in g["touch"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let _ = std::fs::remove_file(&file);
        std::fs::create_dir_all(&root).unwrap();
        if let Some(b) = c["body"].as_array() {
            let bytes: Vec<u8> = b.iter().map(|x| x.as_u64().unwrap() as u8).collect();
            std::fs::write(&file, bytes).unwrap();
        }
        touch_brain_mcp(
            &root,
            &file,
            c["kind"].as_str().unwrap(),
            c["now"].as_f64().unwrap(),
        );
        let got: Option<Vec<u8>> = std::fs::read(&file).ok();
        let want: Option<Vec<u8>> = c["res"]
            .as_array()
            .map(|a| a.iter().map(|x| x.as_u64().unwrap() as u8).collect());
        assert_eq!(got, want, "{name}");
    }
}
