//! Ortak MCP stdio sunucu çekirdeği (`py/claudeops/commands/mcp_queue.py` `_handle` + `run_server`). Yalnız protokol: `initialize`,
//! `notifications/initialized`, `ping`, `tools/list`, `tools/call` (sonuç sarmalama), bilinmeyen yöntem `-32601`, işleyici çökmesi `-32603`,
//! satır döngüsü (evrensel satır sonu, bozuk satırı atla), ASCII `json.dumps` çıktısı. Araçlar [`Server`] içinde veri (`tools`), araç
//! çağrısı kanca.
//!
//! İki kullanım biçimi:
//! - Eşzamanlı: [`Server::handle`] / [`run_server`] (`call` = `FnMut(&str, &Value) -> CallOutcome`).
//! - Eşzamansız (ör. sqlx'li notes): [`Server::step`] araç çağrısını `Step::Call` olarak DIŞARI verir; çağıran aracı (await ile) çalıştırır,
//!   sonucu [`Server::finish_call`]a verir. Satırları [`parse_lines`], yanıtı [`write_reply`] yazar; döngü çağıranındır.
use cops_steward_core::pyc;
use serde_json::{Map, Value};
use std::io::{self, BufRead, Write};

pub const PROTOCOL_VERSION_FALLBACK: &str = "2025-06-18";

/// Araç içi hata: `Api` = panel/uç hata metni (olduğu gibi `isError` metni), `Internal` = `internal error: <metin>`.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolErr {
    Api(String),
    Internal(String),
}

/// `None` = bilinmeyen araç; `Some(Ok(doc))` = araç belgesi; `Some(Err(_))` = araç hatası.
pub type CallOutcome = Option<Result<Value, ToolErr>>;

/// Sunucu kimliği ve araç listesi (`tools/list` yanıtı olduğu gibi; sıra ve anahtar sırası korunur).
#[derive(Debug, Clone)]
pub struct Server {
    pub name: String,
    pub version: String,
    pub tools: Value,
}

/// [`Server::step`] sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Protokol düzeyinde bitti: yanıt (`None` = notification, satır yazılmaz).
    Done(Option<Value>),
    /// Araç çalıştırılmalı; sonuç [`Server::finish_call`]a verilir.
    Call {
        id: Value,
        name: String,
        args: Value,
    },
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

pub fn type_name(v: &Value) -> &'static str {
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

/// Python `AttributeError` metni (`x.get` yokluğu).
pub fn no_get(v: &Value) -> String {
    format!("'{}' object has no attribute 'get'", type_name(v))
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}

/// `{"jsonrpc": "2.0", "id": id, key: v}`.
pub fn reply(id: &Value, key: &str, v: Value) -> Value {
    let mut m = Map::new();
    m.insert("jsonrpc".into(), s("2.0"));
    m.insert("id".into(), id.clone());
    m.insert(key.into(), v);
    Value::Object(m)
}

/// py `_text_result`: `{"content": [{"type": "text", "text": ..}], "isError": ..}`.
pub fn text_result(text: String, is_error: bool) -> Value {
    let mut c = Map::new();
    c.insert("type".into(), s("text"));
    c.insert("text".into(), Value::String(text));
    let mut r = Map::new();
    r.insert("content".into(), Value::Array(vec![Value::Object(c)]));
    r.insert("isError".into(), Value::Bool(is_error));
    Value::Object(r)
}

/// `-32603` (işleyici çöktü) yanıtı; `msg_id` istek kimliği.
pub fn internal_error_reply(msg_id: &Value, text: String) -> Value {
    let mut er = Map::new();
    er.insert("code".into(), Value::from(-32603));
    er.insert("message".into(), Value::String(text));
    reply(msg_id, "error", Value::Object(er))
}

impl Server {
    pub fn new(name: &str, version: &str, tools: Value) -> Self {
        Server {
            name: name.into(),
            version: version.into(),
            tools,
        }
    }

