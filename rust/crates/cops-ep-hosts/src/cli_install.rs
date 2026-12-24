//! `POST /api/cli/install` YEREL dalı (rsremote, TODO "Rust dalga 4"; anahtar `front_cli_install`, varsayılan KAPALI): Python
//! `web.py` + `cli_install.install_cli`. npm (claude/codex/copilot; npm yoksa önce nvm) ya da resmi betik (agy) ile
//! `<durum dizini>/bin` altına kurar, `provider_bin` + `cli_managed` yazar, claude için `tui` varsayılanını tohumlar.
//!
//! Dış komutlar YALNIZ [`Runner`] üzerinden çalışır (testte sahte kurucu; gerçek uygulama [`ProcessRunner`]). `which` ve dosya
//! denetimleri gerçek dosya sistemindedir ([`Env`]).
//!
//! Python'a bırakma (`None`) kararlarının HEPSİ ilk komuttan ÖNCE verilir: komut çalıştıktan sonra bırakmak kurulumu iki
//! kez koşturur. Uzak `host`, metin olmayan `cli`, bozuk gövde, Rust'ın birleştiremeyeceği `settings.json` Python'undur.
//!
//! Bilinen farklar: çıktı UTF-8 değilse kayıplı çözülür (Python istisna, 500); çıktı dosyaya alınır, bu yüzden arka planda
//! süreç bırakan bir betik beklenmez (Python boru kapanana dek bekler).
use crate::cli_status::{all_status, read_settings, which};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::fsutil::{atomic_write_json, create_unique, FileLock};
use cops_state::json::Map as JsonMap;
use cops_state::{pycompat, Json, StateDir, StateDocs};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PATH: &str = "/api/cli/install";
pub const ACTIVATION_FILE: &str = "front_cli_install";
const BODY_LIMIT: usize = 64 * 1024;
/// En uzun yol: curl 60 + nvm betiği 120 + `nvm install` 180 + npm 300 sn.
const HOOK_TIMEOUT: Duration = Duration::from_secs(700);

pub const NVM_INSTALL_SCRIPT_URL: &str =
    "https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.8/install.sh";
/// Python `NVM_INSTALL_SCRIPT_SHA256` ile birlikte güncellenir.
pub const NVM_INSTALL_SCRIPT_SHA256: &str =
    "48a0eee9a60e07422dce0eb5774754c83889570ca1ee2566c516acbe8af03a9e";
const AGY_SCRIPT_URL: &str = "https://antigravity.google/cli/install.sh";

fn npm_package(cli: &str) -> Option<&'static str> {
    match cli {
        "claude" => Some("@anthropic-ai/claude-code"),
        "codex" => Some("@openai/codex"),
        "copilot" => Some("@github/copilot"),
        _ => None,
    }
}

pub fn enabled(state_dir: &Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

/// Bir komutun sonucu. `Failed` = başlatılamadı (Python'da `OSError`, yakalanmaz: 500).
#[derive(Debug, Clone, PartialEq)]
pub enum Run {
    Done {
        code: i32,
        stdout: String,
        stderr: String,
    },
    TimedOut,
    Failed(String),
}

pub trait Runner: Send + Sync {
    fn run(&self, argv: &[String], timeout: Duration) -> Run;
}

/// Gerçek kurucu: stdin kapalı, çıktı adsız geçici dosyalara; süre aşılırsa yalnız kendi çocuğu öldürülür.
pub struct ProcessRunner {
    pub scratch: PathBuf,
}

const TAIL_BYTES: u64 = 64 * 1024;

fn scratch_file(dir: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(dir)?;
    let p = create_unique(dir, ".install-out-", ".log")?;
    let f = std::fs::OpenOptions::new().read(true).write(true).open(&p);
    let _ = std::fs::remove_file(&p);
    f
}

fn tail(mut f: File) -> String {
    let len = f.metadata().map_or(0, |m| m.len());
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .is_ok()
    {
        let _ = f.read_to_end(&mut buf);
    }
    // Python `text=True`: evrensel satır sonları.
    String::from_utf8_lossy(&buf)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

impl Runner for ProcessRunner {
    fn run(&self, argv: &[String], timeout: Duration) -> Run {
        let spawn = || -> std::io::Result<_> {
            let (out, err) = (scratch_file(&self.scratch)?, scratch_file(&self.scratch)?);
            let child = Command::new(&argv[0])
                .args(&argv[1..])
                .stdin(Stdio::null())
                .stdout(out.try_clone()?)
                .stderr(err.try_clone()?)
                .process_group(0) // süre aşımında torunlar da sonlandırılır (Python `_run`)
                .spawn()?;
            Ok((child, out, err))
        };
        let (mut child, out, err) = match spawn() {
            Ok(v) => v,
            Err(e) => return Run::Failed(e.to_string()),
        };
        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(st)) => {
                    return Run::Done {
                        code: st.code().unwrap_or(-1),
                        stdout: tail(out),
                        stderr: tail(err),
                    }
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                Ok(None) => {
                    // Yalnız kendi başlattığımız kurulum komutunun süreç grubu (Python `_run`); çocuk henüz `wait` edilmedi.
                    #[allow(clippy::disallowed_methods)]
                    // SAFETY: yalnız `kill` sistem çağrısı; negatif kimlik, bu koşucunun açtığı süreç grubudur.
                    unsafe {
                        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL)
                    };
                    #[allow(clippy::disallowed_methods)]
                    let _ = child.kill();
                    let _ = child.wait();
                    return Run::TimedOut;
                }
                Err(e) => return Run::Failed(e.to_string()),
            }
        }
    }
}

