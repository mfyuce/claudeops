//! C6c A0: `/api/agents/models|status|result` OKUMA uçlarının saf planlayıcıları (`py/claudeops/commands/web_agents.py`
//! `handle_get`; sözleşme `docs/rs-ep-agents.md` §1-§3). Yan etkisiz: dosya okur, hiçbir şey yazmaz, süreç başlatmaz.
//! Dış olgular [`AgentsEnv`]den gelir (gerçek uygulama [`real_env::RealAgentsEnv`]); planlayıcılar yanıtı ([`Reply`]:
//! gövde + durum) Python ile bayt eşit üretir (`cops_ep_state::pyjson::dumps`, anahtar sırası dahil).
//!
//! Kapsam DIŞI (A3): `parent_closed`, reaper (A1: `send/stop` [`write`]; A2: `start` [`start`]). Bağ copsd'de: `agents_hook` (okuma), `agents_write` (`send|stop`); `start` bağsız.
//!
//! Bilinen sınırlar (gizlenmez):
//! - Python'da yakalanmayan istisna (ör. `last_input_at` listeyse `TypeError`, `created` sayısal olmayan dizgeyse
//!   `ValueError`) sunucuda kesilmiş yanıt/500 verir; burada `Reply{status: 500, {"ok": false, "error": "internal error"}}`.
//! - K2 `agents.use` kapısı (çerezli insan, çok kullanıcı) bu crate'te DEĞİL: çağıran `dispatch_get`ten ÖNCE uygular.
//! - Günlük (`diag_log`) çağrıları [`AgentsEnv`] uygulamasındadır; planlayıcı yazmaz.

use cops_providers::pyjson::Py;
use cops_providers::real::agents::AgentRegistry;
use cops_providers::real::ledger;
use cops_providers::settings::Settings;
use cops_providers::{ucli, ChatTurn};
use cops_state::pycompat::strip;
use cops_state::{Json, Map};
use std::collections::HashSet;

pub mod ask;
pub mod lifecycle;
pub mod real_env;
pub mod real_ops;
pub mod start;
pub mod write;

pub use ask::Question;
pub use lifecycle::{Lifecycle, LifecycleEnv, Misses, ReapMode, ReapOutcome};
pub use start::{plan_start, ParentSession, StartFail, StartOps};
pub use write::{dispatch_post, fold_text, plan_send, plan_stop, AgentOps, StopErr};

/// `/api/agents/*` kapalıyken her uç.
pub const DISABLED: &str = "agents are disabled (settings ucli_agents=off)";
/// Kimlik yok ya da geçersiz (`web.py` GET dalı).
pub const BAD_TOKEN: &str = "missing or invalid token";
/// `web_agents._RECENT_INPUT_SECONDS`.
pub const RECENT_INPUT_SECONDS: f64 = 4.0;
/// `web_agents._MAX_ANSWER_CHARS`.
pub const MAX_ANSWER_CHARS: usize = 256 * 1024;
/// `web_agents._EFFORT_CHOICES`.
pub const EFFORT_CHOICES: [&str; 3] = ["low", "medium", "high"];

/// `web_agents.Caller`: `("human", "")` ya da `("agent", <üst oturum>)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    Human,
    Agent(String),
}

/// `web_agents.Reply`: gövde + durum kodu.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub body: Json,
    pub status: u16,
}

impl Reply {
    /// web.py `_json(obj, status)` gövdesi: `json.dumps(obj)` (ASCII kaçışlı, `", "`/`": "` ayırıcılı).
    pub fn body_bytes(&self) -> Vec<u8> {
        cops_ep_state::pyjson::dumps(&self.body).into_bytes()
    }
}

pub(crate) fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

/// `_err(msg, status)`.
pub(crate) fn err(msg: &str, status: u16) -> Reply {
    Reply {
        body: obj(vec![("ok", Json::Bool(false)), ("error", Json::from(msg))]),
        status,
    }
}

/// Python'da yakalanmayan istisna (sınıf adı) -> 500.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised(pub String);

pub(crate) fn raised(r: Raised) -> Reply {
    let _ = r.0;
    err("internal error", 500)
}

