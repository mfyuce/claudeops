//! C7 dilim 7 (U3): oturumsuz kullanım okuması, TUI yolu (Python `web._usage_fresh_tui`, `usage_tui_sweep`, `_usage_fresh_tui_run`,
//! `_isolated_state`). Ayrı tmux soketinde (`cops-usage-<sağlayıcı>-<pid>`, ASLA `-L cops`) geçici CLI: güven diyaloğu geçilir, `/usage`
//! yazılır, ekran ayrıştırılır, sunucu HER yolda (hata, zaman aşımı, panik) kapatılır. Sağlayıcı ve diyalog mantığı dışarıdan ([`Reader`]):
//! bu crate `cops-providers`/`cops-ep-session`a bağlanmaz. Henüz hiçbir işe bağlı değil: canlı etkisi yok.
//!
//! Python'dan bilinçli farklar (`docs/rs-periodic.md` U3): süpürme sembolik bağ üzerinden `kill-server` YAPMAZ; `TMUX_TMPDIR` açıkça verilir
//! (soket dizini ile hep aynı yer); `-c` klasörü tmux biçim genişletmesine karşı kaçırılır; UTF-8 olmayan ekran okumayı iptal eder; CLI
//! komutu `exec` ile açılır (dash'te Python yolu CLI'yı durduruyor).
use crate::usage_fresh::{entries_row, spawn_wait, Entry};
use cops_state::json::{Json, Map};
use cops_state::{paths, pycompat};
use cops_tmux::{format_literal, shell_quote, strip_ansi};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// `_USAGE_TUI_TTL` (sn): TUI okuması ağır, 30 dk'da bir.
pub const TTL: f64 = 1800.0;
/// `_USAGE_SOCK_PREFIX`.
pub const SOCK_PREFIX: &str = "cops-usage-";
/// `_USAGE_SOCK_MAX_AGE` (sn): bundan eski soket yetimdir.
pub const SOCK_MAX_AGE: f64 = 600.0;
/// Sunucu kapatma zaman aşımı (Python `timeout=10`).
const KILL_TIMEOUT: Duration = Duration::from_secs(10);

/// Diag günlüğü: (olay, alanlar). Bağ: `StateDocs::diag_log_with`.
pub type Log<'a> = &'a dyn Fn(&str, Map);

/// Sağlayıcıya özgü parçalar.
pub struct Reader<'a> {
    /// `provider.name` (soket adına girer).
    pub name: &'a str,
    /// `usage_fresh_tui_argv()`; boş = yol yok.
    pub argv: Vec<String>,
    /// `usage_command()`.
    pub command: Option<&'a str>,
    /// `parse_fresh_usage` (ANSI'siz ekran).
    pub parse: &'a dyn Fn(&str) -> Option<Vec<Entry>>,
    /// `trust_dialog.is_trust_dialog`.
    pub is_trust_dialog: &'a dyn Fn(&str) -> bool,
    /// `trust_dialog.handle(registered=True, strip=kimlik, wait, step)`; `false` = "unregistered" (Yes seçilemedi, okuma iptal).
    pub handle_trust: &'a dyn Fn(&Pane, f64, f64) -> bool,
}

/// tmux ve yalıtım ortamı.
pub struct TuiEnv {
    /// `CLAUDEOPS_DIR`.
    pub state_dir: PathBuf,
    /// Canlı panelin durum dizini (`~/.claude/claudeops`); `state_dir` başka yerse okuma YAPILMAZ.
    pub live_dir: PathBuf,
    pub tmux: OsString,
    /// `TMUX_TMPDIR`: soketler `<dizin>/tmux-<uid>/` altında.
    pub tmux_tmpdir: PathBuf,
    /// tmux süreçlerine (ve açtıkları CLI'ya) ek ortam; testlerin `HOME` yalıtımı için.
    pub extra_env: Vec<(OsString, OsString)>,
}

impl TuiEnv {
    pub fn system(state_dir: PathBuf) -> TuiEnv {
        TuiEnv {
            state_dir,
            live_dir: paths::claude_dir().join("claudeops"),
            tmux: "tmux".into(),
            tmux_tmpdir: "/tmp".into(),
            extra_env: Vec::new(),
        }
    }