/// Kurulumun gördüğü ortam. `path` = `PATH` (yoksa `None`).
#[derive(Debug, Clone)]
pub struct Env {
    pub state_dir: PathBuf,
    pub home: String,
    pub path: Option<String>,
    pub nvm_sha256: String,
}

impl Env {
    fn install_dir(&self) -> PathBuf {
        self.state_dir.join("bin")
    }
    fn nvm_sh(&self) -> String {
        format!("{}/.nvm/nvm.sh", self.home.trim_end_matches('/'))
    }
    fn has(&self, cmd: &str) -> bool {
        which(cmd, self.path.as_deref()).is_some()
    }
}

/// Kurulum adımlarının hatası: `Reply` = 200 `{"ok": false, "error"}`; `Crash` = Python'da yakalanmayan istisna (500).
#[derive(Debug, PartialEq)]
enum Stop {
    Reply(String),
    Crash(String),
}

fn say<'a>(lang: &str, tr: &'a str, en: &'a str) -> &'a str {
    if lang == "tr" {
        tr
    } else {
        en
    }
}

/// `s.strip()[-2000:]`; boşsa `fallback` (Python `(stderr or fallback)`).
fn err_text(first: &str, fallback: &str) -> String {
    let s = if first.is_empty() { fallback } else { first };
    let s = pycompat::strip(s);
    let skip = s.chars().count().saturating_sub(2000);
    s.chars().skip(skip).collect()
}

/// (kod, stdout, stderr); süre aşımı `timeout_msg` cevabı.
fn run(
    r: &dyn Runner,
    argv: &[&str],
    secs: u64,
    timeout_msg: &str,
) -> Result<(i32, String, String), Stop> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    match r.run(&argv, Duration::from_secs(secs)) {
        Run::Done {
            code,
            stdout,
            stderr,
        } => Ok((code, stdout, stderr)),
        Run::TimedOut => Err(Stop::Reply(timeout_msg.to_string())),
        Run::Failed(e) => Err(Stop::Crash(e)),
    }
}

