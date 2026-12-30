//! Çekirdek yerel uçlarının kayıt yeri: her strangler izi crate'ini `copsd/Cargo.toml`a ekler ve [`register`]e TEK satır yazar.
//!
//! ```ignore
//! table.get("/api/files/*", cops_files::hook(&ctx.state_dir));                  // kimliği vekil denetler (yalnız GET)
//! table.own_auth("POST", "/api/start", cops_sessions::hook(&ctx.state_dir));    // kimlik + yetki kancada
//! ```
//!
//! Sözleşme [`cops_proxy::routes::RouteTable`] belgesinde; uç `front_force_proxy` dosyasıyla Python'a geri verilebilir.
//! Yeni kayıt `cops-parity/requests/endpoints.json`a en az bir `"expect": "local"` isteği ister (`tests/route_force.rs`).

use crate::state::ReadDocs;
use cops_auth::authz::BoxFut;
use cops_proxy::front::FrontSecret;
use cops_proxy::routes::RouteTable;
use cops_state::settings_read::SysEnv;
use cops_state::{StateDir, StateDocs};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Kanca kurucularına verilen, copsd'nin çözdüğü ayarlar. Süreç başına BİR kez kurulur ([`RouteCtx::new`]); kancalar
/// `docs`u `Arc` ile paylaşır (ikinci bir `StateDocs` kurmaz: kirli/eşitlendi kayıtları ve önbellekler tek yerde).
#[derive(Debug, Clone)]
pub struct RouteCtx {
    /// Durum dizini ([`crate::state_dir`]); `docs.dir()` ile aynı.
    pub state_dir: PathBuf,
    /// `claudeops.db` (`--db`).
    pub db: PathBuf,
    /// `instances.json` (`--instances`).
    pub instances: PathBuf,
    /// Durum belgeleri, YALNIZ okuma (R2: tek yazar Python; bkz. [`crate::state`]).
    pub docs: Arc<ReadDocs>,
    /// B1: `cops-state` okuyucuları (`Instances`, ayarlar) için SALT OKUMA kipindeki `StateDocs`
    /// ([`StateDocs::into_read_only`]: içe aktarma/uydurma/günlük/yan dosya yok, yazım reddedilir). `docs`taki ile aynı
    /// dizin ve kip kuralı; ayrı nesne çünkü `ReadDocs` içindekini dışarı vermez (`state.rs` B1 yol listesinde değil).
    pub state: Arc<StateDocs>,
    /// copsd'nin DIŞARIDAN dinlenen portu (`cops watch --port`, `POST /api/term/mirror-window`); `None` = bilinmiyor.
    pub listen_port: Option<u16>,
    /// `HOME`/`PATH` okuyan `cops-state` okuyucuları için süreç ortamı (açılışta bir kez alınır).
    pub env: SysEnv,
    /// B2a: terminal okuma uçlarının tmux istemcisi. Canlıda Python `tmux_backend.TMUX_SOCKET` ile aynı soket (`-L cops`;
    /// soket dizini süreç ortamındaki `TMUX_TMPDIR`); `--tmux-socket` yalnız yalıtılmış deneme/parite için.
    pub tmux: cops_tmux::Tmux,
    /// Çok kullanıcı: copsd'ye yerel uç yetki kancası takılı (Python'da authorizer kayıtlı). Terminal uçları yalnız TAM adı
    /// çözer (taban ad geri düşüşü yok): yetki istekteki ada verilir, `x`in sahibi kayıtsız `x7`yi okuyamasın.
    pub multi_user: bool,
    /// D2a-3: `/api/status` yerel dalının vekilden gelen girdileri; `None` = uç kaydedilmez.
    pub status: Option<StatusWiring>,
    /// B2b: `/ws/term` + `POST /api/ws-ticket` (yalnız tek kullanıcı kipinde kaydedilir: [`ws_tickets_owned`]).
    pub ws: WsWiring,
    /// C3: Python yanıtlarından gelen `/ws` uyandırması (vekil [`cops_proxy::Proxy::with_waker`] ile aynı nesne).
    pub wake: Arc<cops_proxy::gate::Wake>,
    /// B3b-1: süreç başına TEK gölge yoklayıcı (hem `/api/poller-shadow` hem D2a-4 uzak satırları kullanır).
    pub shadow: Arc<ShadowCell>,
    /// K14 oturum MCP fabrikası ([`crate::Hooks::session_mcp`]); `None` = yok.
    pub session_mcp: Option<cops_providers::hooks::SessionMcpFactory>,
    /// [`crate::Hooks::session_open_block`].
    pub session_open_block: Option<String>,
    /// `web._prewarm_status` karşılığı: `/api/status` kancası kaydedilince arka planda bir kez hesaplatılır (varsayılan KAPALI;
    /// çalışan tokio çalışma zamanı yoksa atlanır). copsdev bağlar: açılışta `true`.
    pub status_prewarm: bool,
    /// C9: reviewer HTTP yüzü ([`crate::Hooks::review`]); `None` = uç kaydedilmez.
    pub review: Option<Arc<dyn cops_review_run::front::ReviewFront>>,
    /// B15: `/api/stop` `ho:true` + `/api/stop/status` ([`crate::Hooks::ho_stop`]); `None` = uç kaydedilmez.
    pub ho_stop: Option<Arc<dyn crate::ho_stop::HoStopFront>>,
    /// B15: [`crate::Hooks::ho_stop_factory`] (süreç içi paylaşılan oturum çekirdeği + `/ws` uyandırması ile kurulur); `ho_stop` doluysa o kullanılır.
    pub ho_stop_factory: Option<crate::ho_stop::HoStopFactory>,
    /// G8e: `/api/steward/brain` kapıları ([`crate::Hooks::steward_brain`]); `None` = uç kaydedilmez.
    pub steward_brain: Option<crate::brain_route::BrainPorts>,
    /// [`crate::Hooks::steward_up`]; `None` = `/api/steward/up` kaydedilmez.
    pub steward_up: Option<crate::up_route::UpFactory>,
    /// Süreç başına TEK oturum çekirdeği (`session_hook` + `ho_stop` paylaşır): [`RouteCtx::shared_session_svc`].
    pub session_svc: Arc<SessionSvcCell>,
    /// `/api/orch` koşu durumu: rotalar (`orch_hook`) ve status `orch.active` katmanı paylaşır.
    pub orch_state: Arc<cops_ep_orch::OrchState>,
}

/// Oturum çekirdeğinin tembel, tek seferlik kurulumu (`ShadowCell` kalıbı).
#[derive(Default)]
pub struct SessionSvcCell(
    std::sync::OnceLock<Result<Arc<cops_session_svc::SessionSvc>, &'static str>>,
);

impl std::fmt::Debug for SessionSvcCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "SessionSvcCell({})",
            if self.0.get().is_some_and(Result::is_ok) {
                "kurulu"
            } else {
                "boş"
            }
        )
    }
}

impl RouteCtx {
    /// `session_hook` ve `ho_stop` için TEK `SessionSvc` (aynı ad kilidi, aynı spawn çalışma zamanı, aynı K14 fabrikası).
    /// `Err(neden)` = kurulamadı (`--dist`/HOME yok, biçim yanlış, durum dizini UTF-8 değil); sonuç (neden dahil) önbelleklenir.
    pub fn shared_session_svc(&self) -> Result<Arc<cops_session_svc::SessionSvc>, &'static str> {
        self.session_svc
            .0
            .get_or_init(|| crate::session_hook::build_session_svc(self).map(Arc::new))
            .clone()
    }
}

/// Gölge yoklayıcının tembel, tek seferlik kurulumu.
#[derive(Default)]
pub struct ShadowCell(std::sync::OnceLock<Option<Arc<cops_ep_hosts::shadow::Shadow>>>);

impl std::fmt::Debug for ShadowCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ShadowCell({})",
            self.0.get().is_some_and(Option::is_some)
        )
    }
}

/// B3b-2: yazıcı kipindeki gölge (varsa); iç uç `/api/_internal/hosts-cache` yalnız bununla kurulur. `register` SONRASI çağrılır
/// (gölge tembel kurulur).
pub fn owner_shadow(ctx: &RouteCtx) -> Option<Arc<cops_ep_hosts::shadow::Shadow>> {
    ctx.shadow
        .0
        .get()
        .and_then(Clone::clone)
        .filter(|s| s.is_owner())
}

