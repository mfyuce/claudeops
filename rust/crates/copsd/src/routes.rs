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
            docs: Arc::new(ReadDocs::from_docs(mk())),
            state: Arc::new(
                mk().into_read_only()
                    .with_logger(|m| eprintln!("copsd: statedocs {m}")),
            ),
            env: SysEnv::from_process(),
            tmux: cops_tmux::Tmux::cops(),
            multi_user: false,
            status: None,
            state_dir,
            db,
            instances,
        }
    }
}

/// B2a (`cops-ep-term`, `docs/rs-ep-term.md`): `GET /api/term/output` ve `GET /api/term/history`, yalnız yerel pane (uzak
/// `host` ve imzalı iletim başlığı Python'a). `HOME` yoksa (süreç taraması kurulamaz, Python parola veritabanına düşer)
/// KAYDEDİLMEZ. İki uç tek çözüm önbelleğini paylaşır (Python'da da öyle).
fn register_term(table: &mut RouteTable, ctx: &RouteCtx) {
    let Some(home) = ctx.env.home.as_deref().filter(|h| !h.is_empty()) else {
        eprintln!("copsd: /api/term/ Python'da: HOME yok");
        return;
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
        Arc::new(cops_ep_term::HistoryHook(term)),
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

const SLICE_LIMIT: usize = 4 * 1024 * 1024;
const SLICE_TIMEOUT: Duration = Duration::from_secs(5);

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
        slice: Arc::new(PySlice(w.clone())),
    });
    match hook {
        // `get`: kimliği vekil denetler (yetkisiz 401, diğer yerel uçlar gibi); `may_pass` yalnız bu kayıt türünde işler
        Ok(h) => {
            table.get(cops_ep_status::STATUS_PATH, Arc::new(h));
        }
        Err(why) => refuse(why),
    }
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
    register_term(table, ctx);
    register_status(table, ctx);
    register_steward(table, ctx);
    let diag =
        cops_ep_state::diag::diag_log_path(&ctx.state_dir, std::env::var_os("CLAUDEOPS_DIAG_LOG"));
    table.get(
        cops_ep_state::DIAG_LOG_PATH,
        Arc::new(cops_ep_state::DiagLogHook::new(diag)),
    );
}
