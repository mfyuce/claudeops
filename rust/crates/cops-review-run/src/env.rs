//! D4: dış dünya. `ReviewSettings` = ayardan türeyen kancalar (ikili çözümü, bayrak desteği, uç nokta, istem kurucu...;
//! copsd bağı copsdev'de), `ReviewEnv` = koşucunun tek kapısı (süreç, saat, anahtar, dosya yolları). `RealReviewEnv` gerçek
//! uygulayıcıdır: `/bin/sh -c _DETACH_SH` + `setsid`, `/proc/<pid>/stat`, YALNIZ kendi grubumuza `killpg`. Git bu dilimde YOK
//! (`project_head` = git `rev-parse HEAD`, [`Exec`] kapısından). Hepsi `Send + Sync`: koşu iş parçacığına verilir (docs/rs-c9.md §4 Sync dersi).
use crate::argv::AgyEffort;
use crate::evren_scale::QuotaFetch;
use crate::gitrun::{Exec, RealExec};
use crate::remote::RemoteReviewDriver;
use crate::secret::{EnvPairs, Secret};
use cops_state::json::Json;
use std::fs::File;
use std::io;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::Duration;

/// `_DETACH_SH` (web_review.py 1037), birebir.
pub const DETACH_SH: &str =
    "rcf=$1; shift; \"$@\"; rc=$?; printf \"%s\" \"$rc\" > \"$rcf\"; exit $rc";
/// `ANTHROPIC_REVIEW_KEY_FILE` göreli yolu (`~/.claude/claudeops/anthropic_review_key`).
pub const ANTHROPIC_KEY_REL: &str = ".claude/claudeops/anthropic_review_key";
pub const SIGTERM: i32 = 15;
pub const SIGKILL: i32 = 9;

/// Zamanlama sabitleri (Python `HEARTBEAT_SECONDS`, `KILL_GRACE_SECONDS`; testler küçültür).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// Döngü adımı (kalp atışı + dosya izleme + zaman aşımı aynı döngüde).
    pub step: Duration,
    pub heartbeat: Duration,
    /// SIGTERM -> SIGKILL aralığı.
    pub kill_grace: Duration,
    /// SIGKILL sonrası biçme bekleme sınırı (Python `proc.wait(timeout=5)`).
    pub kill_wait: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            step: Duration::from_millis(200),
            heartbeat: Duration::from_secs(10),
            kill_grace: Duration::from_secs(10),
            kill_wait: Duration::from_secs(5),
        }
    }
}

/// Ayardan türeyen kancalar. Gerçek bağ (Ayarlar, `ucli_client`, `LensRegistry`, `cops-providers`) copsdev'de.
pub trait ReviewSettings: Send + Sync {
    /// `settings.resolved_binary(cli)` (claude/codex/copilot/agy).
    fn resolved_binary(&self, cli: &str) -> String;
    /// `ucli_client.resolve_binary(ucli_bin)`.
    fn ucli_binary(&self) -> String;
    /// `binary_supports_flag(binary, flag)` (önbellekli `--help`).
    fn supports_flag(&self, binary: &str, flag: &str) -> bool;
    /// `up.reasoning_effort_for(model, level)`.
    fn reasoning_effort(&self, model: &str, level: &str) -> Option<String>;
    /// `up.endpoint()`.
    fn ucli_endpoint(&self) -> String;
    fn agy_models(&self) -> Vec<String>;
    fn agy_effort(&self) -> &dyn AgyEffort;
    /// `shutil.which("bwrap")`.
    fn bwrap(&self) -> Option<String>;
    /// `settings.byok_env_for("ucli")[name]` (yok = "").
    fn byok_ucli(&self, name: &str) -> String;
    /// `rv.build_review_prompt` (bilinmeyen mercek = `Err("unknown review lens: x")`).
    fn build_prompt(
        &self,
        project: &str,
        cwd: &str,
        lang: &str,
        lens: &str,
    ) -> Result<String, String>;
    /// `copilot_quota_info(now)`in gerçek reset zamanı.
    fn copilot_reset(&self, now: f64) -> Option<f64>;
    /// Uzak review seçili proje (`remote_driver(project) is not None`): sürücü varsa uzak kol (D9), yoksa koşu `deferred` (Python).
    fn is_remote(&self, project: &str) -> bool;
    /// `web_review.remote_driver(project)`: uzak proje için review sürücüsü (D9). Varsayılan `None`: `is_remote` doğru olsa bile
    /// sürücü yoksa koşu eski `deferred` yoluna (Python) bırakılır.
    fn remote_driver(&self, _project: &str) -> Option<Arc<RemoteReviewDriver>> {
        None
    }
    fn quota(&self) -> &dyn QuotaFetch;
    /// `os.environ` (çocuk ortamı `clean_env` ile bundan süzülür).
    fn base_env(&self) -> Vec<(String, String)>;
    /// Süreç başlamadan hemen önce çağrılır (varsayılan: hiçbir şey; testler iptal-öncesi sınaması için bekletir).
    fn before_spawn(&self) {}
    /// `sw.log_event(event, paths=<kimlik>, **fields)`; `root` = kimliğin `steward` kökü. Varsayılan: `<root>/log.jsonl`a
    /// ekleme (dedup + DB aynası YOK; copsdev'de ep-steward `logwrite::log_event`e bağlanır).
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>) {
        default_log_event(root, event, &fields, crate::fsx::wall_now());
    }
}