    /// py `_handle` protokol kısmı: İSTEK (id'li) için yanıt; notification için `None`; araç çağrısı `Step::Call`.
    /// `Err(metin)` = `_handle`ın dışarı fırlattığı istisna (çağıran [`internal_error_reply`]e çevirir).
    pub fn step(&self, msg: &Map<String, Value>) -> Result<Step, String> {
        let null = Value::Null;
        let msg_id = msg.get("id").unwrap_or(&null);
        let method = msg.get("method");
        let params_v = match msg.get("params") {
            Some(v) if pyc::truthy(v) => v.clone(),
            _ => Value::Object(Map::new()),
        };
        let params_obj = || -> Result<&Map<String, Value>, String> {
            match &params_v {
                Value::Object(o) => Ok(o),
                other => Err(no_get(other)),
            }
        };
        match method.and_then(Value::as_str) {
            Some("initialize") => {
                let p = params_obj()?;
                let pv = match p.get("protocolVersion") {
                    Some(v) if pyc::truthy(v) => v.clone(),
                    _ => s(PROTOCOL_VERSION_FALLBACK),
                };
                let mut info = Map::new();
                info.insert("name".into(), s(&self.name));
                info.insert("version".into(), s(&self.version));
                let mut caps = Map::new();
                caps.insert("tools".into(), Value::Object(Map::new()));
                let mut r = Map::new();
                r.insert("protocolVersion".into(), pv);
                r.insert("capabilities".into(), Value::Object(caps));
                r.insert("serverInfo".into(), Value::Object(info));
                return Ok(Step::Done(Some(reply(msg_id, "result", Value::Object(r)))));
            }
            Some("notifications/initialized") => return Ok(Step::Done(None)),
            Some("ping") => {
                return Ok(Step::Done(Some(reply(
                    msg_id,
                    "result",
                    Value::Object(Map::new()),
                ))))
            }
            Some("tools/list") => {
                let mut r = Map::new();
                r.insert("tools".into(), self.tools.clone());
                return Ok(Step::Done(Some(reply(msg_id, "result", Value::Object(r)))));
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
                return match name.as_str() {
                    Some(n) => Ok(Step::Call {
                        id: msg_id.clone(),
                        name: n.to_string(),
                        args,
                    }),
                    // dize olmayan ad hiçbir araçla eşleşmez
                    None => Ok(Step::Done(Some(reply(
                        msg_id,
                        "result",
                        text_result(format!("unknown tool: {}", pyc::repr_value(name)), true),
                    )))),
                };
            }
            _ => {}
        }
        if msg_id.is_null() {
            return Ok(Step::Done(None));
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
        Ok(Step::Done(Some(reply(msg_id, "error", Value::Object(e)))))
    }

    /// Araç sonucunu `tools/call` yanıtına sarar (py `_handle` `tools/call` kolunun ikinci yarısı).
    pub fn finish_call(
        &self,
        id: &Value,
        name: &str,
        outcome: CallOutcome,
    ) -> Result<Value, String> {
        let result = match outcome {
            None => {
                return Ok(reply(
                    id,
                    "result",
                    text_result(format!("unknown tool: {}", pyc::repr_value(&s(name))), true),
                ))
            }
            Some(Err(ToolErr::Api(e))) => return Ok(reply(id, "result", text_result(e, true))),
            Some(Err(ToolErr::Internal(e))) => {
                return Ok(reply(
                    id,
                    "result",
                    text_result(format!("internal error: {e}"), true),
                ))
            }
            Some(Ok(v)) => v,
        };
        let text = ascii_dumps(&result);
        let Value::Object(ro) = &result else {
            return Err(no_get(&result));
        };
        let is_err = !ro.get("ok").is_none_or(pyc::truthy);
        Ok(reply(id, "result", text_result(text, is_err)))
    }

    /// Eşzamanlı tam `_handle`: `call(ad, argümanlar)` aracı çalıştırır.
    pub fn handle(
        &self,
        msg: &Map<String, Value>,
        call: &mut dyn FnMut(&str, &Value) -> CallOutcome,
    ) -> Result<Option<Value>, String> {
        match self.step(msg)? {
            Step::Done(r) => Ok(r),
            Step::Call { id, name, args } => {
                let out = call(&name, &args);
                self.finish_call(&id, &name, out).map(Some)
            }
        }
    }
}

/// Nabız türü: `initialize` = `"connect"`, `tools/call` = `"call"`.
pub fn touch_kind(msg: &Map<String, Value>) -> Option<&'static str> {
    match msg.get("method").and_then(Value::as_str) {
        Some("initialize") => Some("connect"),
        Some("tools/call") => Some("call"),
        _ => None,
    }
}

/// Bir satırın sonucu: atlanacak (stderr metniyle ya da sessiz) ya da JSON-RPC nesnesi.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Skip(Option<String>),
    Msg(Map<String, Value>),
}

/// Bir okuma parçasını Python metin kipi gibi satırlara böler (`\r\n`, yalın `\r` de satır sonu), her satırı ayrıştırır.
pub fn parse_lines(text: &str) -> Vec<Line> {
    let mut v = Vec::new();
    for raw in pyc::universal_newlines(text).split('\n') {
        let line = pyc::strip(raw);
        if line.is_empty() {
            v.push(Line::Skip(None));
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(Value::Object(m)) => v.push(Line::Msg(m)),
            Ok(_) => v.push(Line::Skip(Some("non-object JSON-RPC line, skipped".into()))),
            Err(e) => v.push(Line::Skip(Some(format!("bad JSON-RPC line, skipped: {e}")))),
        }
    }
    v
}

/// Yanıt satırı: ASCII `json.dumps` + `\n`, ardından flush.
pub fn write_reply<W: Write>(out: &mut W, r: &Value) -> io::Result<()> {
    out.write_all(ascii_dumps(r).as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

/// py `mcp_queue.run_server`: satır satır JSON-RPC. `touch(kind)` nabız kancası, `log` stderr satırları. stdin kapanınca `Ok(())`.
pub fn run_server<R: BufRead, W: Write>(
    mut input: R,
    out: &mut W,
    server: &Server,
    call: &mut dyn FnMut(&str, &Value) -> CallOutcome,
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
        for line in parse_lines(&text) {
            let msg = match line {
                Line::Skip(why) => {
                    if let Some(w) = why {
                        log(&w);
                    }
                    continue;
                }
                Line::Msg(m) => m,
            };
            if let Some(k) = touch_kind(&msg) {
                touch(k);
            }
            let rep = match server.handle(&msg, call) {
                Ok(r) => r,
                Err(e) => {
                    log(&format!("handler crashed: {e}"));
                    Some(internal_error_reply(
                        msg.get("id").unwrap_or(&Value::Null),
                        e,
                    ))
                }
            };
            if let Some(r) = rep {
                write_reply(out, &r)?;
            }
        }
    }
    Ok(())
}
