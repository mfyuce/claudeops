//! `cops stuck`, YALNIZ tespit ve listeleme (Python `stuck.find_stuck` + `commands/stuck.run`un `--recover`sız yolu).
//!
//! Takılı = CPU < %2 + son mesaj `user` + meşgul değil + onay kutusunda beklemiyor + (claude/copilot) konuşma kimliği
//! kesin. Bu modül hiçbir süreç öldürmez/başlatmaz, tuş göndermez, dosya yazmaz; tmux'a yalnız `capture-pane` gider.
//! `--recover` içeren her çağrı Python'a devredilir ([`parse`]).

use cops_procscan::procfs::ProcFs;
use cops_procscan::status::Probe;
use cops_procscan::{find_sessions, Config, Session};
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::cost::CostRefusal;
use cops_providers::live::Live;
use cops_providers::probe::Paths;
use cops_providers::pyjson::Py;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::probe::{CostGate, HomeProjects, SearchUrl};
use cops_providers::real::{Env, RealDeps, RealProbe};
use cops_providers::settings::Settings;
use cops_providers::Cli;
use cops_state::{StateDir, StateDocs};
use cops_tmux::Tmux;
use std::fmt::Write;
use std::sync::Arc;

/// `STUCK_CPU_THRESHOLD`.
const CPU_THRESHOLD: f64 = 2.0;
/// `turns.is_busy_now`nin yakaladığı geçmiş satırı.
const CAPTURE_LINES: u32 = 8;

/// Ayrıştırılmış argümanlar (listeleme).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StuckArgs {
    pub no_cpu: bool,
    pub base: Option<String>,
}