/// Gölge yoklayıcı: `front_poller_shadow` varken, tek kullanıcıda ve imzalı iletim dosyaları YOKken (imzacı B3a-2).
pub(crate) fn shadow_of(ctx: &RouteCtx) -> Option<Arc<cops_ep_hosts::shadow::Shadow>> {
    ctx.shadow
        .0
        .get_or_init(|| {
            if !cops_ep_hosts::shadow::enabled(&ctx.state_dir) {
                return None;
            }
            if ctx.multi_user {
                eprintln!("copsd: poller gölgesi kapalı: yerel uç yetki kancası takılı");
                return None;
            }
            if cops_ep_hosts::fwd_present(&ctx.state_dir) {
                eprintln!(
                    "copsd: poller gölgesi kapalı: imzalı iletim dosyaları var (imzacı B3a-2)"
                );
                return None;
            }
            let path = ctx.state_dir.join("hosts.json");
            if cops_ep_hosts::shadow::owner_enabled(&ctx.state_dir) {
                // B3b-2 yazıcı kipi: adres terfisini copsd yazar. Yazma için ayrı, salt okuma OLMAYAN `StateDocs` (C6a kalıbı).
                eprintln!("copsd: poller yazıcı kipi (B3b-2) açık: hosts.json terfisi copsd'de");
                let dir = StateDir::at(&ctx.state_dir);
                let docs =
                    StateDocs::new(dir.clone()).with_logger(|m| eprintln!("copsd: statedocs {m}"));
                let docs = if ctx.db != dir.db() {
                    docs.with_db_path(&ctx.db)
                } else {
                    docs
                };
                let src = cops_ep_hosts::shadow::WritingSource {
                    docs: Arc::new(docs),
                    path,
                };
                return Some(Arc::new(cops_ep_hosts::shadow::Shadow::start_with(
                    Arc::new(src),
                    true,
                )));
            }
            let hosts = Arc::new(cops_ep_hosts::StateHosts {
                docs: ctx.state.clone(),
                path,
            });
            Some(Arc::new(cops_ep_hosts::shadow::Shadow::start(hosts)))
        })
        .clone()
}

/// [`cops_ep_status::RemoteRows`] bağdaştırıcısı: gölge önbelleğinden `merge_status`.
struct ShadowRemote(Arc<cops_ep_hosts::shadow::Shadow>);

impl cops_ep_status::RemoteRows for ShadowRemote {
    fn rows(
        &self,
        open_mirrors: &std::collections::HashSet<String>,
        by_cwd: bool,
    ) -> Option<cops_state::Map> {
        let v = self.0.remote_rows(open_mirrors, by_cwd)?;
        match cops_state::Json::parse(&v.to_string()).ok()? {
            cops_state::Json::Object(m) => Some(m),
            _ => None,
        }
    }
}

/// [`RouteCtx::ws`]: bilet deposu (süreç başına TEK; vekil köprüsü de bunu kullanır), panel token dosyası, Python iç portu.
#[derive(Clone)]
pub struct WsWiring {
    pub tickets: Arc<cops_proxy::ws_ticket::TicketStore>,
    pub token_file: PathBuf,
    /// Python'un verdiği biletleri tüketmek için iç uç (`/api/_internal/ws-ticket/consume`); `None` = yalnız Rust biletleri.
    pub python: Option<(SocketAddr, Arc<FrontSecret>)>,
}

impl std::fmt::Debug for WsWiring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "WsWiring({}, python={:?})",
            self.token_file.display(),
            self.python.as_ref().map(|p| p.0)
        )
    }
}

/// [`RouteCtx::status`]: Python iç portu, ön kapı gizlisi, panel token dosyası, `--dist` ve ortam.
#[derive(Clone)]
pub struct StatusWiring {
    pub upstream: SocketAddr,
    pub front: Arc<FrontSecret>,
    pub token_file: PathBuf,
    pub dist: PathBuf,
    /// Sağlayıcı okumalarının ortamı (canlıda süreç ortamı; test sabit liste verir).
    pub env: cops_providers::real::Env,
}

impl std::fmt::Debug for StatusWiring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StatusWiring({})", self.upstream)
    }
}

impl RouteCtx {
    /// `state_dir` altındaki durum belgeleri + süreç ortamı. Dosya/DB'ye dokunmaz. `db` durum dizinindekinden farklıysa
    /// (`--db`) iki `StateDocs` de onu okur (R-B1-3: copsd'nin tüm yerel uçları tek DB); aynıysa ortam kuralı
    /// (`CLAUDEOPS_DB_URL`, Python ile aynı).
    pub fn new(state_dir: PathBuf, db: PathBuf, instances: PathBuf) -> RouteCtx {
        let explicit = db != StateDir::at(&state_dir).db();
        let mk = || {
            let d = StateDocs::new(StateDir::at(&state_dir));
            if explicit {
                d.with_db_path(&db)
            } else {
                d
            }
        };
        RouteCtx {
            listen_port: None,
            docs: Arc::new(ReadDocs::from_docs(mk())),
            state: Arc::new(
                mk().into_read_only()
                    .with_logger(|m| eprintln!("copsd: statedocs {m}")),
            ),
            env: SysEnv::from_process(),
            tmux: cops_tmux::Tmux::cops(),
            multi_user: false,
            status: None,
            wake: Arc::default(),
            shadow: Arc::default(),
            session_mcp: None,
            session_open_block: None,
            status_prewarm: false,
            review: None,
            ho_stop: None,
            ho_stop_factory: None,
            steward_brain: None,
            steward_up: None,
            session_svc: Arc::default(),
            orch_state: Arc::default(),
            ws: WsWiring {
                tickets: Arc::new(cops_proxy::ws_ticket::TicketStore::new()),
                token_file: state_dir.join("web.token"),
                python: None,
            },
            state_dir,
            db,
            instances,
        }
    }
}

/// B3a-3 (`cops_ep_hosts::post_forward`): uzak `host` taşıyan `POST /api/term/*` ve `/api/files/validate`. YALNIZ durum dizininde
/// [`cops_ep_hosts::post_forward::ACTIVATION_FILE`] varsa (açılışta) ve tek kullanıcıda; yoksa [`RemotePosts::wrap`] kancayı
/// aynen geri verir. `host` gövdede olduğu için ikinci aday olamaz: yerel kanca SARILIR. Geri dönüş dosyayı sil (restart yok) ya da
/// `front_force_proxy` + SIGHUP.
pub(crate) struct RemotePosts {
    cfg: Option<Arc<cops_ep_hosts::RemoteCfg>>,
    wake: Arc<cops_proxy::gate::Wake>,
}

impl RemotePosts {
    fn new(ctx: &RouteCtx) -> RemotePosts {
        let on = ctx
            .state_dir
            .join(cops_ep_hosts::post_forward::ACTIVATION_FILE)
            .is_file();
        if on && ctx.multi_user {
            eprintln!("copsd: uzak host POST vekili Python'da: yerel uç yetki kancası takılı");
        }
        let cfg = (on && !ctx.multi_user).then(|| {
            Arc::new(cops_ep_hosts::RemoteCfg {
                client: Arc::new(cops_hosts::HostClient::default()),
                hosts: Arc::new(cops_ep_hosts::StateHosts {
                    docs: ctx.state.clone(),
                    path: ctx.state_dir.join("hosts.json"),
                }),
                state_dir: ctx.state_dir.clone(),
            })
        });
        RemotePosts {
            cfg,
            wake: ctx.wake.clone(),
        }
    }

    pub(crate) fn wrap(
        &self,
        path: &'static str,
        local: Arc<dyn cops_proxy::gate::RouteHook>,
    ) -> Arc<dyn cops_proxy::gate::RouteHook> {
        match &self.cfg {
            Some(cfg) => Arc::new(cops_ep_hosts::post_forward::RemotePostHook::new(
                path,
                cfg.clone(),
                Some(local),
                self.wake.clone(),
            )),
            None => local,
        }
    }

    /// Yerel dalı kayıtlı olmayan yollar (ör. `open-window` anahtarı kapalı): yalnız uzak dal, yerel istek Python'da.
    fn register_rest(&self, table: &mut RouteTable) {
        let Some(cfg) = &self.cfg else { return };
        for path in cops_ep_hosts::post_forward::PATHS {
            if table.routes().any(|r| r == ("POST", path)) {
                continue;
            }
            table.post(
                path,
                Arc::new(cops_ep_hosts::post_forward::RemotePostHook::new(
                    path,
                    cfg.clone(),
                    None,
                    self.wake.clone(),
                )),
            );
        }
        eprintln!(
            "copsd: uzak host POST vekili (B3a-3) açık: {} uç",
            cops_ep_hosts::post_forward::PATHS.len()
        );
    }
}

