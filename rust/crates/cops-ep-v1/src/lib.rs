//! `/v1` (OpenAI-uyumlu) saf kısımları: `web.py` `_v1_error`, `_v1_models`, `_v1_message_text`, `_v1_last_user_text`,
//! `_v1_chat_completion` doğrulama dalları ve `_v1_stream_chunks`/`_sse_chunks`. Kimlik ve zaman Python'da rastgele/saat;
//! burada çağıran verir (parite testinde sabitlenir).

pub mod chat;
pub mod real_host;
pub mod real_turn;
pub use cops_ep_agents::Reply;
use cops_providers::pyjson::Py;
use cops_state::pycompat::strip;
use cops_state::{Json, Map};

pub const OWNED_BY: &str = "claudeops";
/// `turns.TIMEOUT_SECONDS` (504 iletisinde `:.0f`).
pub const TIMEOUT_SECS: u32 = 180;

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

/// `_v1_error(message, err_type)`.
pub fn v1_error(message: &str, err_type: &str) -> Json {
    obj(vec![(
        "error",
        obj(vec![
            ("message", Json::from(message)),
            ("type", Json::from(err_type)),
            ("code", Json::Null),
        ]),
    )])
}

fn err_reply(message: &str, err_type: &str, status: u16) -> Reply {
    Reply {
        body: v1_error(message, err_type),
        status,
    }
}

fn invalid(message: &str, status: u16) -> Reply {
    err_reply(message, "invalid_request_error", status)
}

