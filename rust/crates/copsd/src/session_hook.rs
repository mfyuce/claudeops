//! C5b (açılış: `POST /api/start`, `/api/new-chat`, `/api/adopt`) ve C5c (kapatma: `POST /api/stop` yalnız `force`/`exact` kolu)
//! Rust'ta (`cops-ep-session` planlayıcı + uygulayıcı, `docs/rs-ep-session.md` §11). Her iki dilim ayrı etkinleştirme dosyasıyla
//! AÇILIR ([`OPEN_ACTIVATION_FILE`], [`CLOSE_ACTIVATION_FILE`]; açılışta bakılır, varsayılan KAPALI), yalnız tek kullanıcıda ve
//! `--dist`/`HOME` varken. Geri dönüş: `front_force_proxy` dosyasına yolları yaz + SIGHUP (istek tümüyle Python'a gider).
//!
//! Öldürme YALNIZ `cops_ep_session::kill::kill_session_and_parent` (Python `kill.py` / `kill_session_and_parent` eşdeğeri:
//! SIGTERM, 10 sn, SIGKILL; tmux `kill-session -t =<tam ad>`); `pkill` ve süreç ağacı YOK. Hedef kilit İÇİNDE yeniden çözülür
//! (`_recheck_targets`); belirsizlikte ve (`exact` iken) tam ad yoksa HİÇBİR şey ölmez.
//!
//! Python'a BIRAKILANLAR (gövde aynen, yan etki yapılmadan ÖNCE karar verilir):
//! - uzak `host` (Python ya da B3a vekili),
//! - `/api/stop` `ho:true` (devir + kapat arka plan işi) ve ne `force:true` ne `exact:true` olan düz kol
//!   (`web_steward.human_stop_with_ho`: değnekçi devir kuralı Python'da),
//! - ucli açılışı (maliyet payı `ucli_cost._RESERVED` süreç başına: iki defter tavanı aşabilir; `fresh` arşivi, `_with_ucli_error`),
//! - dolu `cli_opts` (sağlayıcı doğrulaması `validate_cli_opts` Rust'ta yok),
//! - ucli alt ajan ilişkisi olan oturumun durdurulması (`web_agents.parent_closed`: çocukları durdurur, token'ı iptal eder;
//!   Rust'ta yok). İlişki yoksa Python `parent_closed` da no-op'tur, burada no-op bağlanır.
//!
//! Bilinen farklar (canlıya almadan önce, §11): Python `start_begin/end`, `stop_begin/end` tanılama olayları yok; enterprise K14
//! (`attach_mcp_to_sessions`, ör. `notes`) oturum MCP'si Rust spawn'ına BAĞLI DEĞİL (copsd-ent bağlamadan `front_session_open`
//! açılmamalı); new-chat ad kilidi süreç içi (Python `_NEW_CHAT_NAME_LOCK` gibi; iki süreç aynı gün aynı öneki üretirse yarış).
use crate::routes::RouteCtx;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_session::handover_apply::COMPACT_TIMEOUT_SECONDS;
use cops_ep_session::{
    Asked, Ctx, DiagEnv, Host, Proc, ResumeEnv, Resumed, SaveEnv, Saved, SavedAt,
};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::real::scan::scan_config;
use cops_providers::{claude_defaults, tui, Live};
use cops_proxy::gate::{BodyError, RouteEvent, RouteHook, RouteRequest, RouteResponse, WakeSink};
#[cfg(test)]
use cops_session_svc::{agent_related, has_cli_opts, local_today, stripped};
use cops_session_svc::{handover_io, is_true, Kind, SessionSvc};
pub use cops_session_svc::{
    ADOPT_PATH, CLOSE_PATH, COMPACT_PATH, HANDOVER_PATH, LIVE_EFFORT_PATH, LIVE_MODEL_PATH,
    NEW_CHAT_PATH, REACTIVATE_PATH, RETIRE_PATH, START_PATH, STOP_PATH,
};
use cops_state::{pycompat, Json, StateDir, StateDocs};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Durum dizininde bu dosya varsa C5b uçları (start/new-chat/adopt) Rust'ta.
pub const OPEN_ACTIVATION_FILE: &str = "front_session_open";
/// Durum dizininde bu dosya varsa C5c `/api/stop` (`force`/`exact` kolu) Rust'ta.
pub const CLOSE_ACTIVATION_FILE: &str = "front_session_close";
/// Durum dizininde bu dosya varsa `POST /api/retire|close` (süreç kolu dahil) ve `/api/reactivate` Rust'ta (`front_session_lifecycle`).
/// `reactivate` oturum AÇAR: K14 oturum MCP'si Rust'ta kurulamıyorsa o uç Python'da kalır.
pub const LIFECYCLE_ACTIVATION_FILE: &str = "front_session_lifecycle";
/// Durum dizininde bu dosya varsa `POST /api/handover` ve `/api/compact` (canlı oturuma devir mesajı / `/compact` yazar) Rust'ta.
pub const HANDOVER_ACTIVATION_FILE: &str = "front_session_handover";
/// Durum dizininde bu dosya varsa `POST /api/live-model` ve `/api/live-effort` (transkriptten salt okuma) Rust'ta.
pub const LIVE_ACTIVATION_FILE: &str = "front_session_live";
/// Durum dizininde bu dosya varsa `POST /api/session/lock|unlock|activate` (kendi grafik oturumumuz, `loginctl`) Rust'ta.
pub const GRAPHICAL_ACTIVATION_FILE: &str = "front_session_graphical";
/// Durum dizininde bu dosya varsa `POST /api/layout` (pencere yerleştirme: xdotool/wmctrl/xrandr) Rust'ta.
pub const LAYOUT_ACTIVATION_FILE: &str = "front_session_layout";
pub const LAYOUT_PATH: &str = "/api/layout";
pub const SESSION_LOCK_PATH: &str = "/api/session/lock";
pub const SESSION_UNLOCK_PATH: &str = "/api/session/unlock";
pub const SESSION_ACTIVATE_PATH: &str = "/api/session/activate";
/// Durum dizininde bu dosya varsa `POST /api/snapshot/resume` (W99) Rust'ta ([`SnapshotResumeHook`]).
pub const RESUME_ACTIVATION_FILE: &str = "front_snapshot_resume";
pub const RESUME_PATH: &str = "/api/snapshot/resume";
/// Durum dizininde bu dosya varsa `POST /api/snapshot/save` (W92) Rust'ta ([`SnapshotSaveHook`]).
pub const SAVE_ACTIVATION_FILE: &str = "front_snapshot_save";
pub const SAVE_PATH: &str = "/api/snapshot/save";
/// Durum dizininde bu dosya varsa `POST /api/diag/ask` (W76) Rust'ta ([`DiagAskHook`]).
pub const DIAG_ASK_ACTIVATION_FILE: &str = "front_diag_ask";
pub const DIAG_ASK_PATH: &str = "/api/diag/ask";
/// web.py `MAX_JSON_BODY_BYTES`.
pub const MAX_JSON_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Bir rota isteğindeki `cops-tmux` çağrıları için pay (her biri en çok [`cops_tmux::DEFAULT_TIMEOUT`]). En kötü devir:
/// iki canlı geçiş (~8'er), mesaj gönderimi (~4), `submit_pending` (~8), başıboş diyalog (~6) = ~34.
const TMUX_CALL_BUDGET: u32 = 40;
/// Süreç taraması, transkript ve durum belgesi okuma/yazma payı.
const SCAN_MARGIN: Duration = Duration::from_secs(60);