/// `sw.log_event` en yalın biçim: `{"ts": ..., "event": ..., **fields}` satırı; hata yutulur.
pub fn default_log_event(root: &str, event: &str, fields: &[(String, Json)], now: f64) {
    use std::io::Write;
    let mut m = cops_state::json::Map::new();
    m.insert(
        "ts".into(),
        crate::outcome::local_minute(now)
            .replacen(' ', "T", 1)
            .into(),
    );
    m.insert("event".into(), event.into());
    for (k, v) in fields {
        m.insert(k.clone(), v.clone());
    }
    let line = format!("{}\n", Json::Object(m).to_compact());
    let _ = std::fs::create_dir_all(root);
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(Path::new(root).join("log.jsonl"))
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

/// Koşucunun tek kapısı.
pub trait ReviewEnv: Send + Sync {
    fn settings(&self) -> &dyn ReviewSettings;
    /// `time.time()` (Python `now` parametresi: testte sabit).
    fn now(&self) -> f64;
    fn timing(&self) -> Timing {
        Timing::default()
    }
    /// Çözülmüş Evren anahtarı (`_api_key`: önce ayar, sonra dosya; yok = boş).
    fn ucli_key(&self) -> Secret;
    /// `_anthropic_review_key` (önce ayar `ANTHROPIC_API_KEY`, sonra 600'lük dosya; yok = boş).
    fn anthropic_key(&self) -> Secret;
    fn anthropic_key_file(&self) -> String;
    /// Gerçek HOME (`os.path.expanduser("~")`): agy belirteçleri ve `.rustup` buradan.
    fn real_home(&self) -> String;
    /// `AGY_LOG_DIR` (gerçek agy günlük dizini).
    fn agy_log_dir(&self) -> String;
    /// `/bin/sh -c DETACH_SH sh <rc> argv...`, `setsid`, stdin DEVNULL, stdout/stderr verilen dosyalara.
    fn spawn_detached(
        &self,
        argv: &[String],
        cwd: &str,
        env: &EnvPairs,
        stdout: File,
        stderr: File,
        rc_path: &str,
    ) -> io::Result<Child>;
    /// `/proc/<pid>/stat` başlangıç saati ("" = süreç yok).
    fn proc_start(&self, pid: u32) -> String;
    /// `/proc` kökü (D5: sahiplenme okuyucusu enjekte edilebilir; testte sahte kök). Üretim "/proc".
    fn proc_root(&self) -> String {
        "/proc".into()
    }
    /// D5 self doğrulama zaman aşımı (Python `SELF_VERIFY_TIMEOUT` 900 sn; testler küçültür).
    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(900)
    }
    /// D5: `Popen(argv, cwd, env, stdin=DEVNULL, stdout=PIPE, stderr=PIPE)`; yeni oturum AÇILMAZ (Python self doğrulama).
    fn spawn_piped(&self, argv: &[String], cwd: &str, env: &EnvPairs) -> io::Result<Child> {
        use std::process::Stdio;
        let Some((bin, rest)) = argv.split_first() else {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        };
        let mut cmd = Command::new(bin);
        cmd.args(rest)
            .current_dir(cwd)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v.expose());
        }
        cmd.spawn()
    }
    /// `<ts>.rc` (sarmalayıcının yazdığı çıkış kodu); yok/bozuk = `None`.
    fn read_rc(&self, rc_path: &str) -> Option<i64>;
    /// `os.killpg(pid, sig)`: YALNIZ kendi başlattığımız grup; `pid <= 1` no-op; `sig == 0` = grup var mı.
    fn killpg(&self, pid: u32, sig: i32) -> bool;
    /// `project_head(cwd)`: varsayılan git yok (`None`); gerçek uygulayıcı `git rev-parse HEAD` çalıştırır.
    fn project_head(&self, _cwd: &str) -> Option<String> {
        None
    }
}

