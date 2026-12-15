//! `cops-rs` ikilisi: bkz. `cops_cli` belgesi ve docs/rs-cli.md.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use cops_cli::delegate::{self, Locate, EXIT_DELEGATE};
use cops_cli::front::{self, net::RealNet, systemctl::RealSystemctl, Ctx, Paths, Timing};
use cops_cli::pyenv::Roots;
use cops_cli::{cache_cmd, config_cmd, list, route, selfcmd, stuck_cmd, usage_cmd, Route, Simple};
use cops_state::{StateDir, StateDocs};
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::exit;

fn uid() -> u32 {
    // SAFETY: argümansız libc çağrısı.
    unsafe { libc::getuid() }
}

fn locate_input(roots: Option<&Roots>) -> Locate {
    Locate {
        cops_py: std::env::var_os("COPS_PY"),
        self_exe: std::fs::read_link("/proc/self/exe").ok(),
        state_dir: roots
            .filter(|r| r.claudeops_dir.starts_with('/'))
            .map(|r| PathBuf::from(&r.claudeops_dir)),
    }
}

fn run_delegate(args: &[OsString]) -> ! {
    let roots = Roots::from_env().ok();
    let py = match delegate::locate(&locate_input(roots.as_ref())) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cops-rs: {e}");
            exit(EXIT_DELEGATE);
        }
    };
    let me = std::process::id();
    let depth = delegate::depth_from(std::env::var_os(delegate::DEPTH_ENV).as_deref(), |p| {
        delegate::is_self_or_ancestor(std::path::Path::new("/proc"), me, p)
    });
    let msg = delegate::exec(&py, args, depth);
    eprintln!("cops-rs: {msg}");
    exit(EXIT_DELEGATE)
}

fn run_front(fa: &cops_cli::argp::FrontArgs) -> i32 {
    let roots = match Roots::from_env().and_then(|r| r.check_absolute().map(|_| r)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cops-rs: {e}");
            return 1;
        }
    };
    // `on` planı `DIST_DIR`ı yazar: Python deposundan çözülür (derleme anındaki yol gömülmez).
    let dist = if fa.action == cops_cli::argp::Action::On {
        let py = match delegate::locate(&locate_input(Some(&roots))) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("cops-rs: front on: dist dizini için {e}");
                return EXIT_DELEGATE;
            }
        };
        match py.py_dir().map(front::dist_dir) {
            Some(Ok(d)) => Some(d),
            Some(Err(e)) => {
                eprintln!("cops-rs: front on: dist dizini çözülemedi: {e}");
                return EXIT_DELEGATE;
            }
            None => {
                eprintln!("cops-rs: front on: py/ dizini yok");
                return EXIT_DELEGATE;
            }
        }
    } else {
        None
    };
    let net = RealNet {
        proc_root: PathBuf::from("/proc"),
        uid: uid(),
    };
    let mut sc = RealSystemctl;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut ctx = Ctx {
        paths: Paths::new(&roots, dist),
        // UTF-8 olmayan değer Python gibi "dolu" sayılır (yok sayılıp dosyaya düşülmez)
        env_secret: std::env::var_os("CLAUDEOPS_FRONT_SECRET")
            .map(|v| v.to_string_lossy().into_owned()),
        net: &net,
        sc: &mut sc,
        out: &mut out,
        timing: Timing::default(),
    };
    front::run(&mut ctx, fa)
}

/// `None` = Python'a devret (hiçbir şey yazılmadı).
fn run_list(la: &cops_cli::argp::ListArgs) -> Option<i32> {
    let roots = Roots::from_env().ok()?;
    roots.check_absolute().ok()?;
    let cfg = cops_procscan::Config::from_env()?;
    let docs = StateDocs::new(StateDir::at(cfg.agy_sids.parent()?));
    if list::agy_mirror_reason(&docs, &cfg.agy_sids).is_some() {
        return None;
    }
    let text = list::run(&cfg, la).ok()?;
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Some(0),
        Err(err) => {
            eprintln!("cops-rs: çıktı yazılamadı: {err}");
            Some(1)
        }
    }
}