/// `shlex.quote`.
fn quote(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !s.is_empty() && s.chars().all(safe) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

struct TempScript(PathBuf);

impl TempScript {
    fn new(dir: &Path, name: &str) -> Result<TempScript, Stop> {
        create_unique(dir, &format!(".install-{name}-"), ".sh")
            .map(TempScript)
            .map_err(|e| Stop::Crash(e.to_string()))
    }
    fn as_str(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempScript {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn make_dir(dir: &Path) -> Result<(), Stop> {
    std::fs::create_dir_all(dir).map_err(|e| Stop::Crash(e.to_string()))
}

/// Python `_ensure_node`.
fn ensure_node(env: &Env, r: &dyn Runner, lang: &str) -> Result<(), Stop> {
    if env.has("npm") {
        return Ok(());
    }
    let nvm_sh = env.nvm_sh();
    if !Path::new(&nvm_sh).is_file() {
        if !env.has("curl") {
            return Err(Stop::Reply(
                say(
                    lang,
                    "curl bulunamadı -- nvm kurulamıyor",
                    "curl not found -- can't install nvm",
                )
                .into(),
            ));
        }
        let dir = env.install_dir();
        make_dir(&dir)?;
        let script = TempScript::new(&dir, "nvm")?;
        let path = script.as_str();
        let timeout = say(
            lang,
            "nvm kurulumu zaman aşımına uğradı (120sn)",
            "nvm install timed out (120s)",
        );
        let (code, _, stderr) = run(
            r,
            &["curl", "-fsSL", NVM_INSTALL_SCRIPT_URL, "-o", &path],
            60,
            timeout,
        )?;
        if code != 0 {
            return Err(Stop::Reply(err_text(&stderr, "nvm indirme başarısız")));
        }
        let bytes = std::fs::read(&path).map_err(|e| Stop::Crash(e.to_string()))?;
        let got: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if got != env.nvm_sha256 {
            let msg = say(
                lang,
                "nvm kurulum betiğinin sha256'sı beklenenle uyuşmuyor, çalıştırılmadı",
                "nvm install script sha256 mismatch, not executed",
            );
            return Err(Stop::Reply(format!("{msg} ({})", &got[..12])));
        }
        let (code, _, stderr) = run(r, &["bash", &path], 120, timeout)?;
        if code != 0 || !Path::new(&nvm_sh).is_file() {
            return Err(Stop::Reply(err_text(&stderr, "nvm kurulumu başarısız")));
        }
    }
    let cmd = format!("source \"{nvm_sh}\" --no-use && nvm install --lts");
    let (code, _, stderr) = run(
        r,
        &["bash", "-c", &cmd],
        180,
        say(
            lang,
            "Node.js kurulumu zaman aşımına uğradı (180sn)",
            "Node.js install timed out (180s)",
        ),
    )?;
    if code != 0 {
        return Err(Stop::Reply(err_text(
            &stderr,
            "nvm install --lts başarısız",
        )));
    }
    Ok(())
}

fn install_via_npm(
    env: &Env,
    r: &dyn Runner,
    binary: &str,
    package: &str,
    lang: &str,
) -> Result<PathBuf, Stop> {
    ensure_node(env, r, lang)?;
    let dir = env.install_dir();
    make_dir(&dir)?;
    let prefix = dir.to_string_lossy().into_owned();
    let args = ["install", "-g", "--prefix", prefix.as_str(), package];
    let timeout = say(
        lang,
        "npm install zaman aşımına uğradı (300sn)",
        "npm install timed out (300s)",
    );
    let (code, stdout, stderr) = if env.has("npm") {
        let mut argv = vec!["npm"];
        argv.extend(args);
        run(r, &argv, 300, timeout)?
    } else {
        let quoted: Vec<String> = args.iter().map(|a| quote(a)).collect();
        let cmd = format!(
            "source \"{}\" --no-use && nvm use --lts >/dev/null && npm {}",
            env.nvm_sh(),
            quoted.join(" ")
        );
        run(r, &["bash", "-c", &cmd], 300, timeout)?
    };
    if code != 0 {
        let first = if stderr.is_empty() { &stdout } else { &stderr };
        return Err(Stop::Reply(err_text(first, "npm install failed")));
    }
    Ok(dir.join("bin").join(binary))
}

fn install_via_script(
    env: &Env,
    r: &dyn Runner,
    binary: &str,
    url: &str,
    lang: &str,
) -> Result<PathBuf, Stop> {
    if !env.has("curl") {
        return Err(Stop::Reply(
            say(lang, "curl bulunamadı", "curl not found").into(),
        ));
    }
    let dir = env.install_dir();
    make_dir(&dir)?;
    let script = TempScript::new(&dir, binary)?;
    let path = script.as_str();
    let timeout = say(
        lang,
        "kurulum zaman aşımına uğradı (300sn)",
        "install timed out (300s)",
    );
    let (code, _, stderr) = run(r, &["curl", "-fsSL", url, "-o", &path], 60, timeout)?;
    if code != 0 {
        return Err(Stop::Reply(err_text(&stderr, "indirme başarısız")));
    }
    let prefix = dir.to_string_lossy().into_owned();
    let (code, stdout, stderr) = run(r, &["bash", &path, "--dir", &prefix], 300, timeout)?;
    if code != 0 {
        let first = if stderr.is_empty() { &stdout } else { &stderr };
        return Err(Stop::Reply(err_text(first, "install script failed")));
    }
    Ok(dir.join(binary))
}

/// Python `_seed_claude_tui_default`: her hata sessiz (kurulum düşmez).
fn seed_claude_tui(home: &str) {
    let path = Path::new(home).join(".claude").join("settings.json");
    let Ok(_lock) = FileLock::acquire(&path) else {
        return;
    };
    let exists = path.is_file();
    let mut doc = if exists {
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        match Json::parse_lossy(&text) {
            Ok((Json::Object(m), false)) => m,
            _ => return,
        }
    } else {
        JsonMap::new()
    };
    if doc.contains_key("tui") {
        return;
    }
    doc.insert("tui".into(), Json::Str("default".into()));
    let _ = atomic_write_json(&path, &Json::Object(doc), (!exists).then_some(0o600));
}

/// Kurulumdan sonra yazılacak blok: var olan alanlar + yeni alan (Python `{**(blok or {}), cli: değer}`).
fn block_with(settings: &Value, block: &str, cli: &str, value: &str) -> Json {
    let mut m = JsonMap::new();
    if let Some(cur) = settings.get(block).and_then(Value::as_object) {
        for (k, v) in cur {
            if let Some(s) = v.as_str() {
                m.insert(k.clone(), Json::Str(s.to_string()));
            }
        }
    }
    m.insert(cli.to_string(), Json::Str(value.to_string()));
    Json::Object(m)
}

/// Ön denetim: kurulum sonrası yazım kesin yapılabiliyor mu. `settings.json` yok/boş ya da nesne; `provider_bin` ve
/// `cli_managed` alanlarının hepsi metin (başka türün `str()` yorumu Python'a ait).
pub fn settings_writable(state_dir: &Path) -> bool {
    let text = match std::fs::read_to_string(state_dir.join("settings.json")) {
        Ok(t) => t,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    if text.trim().is_empty() {
        return true;
    }
    if !matches!(Json::parse_lossy(&text), Ok((Json::Object(_), false))) {
        return false;
    }
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    ["provider_bin", "cli_managed"].iter().all(|k| {
        v.get(*k)
            .and_then(Value::as_object)
            .is_none_or(|m| m.values().all(Value::is_string))
    })
}

fn fail(error: &str) -> (u16, Json) {
    let mut m = JsonMap::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str(error.into()));
    (200, Json::Object(m))
}

/// `dir/.install.lock` üzerinde beklemeyen `flock`; `Ok(None)` = başkası tutuyor. Dosya düşünce kilit bırakılır.
fn install_lock(dir: &Path) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(dir)?;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(".install.lock"))?;
    let meta = f.metadata()?;
    // SAFETY: getuid her zaman güvenli; `f` çağrı boyunca açık.
    if !meta.is_file() || meta.uid() != unsafe { libc::getuid() } {
        return Err(std::io::Error::other("kilit dosyası bize ait değil"));
    }
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(f));
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::WouldBlock {
        Ok(None)
    } else {
        Err(e)
    }
}

/// Python `install_cli` (engelleyici). `None` = Python'a bırak (HİÇBİR komut çalışmadı, hiçbir şey yazılmadı).
/// Dönüş: (durum, gövde).
pub fn install(
    env: &Env,
    docs: &StateDocs,
    runner: &dyn Runner,
    cli: &str,
    lang: &str,
) -> Option<(u16, Json)> {
    let package = npm_package(cli);
    if package.is_none() && cli != "agy" {
        return Some(fail(say(
            lang,
            "bu CLI için otomatik kurulum yok",
            "no automated install for this CLI",
        )));
    }
    if !settings_writable(&env.state_dir) {
        return None;
    }
    let status = all_status(
        &read_settings(&env.state_dir),
        env.path.as_deref(),
        Some(&env.home),
    )?;
    // Aynı anda TEK kurulum (Python `install_cli` ile aynı kilit dosyası); ikinci istek beklemez.
    let _lock = match install_lock(&env.install_dir()) {
        Ok(Some(f)) => f,
        Ok(None) => {
            return Some(fail(say(
                lang,
                "başka bir CLI kurulumu sürüyor",
                "another CLI install is running",
            )))
        }
        Err(e) => return Some(fail(&e.to_string())),
    };
    let st = &status["clis"][cli];
    if st["found"] == true && st["managed_by_claudeops"] != true {
        return Some(fail(say(
            lang,
            "zaten kurulu (claudeops tarafından kurulmadı, dokunulmuyor)",
            "already installed (not by claudeops, leaving it alone)",
        )));
    }
    let result = match package {
        Some(p) => install_via_npm(env, runner, cli, p, lang),
        None => install_via_script(env, runner, cli, AGY_SCRIPT_URL, lang),
    };
    let installed = match result {
        Ok(p) => p,
        Err(Stop::Reply(e)) => return Some(fail(&e)),
        Err(Stop::Crash(e)) => {
            eprintln!("copsd: cli kurulumu: {e}");
            return Some((500, fail("cli install failed").1));
        }
    };
    let installed_str = installed.to_string_lossy().into_owned();
    if !installed.is_file() {
        let msg = if lang == "tr" {
            format!("kurulum bitti ama {installed_str} bulunamadı")
        } else {
            format!("install finished but {installed_str} not found")
        };
        return Some(fail(&msg));
    }
    if cli == "claude" {
        seed_claude_tui(&env.home);
    }
    // Kurulum sürerken ayar değişmiş olabilir: yeniden oku.
    let settings = read_settings(&env.state_dir);
    let mut patch = JsonMap::new();
    patch.insert(
        "provider_bin".into(),
        block_with(&settings, "provider_bin", cli, &installed_str),
    );
    patch.insert(
        "cli_managed".into(),
        block_with(&settings, "cli_managed", cli, "1"),
    );
    let dir = StateDir::at(&env.state_dir);
    if cops_ep_settings::merge::save_patch(docs, &dir, &patch).is_none() {
        return Some((500, fail("cli installed but settings could not be saved").1));
    }
    let mut m = JsonMap::new();
    m.insert("ok".into(), Json::Bool(true));
    m.insert("path".into(), Json::Str(installed_str));
    Some((200, Json::Object(m)))
}

/// Gövde -> `(cli, lang)`. `None` = Python'a: bozuk/nesne değil, uzak ya da yorumu belirsiz `host`, metin olmayan `cli`.
pub fn parse(bytes: &[u8]) -> Option<(String, &'static str)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = if text.is_empty() { "{}" } else { text };
    let v: Value = serde_json::from_str(text).ok()?;
    let data = v.as_object()?;
    match data.get("host") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if matches!(pycompat::strip(s), "" | "local") => {}
        _ => return None,
    }
    let cli = match data.get("cli") {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return None,
    };
    let lang = if data.get("lang").and_then(Value::as_str) == Some("en") {
        "en"
    } else {
        "tr"
    };
    Some((cli, lang))
}