/// [`SessionHook`] ve [`DiagAskHook`] rota süre sınırı: vekilin varsayılanı ([`cops_proxy::gate::ROUTE_TIMEOUT`], 60 sn)
/// işi süren isteği 503 ile kesiyordu (`spawn_blocking` durmaz, yeniden deneyen istemci mesajı ikinci kez yazdırır).
/// Python'da sınır yok. En uzun kol devir: `claude_defaults.lock` 300 + `/model` 20 + `/effort` 8 + başıboş diyalog 6 +
/// `submit_pending` 4 + tmux 40×5 = 200 + tarama 60 = 598 sn. Diğerleri bunun altında: compact 180 + 2; açılış
/// (`guard.lock` 60 + güven diyaloğu 20 + süreç 25 + erken ölüm 10, diag ask'ta +30); kapatma (kilit 60 + süreç başına 12).
/// Kanca tek nesne olduğundan sınır tüm yollarına uygulanır.
const SESSION_TIMEOUT: Duration = Duration::from_secs(
    claude_defaults::LOCK_TIMEOUT.as_secs()
        + tui::MODEL_SWITCH_TIMEOUT_SECONDS as u64
        + tui::EFFORT_SWITCH_TIMEOUT_SECONDS as u64
        + tui::STRAY_DIALOG_TIMEOUT_SECONDS as u64
        + (handover_io::SUBMIT_TRIES as u64 + 1) * handover_io::SUBMIT_WAIT as u64
        + TMUX_CALL_BUDGET as u64 * cops_tmux::DEFAULT_TIMEOUT.as_secs()
        + SCAN_MARGIN.as_secs(),
);
const _: () = assert!(SESSION_TIMEOUT.as_secs() == 598);
const _: () = assert!(SESSION_TIMEOUT.as_secs() > COMPACT_TIMEOUT_SECONDS as u64 + 60);

pub struct SessionHook {
    inner: Arc<Inner>,
    open: bool,
    close: bool,
    /// retire/close ([`LIFECYCLE_ACTIVATION_FILE`]).
    lifecycle: bool,
    /// handover + compact ([`HANDOVER_ACTIVATION_FILE`]).
    handover: bool,
    /// live-model + live-effort ([`LIVE_ACTIVATION_FILE`]).
    live: bool,
    /// session/lock|unlock|activate ([`GRAPHICAL_ACTIVATION_FILE`]).
    graphical: bool,
    /// `POST /api/layout` ([`LAYOUT_ACTIVATION_FILE`]).
    layout: bool,
    /// reactivate (lifecycle anahtarı VE oturum açılabiliyor).
    reactivate: bool,
    /// W99 snapshot resume (kendi etkinleştirme dosyası; açılış ön koşulları [`open_enabled`] ile aynı).
    resume: bool,
    /// W92 snapshot save (kendi etkinleştirme dosyası; oturum AÇMAZ: K14 oturum MCP'si kuralı geçerli değil).
    save: bool,
    /// W76 diag ask (kendi etkinleştirme dosyası; oturum AÇAR: K14 kuralı geçerli).
    diag_ask: bool,
}

struct Inner {
    /// Ortak oturum çekirdeği (`cops-session-svc`): spawn çalışma zamanı, durum belgeleri, tmux, ad kilidi, K14 MCP fabrikası.
    svc: Arc<SessionSvc>,
    wake: Arc<dyn WakeSink>,
    /// Süreç açılış anı (`/api/diag/ask` istemindeki "web sunucu uptime"; Python `_WEB_PROC_START_MONO`).
    started: std::time::Instant,
}

impl std::ops::Deref for Inner {
    type Target = SessionSvc;
    fn deref(&self) -> &SessionSvc {
        &self.svc
    }
}

/// C5b etkin mi: etkinleştirme dosyası var VE eklenti MCP'si Rust'ta kurulabiliyor (`block` = kurulamama nedeni).
fn open_enabled(state_dir: &Path, block: Option<&str>) -> bool {
    if !state_dir.join(OPEN_ACTIVATION_FILE).is_file() {
        return false;
    }
    if let Some(why) = block {
        eprintln!("copsd: /api/start|new-chat|adopt Python'da: oturum MCP'si (K14) Rust'ta kurulamadı: {why}");
        return false;
    }
    true
}

/// W99 etkin mi: etkinleştirme dosyası var VE eklenti MCP'si Rust'ta kurulabiliyor (resume oturum AÇAR: K14 kuralı aynı).
fn resume_enabled(state_dir: &Path, block: Option<&str>) -> bool {
    if !state_dir.join(RESUME_ACTIVATION_FILE).is_file() {
        return false;
    }
    if let Some(why) = block {
        eprintln!(
            "copsd: /api/snapshot/resume Python'da: oturum MCP'si (K14) Rust'ta kurulamadı: {why}"
        );
        return false;
    }
    true
}