/// B2a (`cops-ep-term`, `docs/rs-ep-term.md`): `GET /api/term/output` ve `GET /api/term/history`, yalnız yerel pane (uzak
/// `host` ve imzalı iletim başlığı Python'a). `HOME` yoksa (süreç taraması kurulamaz, Python parola veritabanına düşer)
/// KAYDEDİLMEZ. İki uç tek çözüm önbelleğini paylaşır (Python'da da öyle).
fn register_term(
    table: &mut RouteTable,
    ctx: &RouteCtx,
    remote: &RemotePosts,
) -> Option<Arc<cops_ep_term::Term>> {
    let Some(home) = ctx.env.home.as_deref().filter(|h| !h.is_empty()) else {
        eprintln!("copsd: /api/term/ Python'da: HOME yok");
        return None;
    };
    let term = cops_ep_term::Term::with_resolver(
        Box::new(cops_ep_term::SysProbe {
            scan: cops_procscan::Config::for_dirs(std::path::Path::new(home), &ctx.state_dir),
            docs: ctx.state.clone(),
            tmux: ctx.tmux.clone(),
        }),
        ctx.tmux.clone(),
        term_resolver(ctx),
    );
    table.get(
        cops_ep_term::OUTPUT_PATH,
        Arc::new(cops_ep_term::OutputHook(term.clone())),
    );
    table.get(
        cops_ep_term::HISTORY_PATH,
        Arc::new(cops_ep_term::HistoryHook(term.clone())),
    );
    // C2: yazma uçları (`/api/term/input|key|raw|resize|set-mode`), yalnız tek kullanıcıda: çok kullanıcıda yetki gövdedeki ada
    // bağlı ve kişiye bağlı kimlik Rust'ta yok (plan Y5), Python cevaplar. Beşi tek aile: `front_force_proxy` + SIGHUP ile birlikte döner.
    if !ctx.multi_user {
        for path in cops_ep_term::write::PATHS {
            let local = Arc::new(cops_ep_term::write::WriteHook::new(term.clone(), path));
            table.post(path, remote.wrap(path, local));
        }
        // C2 ailesi: `POST /api/context` (pane'e `/context` yazar), AYRI anahtar, varsayılan KAPALI.
        if ctx
            .state_dir
            .join(cops_ep_term::context::ACTIVATION_FILE)
            .is_file()
        {
            table.post(
                cops_ep_term::context::PATH,
                Arc::new(cops_ep_term::context::ContextHook(term.clone())),
            );
        }
        crate::term_window::register_open(table, ctx, &term, remote);
        crate::term_window::register_mirror(table, ctx, &term);
    }
    Some(term)
}

/// B2b: WS bileti Rust'ta mı doğar (tek sahip). Çok kullanıcıda (yerel uç yetki kancası takılı) bilet kişiye bağlıdır ve
/// kimliği Rust bilemez (`LocalAuth` yalnız karar döner): bilet de `/ws/term` de Python'da kalır, vekil köprüsü takılmaz.
pub fn ws_tickets_owned(ctx: &RouteCtx) -> bool {
    !ctx.multi_user
}

/// B2b (`cops-ep-term::ws`, `docs/rs-ep-term.md` "B2b"): `POST /api/ws-ticket` (bilet deposu) ve `GET /ws/term` yerel dalı
/// (`term` yoksa, yani `HOME` yoksa yalnız bilet ucu). Yalnız [`ws_tickets_owned`].
fn register_ws(table: &mut RouteTable, ctx: &RouteCtx, term: Option<Arc<cops_ep_term::Term>>) {
    if !ws_tickets_owned(ctx) {
        eprintln!("copsd: /ws/term ve /api/ws-ticket Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let mk = |term: Arc<cops_ep_term::Term>| {
        let mut c = cops_ep_term::ws::WsCfg::new(
            term,
            ctx.ws.tickets.clone(),
            cops_auth::Token::from_file(&ctx.ws.token_file),
        );
        c.python = ctx.ws.python.clone();
        Arc::new(c)
    };
    let cfg = match term {
        Some(t) => {
            let cfg = mk(t);
            table.ws(
                cops_ep_term::ws::WS_TERM_PATH,
                Arc::new(cops_ep_term::ws::WsTermHook(cfg.clone())),
            );
            cfg
        }
        // Bilet ucu terminale dokunmaz: kullanılmayan bir bağlam yeter.
        None => mk(cops_ep_term::Term::new(
            Box::new(cops_ep_term::NoSessions),
            ctx.tmux.clone(),
        )),
    };
    table.own_auth(
        "POST",
        cops_ep_term::ws::WS_TICKET_PATH,
        Arc::new(cops_ep_term::ws::TicketHook(cfg)),
    );
}

/// Python iç dilimi: loopback GET + ön kapı gizlisi.
struct PySlice(StatusWiring);

impl cops_ep_status::SliceSource for PySlice {
    fn fetch(&self, path_and_query: String) -> BoxFut<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            cops_proxy::internal_get(
                self.0.upstream,
                &self.0.front,
                &path_and_query,
                SLICE_LIMIT,
                SLICE_TIMEOUT,
            )
            .await
        })
    }
}

/// C6c dilim 6: orch Rust'tayken Python dilimindeki `orch_active` Rust durumundan yazılır.
struct OrchSlice(PySlice, Arc<crate::orch_hook::ActiveSource>);

impl cops_ep_status::SliceSource for OrchSlice {
    fn fetch(&self, path_and_query: String) -> BoxFut<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            let body = self.0.fetch(path_and_query).await?;
            // belge okuması (db kipinde SQLite, 5 sn'ye dek bekler) tokio iş parçacığını tutmasın; panik = dilim yok
            let orch = self.1.clone();
            tokio::task::spawn_blocking(move || orch.apply(body))
                .await
                .ok()
        })
    }
}

const SLICE_LIMIT: usize = 4 * 1024 * 1024;
const SLICE_TIMEOUT: Duration = Duration::from_secs(5);

/// Yerel dosya uçlarının ortak bağlamı (`HOME` ve `web.token` ister, çok kullanıcıda yok).
fn files_cfg(ctx: &RouteCtx, what: &str) -> Option<Arc<cops_ep_files::hooks::FilesCfg>> {
    let refuse = |why: &str| {
        eprintln!("copsd: {what} Python'da: {why}");
        None
    };
    if ctx.multi_user {
        return refuse("yerel uç yetki kancası takılı");
    }
    let Some(home) = ctx.env.home.as_deref().filter(|h| !h.is_empty()) else {
        return refuse("HOME yok");
    };
    let home = std::path::Path::new(home);
    Some(Arc::new(cops_ep_files::hooks::FilesCfg::system(
        cops_auth::Token::from_file(&ctx.ws.token_file),
        cops_procscan::Config::for_dirs(home, &ctx.state_dir),
        home.join(".claude").join("projects"),
        ctx.state_dir.clone(),
    )))
}

/// C6b (`docs/rs-ep-files.md`): `POST /api/files/ticket` + `GET /readfile/*`. YALNIZ durum dizininde
/// [`cops_ep_files::ACTIVATION_FILE`] varsa, tek kullanıcıda, `HOME` ve `web.token` varken kaydedilir (varsayılan KAPALI).
fn register_files(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx.state_dir.join(cops_ep_files::ACTIVATION_FILE).is_file() {
        return;
    }
    let Some(cfg) = files_cfg(ctx, "/readfile ve /api/files/ticket") else {
        return;
    };
    table.post(
        cops_ep_files::hooks::TICKET_PATH,
        Arc::new(cops_ep_files::hooks::TicketHook(cfg.clone())),
    );
    table.own_auth(
        "GET",
        cops_ep_files::hooks::READFILE_PATTERN,
        Arc::new(cops_ep_files::hooks::ReadfileHook(cfg)),
    );
}

/// C6b+ dosya gezgini okumaları (`cops_ep_files::browse`): `GET /api/files/list|read`, yalnız yerel host. AYRI anahtar
/// ([`cops_ep_files::browse::ACTIVATION_FILE`], açılışta; varsayılan KAPALI). Uzak host isteği sıradaki adaya
/// ([`register_hosts`]) ya da Python'a düşer. `validate` ve yazan uçlar bağlı DEĞİL.
fn register_files_browse(table: &mut RouteTable, ctx: &RouteCtx) {
    use cops_ep_files::browse;
    if !ctx.state_dir.join(browse::ACTIVATION_FILE).is_file() {
        return;
    }
    let Some(cfg) = files_cfg(ctx, "/api/files/list|read") else {
        return;
    };
    table.get(
        browse::LIST_PATH,
        Arc::new(browse::BrowseHook::list(cfg.clone())),
    );
    table.get(browse::READ_PATH, Arc::new(browse::BrowseHook::read(cfg)));
    eprintln!("copsd: GET /api/files/list|read (yerel) Rust'ta");
}

/// Dosya gezgini YAZAN uçlar (`cops_ep_files::mutate`): `POST /api/files/{delete,rename,mkdir,write}`, yalnız yerel host
/// (uzak `host` ve imzalı iletim kancada `None` = Python/uzak vekil). AYRI anahtar ([`cops_ep_files::mutate::ACTIVATION_FILE`],
/// açılışta; varsayılan KAPALI). Yetki `cops-auth` tablosunda (`files.write`).
fn register_files_mutate(table: &mut RouteTable, ctx: &RouteCtx) {
    use cops_ep_files::mutate;
    if !ctx.state_dir.join(mutate::ACTIVATION_FILE).is_file() {
        return;
    }
    let Some(cfg) = files_cfg(ctx, "/api/files/delete|rename|mkdir|write") else {
        return;
    };
    for p in mutate::PATHS {
        table.post(p, Arc::new(mutate::MutateHook::new(cfg.clone(), p)));
    }
    eprintln!("copsd: POST /api/files/delete|rename|mkdir|write (yerel) Rust'ta");
}

