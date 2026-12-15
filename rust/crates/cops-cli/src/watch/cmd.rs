//! `cops watch` komutu: `register` (argparse karşılığı), `history_warn_at`, `run_once` ve `run` (Python `watch.py` 2132-2237).
//! Bağ YOK: `Route::Watch` + anahtar copsdev kapısıdır, bu modül yalnız çağrılmaya hazır işlevleri verir.
//!
//! ## argparse
//! Yalnız Python ile AYNI sonucu verdiği kanıtlanan biçimler işlenir (`tests/watch_cmd_parity.rs`, Python'un kendi
//! ayrıştırıcısına karşı tüm kombinasyonlar): tam seçenek adları, `--port N`, `--transport X`, bayraklar, tek konumsal
//! (`-` ile başlamayan), her sıra, yinelenen seçenekte son değer. DIŞINDAKİ her şey (`-h`, `=` biçimi, önek kısaltma, `--`,
//! hata, belirsizlik, `-`li değer) [`Parsed::Delegate`] olur: Python kendi iletisini ve çıkış kodunu üretir.
use super::net::{LoopbackHttp, TungsteniteConnect};
use super::runner::{watch_loop, Io, Mode, QuietTerminal, SharedDiag, Stop};
use super::text::{classify_frame, frame_rows, parse_target, Backoff};
use super::transport::{read_token, HttpGet, RestTransport, TransportError, WsTransport};
use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u32 = 8765;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchArgs {
    pub target: String,
    pub port: u32,
    pub transport: String,
    pub once: bool,
    pub plain: bool,
    pub no_resize: bool,
    pub no_follow_size: bool,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Watch(WatchArgs),
    /// Python'a devredilir (neden tanı içindir).
    Delegate(&'static str),
}

/// `args`: `watch` alt komutundan SONRAKİ argümanlar.
pub fn parse_watch(args: &[OsString]) -> Parsed {
    let mut a = WatchArgs {
        target: String::new(),
        port: DEFAULT_PORT,
        transport: "auto".into(),
        once: false,
        plain: false,
        no_resize: false,
        no_follow_size: false,
        read_only: false,
    };
    let mut target: Option<String> = None;
    let mut i = 0;
    let Some(strs) = args
        .iter()
        .map(|s| s.to_str())
        .collect::<Option<Vec<&str>>>()
    else {
        return Parsed::Delegate("utf-8 değil");
    };
    while i < strs.len() {
        let t = strs[i];
        match t {
            "--once" => a.once = true,
            "--plain" => a.plain = true,
            "--no-resize" => a.no_resize = true,
            "--no-follow-size" => a.no_follow_size = true,
            "--read-only" => a.read_only = true,
            "--port" | "--transport" => {
                i += 1;
                let Some(v) = strs.get(i) else {
                    return Parsed::Delegate("değer eksik");
                };
                if v.starts_with('-') {
                    return Parsed::Delegate("değer '-' ile başlıyor");
                }
                if t == "--port" {
                    if v.is_empty() || v.len() > 9 || !v.bytes().all(|b| b.is_ascii_digit()) {
                        return Parsed::Delegate("port tamsayı değil");
                    }
                    a.port = v.parse().unwrap_or(DEFAULT_PORT);
                } else {
                    if !matches!(*v, "auto" | "ws" | "rest") {
                        return Parsed::Delegate("geçersiz seçim");
                    }
                    a.transport = (*v).into();
                }
            }
            _ if t.starts_with('-') => return Parsed::Delegate("bilinmeyen/özel seçenek"),
            _ => {
                if target.is_some() {
                    return Parsed::Delegate("fazla konumsal");
                }
                target = Some(t.into());
            }
        }
        i += 1;
    }
    match target {
        Some(t) => {
            a.target = t;
            Parsed::Watch(a)
        }
        None => Parsed::Delegate("hedef eksik"),
    }
}

/// `history_warn_at`: ayar dosyasındaki pozitif tamsayı (bool değil), yoksa/okunamazsa varsayılan.
pub fn history_warn_at(settings_json: &Path) -> i64 {
    let Ok(text) = std::fs::read_to_string(settings_json) else {
        return super::view::DEFAULT_HISTORY_WARN_AT;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return super::view::DEFAULT_HISTORY_WARN_AT;
    };
    match v.get("history_warn_at") {
        Some(n) if n.is_i64() || n.is_u64() => match n.as_i64() {
            Some(x) if x > 0 => x,
            None => i64::MAX,
            _ => super::view::DEFAULT_HISTORY_WARN_AT,
        },
        _ => super::view::DEFAULT_HISTORY_WARN_AT,
    }
}

fn mono() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64() + 1000.0
}