    pub fn sock_dir(&self) -> PathBuf {
        // SAFETY: `getuid` hata vermez, bellek dokunmaz.
        let uid = unsafe { libc::getuid() };
        self.tmux_tmpdir.join(format!("tmux-{uid}"))
    }

    /// `tmux -L <sock> <args>`; `None` = başlatılamadı ya da zaman aşımı (Python `OSError`/`SubprocessError`).
    fn run(&self, sock: &str, args: &[&str], timeout: Duration) -> Option<(Option<i32>, Vec<u8>)> {
        let mut cmd = Command::new(&self.tmux);
        cmd.arg("-L")
            .arg(sock)
            .args(args)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", &self.tmux_tmpdir)
            .envs(self.extra_env.iter().map(|(k, v)| (k, v)));
        let out = spawn_wait(cmd, timeout).ok()?;
        (!out.timed_out).then_some((out.code, out.stdout))
    }
}

/// Bekleme süreleri; varsayılanlar Python değerleri.
#[derive(Debug, Clone)]
pub struct Timing {
    /// Tek tmux komutu.
    pub cmd: Duration,
    /// İstemin görünmesi için toplam süre.
    pub ready: Duration,
    pub ready_pause: f64,
    pub trust_wait: f64,
    pub trust_step: f64,
    /// Komut metni ile Enter arası.
    pub type_pause: f64,
    /// Kullanım ekranı için toplam süre.
    pub parse: Duration,
    pub parse_step: f64,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            cmd: Duration::from_secs(10),
            ready: Duration::from_secs(25),
            ready_pause: 0.5,
            trust_wait: 10.0,
            trust_step: 0.5,
            type_pause: 0.5,
            parse: Duration::from_secs(15),
            parse_step: 1.0,
        }
    }
}

/// Geçici sunucunun tek pane'i. Bir tmux çağrısı düşerse ya da ekran okunamazsa `broken` olur: artık HİÇBİR tuş gönderilmez.
pub struct Pane<'a> {
    env: &'a TuiEnv,
    sock: &'a str,
    timeout: Duration,
    log: Log<'a>,
    broken: Cell<bool>,
}

impl Pane<'_> {
    /// Soket adı (Python `trust_dialog.handle`e verilen `name`).
    pub fn name(&self) -> &str {
        self.sock
    }

    fn tmux(&self, args: &[&str]) -> Option<(Option<i32>, Vec<u8>)> {
        if self.broken.get() {
            return None;
        }
        let out = self.env.run(self.sock, args, self.timeout);
        if out.is_none() {
            self.broken.set(true);
        }
        out
    }

    /// `_screen`: ANSI'siz ekran. Çıkış kodu bakılmaz (sunucu öldüyse boş).
    fn screen(&self) -> Option<String> {
        let (_, out) = self.tmux(&["capture-pane", "-p", "-t", "0"])?;
        match String::from_utf8(out) {
            Ok(s) => Some(strip_ansi(&s)),
            Err(_) => {
                self.broken.set(true);
                None
            }
        }
    }

    /// `_dialog_screen`: kutu çizgileri boşluk (`│ ❯ 1. Yes │`).
    pub fn capture(&self) -> Option<String> {
        self.screen()
            .map(|s| s.replace(['│', '╭', '╮', '╰', '╯'], " "))
    }

    pub fn send_key(&self, key: &str) -> bool {
        self.tmux(&["send-keys", key]).is_some()
    }

    pub fn send_raw(&self, text: &str) -> bool {
        self.tmux(&["send-keys", "-l", text]).is_some()
    }

    pub fn sleep(&self, secs: f64) {
        if !self.broken.get() {
            std::thread::sleep(Duration::try_from_secs_f64(secs).unwrap_or_default());
        }
    }

    pub fn log(&self, event: &str) {
        let mut m = Map::new();
        m.insert("name".into(), Json::Str(self.sock.into()));
        (self.log)(event, m);
    }
}

/// `finally`: sunucuyu kapat, soket dosyasını sil. `Drop` olduğu için erken dönüş ve panikte de koşar.
struct Server<'a> {
    env: &'a TuiEnv,
    sock: &'a str,
}