/// W76 etkin mi: etkinleştirme dosyası var VE eklenti MCP'si Rust'ta kurulabiliyor (diag ask oturum AÇAR: K14 kuralı aynı).
fn diag_ask_enabled(state_dir: &Path, block: Option<&str>) -> bool {
    if !state_dir.join(DIAG_ASK_ACTIVATION_FILE).is_file() {
        return false;
    }
    if let Some(why) = block {
        eprintln!("copsd: /api/diag/ask Python'da: oturum MCP'si (K14) Rust'ta kurulamadı: {why}");
        return false;
    }
    true
}

/// `Paths` (durum dizini, HOME, depo kökü): `--dist` `py/webui/dist` biçiminde ve HOME dolu olmalı. `build_session_svc` ve
/// `ucli_hook` paylaşır.
pub(crate) fn paths_of(ctx: &RouteCtx) -> Result<cops_providers::Paths, &'static str> {
    let (Some(w), Some(home)) = (
        &ctx.status,
        ctx.env.home.as_deref().filter(|h| !h.is_empty()),
    ) else {
        return Err("--dist ya da HOME yok");
    };
    let Some(repo) = w
        .dist
        .ends_with("py/webui/dist")
        .then(|| w.dist.ancestors().nth(3))
        .flatten()
        .and_then(|r| std::path::absolute(r).ok())
        .and_then(|r| r.to_str().map(String::from))
    else {
        return Err("--dist `py/webui/dist` değil");
    };
    let Some(state) = ctx.state_dir.to_str() else {
        return Err("durum dizini UTF-8 değil");
    };
    Ok(cops_providers::Paths {
        claudeops_dir: state.to_string(),
        home: home.to_string(),
        repo_dir: repo,
    })
}

/// YAZILABİLİR durum belgeleri (`RouteCtx::state` salt okumadır).
pub(crate) fn writable_docs(ctx: &RouteCtx) -> StateDocs {
    let explicit = ctx.db != StateDir::at(&ctx.state_dir).db();
    let d = StateDocs::new(StateDir::at(&ctx.state_dir))
        .with_logger(|m| eprintln!("copsd: statedocs {m}"));
    if explicit {
        d.with_db_path(&ctx.db)
    } else {
        d
    }
}

/// Süreç başına tek [`SessionSvc`] ([`RouteCtx::shared_session_svc`]; `session_hook` ve `ho_stop` paylaşır). `Err` = kurulamama nedeni.
pub(crate) fn build_session_svc(ctx: &RouteCtx) -> Result<SessionSvc, &'static str> {
    let paths = paths_of(ctx)?;
    let w = ctx.status.as_ref().ok_or("--dist ya da HOME yok")?;
    let docs = Arc::new(writable_docs(ctx));
    // `python`: yalnız SearXNG ayrık kurulumu (ucli) kullanır; ucli açılışı Python'a bırakıldığından koşmaz.
    // Tanı günlüğü: `db`/`dual` kipinde Python `diag_log` gibi DB `log` akışına da aynalanır (`files` kipinde ayna no-op).
    let store = StateDocStore::new(docs.clone());
    let diag = cops_providers::real::diaglog::DiagLog::from_env(&paths, &w.env);
    let diag = {
        let mirror = store.diag_mirror(diag.path().to_string());
        diag.with_mirror(mirror)
    };
    let mut parts = RuntimeParts::new(paths, w.env.clone(), "python3", Arc::new(store));
    parts.diag = Some(diag);
    let rt = SpawnRuntime::build(parts);
    Ok(SessionSvc {
        rt,
        docs,
        tmux: ctx.tmux.clone(),
        state_dir: ctx.state_dir.clone(),
        new_chat: Mutex::new(()),
        session_mcp: ctx.session_mcp.clone(),
    })
}

impl SessionHook {
    /// `None` = hiçbir uç kaydedilmemeli (iki dosya da yok ya da ön koşul eksik; neden stderr'e).
    pub fn new(ctx: &RouteCtx) -> Option<SessionHook> {
        let open = open_enabled(&ctx.state_dir, ctx.session_open_block.as_deref());
        let close = ctx.state_dir.join(CLOSE_ACTIVATION_FILE).is_file();
        let lifecycle = ctx.state_dir.join(LIFECYCLE_ACTIVATION_FILE).is_file();
        let handover = ctx.state_dir.join(HANDOVER_ACTIVATION_FILE).is_file();
        let live = ctx.state_dir.join(LIVE_ACTIVATION_FILE).is_file();
        let graphical = ctx.state_dir.join(GRAPHICAL_ACTIVATION_FILE).is_file();
        let layout = ctx.state_dir.join(LAYOUT_ACTIVATION_FILE).is_file();
        let reactivate = lifecycle && ctx.session_open_block.is_none();
        let resume = resume_enabled(&ctx.state_dir, ctx.session_open_block.as_deref());
        let save = ctx.state_dir.join(SAVE_ACTIVATION_FILE).is_file();
        let diag_ask = diag_ask_enabled(&ctx.state_dir, ctx.session_open_block.as_deref());
        if !open
            && !close
            && !lifecycle
            && !handover
            && !live
            && !graphical
            && !layout
            && !resume
            && !save
            && !diag_ask
        {
            return None;
        }
        let refuse = |why: &str| {
            eprintln!("copsd: /api/start|new-chat|adopt|stop Python'da: {why}");
            None
        };
        if ctx.multi_user {
            return refuse("yerel uç yetki kancası takılı");
        }
        let svc = match ctx.shared_session_svc() {
            Ok(svc) => svc,
            Err(why) => return refuse(why),
        };
        Some(SessionHook {
            inner: Arc::new(Inner {
                svc,
                wake: ctx.wake.clone(),
                started: std::time::Instant::now(),
            }),
            open,
            close,
            lifecycle,
            handover,
            live,
            graphical,
            layout,
            reactivate,
            resume,
            save,
            diag_ask,
        })
    }

    /// W76 kancası (`POST /api/diag/ask`); etkin değilse `None`. Oturum kancasının `Inner`ını paylaşır.
    pub fn diag_ask_hook(&self) -> Option<DiagAskHook> {
        self.diag_ask.then(|| DiagAskHook {
            inner: self.inner.clone(),
        })
    }

