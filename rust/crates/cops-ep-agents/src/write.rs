//! C6c A1: `POST /api/agents/send|stop` saf planlayıcıları (`web_agents.handle_post`; `docs/rs-ep-agents.md` §1.1-§1.2).
//! Yan etkiler (tmux girdisi, oturum kapatma, WS bildirimi) [`AgentOps`] üzerinden; kayıt yazımı
//! (`AgentRegistry::update_child`/`mark_stopped`) planlayıcıdadır (Python `ag.*` ile aynı yer).
//!
//! Güvenlik: hedef HER ZAMAN çağıranın verdiği tam ad (ön ek/taban eşleşmesi yok; `_child_for` kaydı + tam ad);
//! uygulayıcı bu adı `exact=true` çözer ([`crate::real_ops`]). Ajan token'ı hiçbir yanıta girmez.

use crate::{
    child_for_py, enabled, err, obj, raised, state, AgentsEnv, Caller, Ctx, Raised, Reply,
};
use cops_providers::pyjson::Py;
use cops_state::pycompat::strip;
use cops_state::Json;

/// `ucli_agents.MAX_TEXT_CHARS`.
pub const MAX_TEXT_CHARS: usize = 20000;

/// Oturum kapatma sonucu (`ops.stop` dönüşü: `error == "not_running"` yutulur).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopErr {
    NotRunning,
    Failed(String),
}

/// `web_agents._stop_child`: `None` = çocuk gitti (işaretlenebilir), `Some(hata)` = canlı olabilir, işaretleme.
/// `no_exact_match` yalnız tarama adı artık listelemiyorsa "gitti" sayılır (`listed` hata verirse sayılmaz).
pub(crate) fn stop_failure(
    res: Result<(), StopErr>,
    listed: impl FnOnce() -> Result<bool, String>,
) -> Option<String> {
    match res {
        Ok(()) | Err(StopErr::NotRunning) => None,
        Err(StopErr::Failed(e)) if e == "no_exact_match" && listed() == Ok(false) => None,
        Err(StopErr::Failed(e)) => Some(e),
    }
}

/// `web._AgentOps`un yazan yarısı (Python `ops.send/stop` + `web_ws.notify_status_changed`).
pub trait AgentOps {
    /// `ops.send(name, text)` = `_term_input(exact=True, auto=True)`: `Err(error kodu)`.
    fn send(&self, name: &str, text: &str) -> Result<(), String>;
    /// `ops.stop(name)` = `_stop(exact=True)`.
    fn stop(&self, name: &str) -> Result<(), StopErr>;
    /// `web_ws.notify_status_changed()` (yalnız başarılı `/api/agents/*` POST'undan sonra).
    fn notify_status_changed(&self);
    /// A2: `start` yeteneği. `None` = bu uygulayıcı oturum açamaz: `/api/agents/start` 501 (kapalı yön).
    fn as_start(&self) -> Option<&dyn crate::start::StartOps> {
        None
    }
}

/// `ucli_agents.fold_text`: çok satırı tek satıra katlar; kontrol karakterleri boşluk; en çok 20000 karakter; `/`, `!`, `@`
/// ile başlayan metnin önüne `Message: ` konur.
pub fn fold_text(text: Option<&Py>) -> String {
    let raw = match text {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    };
    let s = raw.replace("\r\n", "\n").replace('\r', "\n");
    let s: String = s
        .chars()
        .map(|c| match c {
            '\u{0}'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}' => ' ',
            c => c,
        })
        .collect();
    let joined = s
        .split('\n')
        .map(strip)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let s = strip(&joined.split('\t').collect::<Vec<_>>().join(" ")).to_string();
    let s: String = s.chars().take(MAX_TEXT_CHARS).collect();
    match s.chars().next() {
        Some('/' | '!' | '@') => format!("Message: {s}"),
        _ => s,
    }
}

fn ok_reply() -> Reply {
    Reply {
        body: obj(vec![("ok", Json::Bool(true))]),
        status: 200,
    }
}