impl Drop for Server<'_> {
    fn drop(&mut self) {
        let _ = self.env.run(self.sock, &["kill-server"], KILL_TIMEOUT);
        let _ = std::fs::remove_file(self.env.sock_dir().join(self.sock));
    }
}

/// `_isolated_state`: izole/e2e/test paneli gerçek CLI'ya dokunmaz.
pub fn is_isolated(state_dir: &Path, live_dir: &Path) -> bool {
    paths::realpath(state_dir) != paths::realpath(live_dir)
}

/// Süreç var mı (`os.kill(pid, 0)`; sinyal yasak olduğu için `/proc`). `/proc` okunamıyorsa "var" (dokunma).
fn pid_alive(pid: i64) -> bool {
    !Path::new("/proc/self").exists()
        || !matches!(Path::new(&format!("/proc/{pid}")).try_exists(), Ok(false))
}

/// `usage_tui_sweep(now, sock_dir)`: yetim = sahibi ölü ya da soket `SOCK_MAX_AGE`den eski. Yalnız `cops-usage-*` adlarına bakılır.
/// `kill_server(ad)` sembolik bağ için ÇAĞRILMAZ (bağ başka bir sunucuya gidebilir); bağın kendisi silinir.
pub fn sweep_with(sock_dir: &Path, now: f64, kill_server: &mut dyn FnMut(&str), log: Log) -> usize {
    let Ok(rd) = std::fs::read_dir(sock_dir) else {
        return 0;
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(SOCK_PREFIX))
        .collect();
    names.sort();
    let own = i64::from(std::process::id());
    let mut n = 0;
    for name in names {
        let path = sock_dir.join(&name);
        let Ok(md) = std::fs::metadata(&path) else {
            continue;
        };
        let age = now - (md.mtime() as f64 + md.mtime_nsec() as f64 * 1e-9);
        let tail = name.rsplit('-').next().unwrap_or("");
        let pid = match pycompat::parse_int(tail) {
            None => 0,
            // `pid_t`ye sığmayan sayı: Python `OverflowError` ile düşerdi; dokunma.
            Some(v) => match v.as_i64().filter(|p| i32::try_from(*p).is_ok()) {
                Some(p) => p,
                None => continue,
            },
        };
        let alive = pid != 0 && (pid == own || pid_alive(pid));
        if alive && age < SOCK_MAX_AGE {
            continue;
        }
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink()) {
            kill_server(&name);
        }
        let _ = std::fs::remove_file(&path);
        n += 1;
        let mut m = Map::new();
        m.insert("sock".into(), Json::Str(name));
        m.insert("age".into(), Json::Int(age as i64));
        m.insert("pid_alive".into(), Json::Bool(alive));
        log("usage_tui_orphan_closed", m);
    }
    n
}

/// [`sweep_with`] + gerçek `tmux -L <ad> kill-server`.
pub fn sweep(env: &TuiEnv, now: f64, log: Log) -> usize {
    sweep_with(
        &env.sock_dir(),
        now,
        &mut |name| {
            let _ = env.run(name, &["kill-server"], KILL_TIMEOUT);
        },
        log,
    )
}

/// `shutil.which`.
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| {
            std::fs::metadata(d.join(program))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

/// `os.makedirs(cwd, mode=0o700, exist_ok=True)`: kip yalnız son klasöre.
fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(_) if dir.is_dir() => Ok(()),
        r => r,
    }
}

/// `_usage_menu_open`: imleç numaralı bir menüde (`❯ 1. …`): istem değil.
fn menu_open(text: &str) -> bool {
    text.split('❯').skip(1).any(|rest| {
        let rest = rest.trim_start();
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        digits > 0
            && rest[digits..]
                .strip_prefix('.')
                .is_some_and(|t| t.starts_with(char::is_whitespace))
    })
}