    /// W92 kancası (`POST /api/snapshot/save`); etkin değilse `None`. Oturum kancasının `Inner`ını paylaşır.
    pub fn save_hook(&self) -> Option<SnapshotSaveHook> {
        self.save.then(|| SnapshotSaveHook {
            inner: self.inner.clone(),
        })
    }

    /// W99 kancası (`POST /api/snapshot/resume`); etkin değilse `None`. Oturum kancasının `Inner`ını paylaşır.
    pub fn resume_hook(&self) -> Option<SnapshotResumeHook> {
        self.resume.then(|| SnapshotResumeHook {
            inner: self.inner.clone(),
        })
    }

    /// Kaydedilecek yollar.
    pub fn paths(&self) -> Vec<&'static str> {
        let mut v = vec![];
        if self.open {
            v.extend([START_PATH, NEW_CHAT_PATH, ADOPT_PATH]);
        }
        if self.close {
            v.push(STOP_PATH);
        }
        if self.lifecycle {
            v.extend([RETIRE_PATH, CLOSE_PATH]);
        }
        if self.reactivate {
            v.push(REACTIVATE_PATH);
        }
        if self.handover {
            v.extend([HANDOVER_PATH, COMPACT_PATH]);
        }
        if self.live {
            v.extend([LIVE_MODEL_PATH, LIVE_EFFORT_PATH]);
        }
        if self.graphical {
            v.extend([
                SESSION_LOCK_PATH,
                SESSION_UNLOCK_PATH,
                SESSION_ACTIVATE_PATH,
            ]);
        }
        if self.layout {
            v.push(LAYOUT_PATH);
        }
        v
    }

    fn serves(&self, k: Kind) -> bool {
        match k {
            Kind::Stop => self.close,
            Kind::Retire | Kind::Close => self.lifecycle,
            Kind::Reactivate => self.reactivate,
            Kind::Handover | Kind::Compact => self.handover,
            Kind::LiveModel | Kind::LiveEffort => self.live,
            _ => self.open,
        }
    }
}

pub(crate) fn json_reply(status: u16, body: &Json) -> RouteResponse {
    let mut r = cops_ep_state::json_response(body);
    r.status = status;
    r
}

fn fail(status: u16, msg: &str) -> RouteResponse {
    let mut m = cops_state::Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::from(msg.to_string()));
    json_reply(status, &Json::Object(m))
}

/// `_host_from_body` yerel mi (registry_hook ile aynı).
pub(crate) fn local_host(body: &Json) -> bool {
    let h = match body.get("host") {
        None => return true,
        Some(v) if !v.truthy() => return true,
        Some(Json::Str(s)) => s.clone(),
        Some(v) => pycompat::repr(v),
    };
    let h = pycompat::strip(&h);
    h.is_empty() || h == "local"
}

/// Python `do_POST` gövde ayrıştırması: `Err(Some(yanıt))` = 400 (Python'un verdiği gövde), `Err(None)` = Python'a bırak.
fn parse_json_body<B: AsRef<[u8]>>(
    body: Result<B, BodyError>,
) -> Result<Json, Option<RouteResponse>> {
    let bytes = match body {
        Ok(b) => b,
        Err(BodyError::TooLarge) => {
            return Err(Some(fail(
                400,
                "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body",
            )))
        }
        Err(_) => return Err(None),
    };
    let text = std::str::from_utf8(bytes.as_ref()).ok();
    let text = text.map(|t| if t.trim().is_empty() { "{}" } else { t });
    let Some(parsed) = text.and_then(|t| Json::parse(t).ok()) else {
        return Err(Some(fail(400, "geçersiz JSON / invalid JSON")));
    };
    if !matches!(parsed, Json::Object(_)) {
        return Err(Some(fail(
            400,
            "JSON gövde bir nesne olmalı / JSON body must be an object",
        )));
    }
    Ok(parsed)
}

impl RouteHook for SessionHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST"
            && (Kind::of(&view.path).is_some_and(|k| self.serves(k))
                || (self.graphical && is_graphical_path(&view.path))
                || (self.layout && view.path == LAYOUT_PATH)))
            .then_some(MAX_JSON_BODY_BYTES)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        // `may_pass_body` açık: vekil `handle_or_pass_body` çağırır; buraya gelinmez.
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            if self.layout && req.view.path == LAYOUT_PATH {
                let parsed = match parse_json_body(req.body) {
                    Ok(p) => p,
                    Err(r) => return r,
                };
                if !local_host(&parsed) {
                    return None; // `/api/layout` host-routed: uzak host Python'da
                }
                let inner = self.inner.clone();
                return tokio::task::spawn_blocking(move || layout_run(&inner, &parsed))
                    .await
                    .ok()
                    .map(|j| json_reply(200, &j));
            }
            if self.graphical && is_graphical_path(&req.view.path) {
                let view = req.view;
                let parsed = match parse_json_body(req.body) {
                    Ok(p) => p,
                    Err(r) => return r,
                };
                let inner = self.inner.clone();
                return tokio::task::spawn_blocking(move || graphical_run(&inner, &view, &parsed))
                    .await
                    .ok()
                    .flatten()
                    .flatten();
            }
            let kind = Kind::of(&req.view.path)?;
            let parsed = match parse_json_body(req.body) {
                Ok(p) => p,
                Err(r) => return r,
            };
            // Python sırası: `ho:true` dalı host yönlendirmesinden ÖNCE; ikisi de Python'da.
            if kind == Kind::Stop && is_true(&parsed, "ho") {
                return None;
            }
            if !local_host(&parsed) {
                return None;
            }
            let inner = self.inner.clone();
            let (status, body) = tokio::task::spawn_blocking(move || inner.run(kind, &parsed))
                .await
                .ok()??;
            if body.get("ok").is_some_and(Json::truthy) {
                self.inner.wake.wake();
            }
            Some(json_reply(status, &body))
        })
    }

    fn timeout(&self) -> Duration {
        SESSION_TIMEOUT
    }

    fn event_for(&self, view: &RequestView, _resp: &RouteResponse) -> Option<RouteEvent> {
        let ev = match view.path.as_str() {
            NEW_CHAT_PATH => "created",
            STOP_PATH | CLOSE_PATH => "closed",
            RETIRE_PATH => "retired",
            REACTIVATE_PATH => "reactivated",
            ADOPT_PATH => "adopted",
            _ => return None,
        };
        Some(RouteEvent {
            name: ev.into(),
            payload: serde_json::json!({"path": view.path}),
        })
    }
}

