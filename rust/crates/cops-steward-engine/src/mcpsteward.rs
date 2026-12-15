//! C8d G8c: değnekçi beyninin MCP stdio sunucusu (`py/claudeops/commands/mcp_steward.py` + `mcp_queue._handle/run_server`). Hiç kendi
//! durumu yok: her araç panelin `/api/steward/*` yüzeyine ince bir adaptördür. Dış dünya YALNIZ [`Panel`] (127.0.0.1 HTTP, `mcp_queue._api`
//! karşılığı; `Err` = Python `ApiError` metni) ve nabız kancasıdır. Anahtar KAPALI, bağ yok (`SetPorts::brain_control`/`mcp-steward` komutu G8d/copsdev).
//!
//! Parite: araç şemaları (`mcpsteward_tools.json`, Python `TOOLS`ın `json.dumps`ı), her aracın panele giden İSTEK BAYTLARI (yöntem, yol+sorgu,
//! `json.dumps(body)` ASCII gövde), JSON-RPC yanıt satırları (bayt bayt) ve bozuk giriş durumları `parity/mcpsteward_golden.py` ile.
//! Bilinçli sapmalar: (1) stderr günlük metinleri yaklaşık (Python istisna metni taşınamaz); (2) satır ayrıştırıcı `serde_json` (Python'un
//! `NaN`/`Infinity` sabitlerini kabul etmez: o satır "bozuk" sayılıp atlanır); (3) UTF-8 olmayan stdin Python'da çöker, burada döngü hata döner; (4) `u64`e sığmayan tam sayı argümanı (`serde_json`) ondalığa döner, Python tam sayı tutar.
use cops_steward_core::pyc;
use serde_json::{Map, Value};
use std::io::{self, BufRead, Write};

pub const SERVER_NAME: &str = "cops-steward";
pub const PROTOCOL_VERSION_FALLBACK: &str = "2025-06-18";
pub const DEFAULT_PORT: u16 = 8765;

const TOOLS_JSON: &str = include_str!("mcpsteward_tools.json");

/// Panel HTTP istemcisi (py `mcp_queue._api`): `body` hazır `json.dumps(body)` (ASCII) metni; `Err` = `ApiError` metni.
pub trait Panel {
    fn api(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<Value, String>;
}

/// py `McpServerSpec` (beyin oturumuna verilen MCP sunucu tanımı).
#[derive(Debug, Clone, PartialEq)]
pub struct BrainSpec {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub allowed_tools: Vec<String>,
}

/// Araç şemaları (py `TOOLS`), sıra ve anahtar sırası korunur.
pub fn tools() -> Value {
    serde_json::from_str(TOOLS_JSON).unwrap_or(Value::Array(vec![]))
}

/// py `mcp_steward.default_spec(sid)`: `default` argümansız komut satırı, diğerleri `--steward <sid>`.
pub fn default_spec(sid: &str, repo_dir: &str) -> BrainSpec {
    let mut args = vec!["mcp-steward".to_string()];
    if sid != "default" {
        args.push("--steward".into());
        args.push(sid.into());
    }
    let allowed = tools()
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    BrainSpec {
        name: SERVER_NAME.into(),
        command: pyc::path_join(&pyc::path_join(repo_dir, "py"), "cops"),
        args,
        allowed_tools: allowed,
    }
}

/// `json.dumps(v)` (`ensure_ascii=True`).
pub fn ascii_dumps(v: &Value) -> String {
    let s = pyc::json_dumps(v);
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() {
            o.push(c);
        } else {
            let mut b = [0u16; 2];
            for u in c.encode_utf16(&mut b) {
                o.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    o
}

/// py `urllib.parse.quote_plus(str(v))` (utf-8, `safe=''`).
fn quote_plus(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                o.push(b as char)
            }
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// py `_q`: `None` ve `""` değerleri atılır, kalanı `urlencode`.
fn q(params: Vec<(&str, Value)>) -> String {
    let parts: Vec<String> = params
        .into_iter()
        .filter(|(_, v)| !(v.is_null() || v.as_str() == Some("")))
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(&pyc::str_of(&v))))
        .collect();
    format!("?{}", parts.join("&"))
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn no_get(v: &Value) -> String {
    format!("'{}' object has no attribute 'get'", type_name(v))
}

/// Bir aracın sonucu: panel yanıtı (ya da araç içi `{"ok": False, ...}`), ya da hata.
enum ToolErr {
    Api(String),
    Internal(String),
}

struct Ctx<'a> {
    steward: &'a str,
    cops_name: Option<&'a str>,
    panel: &'a mut dyn Panel,
}

impl Ctx<'_> {
    /// py `mcp_steward._api`: default dışında GET'e `steward=` sorgusu, POST gövdesine `steward` (varsa ezilir).
    fn api(
        &mut self,
        method: &str,
        path: &str,
        body: Option<Map<String, Value>>,
    ) -> Result<Value, ToolErr> {
        let mut path = path.to_string();
        let mut body = body;
        if self.steward != "default" {
            if method == "GET" {
                path += if path.contains('?') { "&" } else { "?" };
                path += "steward=";
                path += self.steward;
            } else {
                let mut b = body.unwrap_or_default();
                b.insert("steward".into(), Value::String(self.steward.into()));
                body = Some(b);
            }
        }
        let text = body.map(|b| ascii_dumps(&Value::Object(b)));
        self.panel
            .api(method, &path, text.as_deref())
            .map_err(ToolErr::Api)
    }
    fn source(&self) -> Value {
        match self.cops_name {
            Some(n) if !n.is_empty() => Value::String(n.into()),
            _ => Value::String("brain".into()),
        }
    }
}