/// Planlayıcının dış dünyası (Python: modül işlevleri + `ops`). Her yöntem Python karşılığının "asla fırlatmaz"
/// sarmalını (`_running`, `_history`, `_status_file`, `_waiting_question`) kendisi uygular.
pub trait AgentsEnv {
    /// `load_settings()`.
    fn settings(&self) -> Settings;
    /// `ucli_agents.json` defteri (okuma: `get_child`, `is_live`).
    fn registry(&self) -> &AgentRegistry;
    /// `_running(ops)`: çalışan oturum adları (keşif hatasında boş).
    fn running(&self) -> HashSet<String>;
    /// `time.time()`.
    fn now(&self) -> f64;
    /// `uc.read_status_file(cwd, name)` (nesne değilse/okunamazsa None).
    fn status_file(&self, cwd: &str, name: &str) -> Option<Py>;
    /// `uc.read_chat_history(cwd, name) or []`.
    fn history(&self, cwd: &str, name: &str) -> Vec<ChatTurn>;
    /// `ucli_cost.log_path(name)` (`--usage-log` günlüğü).
    fn usage_log(&self, name: &str) -> String;
    /// `ucli_ask.pending(name)`.
    fn pending_question(&self, name: &str) -> Option<Question>;
    /// `ucli_provider._live_models()` (Evren canlı sohbet modelleri; boş kalamaz).
    fn live_models(&self) -> Vec<String>;
    /// `web_agents._start_block(service, model)`: boş = engel yok, aksi `startable:false` + `reason`.
    fn start_block(&self, settings: &Settings, service: &str, model: &str) -> Vec<(String, Json)>;
}

/// Planlayıcı bağlamı.
pub struct Ctx<'a> {
    pub env: &'a dyn AgentsEnv,
}

// -- kimlik -------------------------------------------------------------------------------------------------------

/// `_agents_caller` girdileri (HTTP katmanı doldurur).
#[derive(Debug, Clone, Copy, Default)]
pub struct Credentials<'a> {
    /// Çok kullanıcı: çerezli insan çözüldü (`has_authenticator() and _principal() is not None`).
    pub cookie_principal: bool,
    /// Panel token'ı geçerli (`_authorized()`).
    pub panel_token_ok: bool,
    /// Ham `Authorization` başlığı.
    pub authorization: Option<&'a str>,
}

/// `web.py _agents_caller`: panel token'ı/çerezli insan -> insan; `Bearer <ajan token'ı>` -> o token'ın ÜST oturumu
/// (YALNIZ Bearer; URL'de kabul yok); ikisi de değilse None (401).
pub fn resolve_caller(c: &Credentials<'_>, registry: &AgentRegistry) -> Option<Caller> {
    if c.cookie_principal || c.panel_token_ok {
        return Some(Caller::Human);
    }
    let auth = c.authorization.unwrap_or("");
    let token = auth.strip_prefix("Bearer ")?;
    registry.parent_for_token(strip(token)).map(Caller::Agent)
}

// -- yardımcılar --------------------------------------------------------------------------------------------------

/// `float(v or 0)`.
fn py_float(v: Option<&Py>) -> Result<f64, Raised> {
    let Some(v) = v.filter(|v| v.truthy()) else {
        return Ok(0.0);
    };
    match v {
        Py::Bool(_) => Ok(1.0),
        Py::Int(i) => Ok(*i as f64),
        Py::Float(f) => Ok(*f),
        Py::BigInt(s) => s.parse().map_err(|_| Raised("ValueError".into())),
        Py::Str(s) => strip(s).parse().map_err(|_| Raised("ValueError".into())),
        _ => Err(Raised("TypeError".into())),
    }
}

/// `str(rec.get(key) or "")`.
fn text_of(rec: &Py, key: &str) -> String {
    rec.get(key)
        .filter(|v| v.truthy())
        .map(Py::py_str)
        .unwrap_or_default()
}

fn role_is(t: &ChatTurn, role: &str) -> bool {
    t.role.as_str() == Some(role)
}

/// `_last_answer`: son kullanıcı turundan SONRAki son boş olmayan asistan metni (en çok [`MAX_ANSWER_CHARS`] karakter).
fn last_answer(turns: &[ChatTurn]) -> String {
    for t in turns.iter().rev() {
        if role_is(t, "assistant") {
            if let Some(text) = t.text.as_str().filter(|s| !strip(s).is_empty()) {
                return text.chars().take(MAX_ANSWER_CHARS).collect();
            }
        } else if role_is(t, "user") {
            break;
        }
    }
    String::new()
}

/// `_cost_usd`: `round(usage_cost_usd(log_path(name), "", write_mult=mult), 4)` (alt sınır; yalnız Claude günlüğü).
pub(crate) fn cost_usd(env: &dyn AgentsEnv, name: &str) -> f64 {
    let mult = cops_providers::cost::write_mult(&env.settings().ucli_cost_config());
    let total = ledger::scan_usage(env.usage_log(name), "", 0.0, mult).total;
    cops_providers::cost::py_round(total, 4)
}

