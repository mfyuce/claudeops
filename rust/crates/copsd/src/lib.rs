//! copsd: OSS ön sunucu. D0 = saf vekil: `--listen` (varsayılan 127.0.0.1:8765) -> `--upstream` (Python iç port, varsayılan
//! [`DEFAULT_UPSTREAM`] = 127.0.0.1:28765, `cops front` `DEFAULT_INTERNAL` ile aynı).
//! Ön kapı gizlisi: `CLAUDEOPS_FRONT_SECRET` (boş değilse) ya da `--secret-file` (varsayılan [`state_dir`]`/front.secret`,
//! Python `front.secret_path` ile aynı). Dosya her sorguda `stat` edilir, değişince yeniden okunur; yok, gevşek (0600 değil) ya da
//! bozuksa gizli YOK sayılır (kapalı yön), açılışta uyarı yazılır, süreç sürer; bkz. [`cops_proxy::front`].
//! `--dist <py/webui/dist>`: /assets/* ve /favicon.svg diskten sunulur (yoksa Python'a aktarılır).
//! `--mounts-file` (varsayılan [`state_dir`]`/derbent/mounts.json`): uygulama mount'ları (`/<id>/` -> yerel derbent loopback portu,
//! kimlik copsd'de). Dosya yoksa ya da 0600 değilse mount kapalı; 2 sn'de bir değişiklik yoklanır. web.token hazır olana dek mount kapalıdır.
//! `GET /api/status` yerel cevabı YALNIZ durum dizininde `front_status_local` dosyası varsa (açılışta) kaydedilir.
//! `POST /api/settings` ve `/api/settings/byok` (C6a) yalnız `front_settings_local` dosyası varsa kaydedilir.
//! Yerel/metrik/mount/rota uçları `web.token` (0600, dolu) ilk hazır olunca açılır (sonradan yazılsa da); değeri her istekte
//! dosyadan okunur (silme/döndürme anında geçerli).
//! `--token-file` verilmezse `web.token` durum dizininden okunur ([`state_dir`]: `--state-dir`, `CLAUDEOPS_DIR`, `~/.claude/claudeops`).
//! Ortam: `COPSD_LISTEN`, `COPSD_UPSTREAM` bayrakların yedeğidir.
//! `--force-proxy-file` (varsayılan [`state_dir`]`/front_force_proxy`): listedeki yol önekleri Rust'ta karşılığı olsa bile
//! Python'a aktarılır ([`cops_proxy::force`]); açılışta ve SIGHUP'ta okunur. `GET /api/front/stats`: uç başına yerel/aktarım
//! sayaçları. Çekirdek yerel uçları [`routes::register`]de kaydedilir. `--tmux-socket AD`: terminal okuma uçlarının tmux soketi
//! (varsayılan `cops`, Python ile aynı; yalnız yalıtılmış deneme için).
//!
//! Kütüphane + ince ikili: `copsd` ikilisi [`run`]'ı çağırır. Başka bir ikili (ör. enterprise) [`run_with`] ile yerel uç
//! kimlik/yetki kancası ([`cops_proxy::gate::LocalAuth`]), [`run_with_hooks`] ile ek olarak vekillenen istek ön süzgeci
//! ([`cops_proxy::gate::ForwardFilter`]) ve Rust'ın kendisinin cevapladığı uçlar ([`cops_proxy::gate::RouteHook`], ör. enterprise
//! `/api/auth/*`) takabilir; kanca yoksa davranış `copsd` ile aynıdır.
pub mod agents_hook;
pub mod agents_reaper;
pub mod brain_route;
pub mod chat_get;
pub mod diag_gate;
pub mod engine_proxy;
pub mod forget_hook;
pub mod graphical_get;
pub mod ho_stop;
pub mod index;
pub mod layout_env;
pub mod orch_hook;
pub mod periodic_hooks;
pub mod periodic_usage;
pub mod registry_hook;
pub mod review;
pub mod routes;
pub mod session_hook;
pub mod state;
pub mod term_window;
pub mod ucli_hook;
pub mod up_route;
pub mod v1_hook;