/// Gerçek uygulayıcının yolları.
#[derive(Debug, Clone)]
pub struct RealPaths {
    pub home: String,
    /// `ucli_key_file()`.
    pub ucli_key_file: String,
    pub agy_log_dir: String,
}

impl RealPaths {
    /// `home` altında Python varsayılanları.
    pub fn under(home: &str, ucli_key_file: &str) -> RealPaths {
        RealPaths {
            home: home.to_string(),
            ucli_key_file: ucli_key_file.to_string(),
            agy_log_dir: format!("{home}/.gemini/antigravity-cli/log"),
        }
    }
}

type ClockFn = Arc<dyn Fn() -> f64 + Send + Sync>;

pub struct RealReviewEnv {
    settings: Arc<dyn ReviewSettings>,
    paths: RealPaths,
    clock: Option<ClockFn>,
    timing: Timing,
    proc_root: String,
    verify_timeout: Duration,
    exec: Arc<dyn Exec>,
}

impl RealReviewEnv {
    pub fn new(settings: Arc<dyn ReviewSettings>, paths: RealPaths) -> RealReviewEnv {
        RealReviewEnv {
            settings,
            paths,
            clock: None,
            timing: Timing::default(),
            proc_root: "/proc".into(),
            verify_timeout: Duration::from_secs(900),
            exec: Arc::new(RealExec::from_process_env()),
        }
    }
    /// git kapısı (varsayılan [`RealExec::from_process_env`]; testler sahte verir).
    pub fn with_exec(mut self, exec: Arc<dyn Exec>) -> RealReviewEnv {
        self.exec = exec;
        self
    }
    /// Sahte `/proc` kökü (testler; `AdoptedProc` ve `proc_start` buradan okur).
    pub fn with_proc_root(mut self, root: &str) -> RealReviewEnv {
        self.proc_root = root.to_string();
        self
    }
    pub fn with_verify_timeout(mut self, d: Duration) -> RealReviewEnv {
        self.verify_timeout = d;
        self
    }
    /// Python `now=` parametresi: sabit/sahte saat (testler).
    pub fn with_clock(mut self, clock: ClockFn) -> RealReviewEnv {
        self.clock = Some(clock);
        self
    }
    pub fn with_timing(mut self, t: Timing) -> RealReviewEnv {
        self.timing = t;
        self
    }
}

fn read_trim(path: &str) -> String {
    std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default()
}