fn err_doc(msg: &str) -> Value {
    let mut m = Map::new();
    m.insert("ok".into(), Value::Bool(false));
    m.insert("error".into(), Value::String(msg.into()));
    Value::Object(m)
}

fn has(args: &Map<String, Value>, k: &str) -> bool {
    args.get(k).is_some_and(pyc::truthy)
}

/// py `_pick`: anahtar var ve değeri `None`/`""` değilse.
fn pick(args: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    let mut m = Map::new();
    for k in keys {
        if let Some(v) = args.get(*k) {
            if !(v.is_null() || v.as_str() == Some("")) {
                m.insert((*k).into(), v.clone());
            }
        }
    }
    m
}

/// `args.get(k) or default`.
fn or(args: &Map<String, Value>, k: &str, default: Value) -> Value {
    match args.get(k) {
        Some(v) if pyc::truthy(v) => v.clone(),
        _ => default,
    }
}

/// `str(args.get(k) or "")`.
fn str_or_empty(args: &Map<String, Value>, k: &str) -> String {
    match args.get(k) {
        Some(v) if pyc::truthy(v) => pyc::str_of(v),
        _ => String::new(),
    }
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}

fn actor_brain(mut m: Map<String, Value>) -> Map<String, Value> {
    m.insert("actor".into(), s("brain"));
    m
}