/// `POST /api/layout` gövdesi (Python `do_POST`: `pin` str, `groups` liste, `claude_only` varsayılan True, `dry_run` varsayılan False).
/// `claude_only` iken bilinen adlar = `find_sessions` adları ∪ `running_mirrors` anahtarları (Python `set(mirrors.running_mirrors())`
/// de anahtarları olduğu gibi katar).
fn layout_run(inner: &Inner, body: &Json) -> Json {
    let lang = if body.get("lang").and_then(Json::as_str) == Some("en") {
        "en"
    } else {
        "tr"
    };
    let pin = body.get("pin").map_or(String::new(), pycompat::str_of);
    let groups: Vec<String> = match body.get("groups") {
        None => Vec::new(),
        Some(Json::Array(a)) => a.iter().map(pycompat::str_of).collect(),
        Some(other) => vec![pycompat::str_of(other)],
    };
    let claude_only = body.get("claude_only").map(Json::truthy).unwrap_or(true);
    let dry_run = body.get("dry_run").is_some_and(Json::truthy);
    let settings = std::fs::read_to_string(inner.rt.paths().settings_json())
        .ok()
        .and_then(|t| Json::parse(&t).ok())
        .filter(|j| matches!(j, Json::Object(_)))
        .unwrap_or_else(|| Json::Object(cops_state::Map::new()));
    let mut known: Vec<String> = Vec::new();
    if claude_only {
        let scfg = scan_config(inner.rt.paths());
        let scan = cops_procscan::find_sessions(&scfg, cops_procscan::CpuMode::Skip);
        known.extend(scan.sessions.into_iter().map(|s| s.name));
        known.extend(cops_procscan::mirrors::running_mirrors(&scfg).into_keys());
    }
    let cfg = cops_ep_session::layout::LayoutCfg {
        settings: &settings,
        known_names: &known,
    };
    cops_ep_session::layout::run_layout(
        &crate::layout_env::RealLayoutEnv,
        &cfg,
        &pin,
        &groups,
        claude_only,
        None,
        dry_run,
        lang,
    )
}

fn is_graphical_path(p: &str) -> bool {
    matches!(
        p,
        SESSION_LOCK_PATH | SESSION_UNLOCK_PATH | SESSION_ACTIVATE_PATH
    )
}

/// Günlük alanı için `Json` -> `serde_json` (yalnız `res.get(..)` türleri: bool/str/null).
fn log_val(j: Option<&Json>) -> serde_json::Value {
    match j {
        Some(Json::Bool(b)) => serde_json::Value::Bool(*b),
        Some(Json::Str(s)) => serde_json::Value::String(s.clone()),
        _ => serde_json::Value::Null,
    }
}

/// `web._session_lock` + `/api/session/activate` gövdesi. `None` = Python'a bırak (uzak host: yalnız `activate` host-routed).
fn graphical_run(inner: &Inner, view: &RequestView, body: &Json) -> Option<Option<RouteResponse>> {
    let env = cops_ep_session::graphical::RealEnv::default();
    let user = cops_ep_session::graphical::current_user();
    let settings = std::fs::read_to_string(inner.rt.paths().settings_json())
        .ok()
        .and_then(|t| Json::parse(&t).ok())
        .filter(|j| matches!(j, Json::Object(_)))
        .unwrap_or_else(|| Json::Object(cops_state::Map::new()));
    let cfg = cops_ep_session::graphical::Cfg {
        user: &user,
        auto: cops_ep_session::graphical::auto_activate_enabled(&settings),
        unlock_enabled: cops_ep_session::graphical::unlock_enabled(&settings),
    };
    let diag = &inner.rt.diag;
    let local = local_host(body);
    if view.path == SESSION_ACTIVATE_PATH {
        if !local {
            return Some(None); // `host` alanı Python'da uzağa yönlenir (HOST_ROUTED_PATHS)
        }
        let confirm = body.get("confirm").is_some_and(Json::truthy);
        let res = cops_ep_session::graphical::activate(&env, &cfg, confirm);
        diag.log(
            "session_activate",
            &[
                ("ok", log_val(res.get("ok"))),
                ("already", log_val(res.get("already"))),
                ("need_confirm", log_val(res.get("need_confirm"))),
                ("active_user", log_val(res.get("active_user"))),
                ("confirm", serde_json::Value::Bool(confirm)),
            ],
        );
        return Some(Some(json_reply(200, &res)));
    }
    let action = if view.path == SESSION_LOCK_PATH {
        "lock"
    } else {
        "unlock"
    };
    // "Yalnız insan" denetimi DEĞİL: `actor` (yoksa "human") ve `confirm` çağıranın beyanıdır; panel token'ını tutan herkes
    // kilidi açabilir. Günlükteki `actor` doğrulanmış kimlik değildir.
    let actor = match body.get("actor") {
        Some(v) if v.truthy() => match v {
            Json::Str(s) => pycompat::strip(s).to_string(),
            other => pycompat::strip(&pycompat::repr(other)).to_string(),
        },
        _ => String::new(),
    };
    let actor = if actor.is_empty() {
        "human".to_string()
    } else {
        actor
    };
    let ip = view.client_ip.to_string();
    if !local {
        return Some(Some(fail(400, "local_only")));
    }
    let agent_token = view
        .header("authorization")
        .and_then(|a| a.strip_prefix("Bearer "))
        .map(|t| t.trim().to_string())
        .is_some_and(|t| {
            cops_providers::real::agents::AgentRegistry::new(inner.rt.paths())
                .parent_for_token(&t)
                .is_some()
        });
    if actor != "human" || agent_token {
        diag.log(
            "session_lock_refused",
            &[
                ("action", serde_json::Value::String(action.into())),
                ("actor", serde_json::Value::String(actor)),
                ("ip", serde_json::Value::String(ip)),
            ],
        );
        return Some(Some(fail(403, "human_only")));
    }
    let confirm = body.get("confirm").is_some_and(Json::truthy);
    let res = cops_ep_session::graphical::set_lock(&env, &cfg, action, confirm, 2.0);
    let origin: String = view
        .header("origin")
        .unwrap_or("")
        .chars()
        .take(80)
        .collect();
    diag.log(
        "session_lock",
        &[
            ("action", serde_json::Value::String(action.into())),
            ("actor", serde_json::Value::String("human".into())),
            ("ip", serde_json::Value::String(ip)),
            ("ok", log_val(res.get("ok"))),
            ("already", log_val(res.get("already"))),
            ("need_confirm", log_val(res.get("need_confirm"))),
            ("error", log_val(res.get("error"))),
            ("origin", serde_json::Value::String(origin)),
        ],
    );
    let status = if res.get("error").and_then(Json::as_str) == Some("unlock_disabled") {
        403
    } else {
        200
    };
    Some(Some(json_reply(status, &res)))
}

