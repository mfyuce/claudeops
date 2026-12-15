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
use cops_ep_session::real_host::{Hooks as HostHooks, ProcfsScan, RealHost, Spawner};
use cops_ep_session::{
    Asked, Call, Ctx, DiagEnv, Host, Proc, ResumeEnv, Resumed, SaveEnv, Saved, SavedAt,
};
use cops_providers::hooks::Hooks as SpawnHooks;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::launch::SystemClock;
use cops_providers::real::probe::RealProbe;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::real::scan::{scan_config, ProcScan};
use cops_providers::real::tmux::CopsTmux;
use cops_providers::spawn_exec::{
    spawn_session, Launcher, SpawnDeps, SpawnFailure, StartRequest, Started,
};
use cops_providers::{Cli, Live, Providers, Settings as ProviderSettings};
use cops_proxy::gate::{BodyError, RouteEvent, RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::{pycompat, Json, StateDir, StateDocs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Durum dizininde bu dosya varsa C5b uçları (start/new-chat/adopt) Rust'ta.
pub const OPEN_ACTIVATION_FILE: &str = "front_session_open";
/// Durum dizininde bu dosya varsa C5c `/api/stop` (`force`/`exact` kolu) Rust'ta.
pub const CLOSE_ACTIVATION_FILE: &str = "front_session_close";
/// Durum dizininde bu dosya varsa `POST /api/snapshot/resume` (W99) Rust'ta ([`SnapshotResumeHook`]).
pub const RESUME_ACTIVATION_FILE: &str = "front_snapshot_resume";
pub const RESUME_PATH: &str = "/api/snapshot/resume";
/// Durum dizininde bu dosya varsa `POST /api/snapshot/save` (W92) Rust'ta ([`SnapshotSaveHook`]).
pub const SAVE_ACTIVATION_FILE: &str = "front_snapshot_save";
pub const SAVE_PATH: &str = "/api/snapshot/save";
/// Durum dizininde bu dosya varsa `POST /api/diag/ask` (W76) Rust'ta ([`DiagAskHook`]).
pub const DIAG_ASK_ACTIVATION_FILE: &str = "front_diag_ask";
pub const DIAG_ASK_PATH: &str = "/api/diag/ask";
pub const START_PATH: &str = "/api/start";
pub const NEW_CHAT_PATH: &str = "/api/new-chat";
pub const ADOPT_PATH: &str = "/api/adopt";
pub const STOP_PATH: &str = "/api/stop";
/// web.py `MAX_JSON_BODY_BYTES`.
pub const MAX_JSON_BODY_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Start,
    NewChat,
    Adopt,
    Stop,
}

impl Kind {
    fn of(path: &str) -> Option<Kind> {
        Some(match path {
            START_PATH => Kind::Start,
            NEW_CHAT_PATH => Kind::NewChat,
            ADOPT_PATH => Kind::Adopt,
            STOP_PATH => Kind::Stop,
            _ => return None,
        })
    }
}

pub struct SessionHook {
    inner: Arc<Inner>,
    open: bool,
    close: bool,
    /// W99 snapshot resume (kendi etkinleştirme dosyası; açılış ön koşulları [`open_enabled`] ile aynı).
    resume: bool,
    /// W92 snapshot save (kendi etkinleştirme dosyası; oturum AÇMAZ: K14 oturum MCP'si kuralı geçerli değil).
    save: bool,
    /// W76 diag ask (kendi etkinleştirme dosyası; oturum AÇAR: K14 kuralı geçerli).
    diag_ask: bool,
}

struct Inner {
    /// Süreç başına TEK spawn çalışma zamanı (maliyet defteri, model önbellekleri, tanı günlüğü).
    rt: SpawnRuntime,
    /// YAZILABİLİR durum belgeleri (`RouteCtx::state` salt okumadır).
    docs: Arc<StateDocs>,
    /// Oturumların açıldığı tmux soketi (canlı `-L cops`; `--tmux-socket` yalnız yalıtılmış deneme).
    tmux: cops_tmux::Tmux,
    state_dir: PathBuf,
    wake: Arc<dyn WakeSink>,
    /// `_NEW_CHAT_NAME_LOCK`: ad üretimi + kayıt.
    new_chat: Mutex<()>,
    /// K14 oturum MCP fabrikası (enterprise `notes`); her açılışta çağrılır.
    session_mcp: Option<cops_providers::hooks::SessionMcpFactory>,
    /// Süreç açılış anı (`/api/diag/ask` istemindeki "web sunucu uptime"; Python `_WEB_PROC_START_MONO`).
    started: std::time::Instant,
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

impl SessionHook {
    /// `None` = hiçbir uç kaydedilmemeli (iki dosya da yok ya da ön koşul eksik; neden stderr'e).
    pub fn new(ctx: &RouteCtx) -> Option<SessionHook> {
        let open = open_enabled(&ctx.state_dir, ctx.session_open_block.as_deref());
        let close = ctx.state_dir.join(CLOSE_ACTIVATION_FILE).is_file();
        let resume = resume_enabled(&ctx.state_dir, ctx.session_open_block.as_deref());
        let save = ctx.state_dir.join(SAVE_ACTIVATION_FILE).is_file();
        let diag_ask = diag_ask_enabled(&ctx.state_dir, ctx.session_open_block.as_deref());
        if !open && !close && !resume && !save && !diag_ask {
            return None;
        }
        let refuse = |why: &str| {
            eprintln!("copsd: /api/start|new-chat|adopt|stop Python'da: {why}");
            None
        };
        if ctx.multi_user {
            return refuse("yerel uç yetki kancası takılı");
        }
        let (Some(w), Some(home)) = (
            &ctx.status,
            ctx.env.home.as_deref().filter(|h| !h.is_empty()),
        ) else {
            return refuse("--dist ya da HOME yok");
        };
        let Some(repo) = w
            .dist
            .ends_with("py/webui/dist")
            .then(|| w.dist.ancestors().nth(3))
            .flatten()
            .and_then(|r| std::path::absolute(r).ok())
            .and_then(|r| r.to_str().map(String::from))
        else {
            return refuse("--dist `py/webui/dist` değil");
        };
        let Some(state) = ctx.state_dir.to_str() else {
            return refuse("durum dizini UTF-8 değil");
        };
        let explicit = ctx.db != StateDir::at(&ctx.state_dir).db();
        let d = StateDocs::new(StateDir::at(&ctx.state_dir))
            .with_logger(|m| eprintln!("copsd: statedocs {m}"));
        let docs = Arc::new(if explicit { d.with_db_path(&ctx.db) } else { d });
        let paths = cops_providers::Paths {
            claudeops_dir: state.to_string(),
            home: home.to_string(),
            repo_dir: repo,
        };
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
        Some(SessionHook {
            inner: Arc::new(Inner {
                rt,
                docs,
                tmux: ctx.tmux.clone(),
                state_dir: ctx.state_dir.clone(),
                wake: ctx.wake.clone(),
                new_chat: Mutex::new(()),
                session_mcp: ctx.session_mcp.clone(),
                started: std::time::Instant::now(),
            }),
            open,
            close,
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
        v
    }

    fn serves(&self, k: Kind) -> bool {
        match k {
            Kind::Stop => self.close,
            _ => self.open,
        }
    }
}

fn json_reply(status: u16, body: &Json) -> RouteResponse {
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
fn local_host(body: &Json) -> bool {
    let h = match body.get("host") {
        None => return true,
        Some(v) if !v.truthy() => return true,
        Some(Json::Str(s)) => s.clone(),
        Some(v) => pycompat::repr(v),
    };
    let h = pycompat::strip(&h);
    h.is_empty() || h == "local"
}

/// `data.get(k) is True`.
fn is_true(body: &Json, k: &str) -> bool {
    matches!(body.get(k), Some(Json::Bool(true)))
}

/// `str(data.get(k, "")).strip()`.
fn stripped(body: &Json, k: &str) -> String {
    let v = match body.get(k) {
        None => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(v) => pycompat::repr(v), // Python `str()` = `repr()` dizgi dışı JSON değerlerinde
    };
    pycompat::strip(&v).to_string()
}

/// `cli_opts if isinstance(cli_opts, dict) else None` ve `if cli_opts:`: dolu nesne mi.
fn has_cli_opts(body: &Json) -> bool {
    matches!(body.get("cli_opts"), Some(Json::Object(m)) if !m.is_empty())
}

/// Gövdenin yalnız `keys` alanları (Python dispatch'in ilettiği), `rename` ile yeniden adlandırılmış.
fn pick(body: &Json, keys: &[(&str, &str)]) -> Json {
    let mut m = cops_state::Map::new();
    for (from, to) in keys {
        if let Some(v) = body.get(from) {
            m.insert((*to).to_string(), v.clone());
        }
    }
    Json::Object(m)
}

fn err(lang: &str, key: &str, args: &[(&str, &str)]) -> Json {
    cops_ep_registry::err::err(lang, key, args).unwrap_or_else(|e| {
        let mut m = cops_state::Map::new();
        m.insert("ok".into(), Json::Bool(false));
        m.insert("error".into(), Json::from(format!("{e:?}")));
        Json::Object(m)
    })
}

/// ucli alt ajan ilişkisi (Python `web_agents.parent_closed` iş yapar mı): çocuk adı (`<üst>_aj<n>`), token dosyası,
/// `ucli_agents.json`da üst kaydı ya da bu üste ait çocuk. Belge okunamazsa/bozuksa `true` (kapalı yön: Python'a bırak).
pub fn agent_related(state_dir: &Path, name: &str) -> bool {
    if let Some((parent, n)) = name.rsplit_once("_aj") {
        let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0');
        if !parent.is_empty() && digits {
            return true;
        }
    }
    if !name.is_empty()
        && !name.contains('/')
        && std::fs::symlink_metadata(state_dir.join("ucli_agent_tokens").join(name)).is_ok()
    {
        return true;
    }
    let text = match std::fs::read_to_string(state_dir.join("ucli_agents.json")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) else {
        return true;
    };
    if doc
        .get("parents")
        .and_then(|p| p.as_object())
        .is_some_and(|p| p.contains_key(name))
    {
        return true;
    }
    doc.get("children")
        .and_then(|c| c.as_object())
        .is_some_and(|c| {
            c.values()
                .any(|r| r.get("parent").and_then(|p| p.as_str()) == Some(name))
        })
}

/// Yerel takvim günü `%Y%m%d` (`time.strftime`); okunamazsa boş (new-chat adı yine benzersizleştirilir).
fn local_today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let Ok(secs) = libc::time_t::try_from(now) else {
        return String::new();
    };
    // SAFETY: `tm` yalnız tam sayı/işaretçi alanlıdır, sıfır geçerli başlangıç; `localtime_r` yeniden girilebilir ve iki
    // işaretçi de bu çağrıya özel.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    format!(
        "{:04}{:02}{:02}",
        i64::from(tm.tm_year) + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

/// Gerçek [`Spawner`]: `SpawnDeps` açılış anında, istenen cli'nin kataloğuyla kurulur (Python `get_provider(cli)`).
struct RtSpawner<'a> {
    rt: &'a SpawnRuntime,
    settings: &'a ProviderSettings,
    probe: &'a RealProbe,
    launcher: Launcher,
    session_mcp: Option<&'a cops_providers::hooks::SessionMcpFactory>,
}

impl Spawner for RtSpawner<'_> {
    fn spawn(&self, req: &StartRequest) -> Result<Started, SpawnFailure> {
        let paths = self.rt.paths();
        let cli = Cli::parse(&req.cli);
        let catalog = self
            .rt
            .models
            .catalog(cli, self.settings, paths, self.probe);
        let providers = Providers {
            settings: self.settings,
            catalog: &catalog,
            paths,
            probe: self.probe,
        };
        let live = Live {
            settings: self.settings,
            paths,
            probe: self.probe,
            clock: self.rt.clock(),
        };
        let agy = self.rt.agy_sids();
        let scan = ProcScan::new(scan_config(paths), &agy, &self.rt.diag);
        // OSS: spawn kancası yok (çok kullanıcı kipinde bu uç kaydedilmez). K14 oturum MCP'si: enterprise fabrikası (copsd-ent),
        // eklenti yoksa boş (Python `attach_mcp_to_sessions` hiç çağrılmamış gibi).
        let hooks = SpawnHooks {
            repo_dir: paths.repo_dir.clone(),
            session_mcp: self.session_mcp.map(|f| f.entries()).unwrap_or_default(),
            ..SpawnHooks::default()
        };
        let deps = SpawnDeps {
            providers: &providers,
            resume: &live,
            scan: &scan,
            hooks: &hooks,
            cost: &*self.rt.ledger,
        };
        spawn_session(&deps, &self.launcher, req)
    }
}

/// İşleyici sonucu: `None` = Python'a bırak (HİÇBİR yan etki yapılmadı).
type Outcome = Option<(u16, Json)>;

impl Inner {
    fn settings(&self) -> ProviderSettings {
        ProviderSettings::from_json(
            &std::fs::read_to_string(self.rt.paths().settings_json()).unwrap_or_default(),
        )
    }

    fn run(&self, kind: Kind, body: &Json) -> Outcome {
        let lang = if body.get("lang").and_then(Json::as_str) == Some("en") {
            "en"
        } else {
            "tr"
        };
        // Python dispatch'in ön denetimleri (gövde ayrıştıktan sonra, işleyiciden önce).
        match kind {
            Kind::NewChat if stripped(body, "base").is_empty() => {
                return Some((400, err(lang, "base_required", &[])))
            }
            Kind::Start | Kind::Adopt | Kind::Stop if stripped(body, "name").is_empty() => {
                return Some((400, err(lang, "name_required", &[])))
            }
            _ => {}
        }
        if kind == Kind::Stop && !is_true(body, "force") && !is_true(body, "exact") {
            return None; // `human_stop_with_ho` (değnekçi devir kuralı) Python'da
        }
        if kind != Kind::Stop && has_cli_opts(body) {
            return None; // `validate_cli_opts` Rust'ta yok
        }

        let mut reply: Option<Option<Json>> = None;
        self.with_ctx(lang, &mut |ctx, host| {
            reply = Some(self.dispatch(kind, body, lang, ctx, host));
        });
        reply.flatten().map(|r| (200, r))
    }

    /// Gerçek yan etkiler (`RealHost`) ve planlayıcı bağlamı ([`Ctx`]) TAZE taramayla kurulur, `f` çağrılır. Her çağrıda yeniden
    /// kurulur (Python `_start`/`_stop` de her çağrıda taze `find_sessions`/`_fleet_status` yapar); `/api/snapshot/resume` her
    /// oturum için bir kez çağırır.
    fn with_ctx(&self, lang: &str, f: &mut dyn FnMut(&Ctx, &RealHost)) {
        let settings = self.settings();
        let probe = self.rt.probe();
        let paths = self.rt.paths();
        let tmux = Arc::new(CopsTmux::new(
            self.tmux.clone(),
            &paths.repo_dir,
            self.rt.env().clone(),
        ));
        let launcher = self.rt.launcher(tmux);
        let display = launcher.detect_display();
        let scan_cfg = scan_config(paths);
        let host = RealHost::new(
            self.tmux.clone(),
            scan_cfg.clone(),
            Box::new(RtSpawner {
                rt: &self.rt,
                settings: &settings,
                probe: &probe,
                launcher,
                session_mcp: self.session_mcp.as_ref(),
            }),
            Box::new(ProcfsScan(scan_cfg)),
            Box::new(SystemClock),
            &self.docs,
        )
        .with_diag(&self.rt.diag)
        .with_hooks(HostHooks {
            // ilişki önceden süzüldü (`agent_related`): Python `parent_closed` bu oturumda no-op'tur
            parent_closed: Some(Box::new(|_| {})),
            ..HostHooks::with_ledger(self.rt.ledger.clone())
        });

        let prov = |cli: &str, f: &dyn Fn(&Providers, Cli) -> String| {
            let c = Cli::parse(cli);
            let catalog = self.rt.models.catalog(c, &settings, paths, &probe);
            f(
                &Providers {
                    settings: &settings,
                    catalog: &catalog,
                    paths,
                    probe: &probe,
                },
                c,
            )
        };
        let default_model = |cli: &str| prov(cli, &|p, c| p.default_model_for(c));
        let default_effort = |cli: &str| prov(cli, &|p, c| p.default_effort_for(c));
        let resolved_model =
            |cli: &str, stored: &str| prov(cli, &|p, c| p.resolved_model_for(c, stored));
        let first_mode = |cli: &str| {
            Cli::parse(cli)
                .permission_modes()
                .first()
                .map_or_else(String::new, |m| (*m).to_string())
        };
        // Yalnız handover/compact planlayıcılarının alanları: bu uçlar BAĞLANMADI, değerleri hiç okunmaz.
        let no_bool = |_: &str| false;
        let running = host.scan();
        let today = local_today();
        let ctx = Ctx {
            docs: &self.docs,
            lang,
            running: &running,
            display: &display,
            default_model: &default_model,
            default_effort: &default_effort,
            resolved_model: &resolved_model,
            today: &today,
            tmux_backed: &|_| false,
            has_conversation: &no_bool,
            open_dialog: &|_| String::new(),
            compact_command: &|_| None,
            has_jsonl: &|_, _| false,
            first_permission_mode: &first_mode,
            prepare_input: &|_, t| t.to_string(),
            handover_message: &|_| String::new(),
        };
        f(&ctx, &host);
    }

    /// Uç gövdesi: `None` = Python'a bırak (yan etki yapılmadı).
    fn dispatch(
        &self,
        kind: Kind,
        body: &Json,
        lang: &str,
        ctx: &Ctx,
        host: &RealHost,
    ) -> Option<Json> {
        let reply = match kind {
            Kind::Start => {
                // Python dispatch `hidden` iletmez (her zaman False); diğerleri `str(...)`.
                let b = pick(
                    body,
                    &[
                        ("name", "name"),
                        ("model", "model"),
                        ("permission_mode", "permission_mode"),
                        ("effort", "effort"),
                        ("fresh", "fresh"),
                        ("cli", "cli"),
                        ("lang", "lang"),
                    ],
                );
                cops_ep_session::start_session(ctx, host, lang, &b)?
            }
            Kind::NewChat => {
                let mut b = pick(
                    body,
                    &[
                        ("model", "model"),
                        ("permission_mode", "permission_mode"),
                        ("effort", "effort"),
                        ("cli", "cli"),
                        ("lang", "lang"),
                    ],
                );
                if let Json::Object(m) = &mut b {
                    m.insert("name".into(), Json::from(stripped(body, "base")));
                }
                let plan = {
                    let _g = self.new_chat.lock().unwrap_or_else(|e| e.into_inner());
                    if cops_ep_session::new_chat_cli(ctx, &b).as_deref() == Some("ucli") {
                        return None;
                    }
                    cops_ep_session::plan_new_chat(ctx, &b)
                };
                if plan.calls.is_empty() {
                    plan.reply
                } else {
                    cops_ep_session::apply_reopen(host, lang, &plan, false).reply
                }
            }
            Kind::Adopt => {
                let old = stripped(body, "name");
                let mut b = pick(
                    body,
                    &[
                        ("new_name", "new_name"),
                        ("model", "model"),
                        ("permission_mode", "permission_mode"),
                        ("effort", "effort"),
                        ("lang", "lang"),
                    ],
                );
                if let Json::Object(m) = &mut b {
                    m.insert("old_name".into(), Json::from(old.clone()));
                }
                if cops_ep_session::adopt_cli(ctx, &b).as_deref() == Some("ucli") {
                    return None;
                }
                let plan = cops_ep_session::plan_adopt(ctx, &b);
                if plan.calls.is_empty() {
                    plan.reply
                } else {
                    cops_ep_session::apply_adopt(host, lang, &plan, &old).reply
                }
            }
            Kind::Stop => {
                let name = stripped(body, "name");
                let exact = is_true(body, "exact");
                let mut b = pick(body, &[("lang", "lang")]);
                if let Json::Object(m) = &mut b {
                    m.insert("name".into(), Json::from(name.clone()));
                    m.insert("exact".into(), Json::Bool(exact));
                }
                let plan = cops_ep_session::plan_stop(ctx, &b);
                let related = std::iter::once(name.as_str())
                    .chain(plan.calls.iter().filter_map(|c| match c {
                        Call::Kill { name, .. } => Some(name.as_str()),
                        _ => None,
                    }))
                    .any(|n| agent_related(&self.state_dir, n));
                if related {
                    return None;
                }
                if plan.calls.is_empty() {
                    plan.reply
                } else {
                    cops_ep_session::apply_stop(host, lang, &plan, &name, exact).reply
                }
            }
        };
        Some(reply)
    }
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
        (view.method == "POST" && Kind::of(&view.path).is_some_and(|k| self.serves(k)))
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

    fn event_for(&self, view: &RequestView, _resp: &RouteResponse) -> Option<RouteEvent> {
        let ev = match view.path.as_str() {
            NEW_CHAT_PATH => "created",
            STOP_PATH => "closed",
            ADOPT_PATH => "adopted",
            _ => return None,
        };
        Some(RouteEvent {
            name: ev.into(),
            payload: serde_json::json!({"path": view.path}),
        })
    }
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

    // `/api/diag/ask` K5 olay yolu DEĞİL (`authz.EVENT_PATHS`): `event_for` varsayılanı (olay yok).
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_needs_file_and_no_mcp_block() {
        let d = tempfile::tempdir().unwrap();
        assert!(!open_enabled(d.path(), None));
        std::fs::write(d.path().join(OPEN_ACTIVATION_FILE), "").unwrap();
        assert!(open_enabled(d.path(), None));
        assert!(!open_enabled(d.path(), Some("notes postgres")));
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