use std::future::Future;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

/// Kanca kurucusuna verilen, copsd'nin çözdüğü ayarlar.
pub struct Ctx {
    /// Python iç portu.
    pub upstream: SocketAddr,
    /// Ön kapı gizlisinin AÇILIŞ anındaki değeri; yoksa `None`. Gizli çalışırken değişebilir: [`Ctx::front`] kullanın.
    pub front_secret: Option<String>,
    /// Canlı ön kapı gizlisi (`X-Cops-Front`): her sorguda [`cops_proxy::front::FrontSecret::current`] (vekille aynı nesne).
    pub front: Arc<cops_proxy::front::FrontSecret>,
}

/// `--upstream`/`COPSD_UPSTREAM` verilmezse Python iç portu (`py/claudeops/commands/front_cmd.py` `DEFAULT_INTERNAL`).
pub const DEFAULT_UPSTREAM: &str = "127.0.0.1:28765";

/// Derlenen kaynağın git commit'i (`build.rs`).
pub const GIT_SHA: &str = env!("COPSD_GIT_SHA");

/// `--help` metni (`name`: ikili adı); seçenekler [`run_with_hooks`] kullanan her ikilide aynıdır.
fn usage(name: &str) -> String {
    format!(
        "{name}: claudeops ön sunucusu
  --listen ADRES (127.0.0.1:8765)   --upstream ADRES (127.0.0.1:28765)
  --secret-file --token-file --state-dir --mounts-file --db --metrics-db --instances YOL
  --force-proxy-file YOL (SIGHUP ile yeniden okunur)   --tmux-socket AD (cops; yalnız yalıtılmış deneme)
  --dist DİZİN (statik dosyalar)    --once    -h, --help    -V, --version"
    )
}

/// İkili girişinin ortak başlangıç kuralları (`copsd` ve enterprise `copsd-ent`). `--help`/`-h` kullanım metnini,
/// `--version`/`-V` `version_line`ı yan etkisiz yazar (dosya okunmaz, port açılmaz) ve `Some` döner: `main` hemen çıkmalı.
/// Aksi halde `PATH`ten güvenilmeyen girdileri atar (P2-2) ve `None` döner.
///
/// `PATH` yazıldığı için tek iş parçacıklıyken çağrılmalı: tokio çalışma zamanı kurulmadan ÖNCE (`#[tokio::main]` içinden değil).
pub fn process_prelude(name: &str, version_line: &str) -> Option<ExitCode> {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("{}", usage(name));
        return Some(ExitCode::SUCCESS);
    }
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("{version_line}");
        return Some(ExitCode::SUCCESS);
    }
    let dropped = cops_state::paths::secure_path_environ();
    if !dropped.is_empty() {
        eprintln!("{name}: PATH'ten güvenilmeyen girdiler atıldı: {dropped:?}");
    }
    tune_malloc();
    None
}

/// glibc arena sayısını sınırla ve bırakılan belleği hızla iade et (D2a RSS: çok iş parçacıklı çalışma zamanında her iş
/// parçacığı kendi arenasını açar, `/api/status` yükü 18,4 MB `RssAnon` bırakıyordu; `MALLOC_ARENA_MAX=2` + trim eşiği
/// 64 KiB ile 9,7 MB, ölçüm `docs/rs-ep-status.md` §15). Kullanıcı ortam değişkeniyle açıkça ayarladıysa dokunulmaz.
/// İş parçacıkları açılmadan ÖNCE çağrılmalı.
pub fn tune_malloc() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `mallopt` tek iş parçacıklı başlangıçta çağrılır; yalnız küresel ayar sayılarını değiştirir.
    unsafe {
        if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
            libc::mallopt(libc::M_ARENA_MAX, 2);
        }
        if std::env::var_os("MALLOC_TRIM_THRESHOLD_").is_none() {
            libc::mallopt(libc::M_TRIM_THRESHOLD, 64 * 1024);
        }
    }
}