/// `_ready`: istem görünene dek güven diyaloğunu geç. Diyalog açıkken ya da istem görünmeden `false`.
fn ready(r: &Reader, pane: &Pane, t: &Timing) -> bool {
    let deadline = Instant::now() + t.ready;
    while Instant::now() < deadline {
        if !(r.handle_trust)(pane, t.trust_wait, t.trust_step) {
            return false;
        }
        let Some(text) = pane.capture() else {
            return false;
        };
        if text.contains('❯') && !(r.is_trust_dialog)(&text) && !menu_open(&text) {
            return true;
        }
        pane.sleep(t.ready_pause);
    }
    false
}

/// Hazır istemde komutu yaz, ekranı ayrıştır, `/exit`.
fn query(r: &Reader, pane: &Pane, command: &str, t: &Timing) -> Option<Vec<Entry>> {
    if !pane.send_raw(command) {
        return None;
    }
    pane.sleep(t.type_pause);
    if !pane.send_key("Enter") {
        return None;
    }
    let deadline = Instant::now() + t.parse;
    let mut entries = None;
    while Instant::now() < deadline && entries.is_none() {
        pane.sleep(t.parse_step);
        entries = (r.parse)(&pane.screen()?).filter(|e| !e.is_empty());
    }
    // Hata önemsiz: sunucu zaten kapatılacak.
    pane.send_raw("/exit");
    pane.send_key("Enter");
    entries
}

/// `_usage_fresh_tui_run`: tek okuma. `None` = okunamadı (ya da bu sağlayıcıda/panelde yol yok).
pub fn run_once(r: &Reader, env: &TuiEnv, t: &Timing, log: Log) -> Option<Json> {
    let command = r.command.filter(|c| !c.is_empty())?;
    if r.argv.is_empty() || is_isolated(&env.state_dir, &env.live_dir) {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    sweep(env, now, log);
    let sock = format!("{SOCK_PREFIX}{}-{}", r.name, std::process::id());
    let mut argv = Vec::new();
    // Panel okuma ortasında ölse bile CLI kendiliğinden biter.
    if on_path("timeout") {
        argv.extend(["timeout".to_string(), "90".to_string()]);
    }
    argv.extend(r.argv.iter().cloned());
    // `exec`: tmux `default-shell`i dash ise komutu çatallar ve `timeout` altındaki CLI ön plan grubunda kalmaz (ilk tty
    // okumasında durdurulur); bash zaten exec'ler.
    let line = std::iter::once("exec".to_string())
        .chain(argv.iter().map(|a| shell_quote(a)))
        .collect::<Vec<_>>()
        .join(" ");

    let _server = Server { env, sock: &sock };
    let cwd = env.state_dir.join("usage-cwd");
    make_private_dir(&cwd).ok()?;
    let cwd = format_literal(cwd.to_str()?);
    let pane = Pane {
        env,
        sock: &sock,
        timeout: t.cmd,
        log,
        broken: Cell::new(false),
    };
    let (code, _) = pane.tmux(&[
        "new-session",
        "-d",
        "-x",
        "200",
        "-y",
        "50",
        "-c",
        &cwd,
        &line,
    ])?;
    if code != Some(0) || !ready(r, &pane, t) {
        return None;
    }
    query(r, &pane, command, t).map(|e| entries_row("fresh_tui", e))
}

/// `_USAGE_TUI_CACHE` + `_usage_fresh_tui`: vade dolmadıysa son BAŞARILI okuma; başarısız okuma son iyi değeri silmez
/// (2 x TTL'e dek `stale_read` ile döner). Çağıran süreç ömrünce tek örnek tutar.
#[derive(Default)]
pub struct Cache(HashMap<String, (f64, Json)>);

impl Cache {
    pub fn read(
        &mut self,
        provider: &str,
        now: f64,
        run: impl FnOnce() -> Option<Json>,
    ) -> Option<Json> {
        if let Some((at, v)) = self.0.get(provider) {
            if now - at < TTL {
                return Some(v.clone());
            }
        }
        if let Some(res) = run() {
            self.0.insert(provider.to_string(), (now, res.clone()));
            return Some(res);
        }
        let (at, v) = self.0.get(provider)?;
        if now - at >= 2.0 * TTL {
            return None;
        }
        let mut v = v.clone();
        if let Json::Object(m) = &mut v {
            m.insert("stale_read".into(), Json::Bool(true));
        }
        Some(v)
    }
}