/// `_state`: `stopped | busy | idle | waiting_input`.
pub(crate) fn state(
    env: &dyn AgentsEnv,
    rec: &Py,
    running: &HashSet<String>,
    name: &str,
    now: f64,
) -> Result<&'static str, Raised> {
    let live = env
        .registry()
        .is_live(rec, running, name, Some(now))
        .map_err(Raised)?;
    if !live {
        return Ok("stopped");
    }
    let cwd = text_of(rec, "cwd");
    let st = env.status_file(&cwd, name);
    let turns = env.history(&cwd, name);
    let busy = match &st {
        Some(st) => {
            let mut busy = cops_providers::ucli_status::status_is_busy(st);
            if !busy && now - py_float(rec.get("last_input_at"))? < RECENT_INPUT_SECONDS {
                busy = true;
            }
            busy
        }
        // durum dosyası yok (başlangıç ya da eski ikili): cevaplanmamış kullanıcı turu varsa meşgul
        None => {
            turns.is_empty() || role_is(&turns[turns.len() - 1], "user") || !running.contains(name)
        }
    };
    if env.pending_question(name).is_some() {
        return Ok("waiting_input");
    }
    Ok(if busy { "busy" } else { "idle" })
}

/// `_child_for`: çocuk kaydı ya da hata yanıtı. Kapsam: ajan yalnız kendi çocuğuna dokunur; başkasının çocuğu ile
/// olmayan çocuk AYNI 404 gövdesini verir (varlık sızmaz).
fn child_for(env: &dyn AgentsEnv, name: &str, caller: &Caller) -> Result<(String, Py), Reply> {
    let name = strip(name);
    if name.is_empty() {
        return Err(err("name required", 400));
    }
    let rec = env.registry().get_child(name);
    let foreign = match (&rec, caller) {
        (Some(rec), Caller::Agent(parent)) => rec.get("parent") != Some(&Py::Str(parent.clone())),
        _ => false,
    };
    match rec {
        Some(rec) if !foreign => Ok((name.to_string(), rec)),
        _ => Err(err("unknown agent", 404)),
    }
}

pub(crate) fn enabled(env: &dyn AgentsEnv) -> bool {
    env.settings().ucli_agents_enabled()
}

/// `_child_for(data.get("name"), caller)` (POST gövdesi): dize değilse/boşsa 400 `name required`.
pub(crate) fn child_for_py(
    env: &dyn AgentsEnv,
    name: Option<&Py>,
    caller: &Caller,
) -> Result<(String, Py), Reply> {
    match name {
        Some(Py::Str(s)) if !strip(s).is_empty() => child_for(env, s, caller),
        _ => Err(err("name required", 400)),
    }
}

// -- planlayıcılar ------------------------------------------------------------------------------------------------

/// `models_catalog` satırı (start_block hariç).
pub(crate) struct CatalogEntry {
    pub id: String,
    pub service: String,
    pub efforts: Vec<String>,
}

/// `models_catalog` (start_block'suz): Evren canlı modelleri + anahtarı girili hizmetlerin modelleri; anahtarsız hizmet
/// listelenmez; yinelenen model kimliğinde ilki.
pub(crate) fn catalog(env: &dyn AgentsEnv, settings: &Settings) -> Vec<CatalogEntry> {
    let mut out: Vec<CatalogEntry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for svc in settings.ucli_services() {
        let ids = if svc.id == "evren" {
            env.live_models()
        } else if !settings.byok_value("ucli", &svc.env).is_empty() {
            svc.models.clone()
        } else {
            continue;
        };
        for m in ids {
            if m.is_empty() || !seen.insert(m.clone()) {
                continue;
            }
            out.push(CatalogEntry {
                efforts: efforts_for(settings, &svc.id, &m),
                id: m,
                service: svc.id.clone(),
            });
        }
    }
    out
}

/// `GET /api/agents/models`: `{ok, models:[{id, service, efforts[, startable:false, reason]}]}`. Evren canlı modelleri +
/// anahtarı girili hizmetlerin modelleri (anahtarsız hizmet listelenmez); yinelenen model kimliğinde ilki.
pub fn plan_models(ctx: &Ctx<'_>) -> Reply {
    let env = ctx.env;
    let settings = env.settings();
    if !settings.ucli_agents_enabled() {
        return err(DISABLED, 403);
    }
    let mut out: Vec<Json> = Vec::new();
    for e in catalog(env, &settings) {
        let mut row = Map::new();
        row.insert("id".into(), Json::from(e.id.clone()));
        row.insert("service".into(), Json::from(e.service.clone()));
        row.insert(
            "efforts".into(),
            Json::Array(e.efforts.iter().cloned().map(Json::from).collect()),
        );
        for (k, v) in env.start_block(&settings, &e.service, &e.id) {
            row.insert(k, v);
        }
        out.push(Json::Object(row));
    }
    Reply {
        body: obj(vec![("ok", Json::Bool(true)), ("models", Json::Array(out))]),
        status: 200,
    }
}