pub struct CliInstallHook {
    env: Env,
    docs: Arc<StateDocs>,
    runner: Arc<dyn Runner>,
    wake: Arc<dyn WakeSink>,
}

impl CliInstallHook {
    /// `docs` YAZABİLİR olmalı.
    pub fn new(
        env: Env,
        docs: Arc<StateDocs>,
        runner: Arc<dyn Runner>,
        wake: Arc<dyn WakeSink>,
    ) -> CliInstallHook {
        CliInstallHook {
            env,
            docs,
            runner,
            wake,
        }
    }
}

impl RouteHook for CliInstallHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == PATH && !crate::has_fwd_header(view))
            .then_some(BODY_LIMIT)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let bytes = req.body.ok()?;
            let (cli, lang) = parse(&bytes)?;
            let (env, docs, runner) = (self.env.clone(), self.docs.clone(), self.runner.clone());
            let wake = self.wake.clone();
            // Uyandırma da engelleyici işin içinde: istemci koparsa kurulum yine biter ve panel haberdar olur.
            let out = tokio::task::spawn_blocking(move || {
                let out = install(&env, &docs, runner.as_ref(), &cli, lang);
                if let Some((200, body)) = &out {
                    if body.get("ok") == Some(&Json::Bool(true)) {
                        wake.wake();
                    }
                }
                out
            })
            .await;
            match out {
                Ok(o) => o.map(|(status, body)| crate::respond(status, &body)),
                // Panik: kurulum yarıda kalmış olabilir, Python'a YENİDEN koşturulmaz.
                Err(_) => Some(RouteResponse::error(500, "internal")),
            }
        })
    }

    fn timeout(&self) -> Duration {
        HOOK_TIMEOUT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_parse_is_narrow() {
        assert_eq!(parse(br#"{"cli":"agy"}"#), Some(("agy".into(), "tr")));
        assert_eq!(
            parse(br#"{"cli":"agy","lang":"en","host":" local "}"#),
            Some(("agy".into(), "en"))
        );
        assert_eq!(parse(b""), Some((String::new(), "tr")));
        for b in [
            &br#"{"cli":5}"#[..],
            br#"{"cli":"agy","host":"node_b"}"#,
            br#"{"cli":"agy","host":1}"#,
            b"[1]",
            b"{bad",
        ] {
            assert_eq!(parse(b), None, "{}", String::from_utf8_lossy(b));
        }
    }

    #[test]
    fn timeout_kills_grandchildren_too() {
        let d = tempfile::tempdir().unwrap();
        let mark = d.path().join("pid");
        let r = ProcessRunner {
            scratch: d.path().join("s"),
        };
        let argv: Vec<String> = [
            "sh",
            "-c",
            "sleep 30 & echo $! > \"$0\"; wait",
            mark.to_str().unwrap(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(r.run(&argv, Duration::from_millis(500)), Run::TimedOut);
        let pid = std::fs::read_to_string(&mark).unwrap().trim().to_string();
        let alive = || {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|s| !s.rsplit(')').next().unwrap_or("").trim().starts_with('Z'))
        };
        let end = Instant::now() + Duration::from_secs(5);
        while alive() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive());
    }

    #[test]
    fn second_install_lock_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let first = install_lock(d.path()).unwrap();
        assert!(first.is_some());
        assert!(install_lock(d.path()).unwrap().is_none());
        drop(first);
        // Paralel testin `fork`ladığı çocuk `exec`e kadar kilit dosyasını açık tutar: kısa süre yeniden denenir.
        let end = Instant::now() + Duration::from_secs(5);
        while install_lock(d.path()).unwrap().is_none() {
            assert!(Instant::now() < end, "kilit bırakılmadı");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn quote_matches_shlex() {
        assert_eq!(quote("@openai/codex"), "@openai/codex");
        assert_eq!(quote("/a b"), "'/a b'");
        assert_eq!(quote("a'b"), "'a'\"'\"'b'");
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn error_text_takes_stripped_tail() {
        assert_eq!(err_text("  x \n", "y"), "x");
        assert_eq!(err_text("", "y"), "y");
        assert_eq!(err_text("   ", "y"), "");
        let long = "ğ".repeat(2001);
        assert_eq!(err_text(&long, "y").chars().count(), 2000);
    }

    #[test]
    fn process_runner_captures_and_times_out() {
        let d = tempfile::tempdir().unwrap();
        let r = ProcessRunner {
            scratch: d.path().join("s"),
        };
        let argv = |s: &str| vec!["sh".to_string(), "-c".into(), s.into()];
        assert_eq!(
            r.run(&argv("printf 'a\\r\\nb'; echo e >&2; exit 3"), HOOK_TIMEOUT),
            Run::Done {
                code: 3,
                stdout: "a\nb".into(),
                stderr: "e\n".into()
            }
        );
        assert_eq!(
            r.run(&argv("exec sleep 30"), Duration::from_millis(200)),
            Run::TimedOut
        );
        assert!(matches!(
            r.run(&["/yok/komut".to_string()], HOOK_TIMEOUT),
            Run::Failed(_)
        ));
        assert_eq!(std::fs::read_dir(d.path().join("s")).unwrap().count(), 0);
    }
}