/// `run_once`: tek kare bas ve çık. Çıktı yazıcıları verilir (test için).
#[allow(clippy::too_many_arguments)] // Python imzası + test için enjekte edilen çıktı/kapı
pub fn run_once(
    host: &str,
    name: &str,
    port: u32,
    plain: bool,
    http: &dyn HttpGet,
    token_file: &Path,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    let tok = || read_token(token_file);
    let clock = mono;
    let sleep = |_: f64| {};
    let rest = RestTransport::new(port as u16, host, name, http, &tok, &clock, &sleep);
    let frame = match rest.fetch() {
        Ok(f) => f,
        Err(e) => {
            let _ = writeln!(err, "cops watch: {}", e.detail);
            return 1;
        }
    };
    let (state, detail) = classify_frame(&frame);
    if state != "live" {
        let _ = writeln!(err, "cops watch: {host}:{name}: {detail}");
        return 1;
    }
    let lite = frame.get("lite").is_some_and(super::text::truthy);
    let text = frame.get("text").and_then(Value::as_str).unwrap_or("");
    let rows = frame_rows(text, lite).join("\n");
    let _ = writeln!(
        out,
        "{}",
        if plain {
            cops_tmux::strip_ansi(&rows)
        } else {
            rows
        }
    );
    0
}

static SIGNALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    SIGNALLED.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn rand01() -> f64 {
    use std::io::Read;
    let mut b = [0u8; 8];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_err()
    {
        return 0.5;
    }
    (u64::from_le_bytes(b) >> 11) as f64 / (1u64 << 53) as f64
}

fn new_input_id() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `diag.log` satırı: `$CLAUDEOPS_DIAG_LOG` ya da `<claudeops_dir>/diag.log` (Python `diag_log`: JSON satırı, best-effort).
fn diag_writer(path: PathBuf) -> SharedDiag {
    std::sync::Arc::new(move |event: &str, fields: &[(&str, Value)]| {
        let mut o = serde_json::Map::new();
        o.insert("ts".into(), Value::String(String::new()));
        o.insert("event".into(), Value::String(event.into()));
        for (k, v) in fields {
            o.insert((*k).into(), v.clone());
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
        {
            let _ = writeln!(f, "{}", Value::Object(o));
        }
    })
}

/// Etkileşimli görüntüleyici (Python `run` gövdesi, `--once` ve ayrıştırma sonrası). Çıkış kodu döner.
pub fn run(args: &WatchArgs, claudeops_dir: &str) -> i32 {
    let (host, name) = match parse_target(&args.target) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("cops watch: {e}");
            return 2;
        }
    };
    let token_file = PathBuf::from(super::super::pyenv::join(claudeops_dir, "web.token"));
    let http = std::sync::Arc::new(LoopbackHttp::system());
    if args.once {
        return run_once(
            &host,
            &name,
            args.port,
            args.plain,
            http.as_ref(),
            &token_file,
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        );
    }
    // SAFETY: isatty yan etkisiz.
    if unsafe { libc::isatty(1) } != 1 {
        eprintln!("cops watch: stdout bir terminal değil (tek kare için --once kullanın)");
        return 2;
    }
    interactive(args, &host, &name, claudeops_dir, &token_file, http)
}