fn run_chat_mirror(remote: String) -> i32 {
    let roots = match Roots::from_env().and_then(|r| r.check_absolute().map(|_| r)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cops-rs: {e}");
            return 1;
        }
    };
    let Some(host) = cops_cli::chat_mirror_cmd::hostname() else {
        eprintln!("cops-rs: chat-mirror: makine adı okunamadı");
        return 1;
    };
    cops_cli::chat_mirror_cmd::run(&cops_cli::chat_mirror_cmd::Cfg {
        home: PathBuf::from(&roots.home),
        claudeops_dir: PathBuf::from(&roots.claudeops_dir),
        remote,
        rclone: PathBuf::from("rclone"),
        host,
    })
}

/// CLI-1 salt okur komutlar: `None` = Python'a devret (hiçbir şey yazılmadı).
fn run_simple(c: &Simple) -> Option<i32> {
    let roots = Roots::from_env().ok()?;
    roots.check_absolute().ok()?;
    let mut buf = Vec::new();
    let code = match c {
        Simple::Cache(ca) => {
            let projects = PathBuf::from(cops_cli::pyenv::join(&roots.claude_dir(), "projects"));
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs_f64();
            buf.extend_from_slice(cache_cmd::run(ca, &projects, now).ok()?.as_bytes());
            0
        }
        Simple::Usage(ua) => {
            let cfg = cops_procscan::Config::from_env()?;
            let docs = StateDocs::new(StateDir::at(cfg.agy_sids.parent()?));
            if list::agy_mirror_reason(&docs, &cfg.agy_sids).is_some() {
                return None;
            }
            let scan = cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip);
            if list::delegate_reason(&scan).is_some() {
                return None;
            }
            let mut reader = cops_procscan::usage::UsageReader::default();
            let text = usage_cmd::run(ua, &scan.sessions, |s| {
                let p = cops_procscan::transcript::jsonl_path_for(&cfg, &s.cwd, s.sid.as_deref())?;
                reader.usage_for_path(&p)
            })
            .ok()?;
            buf.extend_from_slice(text.as_bytes());
            0
        }
        Simple::Stuck(sa) => {
            let cfg = cops_procscan::Config::from_env()?;
            let docs = StateDocs::new(StateDir::at(cfg.agy_sids.parent()?));
            if list::agy_mirror_reason(&docs, &cfg.agy_sids).is_some() {
                return None;
            }
            let src = stuck_cmd::Sources::new(
                &cfg,
                &roots.home,
                &roots.claudeops_dir,
                cops_tmux::Tmux::cops(),
            );
            let (text, code) = stuck_cmd::run(&cfg, &src, sa).ok()?;
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::UcliCost(ca) => {
            let dirs = cops_cli::ucli_cost_cmd::read_dirs(&roots.home, &roots.claudeops_dir)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs_f64();
            buf.extend_from_slice(
                cops_cli::ucli_cost_cmd::run(ca, &dirs, now)
                    .ok()?
                    .as_bytes(),
            );
            0
        }
        Simple::Db(da) => {
            let url = std::env::var("CLAUDEOPS_DB_URL").ok();
            if std::env::var_os("CLAUDEOPS_DB_URL").is_some() && url.is_none() {
                return None;
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs_f64();
            let (text, code) =
                cops_cli::db_cmd::run(da, &roots.claudeops_dir, url.as_deref(), &|| {
                    cops_cli::db_cmd::local_stamp(now)
                })
                .ok()?;
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::RoutingShow => {
            let py = delegate::locate(&locate_input(Some(&roots))).ok()?;
            let bundled = std::fs::canonicalize(py.py_dir()?)
                .ok()?
                .join("claudeops/data/routing.md");
            let settings =
                PathBuf::from(cops_cli::pyenv::join(&roots.claudeops_dir, "settings.json"));
            buf.extend_from_slice(
                cops_cli::routing_cmd::run(&settings, &bundled)
                    .ok()?
                    .as_bytes(),
            );
            0
        }
        Simple::Periodic(cops_cli::periodic_cmd::PeriodicArgs::List) => {
            buf.extend_from_slice(cops_cli::periodic_cmd::list(&roots.claudeops_dir)?.as_bytes());
            0
        }
        Simple::Periodic(
            pa @ (cops_cli::periodic_cmd::PeriodicArgs::Add { .. }
            | cops_cli::periodic_cmd::PeriodicArgs::Set { .. }
            | cops_cli::periodic_cmd::PeriodicArgs::Rm(_)),
        ) => {
            let (code, o) = cops_cli::periodic_cmd::write_cmd(pa, &roots.claudeops_dir)?;
            buf.extend_from_slice(o.as_bytes());
            code
        }
        Simple::Periodic(pa) => {
            let (code, o, e) = cops_cli::periodic_cmd::run(pa, &roots.claudeops_dir);
            buf.extend_from_slice(o.as_bytes());
            if !e.is_empty() {
                eprint!("{e}");
            }
            code
        }
        Simple::MemoryBackup(ma) => {
            let (text, code) = cops_cli::memory_backup_cmd::run(
                ma,
                std::path::Path::new(&roots.home),
                std::path::Path::new(&roots.claudeops_dir),
                &cops_periodic::memory_prv::RealSys,
            )
            .ok()?;
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::CleanupBackups(keep) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs_f64();
            let (text, code) =
                cops_cli::cleanup_backups_cmd::run(*keep, &roots.claudeops_dir, now).ok()?;
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::Label(la) => {
            let (text, code) = cops_cli::label_cmd::run(la, &roots.claudeops_dir).ok()?;
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::LabelWrite(w) => {
            let (text, code) = cops_cli::label_write_cmd::run(w, &roots.claudeops_dir);
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::Steward(sa, sid) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs_f64();
            // paketlenmiş persona yalnız override boşken çözülür (`routing show` ile aynı kalıp)
            let bundled = || {
                let py = delegate::locate(&locate_input(Some(&roots))).ok()?;
                Some(
                    std::fs::canonicalize(py.py_dir()?)
                        .ok()?
                        .join("claudeops/data/steward.md"),
                )
            };
            // yalnız `brain status` çağırır: gerçek `/proc` taraması (salt okunur)
            let running = |name: &str| {
                cops_cli::steward_cmd_e::running_in(&cops_procscan::Config::from_env()?, name)
            };
            let (text, code) = cops_cli::steward_cmd::run_sid(
                sa,
                sid.as_deref(),
                &roots.claudeops_dir,
                &bundled,
                &running,
                now,
            )
            .ok()?;
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::Token(ta) => {
            let r = cops_cli::token_cmd::Roots {
                home: std::path::Path::new(&roots.home),
                claudeops_dir: std::path::Path::new(&roots.claudeops_dir),
            };
            let (text, code) = match ta {
                cops_cli::token_cmd::TokenArgs::Rotate { apply } => {
                    cops_cli::token_cmd::run_rotate(*apply, &r, &mut cops_cli::token_cmd::os_rng)
                }
                cops_cli::token_cmd::TokenArgs::Link => match cops_cli::token_cmd::write_link(&r) {
                    Ok(p) => (format!("bağlantı yazıldı: {} (0600)\n", p.display()), 0),
                    Err(e) => (format!("cops token link: {e}\n"), 1),
                },
                cops_cli::token_cmd::TokenArgs::MailSent => {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()?
                        .as_secs();
                    cops_cli::token_cmd::run_mail_sent(&r, now)
                }
                cops_cli::token_cmd::TokenArgs::Finalize => cops_cli::token_cmd::run_finalize(&r),
                cops_cli::token_cmd::TokenArgs::Redact(logs) => {
                    // eski token argv'ye girmez: stdin'den
                    let mut old = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut old).ok()?;
                    cops_cli::token_cmd::run_redact(logs, &old)
                }
            };
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::UcliPush(pa) => {
            let repo = || {
                let py = delegate::locate(&locate_input(Some(&roots))).ok()?;
                cops_cli::ucli_push_cmd::repo_of_py_dir(py.py_dir()?)
            };
            let (text, code) =
                cops_cli::ucli_push_cmd::run(pa, &roots.claudeops_dir, &repo).ok()?;
            buf.extend_from_slice(text.as_bytes());
            code
        }
        Simple::Config => {
            let p = PathBuf::from(cops_cli::pyenv::join(&roots.home, ".claude.json"));
            match config_cmd::run(&p, &mut buf).ok()? {
                config_cmd::Outcome::Done(c) => c,
                config_cmd::Outcome::Delegate => return None,
            }
        }
    };
    let mut out = std::io::stdout().lock();
    match out.write_all(&buf).and_then(|()| out.flush()) {
        Ok(()) => Some(code),
        Err(err) => {
            eprintln!("cops-rs: çıktı yazılamadı: {err}");
            Some(1)
        }
    }
}

fn run_self() -> i32 {
    let roots = match Roots::from_env() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cops-rs: {e}");
            return 1;
        }
    };
    let cfg = selfcmd::SelfCfg {
        sessions_dir: PathBuf::from(roots.claude_dir()).join("sessions"),
        proc_root: PathBuf::from("/proc"),
        uid: uid(),
        pid: std::process::id(),
        session_id: std::env::var("CLAUDE_CODE_SESSION_ID").ok(),
    };
    let (stdout, stderr) = (std::io::stdout(), std::io::stderr());
    let (mut o, mut e) = (stdout.lock(), stderr.lock());
    match selfcmd::run(&cfg, &mut o, &mut e) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("cops-rs: çıktı yazılamadı: {err}");
            1
        }
    }
}

/// Etkinleştirme dosyası (`<claudeops_dir>/front_cli_watch`); yoksa `cops watch` Python'dadır (anahtar KAPALI varsayılan).
const WATCH_ACTIVATION: &str = "front_cli_watch";

/// `cops watch`: anahtar kapalıysa `None` (Python'a devir). `--port` DIŞ porttur (copsd, 8765): Python'da
/// `server_address[1]` ön sunucu varken iç portu (28765) verirdi; Rust varsayılanı her zaman dış port.
fn run_watch(wa: &cops_cli::watch::cmd::WatchArgs) -> Option<i32> {
    let roots = Roots::from_env().ok()?;
    roots.check_absolute().ok()?;
    if !std::path::Path::new(&roots.claudeops_dir)
        .join(WATCH_ACTIVATION)
        .is_file()
    {
        return None;
    }
    Some(cops_cli::watch::cmd::run(wa, &roots.claudeops_dir))
}

fn main() {
    // P2-2: güvenilmeyen PATH girdileri atılır (Python `__main__` eşi; devredilen Python ve çocuklar temiz PATH devralır)
    cops_state::paths::secure_path_environ();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // İkilinin kaynak sürümü (canlı ikili = main HEAD denetimi); stdout ve çıkış kodu devredilen Python'unkidir.
    if args.len() == 1 && args[0] == "--version" {
        eprintln!("cops-rs {}", env!("COPSD_GIT_SHA"));
    }
    match route(&args) {
        Route::Delegate(_) => run_delegate(&args),
        Route::Front(fa) => exit(run_front(&fa)),
        Route::List(la) => match run_list(&la) {
            Some(code) => exit(code),
            None => run_delegate(&args),
        },
        Route::SelfCmd => exit(run_self()),
        Route::Watch(wa) => match run_watch(&wa) {
            Some(code) => exit(code),
            None => run_delegate(&args),
        },
        Route::ChatMirror(remote) => exit(run_chat_mirror(remote)),
        Route::McpSteward(m) => match Roots::from_env()
            .ok()
            .and_then(|r| cops_cli::mcp_steward_cmd::run(&m, &r))
        {
            Some(code) => exit(code),
            None => run_delegate(&args),
        },
        Route::Simple(c) => match run_simple(&c) {
            Some(code) => exit(code),
            None => run_delegate(&args),
        },
    }
}