/// Komut satırında `name` bayrağının değeri.
pub fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1).cloned())
}

/// Durum dizini: `--state-dir`, yoksa [`cops_state::StateDir::resolve`] (`CLAUDEOPS_DIR` boş değilse; cargo test ikilisinde
/// süreç başına GEÇİCİ dizin, H16; yoksa `$HOME/.claude/claudeops`), `HOME` tanımsız/boşsa `os.path.expanduser("~")` kuralı
/// (passwd ev dizini; Python `paths.CLAUDEOPS_DIR` ile aynı). Enterprise `copsd-ent` de bunu kullanır.
pub fn state_dir() -> std::path::PathBuf {
    if let Some(d) = arg("--state-dir") {
        return d.into();
    }
    match cops_state::StateDir::resolve() {
        Ok(d) => d.root().to_path_buf(),
        Err(_) => std::path::PathBuf::from(cops_state::paths::home()).join(".claude/claudeops"),
    }
}

/// `cops-tmux`un yutulan hatası için copsd günlük satırı. Metin tmux stderr'i ya da G/Ç hatasıdır (gönderilen metni
/// içermez, `cops-tmux` sözleşmesi); yine de günlüğe yalnız İLK satırı, denetim karakterleri `?` yapılarak ve
/// [`SWALLOW_TEXT_MAX`] karakterle kırpılarak girer (çok satırlı/uzun bir çıktı pane metni taşıyabilir).
pub fn tmux_swallow_line(kind: cops_tmux::Swallowed, count: u64, err: &str) -> String {
    let first = err.lines().next().unwrap_or("");
    let mut text: String = first
        .chars()
        .take(SWALLOW_TEXT_MAX)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if first.chars().count() > SWALLOW_TEXT_MAX || err.trim_end().contains('\n') {
        text.push_str(" [kırpıldı]");
    }
    format!(
        "copsd: tmux yutulan hata {} (toplam {count}): {text}",
        kind.code()
    )
}

/// Günlüğe giren yutulan hata metninin üst sınırı (karakter).
pub const SWALLOW_TEXT_MAX: usize = 160;

fn log_tmux_swallow(kind: cops_tmux::Swallowed, err: &str) {
    eprintln!(
        "{}",
        tmux_swallow_line(kind, cops_tmux::swallowed_count(kind), err)
    );
}

/// `flag` verildiyse o yol, yoksa [`state_dir`] altındaki `name`.
fn state_path(flag: &str, name: &str) -> std::path::PathBuf {
    arg(flag)
        .map(Into::into)
        .unwrap_or_else(|| state_dir().join(name))
}

/// `web.token` yolu: `--token-file`, yoksa [`state_dir`]`/web.token` (R1-10: Python token'ı durum dizininden okur; yalnız
/// `$HOME` kullanmak durum dizini farklıyken ikinci bir acil token kabul ettiriyordu).
pub fn token_file() -> std::path::PathBuf {
    state_path("--token-file", "web.token")
}

/// Gizli dosyasının yolu: `--secret-file`, yoksa [`state_dir`]`/front.secret` (Python `front.secret_path` ile aynı).
pub fn secret_file() -> std::path::PathBuf {
    state_path("--secret-file", "front.secret")
}

/// Açılışta bir kez: gizli ortamdan gelmiyorsa ve dosya VAR ama kullanılamıyorsa yüksek sesle günlüğe yazar. Süreç ÇIKMAZ
/// (çıkış systemd yeniden başlatma döngüsüyle dış portu düşürürdü): gizli YOK sayılır, çalışma anı ve Python ile aynı.
fn warn_unusable_secret(front: &cops_proxy::front::FrontSecret) {
    let Some(path) = front.path() else {
        return;
    };
    if let cops_proxy::front::SecretFile::Unusable(why) = cops_proxy::front::read_secret_file(path)
    {
        eprintln!(
            "copsd: UYARI: ön kapı gizlisi KULLANILMIYOR: {}: {why}. Gizli yok sayılıyor (Python iç ucu güvenmez); \
             düzeltmek için `cops front on --apply`",
            path.display()
        );
    }
}