fn call_tool(c: &mut Ctx, name: &str, args: &Value) -> Option<Result<Value, ToolErr>> {
    // `overview` args'a hiç bakmaz; diğerleri `args.get` çağırır (nesne değilse AttributeError)
    if name == "steward_overview" {
        return Some(c.api("GET", "/api/steward/state", None));
    }
    let known = [
        "steward_project_context",
        "steward_read_file",
        "steward_directive",
        "steward_restart",
        "steward_stop",
        "steward_handover",
        "steward_set_project",
        "steward_register_project",
        "steward_ask_user",
        "steward_answer",
        "steward_note",
        "steward_idea",
        "steward_idea_update",
        "steward_questions",
        "steward_log",
        "steward_skip",
        "steward_job_submit",
        "steward_jobs",
    ];
    if !known.contains(&name) {
        return None;
    }
    let Value::Object(args) = args else {
        return Some(Err(ToolErr::Internal(no_get(args))));
    };
    let ok = |v: Result<Value, ToolErr>| Some(v);
    let need = |keys: &[&str], msg: &str| -> Option<Result<Value, ToolErr>> {
        if keys.iter().all(|k| has(args, k)) {
            None
        } else {
            Some(Ok(err_doc(msg)))
        }
    };
    match name {
        "steward_project_context" => {
            let n = str_or_empty(args, "name");
            if n.is_empty() {
                return Some(Ok(err_doc("name is required")));
            }
            let docs = if has(args, "docs") { s("1") } else { s("") };
            ok(c.api(
                "GET",
                &format!(
                    "/api/steward/context{}",
                    q(vec![("name", s(&n)), ("docs", docs)])
                ),
                None,
            ))
        }
        "steward_read_file" => {
            let (n, p) = (str_or_empty(args, "name"), str_or_empty(args, "path"));
            if n.is_empty() || p.is_empty() {
                return Some(Ok(err_doc("name and path are required")));
            }
            let mx = args.get("max_chars").cloned().unwrap_or(Value::Null);
            ok(c.api(
                "GET",
                &format!(
                    "/api/steward/file{}",
                    q(vec![("name", s(&n)), ("path", s(&p)), ("max", mx)])
                ),
                None,
            ))
        }
        "steward_directive" => {
            if let Some(e) = need(&["name", "text"], "name and text are required") {
                return Some(e);
            }
            let mut b = pick(args, &["name", "text", "model", "effort", "reason"]);
            let sis = args.get("start_if_stopped").is_none_or(pyc::truthy);
            b.insert("start_if_stopped".into(), Value::Bool(sis));
            b.insert("source".into(), c.source());
            b.insert("actor".into(), s("brain"));
            ok(c.api("POST", "/api/steward/directive", Some(b)))
        }
        "steward_restart" => {
            if let Some(e) = need(&["name", "directive"], "name and directive are required") {
                return Some(e);
            }
            let mut b = pick(args, &["name", "model", "effort", "reason"]);
            b.insert("text".into(), args["directive"].clone());
            ok(c.api("POST", "/api/steward/restart", Some(actor_brain(b))))
        }
        "steward_stop" => {
            if let Some(e) = need(&["name"], "name is required") {
                return Some(e);
            }
            ok(c.api(
                "POST",
                "/api/steward/stop",
                Some(actor_brain(pick(args, &["name", "reason"]))),
            ))
        }
        "steward_handover" => {
            if let Some(e) = need(&["name"], "name is required") {
                return Some(e);
            }
            ok(c.api(
                "POST",
                "/api/steward/handover",
                Some(actor_brain(pick(args, &["name"]))),
            ))
        }
        "steward_set_project" => {
            if let Some(e) = need(&["name"], "name is required") {
                return Some(e);
            }
            let b = pick(
                args,
                &[
                    "name",
                    "phase",
                    "kind",
                    "goal",
                    "priority",
                    "cadence_minutes",
                    "notes",
                    "model",
                    "effort",
                    "reason",
                ],
            );
            ok(c.api("POST", "/api/steward/project", Some(actor_brain(b))))
        }
        "steward_register_project" => {
            if let Some(e) = need(&["name", "cwd"], "name and cwd are required") {
                return Some(e);
            }
            let mut b = pick(
                args,
                &[
                    "name",
                    "cwd",
                    "goal",
                    "kind",
                    "phase",
                    "cli",
                    "model",
                    "priority",
                    "cadence_minutes",
                    "idea_id",
                ],
            );
            if has(args, "resources") {
                b.insert("resources".into(), args["resources"].clone());
            }
            ok(c.api("POST", "/api/steward/register", Some(actor_brain(b))))
        }
        "steward_ask_user" => {
            if let Some(e) = need(&["question"], "question is required") {
                return Some(e);
            }
            let mut b = Map::new();
            b.insert("project".into(), or(args, "project", s("")));
            b.insert("text".into(), args["question"].clone());
            b.insert("options".into(), or(args, "options", Value::Array(vec![])));
            b.insert("source".into(), c.source());
            ok(c.api("POST", "/api/steward/ask", Some(b)))
        }
        "steward_answer" => {
            if let Some(e) = need(&["id", "answer"], "id and answer are required") {
                return Some(e);
            }
            let mut b = Map::new();
            b.insert("id".into(), args["id"].clone());
            b.insert("answer".into(), args["answer"].clone());
            b.insert("actor".into(), s("brain"));
            ok(c.api("POST", "/api/steward/answer", Some(b)))
        }
        "steward_note" => {
            if let Some(e) = need(&["project", "text"], "project and text are required") {
                return Some(e);
            }
            ok(c.api(
                "POST",
                "/api/steward/note",
                Some(pick(args, &["project", "text"])),
            ))
        }
        "steward_idea" => {
            if let Some(e) = need(&["text"], "text is required") {
                return Some(e);
            }
            let mut b = Map::new();
            b.insert("text".into(), args["text"].clone());
            b.insert("source".into(), c.source());
            ok(c.api("POST", "/api/steward/idea", Some(b)))
        }
        "steward_idea_update" => {
            if let Some(e) = need(&["id", "status"], "id and status are required") {
                return Some(e);
            }
            ok(c.api(
                "POST",
                "/api/steward/idea",
                Some(pick(args, &["id", "status", "project", "reason"])),
            ))
        }
        "steward_questions" => {
            let st = or(args, "status", s("open"));
            ok(c.api(
                "GET",
                &format!("/api/steward/questions{}", q(vec![("status", st)])),
                None,
            ))
        }
        "steward_log" => {
            let n = or(args, "n", Value::from(30));
            ok(c.api(
                "GET",
                &format!("/api/steward/log{}", q(vec![("n", n)])),
                None,
            ))
        }
        "steward_skip" => {
            if let Some(e) = need(&["name"], "name is required") {
                return Some(e);
            }
            ok(c.api(
                "POST",
                "/api/steward/skip",
                Some(pick(args, &["name", "reason"])),
            ))
        }
        "steward_job_submit" => {
            if let Some(e) = need(&["project", "kind"], "project and kind are required") {
                return Some(e);
            }
            let b = pick(
                args,
                &[
                    "project",
                    "kind",
                    "params",
                    "spec_text",
                    "files",
                    "priority",
                    "approval_ref",
                ],
            );
            ok(c.api("POST", "/api/steward/job/submit", Some(actor_brain(b))))
        }
        "steward_jobs" => {
            let g = |k: &str| args.get(k).cloned().unwrap_or(Value::Null);
            let flag = |k: &str| if has(args, k) { s("1") } else { s("") };
            let state = or(args, "status", s("open"));
            let qs = q(vec![
                ("state", state),
                ("project", g("project")),
                ("id", g("id")),
                ("refresh", flag("refresh")),
                ("kinds", flag("kinds")),
            ]);
            ok(c.api("GET", &format!("/api/steward/jobs{qs}"), None))
        }
        _ => None,
    }
}