/// `_v1_models()`: adlar sıralı ve tekil.
pub fn models_body(names: &[String]) -> Json {
    let mut v: Vec<&String> = names.iter().collect();
    v.sort();
    v.dedup();
    obj(vec![
        ("object", Json::from("list")),
        (
            "data",
            Json::Array(
                v.into_iter()
                    .map(|n| {
                        obj(vec![
                            ("id", Json::from(n.as_str())),
                            ("object", Json::from("model")),
                            ("created", Json::Int(0)),
                            ("owned_by", Json::from(OWNED_BY)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// `_v1_message_text(content)`.
pub fn message_text(content: Option<&Py>) -> String {
    match content {
        Some(Py::Str(s)) => s.clone(),
        Some(Py::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Py::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `_v1_last_user_text(messages)`: SON `role == "user"` nesnesinin metni (boşsa da ilk bulunan döner).
pub fn last_user_text(messages: &[Py]) -> String {
    for m in messages.iter().rev() {
        if m.is_object() && m.get("role").and_then(Py::as_str) == Some("user") {
            return strip(&message_text(m.get("content"))).to_string();
        }
    }
    String::new()
}

/// Doğrulanmış istek (oturum çözümünden önce).
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub model: String,
    pub user_text: String,
    pub want_stream: bool,
}

/// `_v1_chat_completion`un oturum çözümünden ÖNCEKİ doğrulaması.
pub fn parse_request(data: &Py) -> Result<Request, Reply> {
    if !data.is_object() {
        return Err(invalid("request body must be a JSON object", 400));
    }
    let want_stream = data.get("stream").is_some_and(Py::truthy);
    let model = strip(
        &data
            .get("model")
            .filter(|v| v.truthy())
            .map(Py::py_str)
            .unwrap_or_default(),
    )
    .to_string();
    if model.is_empty() {
        return Err(invalid(
            "'model' is required — use the name of a running claudeops session (see GET /v1/models)",
            400,
        ));
    }
    let messages = match data.get("messages") {
        Some(Py::Array(a)) if !a.is_empty() => a,
        _ => return Err(invalid("'messages' must be a non-empty array", 400)),
    };
    let user_text = last_user_text(messages);
    if user_text.is_empty() {
        return Err(invalid(
            "no message with role 'user' (with non-empty text content) in 'messages'",
            400,
        ));
    }
    Ok(Request {
        model,
        user_text,
        want_stream,
    })
}

/// Oturum çözülemedi (`_term_resolve` hatası `err.get("error") or model`).
pub fn resolve_failed(err_text: &str, model: &str) -> Reply {
    let head = if err_text.is_empty() { model } else { err_text };
    invalid(
        &format!("{head}. 'model' must name a running, tmux-backed claudeops session (see GET /v1/models)"),
        404,
    )
}

pub fn no_conversation(model: &str) -> Reply {
    invalid(
        &format!("'{model}' has no conversation to talk to (its CLI is a plain shell) — see GET /v1/models for addressable sessions"),
        404,
    )
}

pub fn transcript_unreadable(model: &str) -> Reply {
    invalid(
        &format!("'{model}' runs a CLI whose transcript can't be read back, so its reply can't be returned over this API"),
        404,
    )
}

pub fn send_failed(session: &str) -> Reply {
    err_reply(
        &format!("failed to deliver the message to session '{session}'"),
        "server_error",
        500,
    )
}

/// Oturum açık bir onay/soru diyaloğunda (ya da denetlenemedi): mesaj GÖNDERİLMEDİ.
pub fn dialog_open(session: &str, reason: &str) -> Reply {
    err_reply(
        &format!(
            "session '{session}' is waiting on an open dialog (or it could not be checked: {reason}); the message was NOT sent"
        ),
        "conflict_error",
        409,
    )
}

/// Oturumdaki önceki turlar süresinde bitmedi: mesaj GÖNDERİLMEDİ (Rust'a özgü; Python sınırsız bekler).
pub fn session_busy(session: &str) -> Reply {
    err_reply(
        &format!("session '{session}' is still busy with earlier requests; the message was NOT sent, retry later"),
        "rate_limit_error",
        429,
    )
}

/// Kanca paniği: mesaj gönderilmiş olabilir, istek Python'a yeniden oynatılmaz.
pub fn internal_error() -> Reply {
    err_reply("internal error", "server_error", 500)
}

/// Python `do_POST`: aşırı büyük gövde.
pub fn oversized_body() -> Reply {
    invalid("missing/invalid/oversized Content-Length", 400)
}

/// Aynı anda sürülen `/v1` isteği tavanda: mesaj GÖNDERİLMEDİ (Rust'a özgü).
pub fn overloaded() -> Reply {
    err_reply(
        "too many concurrent requests; the message was NOT sent, retry later",
        "rate_limit_error",
        429,
    )
}

pub fn reply_timeout(model: &str) -> Reply {
    err_reply(
        &format!(
            "'{model}' did not finish a reply within {TIMEOUT_SECS}s. The message WAS delivered and may still be processing — check the session, or read the result later."
        ),
        "timeout_error",
        504,
    )
}

/// 401 gövdesi (`_unauthorized` `/v1/*` için).
pub fn unauthorized() -> Reply {
    invalid(
        "missing or invalid token — send it as 'Authorization: Bearer <token>' (or ?token=...)",
        401,
    )
}

/// `stream:false` yanıtı. `id` = `chatcmpl-` + 24 hex (çağıran üretir).
pub fn completion(id: &str, created: i64, model: &str, reply: &str) -> Reply {
    Reply {
        body: obj(vec![
            ("id", Json::from(id)),
            ("object", Json::from("chat.completion")),
            ("created", Json::Int(created)),
            ("model", Json::from(model)),
            (
                "choices",
                Json::Array(vec![obj(vec![
                    ("index", Json::Int(0)),
                    (
                        "message",
                        obj(vec![
                            ("role", Json::from("assistant")),
                            ("content", Json::from(reply)),
                        ]),
                    ),
                    ("finish_reason", Json::from("stop")),
                ])]),
            ),
            (
                "usage",
                obj(vec![
                    ("prompt_tokens", Json::Int(0)),
                    ("completion_tokens", Json::Int(0)),
                    ("total_tokens", Json::Int(0)),
                ]),
            ),
        ]),
        status: 200,
    }
}

/// `_v1_stream_chunks(model, reply)`.
pub fn stream_chunks(id: &str, created: i64, model: &str, reply: &str) -> Vec<Json> {
    let chunk = |delta: Json, finish: Json| {
        obj(vec![
            ("id", Json::from(id)),
            ("object", Json::from("chat.completion.chunk")),
            ("created", Json::Int(created)),
            ("model", Json::from(model)),
            (
                "choices",
                Json::Array(vec![obj(vec![
                    ("index", Json::Int(0)),
                    ("delta", delta),
                    ("finish_reason", finish),
                ])]),
            ),
        ])
    };
    vec![
        chunk(
            obj(vec![
                ("role", Json::from("assistant")),
                ("content", Json::from(reply)),
            ]),
            Json::Null,
        ),
        chunk(Json::Object(Map::new()), Json::from("stop")),
    ]
}

/// `_sse_chunks` gövdesi: `data: <json>\n\n` satırları + `data: [DONE]\n\n`. İçerik türü
/// `text/event-stream; charset=utf-8`, `Cache-Control: no-cache`, tam `Content-Length`.
pub fn sse_body(chunks: &[Json]) -> String {
    let mut out = String::new();
    for c in chunks {
        out.push_str("data: ");
        out.push_str(&cops_ep_state::pyjson::dumps(c));
        out.push_str("\n\n");
    }
    out.push_str("data: [DONE]\n\n");
    out
}