/// `None` = Python'a: `--recover` (kısaltmaları dahil), `--dry-run`, `--display`, `--grace`, yardım ve tanınmayan biçim.
pub fn parse(args: &[String]) -> Option<StuckArgs> {
    // değer olarak geçse bile: `--recover` içeren çağrıya Rust karışmaz
    if args.iter().any(|a| a.contains("--recover")) {
        return None;
    }
    let mut out = StuckArgs::default();
    let mut it = args.iter();
    while let Some(t) = it.next() {
        let (name, explicit) = match t.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (t.as_str(), None),
        };
        if name.len() <= 2 || !name.starts_with("--") {
            return None;
        }
        // argparse kısaltması: önek TEK seçeneğe uymalı
        let mut hits = [
            "--help",
            "--recover",
            "--dry-run",
            "--base",
            "--no-cpu",
            "--display",
            "--grace",
        ]
        .into_iter()
        .filter(|o| o.starts_with(name));
        match (hits.next(), hits.next(), explicit) {
            (Some("--no-cpu"), None, None) => out.no_cpu = true,
            (Some("--base"), None, Some(v)) => out.base = Some(v.to_string()),
            (Some("--base"), None, None) => {
                let v = it.next()?;
                if v.starts_with('-') && v.len() > 1 {
                    return None;
                }
                out.base = Some(v.clone());
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Okuma yolunda hiç çağrılmayan başlatma sınırları: her zaman "hayır".
struct NoSpawn;
impl CostGate for NoSpawn {
    fn check_and_reserve(&self, _: &str) -> Result<(), CostRefusal> {
        Err(CostRefusal::Unverifiable("salt okuma".into()))
    }
    fn release(&self, _: &str) {}
}
impl SearchUrl for NoSpawn {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

/// Tespitin okuduğu yerler; testler hepsini sahtesine çevirir.
pub struct Sources {
    paths: Paths,
    probe: RealProbe,
    settings: Settings,
    procs: ProcFs,
    ancestry: Probe,
    tmux: Tmux,
}

impl Sources {
    /// `cfg.proc_root`: süreç olguları; `home`/`claudeops_dir`: transkript ve durum kökleri; `tmux`: ekranın okunacağı soket.
    pub fn new(cfg: &Config, home: &str, claudeops_dir: &str, tmux: Tmux) -> Sources {
        let paths = Paths {
            claudeops_dir: claudeops_dir.to_string(),
            home: home.to_string(),
            repo_dir: String::new(),
        };
        let docs = Arc::new(StateDocs::new(StateDir::at(claudeops_dir)));
        let probe = RealProbe::new(
            paths.clone(),
            Env::process(),
            RealDeps {
                docs: Arc::new(StateDocStore::new(docs)),
                projects: Arc::new(HomeProjects::new(home)),
                cost: Arc::new(NoSpawn),
                search: Arc::new(NoSpawn),
                help: Arc::new(HelpCache::default()),
                panel_port: None,
            },
        )
        .with_proc_root(cfg.proc_root.to_string_lossy().into_owned());
        let settings = Settings::from_json(
            &std::fs::read_to_string(paths.settings_json()).unwrap_or_default(),
        );
        Sources {
            paths,
            probe,
            settings,
            procs: ProcFs::new(&cfg.proc_root, cfg.uid),
            ancestry: Probe::new(cfg),
            tmux,
        }
    }

    fn live(&self) -> Live<'_> {
        Live {
            settings: &self.settings,
            paths: &self.paths,
            probe: &self.probe,
            // okunan alanların hiçbiri saate bakmaz
            clock: Clock {
                now: 0.0,
                zone: Zone::Local,
            },
        }
    }

    /// `_is_busy`: yapılandırılmış durum, yoksa tmux ekranı; belirsizlik "meşgul değil".
    fn busy(&self, cli: Cli, s: &Session) -> bool {
        if let Some(v) = self.live().live_busy(cli, &s.cwd, s.sid.as_deref()) {
            return v;
        }
        cli.busy_status_pattern().is_some()
            && self.ancestry.is_tmux_backed(s.pid)
            && self
                .tmux
                .capture_plain(&s.name, CAPTURE_LINES)
                .is_ok_and(|text| cli.screen_busy(&text))
    }

    /// `_argv_id_current` (copilot): süreç yalnız `sid` konuşmasının `inuse.<pid>.hold|lock` dosyasını mı tutuyor.
    fn holds_only(&self, pid: u32, sid: &str) -> bool {
        let Some(files) = self.procs.own(pid).and_then(|p| p.open_files().ok()) else {
            return false;
        };
        let mut held = files.iter().filter_map(|f| held_conversation(f, pid));
        held.next() == Some(sid) && held.all(|h| h == sid)
    }

    fn is_stuck(&self, s: &Session) -> bool {
        let cli = Cli::parse(&s.cli);
        if s.cpu >= CPU_THRESHOLD || !cli.wants_stuck_recovery() {
            return false;
        }
        let live = self.live();
        if cli == Cli::Claude && live.session_waiting(i64::from(s.pid)) {
            return false;
        }
        if self.busy(cli, s) {
            return false;
        }
        let sid = match cli {
            Cli::Claude => match live.own_conversation(&s.cwd, i64::from(s.pid)) {
                Some(sid) => Some(sid),
                None => return false,
            },
            Cli::Copilot => match s.sid.as_deref() {
                Some(sid) if !sid.is_empty() && self.holds_only(s.pid, sid) => s.sid.clone(),
                _ => return false,
            },
            _ => s.sid.clone(),
        };
        live.last_message_role(cli, &s.cwd, sid.as_deref())
            .is_some_and(|role| role == Py::Str("user".into()))
    }
}

/// `.../session-state/<kimlik>/inuse.<pid>.hold|lock` ise kimlik.
fn held_conversation(path: &str, pid: u32) -> Option<&str> {
    let mut parts = path.rsplit('/');
    let (file, sid, dir) = (parts.next()?, parts.next()?, parts.next()?);
    parts.next()?; // `session-state`den önce de `/` olmalı
    let digits = file
        .strip_prefix("inuse.")
        .and_then(|f| f.strip_suffix(".hold").or_else(|| f.strip_suffix(".lock")))?;
    (dir == "session-state"
        && !sid.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && digits.parse() == Ok(pid))
    .then_some(sid)
}

/// Verilen oturumlar için çıktı ve çıkış kodu; `Err` = Python'a devir nedeni.
pub fn answer(
    src: &Sources,
    mut sessions: Vec<Session>,
    base: Option<&str>,
) -> Result<(String, i32), &'static str> {
    if let Some(base) = base {
        sessions.retain(|s| s.base() == base);
    }
    // UTF-8 olmayan argv kayıpla okunur; kimlikle dosya arandığı için karar Python'un
    if sessions
        .iter()
        .any(|s| s.sid.as_deref().is_some_and(|v| v.contains('\u{fffd}')))
    {
        return Err("konuşma kimliğinde kayıplı karakter");
    }
    let stuck: Vec<&Session> = sessions.iter().filter(|s| src.is_stuck(s)).collect();
    Ok(render(&stuck, sessions.len()))
}

fn render(stuck: &[&Session], checked: usize) -> (String, i32) {
    if stuck.is_empty() {
        return (
            format!("✓ stuck session yok (CPU eşiği: {CPU_THRESHOLD:.1}%, {checked} session kontrol edildi)\n"),
            0,
        );
    }
    let mut out = format!(
        "⚠ {} stuck session (son=user, CPU<{CPU_THRESHOLD:.1}%):\n{:<13}{:>8}  {:>6}  {:>10}\n{}\n",
        stuck.len(),
        "NAME",
        "PID",
        "CPU%",
        "CLI",
        "-".repeat(55)
    );
    for s in stuck {
        // String'e yazım hata vermez
        let _ = writeln!(
            out,
            "{:<13}{:>8}  {:>6.1}  {:>10}",
            s.name, s.pid, s.cpu, s.cli
        );
    }
    out.push_str("\n  Kurtarmak için: py/cops stuck --recover [--dry-run]\n");
    (out, 1)
}

/// Tarar ve cevaplar; tarama kuşkuluysa `list` ile aynı kuralla devreder.
pub fn run(cfg: &Config, src: &Sources, args: &StuckArgs) -> Result<(String, i32), &'static str> {
    let scan = crate::list::checked_scan(args.no_cpu, |cpu| find_sessions(cfg, cpu))?;
    answer(src, scan.sessions, args.base.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Option<StuckArgs> {
        parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn listing_forms_are_accepted() {
        assert_eq!(p(&[]), Some(StuckArgs::default()));
        let a = p(&["--no", "--ba", "hc"]).unwrap();
        assert_eq!((a.no_cpu, a.base.as_deref()), (true, Some("hc")));
        assert_eq!(p(&["--base="]).unwrap().base.as_deref(), Some(""));
        assert_eq!(p(&["--base", "-"]).unwrap().base.as_deref(), Some("-"));
    }

    #[test]
    fn recover_and_everything_else_is_delegated() {
        for v in [
            &["--recover"][..],
            &["--recover", "--dry-run"],
            &["--rec"],
            &["--r"],
            &["--base", "--recover"],
            &["--base=--recover"],
            &["--dry-run"],
            &["--display", ":0"],
            &["--grace", "1"],
            &["--d"],
            &["--base"],
            &["--base", "-x"],
            &["--no-cpu=1"],
            &["-h"],
            &["--help"],
            &["--"],
            &["x"],
        ] {
            assert_eq!(p(v), None, "{v:?}");
        }
    }

    #[test]
    fn hold_file_names() {
        fn h(f: &str) -> Option<&str> {
            held_conversation(f, 12)
        }
        assert_eq!(h("/h/.copilot/session-state/c1/inuse.12.hold"), Some("c1"));
        assert_eq!(h("/session-state/c1/inuse.12.lock"), Some("c1"));
        for f in [
            "/h/session-state/c1/inuse.13.hold",
            "/h/session-state/c1/inuse.+12.hold",
            "/h/session-state/c1/inuse.12.db",
            "/h/session-state/c1/x/inuse.12.hold",
            "/h/state/c1/inuse.12.hold",
            "session-state/c1/inuse.12.hold",
        ] {
            assert_eq!(h(f), None, "{f}");
        }
    }
}