/// Gerçek [`ResumeEnv`]: her adım `Inner::with_ctx` ile TAZE taramayla kurulur.
struct RealResume<'a> {
    inner: &'a Inner,
    lang: &'a str,
}

impl ResumeEnv for RealResume<'_> {
    fn docs(&self) -> &StateDocs {
        &self.inner.docs
    }
    fn lang(&self) -> &str {
        self.lang
    }
    fn scan(&self) -> Vec<Proc> {
        let mut out = Vec::new();
        self.inner
            .with_ctx(self.lang, &mut |ctx, _| out = ctx.running.to_vec());
        out
    }
    fn default_model(&self, cli: &str) -> String {
        let mut out = String::new();
        self.inner
            .with_ctx(self.lang, &mut |ctx, _| out = (ctx.default_model)(cli));
        out
    }
    fn with_start(&self, f: &mut dyn FnMut(&Ctx, &dyn Host)) {
        self.inner
            .with_ctx(self.lang, &mut |ctx, host| f(ctx, host));
    }
}

/// `POST /api/snapshot/resume` (W99, `docs/rs-ep-session.md` §13). Ayrı kanca: bir istek N oturum açar (her biri 25-35 sn), vekilin
/// varsayılan 60 sn rota süre sınırı bunu 503 ile keserdi (iş sürerdi, istemci yeniden denerdi); Python'da süre sınırı yok.
pub struct SnapshotResumeHook {
    inner: Arc<Inner>,
}

/// Rota süre sınırı (snapshot en çok 50 kayıt, oturum başına en kötü ~95 sn).
const RESUME_TIMEOUT: Duration = Duration::from_secs(2 * 3600);

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `None` = Python'a bırak (hiçbir yan etki yapılmadı).
fn resume_run(inner: &Inner, body: &Json) -> Option<(u16, Json)> {
    {
        let lang = if body.get("lang").and_then(Json::as_str) == Some("en") {
            "en"
        } else {
            "tr"
        };
        let saved_at = match cops_ep_session::parse_saved_at(body) {
            SavedAt::Absent => None,
            SavedAt::At(t) => Some(t),
            SavedAt::Invalid => {
                let mut m = cops_state::Map::new();
                m.insert("ok".into(), Json::Bool(false));
                m.insert("error".into(), Json::from("saved_at must be a number"));
                return Some((400, Json::Object(m)));
            }
            SavedAt::Unsupported => return None,
        };
        let hidden = body.get("hidden").is_some_and(Json::truthy);
        let all = cops_ep_status::snapshot_entries(&inner.docs, now_secs()).ok()?;
        let env = RealResume { inner, lang };
        match cops_ep_session::snapshot_resume(&env, &all, saved_at, hidden) {
            Resumed::Reply(j) => Some((200, j)),
            Resumed::Defer(why) => {
                eprintln!("copsd: /api/snapshot/resume Python'da: {why}");
                None
            }
        }
    }
}

impl RouteHook for SnapshotResumeHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == RESUME_PATH).then_some(MAX_JSON_BODY_BYTES)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let parsed = match parse_json_body(req.body) {
                Ok(p) => p,
                Err(r) => return r,
            };
            // `snapshot/*` Python'da host-routed DEĞİL: gövdedeki `host` yok sayılır (`web_hosts.HOST_ROUTED_PATHS`).
            let inner = self.inner.clone();
            let (status, body) = tokio::task::spawn_blocking(move || resume_run(&inner, &parsed))
                .await
                .ok()??;
            if body.get("ok").is_some_and(Json::truthy) {
                self.inner.wake.wake();
            }
            Some(json_reply(status, &body))
        })
    }

    fn timeout(&self) -> Duration {
        RESUME_TIMEOUT
    }

    // `/api/snapshot/resume` K5 olay yolu DEĞİL (`authz.EVENT_PATHS`): `event_for` varsayılanı (olay yok).
}

/// Gerçek [`SaveEnv`] (W92): tarama `cops_procscan::find_sessions(Skip)`, aynalar `running_mirrors`, transkript `Live` (süreç başına
/// tek `RealProbe`), geçmiş yükleyici `cops_ep_status::snapshot_entries` (= `snapshot._load_all`). X araçları (`xwininfo`/`wmctrl`)
/// KULLANILMAZ: Python da aynalara süreç taramasıyla (`mirrors.running_mirrors`) bakar.
struct RealSave<'a> {
    inner: &'a Inner,
}

impl RealSave<'_> {
    fn scan_config(&self) -> cops_procscan::Config {
        scan_config(self.inner.rt.paths())
    }
}

impl SaveEnv for RealSave<'_> {
    fn docs(&self) -> &StateDocs {
        &self.inner.docs
    }
    fn now(&self) -> f64 {
        now_secs()
    }
    fn scan(&self) -> Option<Vec<cops_procscan::Session>> {
        let scan = cops_procscan::find_sessions(&self.scan_config(), cops_procscan::CpuMode::Skip);
        // Python `find_sessions` süreç tablosu okunamazsa istisna atar; yeni öğrenilen agy eşlemesini `agy_sids`e Python yazar.
        if scan.diag.proc_root_error.is_some() || !scan.agy_learned.is_empty() {
            return None;
        }
        Some(scan.sessions)
    }
    fn transcript_model_effort(&self, cwd: &str, sid: &str) -> (Option<String>, Option<String>) {
        let settings = self.inner.settings();
        let probe = self.inner.rt.probe();
        let live = Live {
            settings: &settings,
            paths: self.inner.rt.paths(),
            probe: &probe,
            clock: self.inner.rt.clock(),
        };
        cops_ep_session::transcript_model_effort(&live, cwd, sid)
    }
    fn mirrors(&self) -> Vec<String> {
        cops_procscan::mirrors::running_mirrors(&self.scan_config())
            .into_keys()
            .collect()
    }
    fn load_all(&self, now: f64) -> Option<Vec<Json>> {
        cops_ep_status::snapshot_entries(&self.inner.docs, now).ok()
    }
}