/// Dosya ailesinin kalan yerel uçları, HER BİRİ ayrı anahtarla (açılışta; varsayılan KAPALI): `POST /api/files/validate`
/// ([`cops_ep_files::browse::VALIDATE_ACTIVATION_FILE`]), `POST /api/vscode/open` ([`cops_ep_files::vscode::ACTIVATION_FILE`]),
/// `GET /api/files/download` yerel dalı ([`cops_ep_files::DOWNLOAD_ACTIVATION_FILE`]; uzak host ikinci aday, [`register_hosts`]).
fn register_files_rest(table: &mut RouteTable, ctx: &RouteCtx, remote: &RemotePosts) {
    use cops_ep_files::{browse, download, vscode};
    let on = |f: &str| ctx.state_dir.join(f).is_file();
    if on(browse::VALIDATE_ACTIVATION_FILE) {
        if let Some(cfg) = files_cfg(ctx, "/api/files/validate") {
            table.post(
                browse::VALIDATE_PATH,
                remote.wrap(browse::VALIDATE_PATH, Arc::new(browse::ValidateHook(cfg))),
            );
            eprintln!("copsd: POST /api/files/validate (yerel) Rust'ta");
        }
    }
    if on(vscode::ACTIVATION_FILE) {
        if let Some(cfg) = files_cfg(ctx, "/api/vscode/open") {
            table.post(
                vscode::PATH,
                Arc::new(vscode::VscodeHook::new(cfg, Arc::new(vscode::SystemCode))),
            );
            eprintln!("copsd: POST /api/vscode/open (yerel) Rust'ta");
        }
    }
    if on(cops_ep_files::DOWNLOAD_ACTIVATION_FILE) {
        if let Some(cfg) = files_cfg(ctx, "/api/files/download") {
            table.stream_get(
                download::DOWNLOAD_PATH,
                Arc::new(download::DownloadHook(cfg)),
            );
            eprintln!("copsd: GET /api/files/download (yerel) Rust'ta");
        }
    }
}