fn log_force(f: &cops_proxy::force::ForceProxy) {
    let list = f.list();
    if !list.is_empty() {
        eprintln!(
            "copsd: force_proxy ({}): {} önek Python'a: {}",
            f.path().display(),
            list.len(),
            list.join(" ")
        );
    }
}

/// SIGHUP -> `force_proxy` dosyası yeniden okunur. İşleyici bu işlev döndüğünde KURULUDUR.
fn watch_sighup(f: Arc<cops_proxy::force::ForceProxy>) -> std::io::Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut hup = signal(SignalKind::hangup())?;
    tokio::spawn(async move {
        while hup.recv().await.is_some() {
            match f.reload() {
                Ok(n) => {
                    eprintln!("copsd: SIGHUP: force_proxy yeniden okundu ({n} önek)");
                    log_force(&f);
                }
                Err(e) => eprintln!(
                    "copsd: SIGHUP: force_proxy okunamadı, TÜM istekler Python'a: {}: {e}",
                    f.path().display()
                ),
            }
        }
    });
    Ok(())
}

/// Takılabilir kancalar (hepsi isteğe bağlı; `Default` = hiçbiri: davranış `copsd` ile aynı).
#[derive(Default)]
pub struct Hooks {
    /// Yerel uç kimlik/yetki kancası.
    pub local_auth: Option<Arc<dyn cops_proxy::gate::LocalAuth>>,
    /// Python'a aktarılan istekler için kimlik bilgisi ön süzgeci.
    pub forward_filter: Option<Arc<dyn cops_proxy::gate::ForwardFilter>>,
    /// Rust'ın kendisinin cevapladığı uçlar (enterprise `/api/auth/*`); üstlenmediği istek bugünkü gibi.
    pub routes: Option<Arc<dyn cops_proxy::gate::RouteHook>>,
    /// K14 (`attach_mcp_to_sessions`): Rust'ın açtığı claude oturumlarına eklenti MCP'si (enterprise `notes`). Çekirdek eklentiyi
    /// import ETMEZ; yalnız fabrikayı çağırır. `None` = eklenti MCP'si yok (OSS davranışı).
    pub session_mcp: Option<cops_providers::hooks::SessionMcpFactory>,
    /// `Some(neden)`: eklenti MCP'si Rust'ta kurulamıyor (ör. notes Postgres'te): C5b açılış uçları (`front_session_open`)
    /// KAYDEDİLMEZ, istek Python'a gider (oturum notes araçsız açılmasın). C5c (stop) etkilenmez.
    pub session_open_block: Option<String>,
    /// C9: reviewer koşucusunun HTTP yüzü (`cops-review-wire`; steward çekirdeğine bağlı olduğundan çekirdek `copsd` import ETMEZ).
    /// Uçlar yalnız `front_review` etkinleştirme dosyası + tek kullanıcı kipinde kaydedilir ([`review`]). `None` = OSS davranışı.
    pub review: Option<Arc<dyn cops_review_run::front::ReviewFront>>,
    /// B15: `POST /api/stop` `ho:true` ("devir + kapat" arka plan işi) + `GET /api/stop/status` (`cops-ho-stop-hook`; motor `preserve_order`
    /// getirdiğinden çekirdek `copsd` import ETMEZ). Uçlar yalnız `front_ho_stop_local` dosyası + tek kullanıcı kipinde kaydedilir
    /// ([`ho_stop`]). `None` = OSS davranışı.
    pub ho_stop: Option<Arc<dyn ho_stop::HoStopFront>>,
    /// B15: `ho_stop` yerine, süreç içi paylaşılan `SessionSvc` + `/ws` uyandırması verilerek kurulan front ([`ho_stop::HoStopEnv`]).
    /// `ho_stop` da doluysa o önceliklidir. `None` = yok.
    pub ho_stop_factory: Option<ho_stop::HoStopFactory>,
    /// G8e: `POST /api/steward/brain` kapıları (yalnız `brain_control` gerçek; steward motoruna bağlı olduğundan gömen ikili verir).
    /// Uç yalnız `front_brain_local` dosyası + tek kullanıcı kipinde kaydedilir ([`brain_route`]). `None` = OSS davranışı.
    pub steward_brain: Option<brain_route::BrainPorts>,
    /// `POST /api/steward/up` kapıları; uç yalnız `front_steward_up_local` dosyası + tek kullanıcı kipinde kaydedilir
    /// ([`up_route`]). `None` = OSS davranışı.
    pub steward_up: Option<up_route::UpFactory>,
}