fn interactive(
    args: &WatchArgs,
    host: &str,
    name: &str,
    claudeops_dir: &str,
    token_file: &Path,
    http: std::sync::Arc<LoopbackHttp>,
) -> i32 {
    use super::clients::{ActionRunner, HistoryClient, InputSender, TokenFn};
    use super::context::{ContextClient, INTERVAL_SECONDS};
    use super::input::{InputController, Keys as KeysTrait, INPUT_HINT};
    use super::size::SizeFollower;
    use super::sys::LoopbackPanel;
    use super::tty::Keys;
    use super::view::{real_size, Screen, Viewer};
    use super::winact::{lock_base, make_run_fn, ActionLock, PanelClient};
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let port = args.port as u16;
    let stop = Stop::new();
    for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        // SAFETY: yalnız atomik bayrak yazan, eşzamansız-sinyal-güvenli işleyici.
        unsafe {
            libc::signal(
                sig,
                on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t,
            )
        };
    }
    let mode = Mode::parse(&args.transport).unwrap_or(Mode::Auto);
    let target = format!("{host}:{name}");
    let diag = diag_writer(PathBuf::from(
        std::env::var("CLAUDEOPS_DIAG_LOG")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| super::super::pyenv::join(claudeops_dir, "diag.log")),
    ));

    let tf = token_file.to_path_buf();
    let token: TokenFn = Arc::new(move || read_token(&tf));
    let tok_ref = {
        let t = token.clone();
        move || t()
    };
    let clock = mono;
    let sleep = |s: f64| std::thread::sleep(Duration::from_secs_f64(s.max(0.0)));
    let connect = TungsteniteConnect::system();
    let ws_tr = (mode != Mode::Rest)
        .then(|| WsTransport::new(port, host, name, &connect, &tok_ref, &clock));
    let rest_tr = RestTransport::new(port, host, name, http.as_ref(), &tok_ref, &clock, &sleep);

    let screen = Screen::new(
        std::io::stdout(),
        &target,
        Some(Box::new(real_size)),
        !args.read_only,
    );
    let mut viewer = Viewer::new(screen, !args.no_resize, &clock);
    viewer.history_warn_at = history_warn_at(&PathBuf::from(super::super::pyenv::join(
        claudeops_dir,
        "settings.json",
    )));

    // Boyut izleyici: gözlem + (gerekirse) arka plan gönderimi.
    let follower: Option<Arc<SizeFollower<'static>>> = (!args.no_resize && !args.no_follow_size)
        .then(|| {
            let panel: &'static LoopbackPanel = Box::leak(Box::new(LoopbackPanel {
                port,
                token_file: token_file.to_path_buf(),
                timeout: Duration::from_secs(20),
            }));
            let ck: &'static (dyn Fn() -> f64 + Sync) = &mono;
            Arc::new(SizeFollower::new(host, name, 0.8, panel, ck))
        });
    if let Some(f) = follower.clone() {
        viewer.follow = Some(Box::new(move |window, expected| {
            if let Some(want) = f.observe(window, Some(expected)) {
                let f2 = f.clone();
                std::thread::spawn(move || f2.send(want));
            }
        }));
    }

    // Bağlam rozeti: ayrı iş parçacığı, sonuç paylaşılan dizgede.
    let shared_ctx: Arc<Mutex<String>> = Arc::default();
    let ctx_stop = stop.clone();
    let ctx_http = http.clone();
    let ctx_shared = shared_ctx.clone();
    let ctx_token = token.clone();
    let (c_host, c_name) = (host.to_string(), name.to_string());
    let ctx_thread = std::thread::spawn(move || {
        let tk = move || ctx_token();
        let ck = mono;
        let client = ContextClient::new(port, &c_host, &c_name, ctx_http.as_ref(), &tk, &ck);
        let mut local = String::new();
        while !ctx_stop.is_set() {
            client.fetch_once(&mut local);
            *ctx_shared.lock().unwrap_or_else(|e| e.into_inner()) = local.clone();
            let end = mono() + INTERVAL_SECONDS;
            while !ctx_stop.is_set() && mono() < end {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });

    viewer.screen.enter();
    let keys = Rc::new(RefCell::new(Keys::enter(0)));
    struct KeysAdapter(Rc<RefCell<Keys>>);
    impl KeysTrait for KeysAdapter {
        fn set_passthrough(&mut self, on: bool) {
            self.0.borrow_mut().set_passthrough(on);
        }
    }
    let quiet = QuietTerminal::enter(&target, diag.clone());
    let mut controller = (!args.read_only).then(|| {
        let panel = Arc::new(PanelClient::new(
            port,
            token.clone(),
            http.clone(),
            http.clone(),
        ));
        let base = lock_base(
            std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
            claudeops_dir,
        );
        let locks: super::clients::LockFactory = Arc::new(move |h: &str, n: &str| {
            Box::new(ActionLock::new(&base, h, n)) as Box<dyn super::clients::ActionLockT>
        });
        let sender = InputSender::new(
            port,
            host,
            name,
            token.clone(),
            http.clone(),
            Arc::new(new_input_id),
        );
        let hist = HistoryClient::new(port, host, name, token.clone(), http.clone());
        let actions = ActionRunner::new(host, name, make_run_fn(panel), locks);
        InputController::new(
            host,
            name,
            Box::new(sender),
            Some(Box::new(hist)),
            Some(Box::new(KeysAdapter(keys.clone()))),
            Some(Box::new(actions)),
            &clock,
        )
    });
    if controller.is_some() {
        viewer.hint = INPUT_HINT.into();
    }

    let keys_poll = keys.clone();
    let mut poll = move || keys_poll.borrow_mut().poll();
    let rand = rand01;
    let mut backoff = Backoff::new(1.0, 15.0, &rand);
    let diag_fn = {
        let d = diag.clone();
        move |e: &str, f: &[(&str, Value)]| d(e, f)
    };
    // Kullanıcı sinyali (Ctrl-C, SIGTERM, SIGHUP) durdurma bayrağına yansır.
    let sig_stop = stop.clone();
    let sig_watch = std::thread::spawn(move || {
        while !sig_stop.is_set() {
            if SIGNALLED.load(std::sync::atomic::Ordering::SeqCst) {
                sig_stop.set();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    {
        let mut io = Io::new(&mut viewer, Some(&mut poll), controller.as_mut(), &stop);
        io.shared_context = Some(shared_ctx.clone());
        let ws_dyn: Option<&dyn super::runner::FrameSource> =
            ws_tr.as_ref().map(|w| w as &dyn super::runner::FrameSource);
        watch_loop(
            &mut io,
            ws_dyn,
            &rest_tr,
            mode,
            &target,
            &mut backoff,
            &clock,
            &sleep,
            &diag_fn,
        );
    }
    if let Some(c) = controller.as_mut() {
        c.shutdown(&mut viewer);
    }
    drop(quiet);
    drop(keys); // terminal ayarlarını geri koyar (`Keys.__exit__`)
    stop.set();
    if let Some(f) = follower {
        f.release();
    }
    viewer.screen.leave();
    let _ = std::io::stdout().flush();
    let _ = ctx_thread.join();
    let _ = sig_watch.join();
    0
}

/// Testler için: hata türü (Python `TransportError`) dışarıdan gösterilebilsin.
pub fn transport_error(detail: &str) -> TransportError {
    TransportError::new(detail, false)
}