/// `_efforts_for`: hizmet kuralındaki low|medium|high alt kümesi; boşsa ucli ön ayarları.
fn efforts_for(settings: &Settings, service: &str, model: &str) -> Vec<String> {
    let rule = if service == "evren" {
        None
    } else {
        settings.ucli_effort_levels_for(service, model)
    };
    let got: Vec<String> = rule
        .unwrap_or_default()
        .into_iter()
        .filter(|x| EFFORT_CHOICES.contains(&x.as_str()))
        .collect();
    if got.is_empty() {
        ucli::EFFORT_LEVELS
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    } else {
        got
    }
}

/// `GET /api/agents/status?name=`: `{ok, state, cost_usd, turns[, question{header<=200, question<=2000}]}`.
pub fn plan_status(ctx: &Ctx<'_>, caller: &Caller, name: &str) -> Reply {
    let env = ctx.env;
    if !enabled(env) {
        return err(DISABLED, 403);
    }
    status_inner(env, caller, name).unwrap_or_else(raised)
}

fn status_inner(env: &dyn AgentsEnv, caller: &Caller, name: &str) -> Result<Reply, Raised> {
    let (name, rec) = match child_for(env, name, caller) {
        Ok(x) => x,
        Err(reply) => return Ok(reply),
    };
    let running = env.running();
    let state = state(env, &rec, &running, &name, env.now())?;
    let cwd = text_of(&rec, "cwd");
    let st = env.status_file(&cwd, &name);
    let turns = match st.as_ref().and_then(|s| s.get("turns")) {
        Some(Py::Int(i)) => Json::Int(*i),
        Some(Py::BigInt(s)) => Json::BigInt(s.clone()),
        _ => Json::Int(
            env.history(&cwd, &name)
                .iter()
                .filter(|t| role_is(t, "user"))
                .count() as i64,
        ),
    };
    let mut pairs = vec![
        ("ok", Json::Bool(true)),
        ("state", Json::from(state)),
        ("cost_usd", Json::Float(cost_usd(env, &name))),
        ("turns", turns),
    ];
    if state == "waiting_input" {
        let q = env.pending_question(&name).unwrap_or(Question {
            header: String::new(),
            question: String::new(),
        });
        pairs.push((
            "question",
            obj(vec![
                (
                    "header",
                    Json::from(q.header.chars().take(200).collect::<String>()),
                ),
                (
                    "question",
                    Json::from(q.question.chars().take(2000).collect::<String>()),
                ),
            ]),
        ));
    }
    Ok(Reply {
        body: obj(pairs),
        status: 200,
    })
}

/// `GET /api/agents/result?name=`: `{ok, state, answer}`; `answer` son kullanıcı turundan SONRAki son boş olmayan
/// asistan metni (en çok 256 KiB karakter), yoksa `""` (eski cevap yeni turun cevabı sanılmaz).
pub fn plan_result(ctx: &Ctx<'_>, caller: &Caller, name: &str) -> Reply {
    let env = ctx.env;
    if !enabled(env) {
        return err(DISABLED, 403);
    }
    result_inner(env, caller, name).unwrap_or_else(raised)
}

fn result_inner(env: &dyn AgentsEnv, caller: &Caller, name: &str) -> Result<Reply, Raised> {
    let (name, rec) = match child_for(env, name, caller) {
        Ok(x) => x,
        Err(reply) => return Ok(reply),
    };
    let running = env.running();
    let state = state(env, &rec, &running, &name, env.now())?;
    let answer = last_answer(&env.history(&text_of(&rec, "cwd"), &name));
    Ok(Reply {
        body: obj(vec![
            ("ok", Json::Bool(true)),
            ("state", Json::from(state)),
            ("answer", Json::from(answer)),
        ]),
        status: 200,
    })
}

/// web.py `do_GET` `/api/agents/*` dalı + `web_agents.handle_get`: kimlik yoksa 401; ayar kapalıysa 403; üç okuma
/// ucu dışındaki yol 404 `not found`. `raw_query` = `?` sonrası ham sorgu (Python `parse_qs`: ilk dolu `name`).
pub fn dispatch_get(ctx: &Ctx<'_>, path: &str, raw_query: &str, caller: Option<Caller>) -> Reply {
    let Some(caller) = caller else {
        return err(BAD_TOKEN, 401);
    };
    if !enabled(ctx.env) {
        return err(DISABLED, 403);
    }
    let name = cops_auth::query_param(raw_query, "name").unwrap_or_default();
    match path {
        "/api/agents/models" => plan_models(ctx),
        "/api/agents/status" => plan_status(ctx, &caller, &name),
        "/api/agents/result" => plan_result(ctx, &caller, &name),
        _ => err("not found", 404),
    }
}