/// `copsd` ikilisi: kanca yok.
pub async fn run() -> std::io::Result<()> {
    run_with_hooks(|_| async { Hooks::default() }).await
}

/// `hook`: dinlemeye başlamadan hemen önce bir kez çağrılır (`--once` kipinde çağrılmaz). `None` = kanca yok.
pub async fn run_with<F, Fut>(hook: F) -> std::io::Result<()>
where
    F: FnOnce(Ctx) -> Fut,
    Fut: Future<Output = Option<Arc<dyn cops_proxy::gate::LocalAuth>>>,
{
    run_with_hooks(|ctx| async move {
        Hooks {
            local_auth: hook(ctx).await,
            forward_filter: None,
            routes: None,
            session_mcp: None,
            session_open_block: None,
            review: None,
            ho_stop: None,
            ho_stop_factory: None,
            steward_brain: None,
            steward_up: None,
        }
    })
    .await
}

/// [`run_with`] + vekillenen istek ön süzgeci. `hooks`: dinlemeye başlamadan hemen önce bir kez çağrılır (`--once` kipinde
/// çağrılmaz).
pub async fn run_with_hooks<F, Fut>(hooks: F) -> std::io::Result<()>
where
    F: FnOnce(Ctx) -> Fut,
    Fut: Future<Output = Hooks>,
{
    // `cops-tmux` yutulan hataları copsd günlüğüne (yoksa kendi stderr satırı). İkinci kurulum (aynı süreçte yeniden
    // `run_*`) değişiklik yapmaz.
    cops_tmux::set_swallow_hook(log_tmux_swallow);
    let listen: SocketAddr = arg("--listen")
        .or_else(|| std::env::var("COPSD_LISTEN").ok())
        .unwrap_or_else(|| "127.0.0.1:8765".into())
        .parse()
        .expect("--listen");
    let up: SocketAddr = arg("--upstream")
        .or_else(|| std::env::var("COPSD_UPSTREAM").ok())
        .unwrap_or_else(|| DEFAULT_UPSTREAM.into())
        .parse()
        .expect("--upstream");
    // Tek gizli kaynağı: vekil ve kancalar ([`Ctx::front`]) aynı nesneyi okur. Gizli ortamdan geldiyse sabit, dosyadan ise her
    // sorguda imza denetimiyle (döndürme/silme/sonradan oluşma anında etkili).
    let front = Arc::new(cops_proxy::front::FrontSecret::from_env_or_file(
        secret_file(),
    ));
    warn_unusable_secret(&front);
    let secret = front.current();
    let front_secret = secret.clone().unwrap_or_default();
    let status_front = front.clone();
    let ws_front = front.clone();
    eprintln!(
        "copsd {GIT_SHA}: {listen} -> {up} (gizli: {})",
        if secret.is_some() {
            "var"
        } else {
            "YOK: Python X-Forwarded-For'a güvenmez; uzak istemci adresi Cf-Connecting-IP ile iletilir"
        }
    );
    let proxy = cops_proxy::Proxy::new(up)
        .with_front_secret(front.clone())
        .with_version(GIT_SHA);
    let proxy = match arg("--dist") {
        Some(d) => proxy.with_dist(std::path::PathBuf::from(d)),
        None => proxy,
    };
    // SIGHUP işleyicisi HEMEN kurulur (varsayılan davranış süreci öldürür; kancaların kurulumu saniyeler sürebilir).
    let force = Arc::new(cops_proxy::force::ForceProxy::load(state_path(
        "--force-proxy-file",
        "front_force_proxy",
    )));
    log_force(&force);
    watch_sighup(force.clone())?;
    let proxy = proxy
        .with_force_proxy(force)
        .with_stats(cops_proxy::StatsCfg {
            token: cops_auth::Token::from_file(&token_file()),
            front_secret: cops_auth::Token::new(&front_secret),
        });
    // Yerel uçlar (Aşama 1): token dosyası (0600, dolu) ve DB hazır olana dek uç KAPALI (istek Python'a gider; vekil ilk
    // hazır oluşta açar, yeniden başlatma gerekmez).
    let tok_path = token_file();
    let db_path = state_path("--db", "claudeops.db");
    let tok_ready = !cops_auth::Token::from_file(&tok_path).is_empty();
    if tok_ready && db_path.exists() {
        eprintln!("copsd: yerel uç açık: GET /api/steward/questions");
    } else {
        eprintln!("copsd: yerel uç kapalı: web.token (0600) ya da DB henüz yok");
    }
    let proxy = proxy.with_local(cops_proxy::LocalCfg {
        token: cops_auth::Token::from_file(&tok_path),
        db: db_path.clone(),
    });
    // Metrik deposu (cops-metrics): `--metrics-db` (varsayılan [`state_dir`]`/metrics.db`). Uçlar: POST /api/metrics/points
    // (web.token ya da loopback + ön kapı gizlisi), GET /api/metrics/series|names (web.token). Token yoksa uçlar AÇILMAZ (Python'a gider).
    let mdb = state_path("--metrics-db", "metrics.db");
    let store = match cops_metrics::Store::open(&mdb) {
        Ok(s) => Some(std::sync::Arc::new(s)),
        Err(e) => {
            eprintln!("copsd: metrik deposu açılamadı: {e}");
            None
        }
    };
    let instances = state_path("--instances", "instances.json");
    // Günlük proje ilerleme işi (model YOK). `--once`: bir kez koş ve çık (elle/sınama). Aksi halde açılışta son nokta 20 saatten eskiyse koşar, sonra saatte bir bakar.
    if let Some(st) = store.clone() {
        let (db, inst) = (db_path.clone(), instances.clone());
        let tick = move || -> Result<(usize, usize), String> {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let last = st.last_ts("job.project_progress", "ms")?.unwrap_or(0.0);
            if now - last < 20.0 * 3600.0 && !std::env::args().any(|a| a == "--once") {
                return Ok((0, 0));
            }
            cops_progress::run(&st, &db, &inst, now)
        };
        if std::env::args().any(|a| a == "--once") {
            match tick() {
                Ok((p, n)) => println!("project-progress: {p} proje, {n} nokta"),
                Err(e) => {
                    eprintln!("project-progress: {e}");
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
        tokio::spawn(async move {
            loop {
                let t = tick.clone();
                match tokio::task::spawn_blocking(t).await {
                    Ok(Ok((p, n))) if p > 0 => {
                        eprintln!("copsd: proje ilerleme: {p} proje, {n} nokta")
                    }
                    Ok(Err(e)) => eprintln!("copsd: proje ilerleme hatası: {e}"),
                    _ => {}
                }
                tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            }
        });
    }
    // C7 (cops-periodic, docs/rs-periodic.md): devredilmiş periyodik işlerin Rust zamanlayıcısı. YALNIZ durum dizininde
    // `front_periodic_exec` varsa (açılışta bakılır) başlar; devir kaydı yoksa her dakika hiçbir şey yapmaz.
    if state_dir().join("front_periodic_exec").is_file() {
        let sd = state_dir();
        eprintln!("copsd: periyodik iş zamanlayıcısı açık (devredilmiş işler)");
        let home = std::env::var("HOME").unwrap_or_default();
        let dist = arg("--dist").map(std::path::PathBuf::from);
        let hooks = std::sync::Arc::new(periodic_hooks::hooks(&sd, &home, dist.as_deref()));
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                let sd = sd.clone();
                let hooks = hooks.clone();
                let r = tokio::task::spawn_blocking(move || {
                    let dir = cops_state::StateDir::at(&sd);
                    let st = cops_periodic::state::State::open(&dir.join("periodic.db")).ok()?;
                    let now = cops_state::now();
                    Some(cops_periodic::exec::tick_with(&dir, &st, now, &hooks))
                })
                .await;
                if let Ok(Some(ran)) = r {
                    if !ran.is_empty() {
                        eprintln!("copsd: periyodik iş koştu: {}", ran.join(", "));
                    }
                }
            }
        });
    }
    let proxy = match store {
        Some(store) => {
            if tok_ready {
                eprintln!("copsd: metrik uçları açık: /api/metrics/points|series|names");
            } else {
                eprintln!("copsd: metrik uçları kapalı: web.token yok ya da 0600 değil");
            }
            proxy.with_metrics(cops_proxy::MetricsCfg {
                store,
                token: cops_auth::Token::from_file(&tok_path),
                front_secret: cops_auth::Token::new(&front_secret),
            })
        }
        None => proxy,
    };
    // Uygulama mount'ları: kimlik web.token (0600) + `cops_ext` çerezi; token hazır olana dek mount KAPALI (istek Python'a).
    let mounts_file = state_path("--mounts-file", "derbent/mounts.json");
    let mounts = cops_proxy::mount::Mounts::with_db(
        mounts_file.clone(),
        db_path.exists().then(|| db_path.clone()),
    );
    match mounts.refresh() {
        Some(line) => eprintln!("copsd: {line}"),
        None => eprintln!(
            "copsd: mount kapalı: {} yok (2 sn'de bir yoklanır)",
            mounts_file.display()
        ),
    }
    if !tok_ready {
        eprintln!("copsd: mount kapalı: web.token yok ya da 0600 değil");
    }
    mounts.spawn_watch(std::time::Duration::from_secs(2));
    let proxy = proxy.with_mounts(cops_proxy::MountCfg {
        mounts,
        token: cops_auth::Token::from_file(&tok_path),
    });
    // C3: `/ws` Rust'ta ise (`front_ws_local`) Python'a aktarılan başarılı mutasyon POST'ları yayını uyandırır.
    let wake = std::sync::Arc::new(cops_proxy::gate::Wake::default());
    let proxy = if state_dir()
        .join(cops_ep_status::wsstatus::ACTIVATION_FILE)
        .is_file()
    {
        proxy.with_waker(wake.clone())
    } else {
        proxy
    };
    // Kancalar rota tablosundan ÖNCE: yerel uç yetki kancası takılıysa (çok kullanıcı) terminal uçları yalnız tam adı çözer.
    let h = hooks(Ctx {
        upstream: up,
        front_secret: Some(front_secret).filter(|s| !s.is_empty()),
        front,
    })
    .await;
    // Çoklu rota tablosu: panel kimlikli kayıtlar web.token ister; yoksa tablo AÇILMAZ (istek Python'a gider).
    let mut table = cops_proxy::routes::RouteTable::new();
    let mut rctx = routes::RouteCtx::new(state_dir(), db_path.clone(), instances.clone());
    // Yalıtılmış deneme/parite: canlı soket (`cops`) yerine verilen ad (soket dizini yine `TMUX_TMPDIR`).
    if let Some(sock) = arg("--tmux-socket").filter(|s| !s.is_empty()) {
        eprintln!("copsd: tmux soketi: {sock}");
        rctx.tmux = cops_tmux::Tmux::with_socket(sock);
    }
    rctx.wake = wake;
    rctx.listen_port = Some(listen.port()).filter(|p| *p != 0);
    rctx.multi_user = h.local_auth.is_some();
    rctx.session_mcp = h.session_mcp.clone();
    rctx.session_open_block = h.session_open_block.clone();
    rctx.review = h.review.clone();
    rctx.ho_stop = h.ho_stop.clone();
    rctx.ho_stop_factory = h.ho_stop_factory.clone();
    rctx.steward_brain = h.steward_brain.clone();
    rctx.steward_up = h.steward_up.clone();
    rctx.status = arg("--dist").map(|d| routes::StatusWiring {
        upstream: up,
        front: status_front,
        token_file: tok_path.clone(),
        dist: d.into(),
        env: cops_providers::real::Env::process(),
    });
    rctx.ws.token_file = tok_path.clone();
    rctx.ws.python = Some((up, ws_front));
    routes::register(&mut table, &rctx);
    agents_reaper::start(&rctx);
    // B3b-2: poller sahibi Rust ise Python `get_cached` iç uçtan okur (loopback + gizli + uid; dışarıya 404).
    let proxy = match routes::owner_shadow(&rctx) {
        Some(sh) => {
            eprintln!("copsd: iç uç {} açık", cops_ep_hosts::shadow::INTERNAL_PATH);
            proxy.with_internal_get(cops_ep_hosts::shadow::INTERNAL_PATH, sh)
        }
        None => proxy,
    };
    // B2b: bilet Rust'ta doğuyorsa Python'a aktarılan `/ws`, `/ws/term` el sıkışmasındaki Rust bileti köprülenir.
    // Danış soru okuması `store_backend` kipine uyar (`files`/`dual`te dosya doğruluk kaynağı): bayat DB dönmez.
    let proxy = {
        let docs = rctx.state.clone();
        proxy.with_local_reader(Arc::new(move |name: &str| {
            let path = docs.dir().join(format!("{name}.json"));
            match cops_ep_steward::store::load(&docs, &path) {
                Some(Some(v)) => Ok(Some(v.to_compact())),
                Some(None) => Ok(None),
                None => Err(format!("{name}: durum belgesi okunamadı")),
            }
        }))
    };
    let proxy = if routes::ws_tickets_owned(&rctx) {
        proxy.with_ws_tickets(
            rctx.ws.tickets.clone(),
            cops_auth::Token::from_file(&tok_path),
        )
    } else {
        proxy
    };
    let proxy = if table.is_empty() {
        proxy
    } else {
        for (method, pattern) in table.routes() {
            let state = if tok_ready {
                "açık"
            } else {
                "kapalı (web.token yok)"
            };
            eprintln!("copsd: yerel uç {state}: {method} {pattern}");
        }
        proxy.with_route_table(table, cops_auth::Token::from_file(&tok_path))
    };
    let proxy = match h.local_auth {
        Some(h) => proxy.with_local_auth(h),
        None => proxy,
    };
    let proxy = match h.forward_filter {
        Some(f) => proxy.with_forward_filter(f),
        None => proxy,
    };
    let proxy = match h.routes {
        Some(r) => proxy.with_routes(r),
        None => proxy,
    };
    let listener = tokio::net::TcpListener::bind(listen).await?;
    orch_hook::recover_at_boot(&rctx); // port bizim olduktan sonra: başka canlı copsd'nin koşusu ezilmesin
    cops_proxy::serve_on(listener, proxy).await
}