fn reply(id: &Value, key: &str, v: Value) -> Value {
    let mut m = Map::new();
    m.insert("jsonrpc".into(), s("2.0"));
    m.insert("id".into(), id.clone());
    m.insert(key.into(), v);
    Value::Object(m)
}

fn text_result(text: String, is_error: bool) -> Value {
    let mut c = Map::new();
    c.insert("type".into(), s("text"));
    c.insert("text".into(), Value::String(text));
    let mut r = Map::new();
    r.insert("content".into(), Value::Array(vec![Value::Object(c)]));
    r.insert("isError".into(), Value::Bool(is_error));
    Value::Object(r)
}

/// py `_handle`: İSTEK (id'li) için yanıt; notification için `None`. `Err(metin)` = `_handle`ın dışarı fırlattığı istisna
/// (çağıran `-32603` yanıtına çevirir).
pub fn handle(
    msg: &Map<String, Value>,
    steward: &str,
    cops_name: Option<&str>,
    panel: &mut dyn Panel,
) -> Result<Option<Value>, String> {
    let null = Value::Null;
    let msg_id = msg.get("id").unwrap_or(&null);
    let method = msg.get("method");
    let params_raw = msg.get("params");
    let params_v = match params_raw {
        Some(v) if pyc::truthy(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let m = method.and_then(Value::as_str);
    let params_obj = || -> Result<&Map<String, Value>, String> {
        match &params_v {
            Value::Object(o) => Ok(o),
            other => Err(no_get(other)),
        }
    };
    match m {
        Some("initialize") => {
            let p = params_obj()?;
            let pv = match p.get("protocolVersion") {
                Some(v) if pyc::truthy(v) => v.clone(),
                _ => s(PROTOCOL_VERSION_FALLBACK),
            };
            let mut info = Map::new();
            info.insert("name".into(), s(SERVER_NAME));
            info.insert("version".into(), s("0.1.0"));
            let mut caps = Map::new();
            caps.insert("tools".into(), Value::Object(Map::new()));
            let mut r = Map::new();
            r.insert("protocolVersion".into(), pv);
            r.insert("capabilities".into(), Value::Object(caps));
            r.insert("serverInfo".into(), Value::Object(info));
            return Ok(Some(reply(msg_id, "result", Value::Object(r))));
        }
        Some("notifications/initialized") => return Ok(None),
        Some("ping") => return Ok(Some(reply(msg_id, "result", Value::Object(Map::new())))),
        Some("tools/list") => {
            let mut r = Map::new();
            r.insert("tools".into(), tools());
            return Ok(Some(reply(msg_id, "result", Value::Object(r))));
        }
        Some("tools/call") => {
            let p = params_obj()?;
            let name = p.get("name").unwrap_or(&null);
            let args = match p.get("arguments") {
                Some(v) if pyc::truthy(v) => v.clone(),
                _ => Value::Object(Map::new()),
            };
            if matches!(name, Value::Array(_) | Value::Object(_)) {
                return Err(format!("unhashable type: '{}'", type_name(name)));
            }
            let mut ctx = Ctx {
                steward,
                cops_name,
                panel,
            };
            let out = match name.as_str().and_then(|n| call_tool(&mut ctx, n, &args)) {
                None => {
                    return Ok(Some(reply(
                        msg_id,
                        "result",
                        text_result(format!("unknown tool: {}", pyc::repr_value(name)), true),
                    )))
                }
                Some(r) => r,
            };
            let result = match out {
                Err(ToolErr::Api(e)) => {
                    return Ok(Some(reply(msg_id, "result", text_result(e, true))))
                }
                Err(ToolErr::Internal(e)) => {
                    return Ok(Some(reply(
                        msg_id,
                        "result",
                        text_result(format!("internal error: {e}"), true),
                    )))
                }
                Ok(v) => v,
            };
            let text = ascii_dumps(&result);
            let Value::Object(ro) = &result else {
                return Err(no_get(&result));
            };
            let is_err = !ro.get("ok").is_none_or(pyc::truthy);
            return Ok(Some(reply(msg_id, "result", text_result(text, is_err))));
        }
        _ => {}
    }
    if msg_id.is_null() {
        return Ok(None);
    }
    let mut e = Map::new();
    e.insert("code".into(), Value::from(-32601));
    e.insert(
        "message".into(),
        Value::String(format!(
            "method not found: {}",
            pyc::str_of(method.unwrap_or(&null))
        )),
    );
    Ok(Some(reply(msg_id, "error", Value::Object(e))))
}

/// py `mcp_queue.run_server`: satır satır JSON-RPC. `touch(kind)` = beyin nabzı (`"connect"` initialize, `"call"` tools/call),
/// `log` = stderr satırları. stdin kapanınca `Ok(())`.
pub fn run_server<R: BufRead, W: Write>(
    mut input: R,
    out: &mut W,
    steward: &str,
    cops_name: Option<&str>,
    panel: &mut dyn Panel,
    touch: &mut dyn FnMut(&str),
    log: &mut dyn FnMut(&str),
) -> io::Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        let text = String::from_utf8(buf.clone())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        // Python metin kipi: `\r\n` ve yalın `\r` de satır sonudur (evrensel satır sonları)
        for raw in pyc::universal_newlines(&text).split('\n') {
            let line = pyc::strip(raw);
            if line.is_empty() {
                continue;
            }
            let msg = match serde_json::from_str::<Value>(line) {
                Ok(v) => v,
                Err(e) => {
                    log(&format!("bad JSON-RPC line, skipped: {e}"));
                    continue;
                }
            };
            let Value::Object(msg) = msg else {
                log("non-object JSON-RPC line, skipped");
                continue;
            };
            match msg.get("method").and_then(Value::as_str) {
                Some("initialize") => touch("connect"),
                Some("tools/call") => touch("call"),
                _ => {}
            }
            let rep = match handle(&msg, steward, cops_name, panel) {
                Ok(r) => r,
                Err(e) => {
                    log(&format!("handler crashed: {e}"));
                    let mut er = Map::new();
                    er.insert("code".into(), Value::from(-32603));
                    er.insert("message".into(), Value::String(e));
                    Some(reply(
                        msg.get("id").unwrap_or(&Value::Null),
                        "error",
                        Value::Object(er),
                    ))
                }
            };
            if let Some(r) = rep {
                out.write_all(ascii_dumps(&r).as_bytes())?;
                out.write_all(b"\n")?;
                out.flush()?;
            }
        }
    }
    Ok(())
}