/// Akışlı yükleme (TBD#483 s.2, B3a-2): `POST /api/files/upload` TEK kancada. Yerel dal AYRI anahtar
/// (`front_upload_local`), uzak `host` dalı AYRI anahtar (`front_upload_remote`; ayrıca istek başına `front_hosts_local`
/// ister). Varsayılan KAPALI; çok kullanıcıda kayıt YOK.
fn register_upload(table: &mut RouteTable, ctx: &RouteCtx) {
    let local_on = ctx
        .state_dir
        .join(cops_ep_files::UPLOAD_ACTIVATION_FILE)
        .is_file();
    let remote_on = ctx
        .state_dir
        .join(cops_ep_hosts::upload::REMOTE_UPLOAD_ACTIVATION_FILE)
        .is_file();
    if !local_on && !remote_on {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: /api/files/upload Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let local: Option<Arc<dyn cops_proxy::gate::StreamHook>> = if local_on {
        files_cfg(ctx, "/api/files/upload (yerel)")
            .map(|c| Arc::new(cops_ep_files::upload::UploadHook(c)) as _)
    } else {
        None
    };
    if !remote_on {
        if let Some(l) = local {
            table.stream_post(cops_ep_files::upload::UPLOAD_PATH, l);
        }
        return;
    }
    let cfg = Arc::new(cops_ep_hosts::RemoteCfg {
        client: Arc::new(cops_hosts::HostClient::default()),
        hosts: Arc::new(cops_ep_hosts::StateHosts {
            docs: ctx.state.clone(),
            path: ctx.state_dir.join("hosts.json"),
        }),
        state_dir: ctx.state_dir.clone(),
    });
    table.stream_post(
        cops_ep_files::upload::UPLOAD_PATH,
        Arc::new(cops_ep_hosts::upload::RemoteUploadHook::new(cfg, local)),
    );
    eprintln!("copsd: /api/files/upload uzak host dalı (B3a-2) açık");
}

/// C6d (`docs/rs-ep-desktop.md`): `GET /desktop/viewer.js|gestures.js` + `/ws/desktop` (uzakgoz ham bayt köprüsü). YALNIZ durum
/// dizininde [`cops_ep_desktop::ACTIVATION_FILE`] varsa, tek kullanıcıda kaydedilir (varsayılan KAPALI). `/api/desktop/start|stop`
/// AYRI anahtar: [`register_desktop_daemon`].
fn register_desktop(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx
        .state_dir
        .join(cops_ep_desktop::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    if ctx.multi_user {
        return eprintln!("copsd: /ws/desktop Python'da: yerel uç yetki kancası takılı");
    }
    let daemon = cops_ep_desktop::daemon_from_files(
        ctx.state_dir.clone(),
        std::path::PathBuf::from("/proc"),
    );
    for (path, asset) in [
        (cops_ep_desktop::VIEWER_PATH, "viewer.js"),
        (cops_ep_desktop::GESTURES_PATH, "gestures.js"),
    ] {
        table.get(
            path,
            Arc::new(cops_ep_desktop::AssetHook {
                daemon: daemon.clone(),
                path,
                asset,
            }),
        );
    }
    table.ws(
        cops_ep_desktop::WS_PATH,
        Arc::new(cops_ep_desktop::WsDesktopHook {
            token: cops_auth::Token::from_file(&ctx.ws.token_file),
            daemon,
        }),
    );
}

/// `POST /api/desktop/start|stop` (`cops_ep_desktop::daemon`, süreç sahibi copsd). YALNIZ durum dizininde
/// [`cops_ep_desktop::daemon::ACTIVATION_FILE`] varsa (açılışta), tek kullanıcıda, `HOME` dolu ve `--dist` `py/webui/dist`
/// iken (depo kökü: `bin/uzakgoz`) kaydedilir; varsayılan KAPALI. Geri dönüş: dosyayı sil + restart ya da `front_force_proxy`.
fn register_desktop_daemon(table: &mut RouteTable, ctx: &RouteCtx) {
    use cops_ep_desktop::daemon;
    if !ctx.state_dir.join(daemon::ACTIVATION_FILE).is_file() {
        return;
    }
    if ctx.multi_user {
        return eprintln!("copsd: /api/desktop/* Python'da: yerel uç yetki kancası takılı");
    }
    let repo = ctx.status.as_ref().and_then(|w| {
        w.dist
            .ends_with("py/webui/dist")
            .then(|| w.dist.ancestors().nth(3))
            .flatten()
    });
    let (Some(repo), true) = (repo, ctx.env.home.as_deref().is_some_and(|h| !h.is_empty())) else {
        return eprintln!("copsd: /api/desktop/* Python'da: --dist ya da HOME yok");
    };
    let (dir, env) = (StateDir::at(&ctx.state_dir), ctx.env.clone());
    let sys = daemon::RealSys::new(Arc::new(move || {
        cops_state::settings::load(&dir).uzakgoz_config(&env)
    }));
    let manager = Arc::new(daemon::DaemonManager::new(
        daemon::DaemonPaths::from_dirs(&ctx.state_dir, repo),
        Arc::new(sys),
    ));
    let sink = ctx.wake.clone();
    let wake: daemon::Wake = Arc::new(move || cops_proxy::gate::WakeSink::wake(sink.as_ref()));
    table.post(
        daemon::START_PATH,
        Arc::new(daemon::DesktopLifecycleHook::start(
            manager.clone(),
            wake.clone(),
        )),
    );
    table.post(
        daemon::STOP_PATH,
        Arc::new(daemon::DesktopLifecycleHook::stop(manager, wake)),
    );
    eprintln!("copsd: POST /api/desktop/start|stop Rust'ta");
}

/// C6d ses (`docs/rs-ep-desktop.md` "Ses akışı"): `GET /api/audio/state` + `GET /api/audio/live.mp3`. YALNIZ durum dizininde
/// [`cops_ep_desktop::audio::ACTIVATION_FILE`] varsa, tek kullanıcıda kaydedilir (varsayılan KAPALI).
fn register_audio(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx
        .state_dir
        .join(cops_ep_desktop::audio::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    if ctx.multi_user {
        return eprintln!("copsd: /api/audio Python'da: yerel uç yetki kancası takılı");
    }
    let hooks =
        cops_ep_desktop::audio::AudioHooks::new(Arc::new(cops_ep_desktop::audio::SystemAudio));
    table.get(
        cops_ep_desktop::audio::STATE_PATH,
        Arc::new(cops_ep_desktop::audio::StateHook(hooks.clone())),
    );
    table.stream_get(
        cops_ep_desktop::audio::LIVE_PATH,
        Arc::new(cops_ep_desktop::audio::LiveHook(hooks)),
    );
}

/// D2a-3 (`docs/rs-ep-status.md`): `GET /api/status`. YALNIZ durum dizininde [`cops_ep_status::ACTIVATION_FILE`] varsa
/// (açılışta bakılır) kaydedilir. Yetki kancası takılıyken (çok kullanıcı; K3 süzgeci Rust'ta yok), `--dist`/`HOME` yokken
/// ya da `--instances` durum dizini dışındayken KAYDEDİLMEZ.
fn register_status(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx
        .state_dir
        .join(cops_ep_status::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    let refuse = |why: &str| eprintln!("copsd: /api/status Python'da: {why}");
    if ctx.multi_user {
        return refuse("yerel uç yetki kancası takılı");
    }
    if ctx.instances != StateDir::at(&ctx.state_dir).instances_json() {
        return refuse("--instances durum dizini dışında");
    }
    let (Some(w), Some(home)) = (&ctx.status, ctx.env.home.as_deref()) else {
        return refuse("--dist ya da HOME yok");
    };
    // D2a-4: uzak satırlar Rust önbelleğinden (yalnız gölge açıkken ve `front_status_remote` varken; taze değilse Python dilimi).
    let remote: Option<Arc<dyn cops_ep_status::RemoteRows>> = ctx
        .state_dir
        .join(cops_ep_status::REMOTE_FILE)
        .is_file()
        .then(|| shadow_of(ctx))
        .flatten()
        .map(|s| Arc::new(ShadowRemote(s)) as Arc<dyn cops_ep_status::RemoteRows>);
    if remote.is_some() {
        eprintln!("copsd: /api/status uzak satırları Rust önbelleğinden (D2a-4)");
    }
    let hook = cops_ep_status::StatusHook::new(cops_ep_status::StatusConfig {
        docs: ctx.state.clone(),
        home: home.to_string(),
        state_dir: ctx.state_dir.clone(),
        dist: w.dist.clone(),
        procs: cops_procscan::Config::for_dirs(std::path::Path::new(home), &ctx.state_dir),
        tmux: ctx.tmux.clone(),
        token: cops_auth::Token::from_file(&w.token_file),
        env: w.env.clone(),
        path_env: w.env.get("PATH").map(Into::into),
        diag_log: cops_ep_state::diag::diag_log_path(
            &ctx.state_dir,
            std::env::var_os("CLAUDEOPS_DIAG_LOG"),
        ),
        slice: match crate::orch_hook::active_source(ctx) {
            Some(orch) => Arc::new(OrchSlice(PySlice(w.clone()), Arc::new(orch))),
            None => Arc::new(PySlice(w.clone())),
        },
        remote,
    });
    match hook {
        // `get`: kimliği vekil denetler (yetkisiz 401, diğer yerel uçlar gibi); `may_pass` yalnız bu kayıt türünde işler
        Ok(h) => {
            let h = Arc::new(h);
            if ctx.status_prewarm {
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    let p = h.clone();
                    rt.spawn(async move {
                        if !p.prewarm().await {
                            eprintln!("copsd: status_prewarm_failed");
                        }
                    });
                }
            }
            table.get(cops_ep_status::STATUS_PATH, h.clone());
            register_status_ws(table, ctx, h);
        }
        Err(why) => refuse(why),
    }
}

/// D2a-5: `GET /ws` (fleet durum yayını). YALNIZ [`cops_ep_status::wsstatus::ACTIVATION_FILE`] varken (açılışta bakılır) ve
/// çok kullanıcıda DEĞİLKEN (K3 süzgeci Rust'ta yok). Yayın gövdesi `/api/status` kancasının AYNI hesabıdır (eşzamanlı istekler
/// tek hesabı paylaşır); C3 uyandırması `ctx.wake` (vekil Python yanıtlarından besler).
fn register_status_ws(
    table: &mut RouteTable,
    ctx: &RouteCtx,
    status: Arc<cops_ep_status::StatusHook>,
) {
    if !ctx
        .state_dir
        .join(cops_ep_status::wsstatus::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    if !ws_tickets_owned(ctx) {
        return eprintln!("copsd: /ws Python'da: yerel uç yetki kancası takılı");
    }
    let mut cfg = cops_ep_term::ws::WsCfg::new(
        cops_ep_term::Term::new(Box::new(cops_ep_term::NoSessions), ctx.tmux.clone()),
        ctx.ws.tickets.clone(),
        cops_auth::Token::from_file(&ctx.ws.token_file),
    );
    cfg.python = ctx.ws.python.clone();
    table.ws(
        cops_ep_status::wsstatus::WS_PATH,
        Arc::new(cops_ep_status::wsstatus::WsStatusHook::new(
            Arc::new(cfg),
            status,
            ctx.wake.clone(),
        )),
    );
    eprintln!("copsd: /ws (D2a-5) Rust'ta");
}

/// C1 (`index::IndexHook`): `GET /` panel index.html. `--dist` yokken ya da çok kullanıcıda (yetki kancası takılı: Python
/// 302 ile giriş sayfasına yönlendirir) KAYDEDİLMEZ.
fn register_index(table: &mut RouteTable, ctx: &RouteCtx) {
    if ctx.multi_user {
        return;
    }
    let Some(w) = &ctx.status else {
        eprintln!("copsd: GET / Python'da: --dist yok");
        return;
    };
    table.get(
        crate::index::ROOT_PATH,
        Arc::new(crate::index::IndexHook::new(w.dist.clone())),
    );
}

/// Terminal uçlarının çözüm önbelleği: çok kullanıcıda yalnız tam ad ([`RouteCtx::multi_user`]).
pub fn term_resolver(ctx: &RouteCtx) -> cops_ep_term::resolve::Resolver {
    let r = cops_ep_term::resolve::Resolver::default();
    if ctx.multi_user {
        r.exact_only()
    } else {
        r
    }
}

/// B4 (`cops-ep-steward`, `docs/rs-ep-steward.md`): `/api/steward/*` salt okuma dilimi. Çok kullanıcıda hiçbiri istek
/// üstlenmez (Python cevaplar).
fn register_steward(table: &mut RouteTable, ctx: &RouteCtx) {
    for e in cops_ep_steward::Endpoint::ALL {
        table.get(
            e.path(),
            Arc::new(cops_ep_steward::StewardHook::new(
                e,
                ctx.state.clone(),
                ctx.multi_user,
            )),
        );
    }
}

/// G7 (`cops-ep-steward::getplus`): salt dosyadan cevaplanan `GET /api/steward/{projects,jobs,services}`. VARSAYILAN KAPALI:
/// YALNIZ durum dizininde [`cops_ep_steward::getplus::ACTIVATION_FILE`] varsa (açılışta bakılır) ve çok kullanıcı kipinde DEĞİLKEN.
/// Geri dönüş: dosyayı sil + restart, ya da `front_force_proxy`ye `/api/steward/<uç>` + SIGHUP.
fn register_steward_get(table: &mut RouteTable, ctx: &RouteCtx) {
    if ctx.multi_user
        || !ctx
            .state_dir
            .join(cops_ep_steward::getplus::ACTIVATION_FILE)
            .is_file()
    {
        return;
    }
    let ports: Arc<dyn cops_ep_steward::getports::GetPorts> =
        Arc::new(cops_ep_steward::getports::DocsOnlyPorts);
    for e in cops_ep_steward::getplus::PlusEndpoint::DOCS_ONLY {
        table.get(
            e.path(),
            Arc::new(cops_ep_steward::getplus::StewardPlusHook::new(
                e,
                ctx.state.clone(),
                ports.clone(),
                ctx.multi_user,
            )),
        );
    }
    eprintln!("copsd: steward GET (projects/jobs/services) Rust'ta");
}

/// C4 (`cops-ep-steward::posthook`): D sınıfı `/api/steward/*` POST uçları. VARSAYILAN KAPALI: YALNIZ durum dizininde
/// [`cops_ep_steward::posthook::ACTIVATION_FILE`] varsa (açılışta bakılır) ve çok kullanıcı kipinde DEĞİLKEN kaydedilir. Yazım
/// kipinde AYRI bir `StateDocs` (copsd'nin `docs`u salt okumadır, R2); yazımdan sonra `/ws` yayını `ctx.wake` ile uyandırılır.
/// Geri dönüş: dosyayı sil + restart, ya da `front_force_proxy`ye `/api/steward/<uç>` + SIGHUP.
fn register_steward_post(
    table: &mut RouteTable,
    ctx: &RouteCtx,
) -> Option<Arc<dyn cops_proxy::gate::RouteHook>> {
    if !ctx
        .state_dir
        .join(cops_ep_steward::posthook::ACTIVATION_FILE)
        .is_file()
    {
        return None;
    }
    if ctx.multi_user {
        eprintln!("copsd: steward POST Python'da: yerel uç yetki kancası takılı");
        return None;
    }
    let docs = Arc::new(
        StateDocs::new(StateDir::at(&ctx.state_dir))
            .with_logger(|m| eprintln!("copsd: statedocs {m}")),
    );
    // `skip` canlı oturum çözücüsü (`find_sessions`) ister: `HOME` yoksa süreç taraması kurulamaz, `skip` Python'da kalır.
    let scan = ctx
        .env
        .home
        .as_deref()
        .filter(|h| !h.is_empty())
        .map(|h| cops_procscan::Config::for_dirs(std::path::Path::new(h), &ctx.state_dir));
    let hook = Arc::new(cops_ep_steward::posthook::StewardPostHook::new(
        docs,
        ctx.wake.clone(),
        ctx.multi_user,
        scan,
    ));
    let paths = hook.paths();
    // C9: reviewer HTTP yüzü açıksa `review/pool` ve `review/export` ona aittir (ep-steward kancası onun İÇİNDE önce sorulur).
    let review_on = review_active(ctx);
    for p in paths.iter().copied() {
        if review_on
            && crate::review::POST_PATHS.contains(&p)
            && [crate::review::EXPORT_PATH, cops_review_run::http::POOL].contains(&p)
        {
            continue;
        }
        table.post(p, hook.clone());
    }
    eprintln!("copsd: steward POST (C4) açık: {} uç", paths.len());
    Some(hook)
}

/// C9: reviewer HTTP yüzü kaydedilecek mi (`front_review` dosyası + tek kullanıcı + gömen ikili `Hooks::review` verdi).
fn review_active(ctx: &RouteCtx) -> bool {
    ctx.review.is_some()
        && !ctx.multi_user
        && ctx.state_dir.join(crate::review::ACTIVATION_FILE).is_file()
}

/// C9 (`crate::review`, `docs/rs-c9.md`): GET `review/state|live|chat|runs` + POST `review/run|cancel|verify|pool|export`.
/// VARSAYILAN KAPALI. `inner` = ep-steward POST kancası (yerel `pool` kolları ve yerel export için; açık değilse `None`).
fn register_review(
    table: &mut RouteTable,
    ctx: &RouteCtx,
    inner: Option<Arc<dyn cops_proxy::gate::RouteHook>>,
) {
    let Some(front) = ctx.review.clone().filter(|_| review_active(ctx)) else {
        return;
    };
    for p in crate::review::GET_PATHS {
        table.get(
            p,
            Arc::new(crate::review::ReviewGetHook::new(
                front.clone(),
                ctx.multi_user,
            )),
        );
    }
    let post = Arc::new(crate::review::ReviewPostHook::new(
        front,
        inner,
        ctx.wake.clone(),
        ctx.multi_user,
    ));
    for p in crate::review::POST_PATHS {
        table.post(p, post.clone());
    }
    eprintln!(
        "copsd: reviewer HTTP (C9) açık: {} GET + {} POST",
        crate::review::GET_PATHS.len(),
        crate::review::POST_PATHS.len()
    );
}

/// B3a-1 (`cops-ep-hosts`, `docs/rs-ep-hosts.md`): uzak `host` taşıyan GET okumaları (`GET_HOST_ROUTED_PATHS`) ve
/// `/api/files/download`. YALNIZ durum dizininde [`cops_ep_hosts::ACTIVATION_FILE`] varsa (açılışta bakılır) ve yerel uç
/// yetki kancası takılı DEĞİLKEN (tek kullanıcı; giden istek `LEGACY` adına) kaydedilir. Yerel dalı olan uçlarda (B1/B2a)
/// ikinci aday: yerel kanca önce sorulur, bu yüzden [`register`]in SONUNDA çağrılır. Çekirdekte imzalayıcı yok
/// (`HostClient::signer = None`); enterprise imzalı iletim dosyaları varken kanca isteği Python'a bırakır.
pub fn register_hosts(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx.state_dir.join(cops_ep_hosts::ACTIVATION_FILE).is_file() {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: uzak host vekili Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let cfg = Arc::new(cops_ep_hosts::RemoteCfg {
        client: Arc::new(cops_hosts::HostClient::default()),
        hosts: Arc::new(cops_ep_hosts::StateHosts {
            docs: ctx.state.clone(),
            path: ctx.state_dir.join("hosts.json"),
        }),
        state_dir: ctx.state_dir.clone(),
    });
    for ep in cops_ep_hosts::Endpoint::ALL {
        let hook = Arc::new(cops_ep_hosts::RemoteHook::new(ep, cfg.clone()));
        // list/read'in yerel dalı ayrı anahtarla (`register_files_browse`) gelir; `get_also` kayıt yoksa `get` gibidir.
        let local_optional = matches!(
            ep,
            cops_ep_hosts::Endpoint::FilesList
                | cops_ep_hosts::Endpoint::FilesRead
                | cops_ep_hosts::Endpoint::FilesDownload
                | cops_ep_hosts::Endpoint::CliStatus
                | cops_ep_hosts::Endpoint::SessionGraphical
                | cops_ep_hosts::Endpoint::TermChat
        );
        if ep.has_local_hook() || local_optional {
            table.get_also(ep.path(), hook);
        } else {
            table.get(ep.path(), hook);
        }
    }
    eprintln!(
        "copsd: uzak host vekili (B3a-1) açık: {} uç",
        cops_ep_hosts::Endpoint::ALL.len()
    );
}

/// rsremote: `GET /api/cli/status` YEREL dalı (`cops_ep_hosts::cli_status`, salt okuma). `front_cli_status_local` dosyası varsa
/// (açılışta; varsayılan KAPALI) ve çok kullanıcıda DEĞİLKEN kaydedilir; uzak `host` B3a vekiline (`get_also`) kalır, bu yüzden
/// [`register_hosts`]tan ÖNCE çağrılır. Geri dönüş dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
fn register_cli_status(table: &mut RouteTable, ctx: &RouteCtx) {
    if !cops_ep_hosts::cli_status::enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: GET /api/cli/status Python'da: yerel uç yetki kancası takılı");
        return;
    }
    table.get(
        cops_ep_hosts::cli_status::PATH,
        Arc::new(cops_ep_hosts::cli_status::CliStatusHook::new(
            ctx.state_dir.clone(),
            ctx.env.home.clone(),
        )),
    );
    eprintln!("copsd: GET /api/cli/status (rsremote, yerel) Rust'ta");
}

/// C5a (`registry_hook`): `POST /api/register|edit|labels`. YALNIZ durum dizininde [`crate::registry_hook::ACTIVATION_FILE`] varsa
/// (açılışta bakılır; varsayılan KAPALI). Geri dönüş `front_force_proxy` + SIGHUP.
fn register_registry(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx
        .state_dir
        .join(crate::registry_hook::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    let Some(h) = crate::registry_hook::RegistryHook::new(ctx) else {
        return;
    };
    let h = Arc::new(h);
    for p in [
        crate::registry_hook::REGISTER_PATH,
        crate::registry_hook::EDIT_PATH,
        crate::registry_hook::LABELS_PATH,
    ] {
        table.post(p, h.clone());
    }
    eprintln!("copsd: /api/register|edit|labels (C5a) Rust'ta");
}

/// rsremote (`forget_hook`): `POST /api/instances/forget`. YALNIZ durum dizininde [`crate::forget_hook::ACTIVATION_FILE`] varsa
/// (açılışta bakılır; varsayılan KAPALI). Geri dönüş dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
fn register_instances_forget(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx
        .state_dir
        .join(crate::forget_hook::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    let Some(h) = crate::forget_hook::ForgetHook::new(ctx) else {
        return;
    };
    table.post(crate::forget_hook::PATH, Arc::new(h));
    eprintln!("copsd: POST /api/instances/forget (rsremote) Rust'ta");
}

/// C5b/C5c (`session_hook`): `POST /api/start|new-chat|adopt` ([`crate::session_hook::OPEN_ACTIVATION_FILE`]) ve `POST /api/stop`
/// `force`/`exact` kolu ([`crate::session_hook::CLOSE_ACTIVATION_FILE`]). Dosyalar açılışta okunur; varsayılan KAPALI. Geri dönüş
/// `front_force_proxy` + SIGHUP. Canlıya alma ön koşulları `docs/rs-ep-session.md` §11.
///
/// B15: `defer_stop` (`front_ho_stop_local` açık) iken `POST /api/stop` BURADA kaydedilmez (tabloda aynı yol iki kez kaydedilemez):
/// oturum kancası dönüş değeriyle verilir, [`register_ho_stop`] onu `ho` kancasının İÇİNE alır (`ho_stop` modül belgesi).
fn register_session(
    table: &mut RouteTable,
    ctx: &RouteCtx,
    defer_stop: bool,
) -> Option<Arc<dyn cops_proxy::gate::RouteHook>> {
    let h = crate::session_hook::SessionHook::new(ctx)?;
    let paths = h.paths();
    let h = Arc::new(h);
    let mut deferred: Option<Arc<dyn cops_proxy::gate::RouteHook>> = None;
    for p in &paths {
        if defer_stop && *p == crate::session_hook::STOP_PATH {
            deferred = Some(h.clone());
            continue;
        }
        table.post(p, h.clone());
    }
    if !paths.is_empty() {
        eprintln!("copsd: {} (C5b/C5c) Rust'ta", paths.join("|"));
    }
    // W99: `POST /api/snapshot/resume` (ayrı etkinleştirme dosyası, ayrı kanca: uzun rota süre sınırı)
    if let Some(r) = h.resume_hook() {
        table.post(crate::session_hook::RESUME_PATH, Arc::new(r));
        eprintln!("copsd: {} (W99) Rust'ta", crate::session_hook::RESUME_PATH);
    }
    // W76: `POST /api/diag/ask` (ayrı etkinleştirme dosyası `front_diag_ask`)
    if let Some(r) = h.diag_ask_hook() {
        table.post(crate::session_hook::DIAG_ASK_PATH, Arc::new(r));
        eprintln!(
            "copsd: {} (W76) Rust'ta",
            crate::session_hook::DIAG_ASK_PATH
        );
    }
    // W92: `POST /api/snapshot/save` (ayrı etkinleştirme dosyası `front_snapshot_save`; oturum açmaz)
    if let Some(r) = h.save_hook() {
        table.post(crate::session_hook::SAVE_PATH, Arc::new(r));
        eprintln!("copsd: {} (W92) Rust'ta", crate::session_hook::SAVE_PATH);
    }
    deferred
}

/// B15 (`crate::ho_stop`, `docs/rs-stew.md`): `POST /api/stop` `ho:true` + `GET /api/stop/status`. `front` = [`crate::ho_stop::active`]
/// (`front_ho_stop_local` dosyası + tek kullanıcı + gömen ikili `Hooks::ho_stop`). `session_stop` = [`register_session`]in bu yol için
/// ertelediği oturum kancası (`front_session_close` açıksa): `/api/stop` TEK kayıttır, `ho` olmayan istekler ona devredilir.
fn register_ho_stop(
    table: &mut RouteTable,
    ctx: &RouteCtx,
    front: Option<Arc<dyn crate::ho_stop::HoStopFront>>,
    session_stop: Option<Arc<dyn cops_proxy::gate::RouteHook>>,
) {
    let Some(front) = front else { return };
    table.post(
        crate::ho_stop::STOP_PATH,
        Arc::new(crate::ho_stop::HoStopPostHook::new(
            front.clone(),
            session_stop,
            ctx.multi_user,
        )),
    );
    table.get(
        crate::ho_stop::STATUS_PATH,
        Arc::new(crate::ho_stop::HoStopGetHook::new(front, ctx.multi_user)),
    );
    eprintln!(
        "copsd: {} ho:true + {} (B15) Rust'ta",
        crate::ho_stop::STOP_PATH,
        crate::ho_stop::STATUS_PATH
    );
}

/// B3b-1: gölge yoklayıcının görünüm ucu (`docs/rs-ep-status.md` §13). Yazmaz, Python poller sürer.
fn register_poller_shadow(table: &mut RouteTable, ctx: &RouteCtx) {
    let Some(shadow) = shadow_of(ctx) else { return };
    table.get(
        cops_ep_hosts::shadow::SHADOW_PATH,
        Arc::new(cops_ep_hosts::shadow::ShadowHook::new(shadow)),
    );
    eprintln!(
        "copsd: poller gölgesi (B3b-1) açık: {}",
        cops_ep_hosts::shadow::SHADOW_PATH
    );
}

/// Yerel commit önbelleği süresi: `claudeops-web` yeniden başlayınca değer en geç bu kadar sonra güncellenir.
const BUILD_TTL: Duration = Duration::from_secs(10);

/// Python web sürecinin çalışan commit'i (`build_info.RUNNING`): iç dilimin `build.running` alanı, [`BUILD_TTL`] önbellekli.
/// Alınamazsa (kablo yok, Python cevapsız, `ok: false`) `None`: uç Python'a bırakılır; hata önbelleğe alınmaz.
fn python_build(wiring: Option<StatusWiring>) -> cops_ep_hosts::probe_view::LocalBuild {
    let slice = wiring.map(|w| Arc::new(PySlice(w)));
    let cache: Arc<tokio::sync::Mutex<Option<(std::time::Instant, String)>>> = Arc::default();
    Arc::new(move || {
        let (slice, cache) = (slice.clone(), cache.clone());
        Box::pin(async move {
            use cops_ep_status::SliceSource;
            let mut cached = cache.lock().await;
            if let Some((_, v)) = cached.as_ref().filter(|(at, _)| at.elapsed() < BUILD_TTL) {
                return Some(v.clone());
            }
            let body = slice?.fetch(cops_ep_status::SLICE_PATH.to_string()).await?;
            let running = running_of(&body)?;
            *cached = Some((std::time::Instant::now(), running.clone()));
            Some(running)
        })
    })
}

/// İç dilim gövdesinden `build.running`; `ok: true` değilse `None`.
fn running_of(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    if v.get("ok")?.as_bool() != Some(true) {
        return None;
    }
    Some(v.get("build")?.get("running")?.as_str()?.to_string())
}

/// B3b-2 okuyucuları: `GET /api/hosts` Rust'ta (`cops_ep_hosts::probe_view`). YALNIZ poller yazıcı kipindeyken VE
/// `front_hosts_list` varsa (açılışta bakılır; varsayılan KAPALI). Geri dönüş `front_force_proxy` + SIGHUP ya da dosyayı sil + restart.
fn register_hosts_list(table: &mut RouteTable, ctx: &RouteCtx) {
    if !cops_ep_hosts::probe_view::enabled(&ctx.state_dir) {
        return;
    }
    let Some(shadow) = owner_shadow(ctx) else {
        eprintln!(
            "copsd: /api/hosts Rust'ta DEĞİL: poller yazıcı kipi (front_poller_owner) kapalı"
        );
        return;
    };
    table.get(
        cops_ep_hosts::probe_view::PATH,
        Arc::new(cops_ep_hosts::probe_view::HostsListHook::new(
            shadow,
            ctx.state_dir.clone(),
            python_build(ctx.status.clone()),
        )),
    );
    eprintln!("copsd: GET /api/hosts (B3b-2 okuyucu) Rust'ta");
}

/// W91: `POST /api/hosts/test` Rust'ta (`cops_ep_hosts::hosts_test`). Koşullar `register_hosts_list` ile aynı (yazıcı kipi) +
/// `front_hosts_test` dosyası (açılışta; varsayılan KAPALI). Geri dönüş dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
fn register_hosts_test(table: &mut RouteTable, ctx: &RouteCtx) {
    if !cops_ep_hosts::hosts_test::enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: POST /api/hosts/test Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let Some(shadow) = owner_shadow(ctx) else {
        eprintln!(
            "copsd: POST /api/hosts/test Python'da: poller yazıcı kipi (front_poller_owner) kapalı"
        );
        return;
    };
    table.post(
        cops_ep_hosts::hosts_test::PATH,
        Arc::new(cops_ep_hosts::hosts_test::HostsTestHook::new(
            shadow,
            ctx.wake.clone(),
        )),
    );
    eprintln!("copsd: POST /api/hosts/test (W91) Rust'ta");
}

/// rsremote: `POST /api/hosts/remove` Rust'ta (`cops_ep_hosts::hosts_remove`). `front_hosts_remove` dosyası varsa (açılışta;
/// varsayılan KAPALI) ve çok kullanıcıda DEĞİLKEN kaydedilir. Yazım `hosts.json.lock` altında; poller yazıcı kipi GEREKMEZ
/// (Python da yalnız belgeyi yazar, poller her turda yeniden okur). Geri dönüş dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
fn register_hosts_remove(table: &mut RouteTable, ctx: &RouteCtx) {
    if !cops_ep_hosts::hosts_remove::enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: POST /api/hosts/remove Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let dir = StateDir::at(&ctx.state_dir);
    let docs = StateDocs::new(dir.clone()).with_logger(|m| eprintln!("copsd: statedocs {m}"));
    let docs = if ctx.db != dir.db() {
        docs.with_db_path(&ctx.db)
    } else {
        docs
    };
    table.post(
        cops_ep_hosts::hosts_remove::PATH,
        Arc::new(cops_ep_hosts::hosts_remove::HostsRemoveHook::new(
            Arc::new(docs),
            ctx.state_dir.join("hosts.json"),
            ctx.wake.clone(),
        )),
    );
    eprintln!("copsd: POST /api/hosts/remove (rsremote) Rust'ta");
}

/// rsremote: `POST /api/hosts` (upsert) Rust'ta (`cops_ep_hosts::hosts_save`). `front_hosts_save` dosyası varsa (açılışta;
/// varsayılan KAPALI) ve çok kullanıcıda DEĞİLKEN kaydedilir. Geri dönüş dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
fn register_hosts_save(table: &mut RouteTable, ctx: &RouteCtx) {
    if !cops_ep_hosts::hosts_save::enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: POST /api/hosts Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let dir = StateDir::at(&ctx.state_dir);
    let docs = StateDocs::new(dir.clone()).with_logger(|m| eprintln!("copsd: statedocs {m}"));
    let docs = if ctx.db != dir.db() {
        docs.with_db_path(&ctx.db)
    } else {
        docs
    };
    table.post(
        cops_ep_hosts::hosts_save::PATH,
        Arc::new(cops_ep_hosts::hosts_save::HostsSaveHook::new(
            ctx.state_dir.clone(),
            Arc::new(docs),
            ctx.wake.clone(),
        )),
    );
    eprintln!("copsd: POST /api/hosts (rsremote) Rust'ta");
}

/// rsremote: `POST /api/cli/install` YEREL dalı (`cops_ep_hosts::cli_install`; npm/nvm/betik çalıştırır). `front_cli_install`
/// dosyası varsa (açılışta; varsayılan KAPALI) ve çok kullanıcıda DEĞİLKEN kaydedilir; uzak `host` Python'a geçer. Komutlar
/// copsd'nin ortamını (`PATH`, `HOME`) görür. Geri dönüş dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
fn register_cli_install(table: &mut RouteTable, ctx: &RouteCtx) {
    use cops_ep_hosts::cli_install as ci;
    if !ci::enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: POST /api/cli/install Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let Some(home) = ctx.env.home.clone().filter(|h| !h.is_empty()) else {
        eprintln!("copsd: POST /api/cli/install Python'da: HOME yok");
        return;
    };
    let dir = StateDir::at(&ctx.state_dir);
    let docs = StateDocs::new(dir.clone()).with_logger(|m| eprintln!("copsd: statedocs {m}"));
    let docs = if ctx.db != dir.db() {
        docs.with_db_path(&ctx.db)
    } else {
        docs
    };
    let env = ci::Env {
        state_dir: ctx.state_dir.clone(),
        home,
        path: std::env::var("PATH").ok(),
        nvm_sha256: ci::NVM_INSTALL_SCRIPT_SHA256.to_string(),
    };
    let runner = ci::ProcessRunner {
        scratch: ctx.state_dir.join("bin"),
    };
    table.post(
        ci::PATH,
        Arc::new(ci::CliInstallHook::new(
            env,
            Arc::new(docs),
            Arc::new(runner),
            ctx.wake.clone(),
        )),
    );
    eprintln!("copsd: POST /api/cli/install (rsremote) Rust'ta");
}

/// W93: `POST /api/snapshot/list` Rust'ta (`cops_ep_status::snaplist`, salt okuma). `front_snapshot_list` dosyası varsa (açılışta;
/// varsayılan KAPALI) ve çok kullanıcıda DEĞİLKEN kaydedilir. Geri dönüş dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
fn register_snapshot_list(table: &mut RouteTable, ctx: &RouteCtx) {
    if !cops_ep_status::snaplist::enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: POST /api/snapshot/list Python'da: yerel uç yetki kancası takılı");
        return;
    }
    table.post(
        cops_ep_status::snaplist::PATH,
        Arc::new(cops_ep_status::snaplist::SnapshotListHook::new(
            ctx.state.clone(),
        )),
    );
    eprintln!("copsd: POST /api/snapshot/list (W93) Rust'ta");
}

/// C6a (`cops-ep-settings`, `docs/rs-ep-settings.md`): `POST /api/settings` ve `POST /api/settings/byok`. YALNIZ durum
/// dizininde [`cops_ep_settings::ACTIVATION_FILE`] varsa (açılışta bakılır) ve çok kullanıcı kipinde DEĞİLKEN kaydedilir
/// (çok kullanıcıda ayar yetkisi kişiye bağlı, Python cevaplar). Yazma için ayrı, SALT OKUMA OLMAYAN `StateDocs`.
fn register_settings(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx
        .state_dir
        .join(cops_ep_settings::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: /api/settings Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let dir = StateDir::at(&ctx.state_dir);
    let docs = StateDocs::new(dir.clone()).with_logger(|m| eprintln!("copsd: statedocs {m}"));
    let docs = if ctx.db != dir.db() {
        docs.with_db_path(&ctx.db)
    } else {
        docs
    };
    let hook: Arc<dyn cops_proxy::gate::RouteHook> = Arc::new(
        cops_ep_settings::SettingsHook::new(Arc::new(docs), dir).with_wake(ctx.wake.clone()),
    );
    table.post(cops_ep_settings::merge::SETTINGS_PATH, hook.clone());
    table.post(cops_ep_settings::merge::BYOK_PATH, hook);
}

/// C7 (`cops-ep-periodic`, `docs/rs-periodic.md`): `GET`/`POST /api/periodic`. YALNIZ durum dizininde
/// [`cops_ep_periodic::ACTIVATION_FILE`] varsa (açılışta bakılır) ve çok kullanıcı kipinde DEĞİLKEN kaydedilir.
fn register_periodic(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx
        .state_dir
        .join(cops_ep_periodic::ACTIVATION_FILE)
        .is_file()
    {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: /api/periodic Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let hook: Arc<dyn cops_proxy::gate::RouteHook> = Arc::new(cops_ep_periodic::PeriodicHook::new(
        StateDir::at(&ctx.state_dir),
    ));
    table.get(cops_ep_periodic::PERIODIC_PATH, hook.clone());
    table.post(cops_ep_periodic::PERIODIC_PATH, hook);
}

/// Çekirdek rota tablosu (Dalga 2 izleri satırlarını buraya ekler).
///
/// B1 (`cops-ep-state`, `docs/rs-ep-state.md`): `GET /api/instances` (yalnız yerel `host`; uzak istek Python'a) ve
/// `GET /api/diag/log`. `--instances` durum dizinindeki `instances.json`dan farklıysa `/api/instances` KAYDEDİLMEZ (Python
/// `instances.json`u yalnız durum dizininde bilir).
pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    let dir = StateDir::at(&ctx.state_dir);
    if ctx.instances == dir.instances_json() {
        let scan = ctx
            .env
            .home
            .as_deref()
            .filter(|h| !h.is_empty())
            .map(|h| cops_procscan::Config::for_dirs(std::path::Path::new(h), &ctx.state_dir));
        table.get(
            cops_ep_state::INSTANCES_PATH,
            Arc::new(cops_ep_state::InstancesHook::new(ctx.state.clone(), scan)),
        );
    } else {
        eprintln!(
            "copsd: /api/instances Python'da: --instances {} durum dizini dışında",
            ctx.instances.display()
        );
    }
    let remote = RemotePosts::new(ctx);
    let term = register_term(table, ctx, &remote);
    register_ws(table, ctx, term);
    register_status(table, ctx);
    register_files(table, ctx);
    register_files_browse(table, ctx);
    crate::agents_hook::register(table, ctx);
    register_files_mutate(table, ctx);
    register_files_rest(table, ctx, &remote);
    remote.register_rest(table);
    register_upload(table, ctx);
    register_desktop(table, ctx);
    register_desktop_daemon(table, ctx);
    register_audio(table, ctx);
    register_steward(table, ctx);
    register_steward_get(table, ctx);
    let steward_post = register_steward_post(table, ctx);
    register_review(table, ctx, steward_post);
    crate::brain_route::register(table, ctx);
    crate::up_route::register(table, ctx);
    crate::engine_proxy::register(table, ctx);
    register_index(table, ctx);
    register_settings(table, ctx);
    register_periodic(table, ctx);
    let diag =
        cops_ep_state::diag::diag_log_path(&ctx.state_dir, std::env::var_os("CLAUDEOPS_DIAG_LOG"));
    table.get(
        cops_ep_state::DIAG_LOG_PATH,
        Arc::new(cops_ep_state::DiagLogHook::new(diag)),
    );
    register_cli_status(table, ctx);
    crate::graphical_get::register(table, ctx);
    crate::chat_get::register(table, ctx);
    crate::diag_gate::register(table, ctx);
    register_hosts(table, ctx);
    register_poller_shadow(table, ctx);
    register_hosts_list(table, ctx);
    register_hosts_test(table, ctx);
    register_hosts_remove(table, ctx);
    register_hosts_save(table, ctx);
    register_cli_install(table, ctx);
    register_instances_forget(table, ctx);
    register_snapshot_list(table, ctx);
    crate::ucli_hook::register(table, ctx);
    crate::v1_hook::register(table, ctx);
    crate::orch_hook::register(table, ctx);
    register_registry(table, ctx);
    let ho_front = crate::ho_stop::active(ctx);
    let stop_session = register_session(table, ctx, ho_front.is_some());
    register_ho_stop(table, ctx, ho_front, stop_session);
}

#[cfg(test)]
mod build_tests {
    use super::running_of;

    #[test]
    fn running_commit_from_slice() {
        let ok = br#"{"ok": true, "build": {"running": "9cc94b82", "disk": "x"}}"#;
        assert_eq!(running_of(ok).as_deref(), Some("9cc94b82"));
        let empty = br#"{"ok": true, "build": {"running": ""}}"#;
        assert_eq!(running_of(empty).as_deref(), Some(""));
        for bad in [
            &br#"{"ok": false, "reason": "authz"}"#[..],
            br#"{"ok": true}"#,
            br#"{"ok": true, "build": {"running": null}}"#,
            b"<html>",
        ] {
            assert_eq!(running_of(bad), None);
        }
    }
}