/// `POST /api/snapshot/save` (W92, `docs/rs-ep-session.md` §14). `None` = Python'a bırak.
fn save_run(inner: &Inner) -> Option<(u16, Json)> {
    match cops_ep_session::snapshot_save(&RealSave { inner }) {
        Saved::Reply(j) => Some((200, j)),
        Saved::Defer(why) => {
            eprintln!("copsd: /api/snapshot/save Python'da: {why}");
            None
        }
    }
}

pub struct SnapshotSaveHook {
    inner: Arc<Inner>,
}

impl RouteHook for SnapshotSaveHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == SAVE_PATH).then_some(MAX_JSON_BODY_BYTES)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            // gövde içeriği kullanılmaz ama Python dispatch'i gibi önce ayrıştırılır (geçersiz JSON/nesne değil = 400)
            if let Err(r) = parse_json_body(req.body) {
                return r;
            }
            // `snapshot/*` Python'da host-routed DEĞİL: gövdedeki `host` yok sayılır (`web_hosts.HOST_ROUTED_PATHS`).
            let inner = self.inner.clone();
            let (status, body) = tokio::task::spawn_blocking(move || save_run(&inner))
                .await
                .ok()??;
            if body.get("ok").is_some_and(Json::truthy) {
                self.inner.wake.wake();
            }
            Some(json_reply(status, &body))
        })
    }

    // `/api/snapshot/save` K5 olay yolu DEĞİL (`authz.EVENT_PATHS`): `event_for` varsayılanı (olay yok).
}

/// Gerçek [`DiagEnv`] (W76): Python `_diag_status`ın `/api/diag/ask` isteminde kullanılan DÖRT alanı + `diag_log_tail(10)`.
/// Fark (bilinçli): `web_pid`/`uptime` Python süreci değil bu süreç (copsd, panelin dış kapısı) için; başka hiçbir alan etkilenmez.
struct RealDiag<'a> {
    inner: &'a Inner,
}

impl RealDiag<'_> {
    fn scan_config(&self) -> cops_procscan::Config {
        scan_config(self.inner.rt.paths())
    }
}

impl DiagEnv for RealDiag<'_> {
    fn repo_dir(&self) -> String {
        self.inner.rt.paths().repo_dir.clone()
    }
    fn web_pid(&self) -> i64 {
        i64::from(std::process::id())
    }
    fn web_uptime_seconds(&self) -> i64 {
        self.inner.started.elapsed().as_secs_f64().round_ties_even() as i64
    }
    /// `_find_gnome_terminal_server` (yalnız kendi süreçlerimiz, pid sırasıyla) + `round(now - create_time)`.
    fn gnome_terminal(&self) -> Option<(i64, i64)> {
        let cfg = self.scan_config();
        let procs = cops_procscan::procfs::ProcFs::new(&cfg.proc_root, cfg.uid);
        let probe = cops_procscan::status::Probe::new(&cfg);
        let gt = procs.own_processes().into_iter().find(|p| {
            p.cmdline()
                .iter()
                .any(|a| a.contains("gnome-terminal-server"))
        })?;
        let up = (now_secs() - probe.started_at(gt.pid())?).round_ties_even() as i64;
        Some((i64::from(gt.pid()), up))
    }
    /// tmux-backed ama hiçbir terminal istemcisi bağlı olmayan oturumlar; sayısı bilinmeyen (`Err`) "penceresiz" sayılmaz;
    /// tarama düşerse (Python `windowless=None`) boş (istemde satır yok).
    fn windowless(&self) -> Vec<String> {
        let cfg = self.scan_config();
        let scan = cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip);
        if scan.diag.proc_root_error.is_some() {
            return Vec::new();
        }
        let probe = cops_procscan::status::Probe::new(&cfg);
        scan.sessions
            .iter()
            .filter(|s| probe.is_tmux_backed(s.pid))
            .filter(|s| matches!(self.inner.tmux.client_count(&s.name), Ok(0)))
            .map(|s| s.name.clone())
            .collect()
    }
    fn diag_tail(&self, n: usize) -> Vec<String> {
        cops_ep_state::diag::diag_log_tail(Path::new(self.inner.rt.diag.path()), n)
    }
    fn defers_first_prompt(&self, cli: &str) -> bool {
        cli == "claude" && cops_tmux::tmux_available()
    }
}

/// `None` = Python'a bırak (hiçbir yan etki yapılmadı).
fn diag_ask_run(inner: &Inner, body: &Json) -> Option<(u16, Json)> {
    let lang = if body.get("lang").and_then(Json::as_str) == Some("en") {
        "en"
    } else {
        "tr"
    };
    let mut out: Option<Json> = None;
    inner.with_ctx(lang, &mut |ctx, host| {
        let plan = {
            // ad üretimi + instance kaydı tek adım (Python `_diag_ask` kilitsizdir; burada new-chat ile aynı kilit)
            let _g = inner.new_chat.lock().unwrap_or_else(|e| e.into_inner());
            cops_ep_session::plan_diag_ask(ctx, &RealDiag { inner }, body)
        };
        out = match plan {
            Asked::Plan(p) => Some(cops_ep_session::apply_diag_ask(host, lang, &p).reply),
            Asked::Defer(why) => {
                eprintln!("copsd: /api/diag/ask Python'da: {why}");
                None
            }
        };
    });
    out.map(|r| (200, r))
}

/// `POST /api/diag/ask` (W76, `docs/rs-ep-session.md` §15). Açılış 25-35 sn `spawn_blocking`te bekler (Python'da da aynı).
pub struct DiagAskHook {
    inner: Arc<Inner>,
}