fn text_or(e: &str, fallback: &str) -> String {
    if e.is_empty() {
        fallback.into()
    } else {
        e.into()
    }
}

/// `POST /api/agents/send {name, text}`.
pub fn plan_send(ctx: &Ctx<'_>, ops: &dyn AgentOps, caller: &Caller, body: &Py) -> Reply {
    if !enabled(ctx.env) {
        return err(crate::DISABLED, 403);
    }
    send_inner(ctx.env, ops, caller, body).unwrap_or_else(raised)
}

fn send_inner(
    env: &dyn AgentsEnv,
    ops: &dyn AgentOps,
    caller: &Caller,
    body: &Py,
) -> Result<Reply, Raised> {
    let (name, rec) = match child_for_py(env, body.get("name"), caller) {
        Ok(x) => x,
        Err(reply) => return Ok(reply),
    };
    let text = fold_text(body.get("text"));
    if text.is_empty() {
        return Ok(err("text required", 400));
    }
    let running = env.running();
    if state(env, &rec, &running, &name, env.now())? == "stopped" {
        return Ok(err("agent is stopped", 409));
    }
    if let Err(e) = ops.send(&name, &text) {
        return Ok(err(&text_or(&e, "send failed"), 502));
    }
    env.registry()
        .update_child(
            &name,
            vec![("last_input_at".to_string(), Py::Float(env.now()))],
        )
        .map_err(Raised)?;
    Ok(ok_reply())
}

/// `POST /api/agents/stop {name}`: çalışıyorsa `ops.stop` (tam ad), sonra kayıt `stopped_by_request`.
pub fn plan_stop(ctx: &Ctx<'_>, ops: &dyn AgentOps, caller: &Caller, body: &Py) -> Reply {
    stop_inner(ctx.env, ops, caller, body).unwrap_or_else(raised)
}

fn stop_inner(
    env: &dyn AgentsEnv,
    ops: &dyn AgentOps,
    caller: &Caller,
    body: &Py,
) -> Result<Reply, Raised> {
    let (name, _rec) = match child_for_py(env, body.get("name"), caller) {
        Ok(x) => x,
        Err(reply) => return Ok(reply),
    };
    if env.running().contains(&name) {
        if let Some(e) = stop_failure(ops.stop(&name), || Ok(env.running().contains(&name))) {
            return Ok(err(&text_or(&e, "stop failed"), 502));
        }
    }
    env.registry()
        .mark_stopped(&name, "stopped_by_request")
        .map_err(Raised)?;
    Ok(ok_reply())
}

/// web.py `do_POST` `/api/agents/*` dalı: kimlik yoksa 401; ayar kapalıysa 403 (`stop` hariç); `send`/`stop`; başarıda
/// `notify_status_changed`. `start` A2'de ([`AgentOps::as_start`] yoksa 501, Python'da çalışır: bağsız olduğu için gizlenmez); bilinmeyen yol 404.
pub fn dispatch_post(
    ctx: &Ctx<'_>,
    ops: &dyn AgentOps,
    path: &str,
    body: &Py,
    caller: Option<Caller>,
) -> Reply {
    let Some(caller) = caller else {
        return err(crate::BAD_TOKEN, 401);
    };
    // `stop` yalnız daraltır: ayar kapalıyken de üst kendi çocuğunu durdurabilir (kimlik + `_child_for` aynen geçerli).
    if path != "/api/agents/stop" && !enabled(ctx.env) {
        return err(crate::DISABLED, 403);
    }
    let reply = match path {
        "/api/agents/send" => plan_send(ctx, ops, &caller, body),
        "/api/agents/stop" => plan_stop(ctx, ops, &caller, body),
        "/api/agents/start" => match ops.as_start() {
            Some(s) => crate::start::plan_start(ctx, s, &caller, body),
            None => err("not implemented (A2)", 501),
        },
        _ => err("not found", 404),
    };
    if reply.status == 200 && reply.body.get("ok") == Some(&Json::Bool(true)) {
        ops.notify_status_changed();
    }
    reply
}