impl ReviewEnv for RealReviewEnv {
    fn settings(&self) -> &dyn ReviewSettings {
        &*self.settings
    }
    fn now(&self) -> f64 {
        self.clock
            .as_ref()
            .map_or_else(crate::fsx::wall_now, |c| c())
    }
    fn timing(&self) -> Timing {
        self.timing
    }
    fn ucli_key(&self) -> Secret {
        let k = self.settings.byok_ucli("UCLI_API_KEY").trim().to_string();
        Secret::new(if k.is_empty() {
            read_trim(&self.paths.ucli_key_file)
        } else {
            k
        })
    }
    fn anthropic_key(&self) -> Secret {
        let k = self
            .settings
            .byok_ucli("ANTHROPIC_API_KEY")
            .trim()
            .to_string();
        Secret::new(if k.is_empty() {
            read_trim(&self.anthropic_key_file())
        } else {
            k
        })
    }
    fn anthropic_key_file(&self) -> String {
        format!("{}/{ANTHROPIC_KEY_REL}", self.paths.home)
    }
    fn real_home(&self) -> String {
        self.paths.home.clone()
    }
    fn agy_log_dir(&self) -> String {
        self.paths.agy_log_dir.clone()
    }
    fn spawn_detached(
        &self,
        argv: &[String],
        cwd: &str,
        env: &EnvPairs,
        stdout: File,
        stderr: File,
        rc_path: &str,
    ) -> io::Result<Child> {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(DETACH_SH)
            .arg("sh")
            .arg(rc_path)
            .args(argv)
            .current_dir(cwd)
            .env_clear();
        for (k, v) in env {
            cmd.env(k, v.expose());
        }
        crate::sys::spawn_new_session(cmd, stdout, stderr)
    }
    fn proc_start(&self, pid: u32) -> String {
        crate::fsx::proc_start_in(&self.proc_root, i64::from(pid))
    }
    fn proc_root(&self) -> String {
        self.proc_root.clone()
    }
    fn verify_timeout(&self) -> Duration {
        self.verify_timeout
    }
    fn read_rc(&self, rc_path: &str) -> Option<i64> {
        crate::fsx::read_rc(rc_path)
    }
    fn killpg(&self, pid: u32, sig: i32) -> bool {
        crate::sys::killpg(pid, sig)
    }
    /// Python `project_head(cwd) or None`: git değil/okunamadı = `None`.
    fn project_head(&self, cwd: &str) -> Option<String> {
        Some(crate::localcopy::project_head(&*self.exec, cwd)).filter(|h| !h.is_empty())
    }
}

#[cfg(test)]
mod head_tests {
    use super::*;
    use crate::gitrun::ExecOut;

    struct Fake(ExecOut);
    impl Exec for Fake {
        fn exec(&self, _a: &[String], _t: Duration) -> ExecOut {
            self.0.clone()
        }
    }
    struct NoSettings;
    struct NoQuota;
    impl QuotaFetch for NoQuota {
        fn fetch(&self) -> Option<crate::evren_scale::Quota> {
            None
        }
    }
    impl ReviewSettings for NoSettings {
        fn resolved_binary(&self, _: &str) -> String {
            String::new()
        }
        fn ucli_binary(&self) -> String {
            String::new()
        }
        fn supports_flag(&self, _: &str, _: &str) -> bool {
            false
        }
        fn reasoning_effort(&self, _: &str, _: &str) -> Option<String> {
            None
        }
        fn ucli_endpoint(&self) -> String {
            String::new()
        }
        fn agy_models(&self) -> Vec<String> {
            vec![]
        }
        fn agy_effort(&self) -> &dyn AgyEffort {
            unreachable!()
        }
        fn bwrap(&self) -> Option<String> {
            None
        }
        fn byok_ucli(&self, _: &str) -> String {
            String::new()
        }
        fn build_prompt(&self, _: &str, _: &str, _: &str, _: &str) -> Result<String, String> {
            Ok(String::new())
        }
        fn copilot_reset(&self, _: f64) -> Option<f64> {
            None
        }
        fn is_remote(&self, _: &str) -> bool {
            false
        }
        fn quota(&self) -> &dyn QuotaFetch {
            &NoQuota
        }
        fn base_env(&self) -> Vec<(String, String)> {
            vec![]
        }
    }
    fn env(out: ExecOut) -> RealReviewEnv {
        RealReviewEnv::new(Arc::new(NoSettings), RealPaths::under("/h", "/k"))
            .with_exec(Arc::new(Fake(out)))
    }
    fn ok(s: &str) -> ExecOut {
        ExecOut::Done {
            code: 0,
            stdout: s.into(),
            stderr: String::new(),
        }
    }
    #[test]
    fn head_is_some_only_for_valid_hash_in_real_dir() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().to_str().unwrap();
        assert_eq!(
            env(ok("abc1234\n")).project_head(p).as_deref(),
            Some("abc1234")
        );
        assert_eq!(env(ok("not-a-hash")).project_head(p), None);
        assert_eq!(env(ExecOut::Timeout).project_head(p), None);
        assert_eq!(env(ok("abc1234")).project_head(""), None);
        assert_eq!(
            env(ok("abc1234")).project_head("/nonexistent-dir-xyz"),
            None
        );
    }
}