impl RouteHook for DiagAskHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == DIAG_ASK_PATH).then_some(MAX_JSON_BODY_BYTES)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let parsed = match parse_json_body(req.body) {
                Ok(p) => p,
                Err(r) => return r,
            };
            // `/api/diag/ask` Python'da host-routed DEĞİL (`web_hosts.HOST_ROUTED_PATHS` dışı): gövdedeki `host` yok sayılır.
            let inner = self.inner.clone();
            let (status, body) = tokio::task::spawn_blocking(move || diag_ask_run(&inner, &parsed))
                .await
                .ok()??;
            if body.get("ok").is_some_and(Json::truthy) {
                self.inner.wake.wake();
            }
            Some(json_reply(status, &body))
        })
    }

    fn timeout(&self) -> Duration {
        SESSION_TIMEOUT
    }

    // `/api/diag/ask` K5 olay yolu DEĞİL (`authz.EVENT_PATHS`): `event_for` varsayılanı (olay yok).
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gerçek [`SessionHook`] (geçici durum dizini/HOME; hiçbir istek işlenmez).
    fn hook_in(root: &Path) -> SessionHook {
        let state = root.join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join(HANDOVER_ACTIVATION_FILE), "").unwrap();
        let mut ctx = crate::routes::RouteCtx::new(
            state.clone(),
            state.join("claudeops.db"),
            state.join("instances.json"),
        );
        ctx.status = Some(crate::routes::StatusWiring {
            upstream: "127.0.0.1:9".parse().unwrap(),
            front: Arc::new(cops_proxy::front::FrontSecret::fixed(None)),
            token_file: state.join("web.token"),
            dist: root.join("repo/py/webui/dist"),
            env: cops_providers::real::Env::default(),
        });
        ctx.env.home = Some(root.join("home").to_str().unwrap().to_string());
        SessionHook::new(&ctx).expect("devir anahtarı açık")
    }

    /// Sanal saatte `work` süren, rota sınırı `limit` olan kanca.
    struct Slow {
        limit: Duration,
        work: Duration,
    }

    impl RouteHook for Slow {
        fn route(&self, _view: &RequestView) -> Option<usize> {
            Some(0)
        }
        fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
            Box::pin(async { RouteResponse::error(500, "internal") })
        }
        fn handle_or_pass_body(&self, _req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
            Box::pin(async move {
                tokio::time::sleep(self.work).await;
                Some(json_reply(200, &Json::Null))
            })
        }
        fn timeout(&self) -> Duration {
            self.limit
        }
    }

    async fn status_after(limit: Duration, work_secs: u64) -> u16 {
        let req = RouteRequest {
            view: RequestView {
                method: "POST".into(),
                path: HANDOVER_PATH.into(),
                raw_query: String::new(),
                headers: Vec::new(),
                client_ip: "127.0.0.1".parse().unwrap(),
                peer_loopback: true,
            },
            body: Ok(Default::default()),
            https: false,
        };
        let hook = Arc::new(Slow {
            limit,
            work: Duration::from_secs(work_secs),
        });
        cops_proxy::gate::pass_body_call(hook, req)
            .await
            .unwrap()
            .status
    }

    #[tokio::test(start_paused = true)]
    async fn session_route_limit_outlives_the_proxy_default() {
        let d = tempfile::tempdir().unwrap();
        let limit = hook_in(d.path()).timeout();
        // en kötü devir: 300 sn kilit + geçişler + gönderim
        assert_eq!(status_after(limit, 500).await, 200);
        assert_eq!(status_after(cops_proxy::gate::ROUTE_TIMEOUT, 61).await, 503);
    }

    #[test]
    fn open_needs_file_and_no_mcp_block() {
        let d = tempfile::tempdir().unwrap();
        assert!(!open_enabled(d.path(), None));
        std::fs::write(d.path().join(OPEN_ACTIVATION_FILE), "").unwrap();
        assert!(open_enabled(d.path(), None));
        assert!(!open_enabled(d.path(), Some("notes postgres")));
    }

    #[test]
    fn layout_off_by_default_and_path_fixed() {
        // SessionHook::new kaydı etkinleştirme DOSYASINA bağlı: dosya yokken bayrak kapalı, yol sabit.
        let d = tempfile::tempdir().unwrap();
        assert!(!d.path().join(LAYOUT_ACTIVATION_FILE).is_file());
        assert_eq!(LAYOUT_ACTIVATION_FILE, "front_session_layout");
        assert_eq!(LAYOUT_PATH, "/api/layout");
        assert!(!is_graphical_path(LAYOUT_PATH));
    }

    #[test]
    fn agent_relation_fails_closed() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(!agent_related(p, "proj"));
        assert!(agent_related(p, "proj_aj1"));
        assert!(agent_related(p, "a_b_aj12"));
        assert!(!agent_related(p, "proj_aj0"));
        assert!(!agent_related(p, "proj_aj"));
        assert!(!agent_related(p, "_aj3"));
        std::fs::create_dir(p.join("ucli_agent_tokens")).unwrap();
        std::fs::write(p.join("ucli_agent_tokens/tok"), "x").unwrap();
        assert!(agent_related(p, "tok"));
        std::fs::write(
            p.join("ucli_agents.json"),
            r#"{"parents": {"par": {}}, "children": {"c_aj1": {"parent": "dad"}}}"#,
        )
        .unwrap();
        assert!(agent_related(p, "par"));
        assert!(agent_related(p, "dad"));
        assert!(!agent_related(p, "other"));
        std::fs::write(p.join("ucli_agents.json"), "{bozuk").unwrap();
        assert!(agent_related(p, "other"));
    }

    #[test]
    fn body_helpers_follow_python() {
        let b =
            Json::parse(r#"{"name": "  x ", "force": 1, "exact": true, "cli_opts": {}}"#).unwrap();
        assert_eq!(stripped(&b, "name"), "x");
        assert!(!is_true(&b, "force"));
        assert!(is_true(&b, "exact"));
        assert!(!has_cli_opts(&b));
        let b = Json::parse(r#"{"cli_opts": {"service": "a"}}"#).unwrap();
        assert!(has_cli_opts(&b));
        assert_eq!(local_today().len(), 8);
    }
}
