//! B3 (docs/rs-stew.md): [`QuotaPorts`]'un GERÇEK uygulaması [`RealQuotaPorts`] (py `web_steward.quota_config/quota_read_usage/_quota_stop`
//! içindeki G/Ç + `shutdown_start` + `save_settings` + `notify_phone`). Durum makinesi `quotaguard.rs`tir; bu dosya yalnız dış dünya.
//!
//! - **Kullanım okuma** ([`QuotaPorts::read_usage`]): önce `usage_state.json` (claude girdisi taze ve `available` ise
//!   `cops_steward_core::quota::usage_from_entries`), olmazsa `claude -p /usage --no-session-persistence` ([`UsageRunner`]; `CLAUDE*` ortamı
//!   süzülür, cwd `<durum>/steward/oneshot`, 90 sn). Sıfırlanma saati dilimi için [`crate::realports_tz::ZoneRoots`] (tzdata okuyucu).
//! - **`shutdown_start`**: `cops-ep-steward::post::handle_ctl("/api/steward/shutdown")` (Python `http_shutdown` ile parite testli; `state.json`
//!   `shutdown` + ayar `enabled=off` + `shutdown_start` günlüğü). Yanıt `None` (Rust cevaplayamadı) ya da `ok:false` ise hata [`RealQuotaPorts::take_errors`]
//!   kuyruğuna düşer (Python `diag_log("steward_quota_stop_failed")` eşi); kapatma Python'a DEVREDİLEMEZ, çağıran kuyruğa bakar.
//! - **Ayar yazma** ([`QuotaPorts::enable_steward`]): `cops-ep-steward::setwrite::save` (`save_settings({"steward"|"stewards": {sid: {"enabled": "on"}}})`).
//! - **Kimlik/ayar/idle girdileri**: `Reader` (settings + `projects.json` + TODO taraması `TodoFs`); canlı oturum listesi, sert durdurma ve görünümler
//!   [`QuotaHost`] portunda (süreç taraması/`kill.py` yolu burada YOK: durdurma YALNIZ portun gerçek uygulamasında).
//! - **Bildirim** ([`QuotaPorts::notify_phone`]): `ntfy::plan(<durum>, "default", "", metin, "")` + `ntfy::send` (py `notify_phone(text)`: başlık
//!   `claudeops degnekci`, ortak `ntfy_topic.txt`); testte `with_notifier` ile değiştirilir.
use crate::callers::CwdResolver;
use crate::ntfy;
use crate::quotaguard::{Cand, QuotaPorts, ShutdownOutcome, Steward};
use crate::reader::{Doc, Reader};
use crate::realports::{system_clock, ClockFn};
use crate::realports_tz::ZoneRoots;
use crate::todofs::TodoFs;
use cops_ep_steward::ctlports::{CtlPorts, JobSubmit};
use cops_ep_steward::post::{handle_ctl, Clock as PostClock};
use cops_ep_steward::setwrite::{self, Patch, StewardsOp};
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::consts_gen::ACTIVE_PHASES;
use cops_steward_core::quota::{self, Usage};
use cops_steward_core::types::{SessionView, World};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// py `QUOTA_METERED_CLIS`.
pub const QUOTA_METERED_CLIS: [&str; 1] = ["claude"];
/// py `usage_state.STALE_SECONDS`.
pub const USAGE_STALE_SECONDS: f64 = 600.0;
/// py `quota_read_usage` içindeki `subprocess.run(timeout=90)`.
pub const USAGE_TIMEOUT: Duration = Duration::from_secs(90);

/// py `notify_phone(text)` kapanışı (dönüş: başlatıldı mı).
pub type Notifier = Box<dyn FnMut(&str) -> bool>;

/// `claude -p /usage` çalıştırıcısı. Dönüş: stdout (çıkış kodu önemsiz, py gibi); çalıştırılamadı/zaman aşımı = `None`.
pub trait UsageRunner {
    fn run(&mut self, argv: &[String], cwd: &Path, env: &[(String, String)]) -> Option<String>;
}

/// Gerçek çalıştırıcı: zaman sınırı işletim sistemi `timeout` aracıyla (coreutils; sınır dolunca ÇOCUĞU o durdurur, burada hiçbir sinyal/kill
/// kodu yok). Çıkış kodu 124 (sınır doldu) = `None` (py `TimeoutExpired`). `timeout` bulunamazsa çalıştırılmaz (`None`): sınırsız bekleme yok.
pub struct CommandRunner {
    pub timeout: Duration,
}

impl Default for CommandRunner {
    fn default() -> Self {
        CommandRunner {
            timeout: USAGE_TIMEOUT,
        }
    }
}

impl UsageRunner for CommandRunner {
    fn run(&mut self, argv: &[String], cwd: &Path, env: &[(String, String)]) -> Option<String> {
        let out = std::process::Command::new("timeout")
            .arg(format!("{}", self.timeout.as_secs().max(1)))
            .args(argv)
            .current_dir(cwd)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if out.status.code() == Some(124) {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// Canlı oturum dünyası (süreç taraması + `kill.py` yolu). Gerçek uygulamayı motor bağı verir (`apply::apply` + `RealEffects`).
pub trait QuotaHost {
    /// py `_collect_views(cfg)`: kimliğin (yerel + uzak) görünümleri. `None` = okunamadı.
    fn views(&mut self, sid: &str) -> Option<Vec<SessionView>>;
    /// py `len([s for s in find_sessions(measure_cpu=False) if s.cli in ("claude","ucli","codex","agy")])`.
    fn running_sessions(&mut self) -> i64;
    /// py `_apply(sw.Action("stop", name, "quota-hard"), cfg, projects, world)`: oturum durdurma. KAPALI DEĞİL port: burada süreç öldürme
    /// kodu YOK, gerçek uygulama `kill.py` yolunu (tam ad) kullanır.
    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String>;
}

/// py `_quota_stop` içindeki sert kapatma aday süzgeci (saf). `scoped` (beyin ucli'de): yalnız sayaçlı CLI'ların (`claude`) çalışan KENDİ
/// oturumları, beyin hariç; değilse çalışan kendi oturumları + çalışan beyin. Onay/girdi kutusunda bekleyen adayda `waiting_for` dolu kalır
/// (durdurma kararı `quotaguard`da).
pub fn select_hard_candidates(
    scoped: bool,
    brain_name: &str,
    views: &[SessionView],
    world: &World,
) -> Vec<Cand> {
    views
        .iter()
        .filter(|v| {
            let own = world.session_class(&v.name, v.blueprint.as_deref()) == "own";
            if scoped {
                v.running
                    && QUOTA_METERED_CLIS.contains(&v.cli.as_str())
                    && v.name != brain_name
                    && own
            } else {
                (v.running && own) || (v.running && v.name == brain_name)
            }
        })
        .map(|v| Cand {
            name: v.name.clone(),
            waiting_for: v.waiting_for.clone(),
            host: if v.host == "local" {
                String::new()
            } else {
                v.host.clone()
            },
        })
        .collect()
}

/// `shutdown` ucu motor/beyin/varaka kapılarına dokunmaz; `CtlPorts` yine de zorunlu: hiçbiri çağrılmaz.
struct NoCtl;

impl CtlPorts for NoCtl {
    fn tick_manual(&self, _: &str) -> Option<Json> {
        None
    }
    fn tour_forced(&self, _: &str) -> Option<Json> {
        None
    }
    fn brain_start(&self, _: &str) -> Option<Json> {
        None
    }
    fn reopen_models(&self, _: &str) -> Option<bool> {
        None
    }
    fn project_cwd(&self, _: &str) -> Option<String> {
        None
    }
    fn note_dry(&self, _: &str, _: &Json) {}
    fn submit_job(&self, _: &JobSubmit) -> Option<Json> {
        None
    }
    fn notify_approvals(&self, _: &str) {}
}

/// `which`: PATH'te çalıştırılabilir dosya (py `shutil.which`).
fn which_in(path_env: &str, name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    path_env.split(':').find_map(|d| {
        let dir = if d.is_empty() { "." } else { d };
        let p = Path::new(dir).join(name);
        let m = std::fs::metadata(&p).ok()?;
        (m.is_file() && m.permissions().mode() & 0o111 != 0).then_some(p)
    })
}

/// py `float(x or 0)`; Python'un istisna verdiği değer (`ValueError`/`TypeError`) ya da sonlu olmayan `int()` girdisi `None`.
fn float_or_zero(v: Option<&Value>) -> Option<f64> {
    match v {
        None | Some(Value::Null) => Some(0.0),
        Some(v) if !cops_steward_core::pyc::truthy(v) => Some(0.0),
        Some(v) => cops_steward_core::pyc::to_float(v),
    }
}

/// Gerçek kota kapıları. Kurucu: [`RealQuotaPorts::new`].
pub struct RealQuotaPorts {
    state_dir: PathBuf,
    reader: Reader,
    docs: StateDocs,
    zones: ZoneRoots,
    path_env: String,
    env: Vec<(String, String)>,
    runner: Box<dyn UsageRunner>,
    host: Box<dyn QuotaHost>,
    notifier: Option<Notifier>,
    clock: ClockFn,
    errors: Vec<String>,
}

impl RealQuotaPorts {
    /// `state_dir` = `CLAUDEOPS_DIR`; `host` canlı oturum kapısı. Ortam/`PATH` süreçten alınır (`CLAUDE*` anahtarları süzülür).
    pub fn new(state_dir: &Path, host: Box<dyn QuotaHost>) -> RealQuotaPorts {
        RealQuotaPorts {
            state_dir: state_dir.to_path_buf(),
            reader: Reader::new(state_dir),
            docs: StateDocs::new(StateDir::at(state_dir)),
            zones: ZoneRoots::default(),
            path_env: std::env::var("PATH").unwrap_or_default(),
            env: std::env::vars()
                .filter(|(k, _)| !k.starts_with("CLAUDE"))
                .collect(),
            runner: Box::new(CommandRunner::default()),
            host,
            notifier: None,
            clock: system_clock(),
            errors: Vec::new(),
        }
    }

    pub fn with_runner(mut self, r: Box<dyn UsageRunner>) -> Self {
        self.runner = r;
        self
    }

    pub fn with_zones(mut self, z: ZoneRoots) -> Self {
        self.zones = z;
        self
    }

    pub fn with_path_env(mut self, p: &str) -> Self {
        self.path_env = p.to_string();
        self
    }

    pub fn with_env(mut self, e: Vec<(String, String)>) -> Self {
        self.env = e
            .into_iter()
            .filter(|(k, _)| !k.starts_with("CLAUDE"))
            .collect();
        self
    }

    pub fn with_notifier(mut self, n: Notifier) -> Self {
        self.notifier = Some(n);
        self
    }

    pub fn with_clock(mut self, c: ClockFn) -> Self {
        self.clock = c;
        self
    }

    /// Biriken hatalar (py `diag_log("steward_quota_*_failed", ...)` satırları); okununca boşalır.
    pub fn take_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.errors)
    }

    /// `handle_ctl` `None` verdi (Rust cevaplayamadı). Python `shutdown_start(sid)`in AYNI durumda ne yapacağı (her biri gerçek
    /// Python ile denetlendi, `parity/quota_fail_golden.py`):
    /// * istisna (kimlik atlanır, `diag_log("steward_quota_stop_failed")`): geçersiz kimlik biçimi (`ValueError`), kimlik klasörü
    ///   oluşturulamıyor/`.lock` açılamıyor (`OSError`), `state["shutdown"]` doğru değerli ve sözlük değil (`AttributeError`),
    ///   ayar dosyası yazılamıyor/okunamıyor (`SettingsReadError`/`PermissionError`; Python durumu o ana dek yazmış olabilir, Rust
    ///   HİÇBİR şey yazmaz);
    /// * başarı (bozuk/sözlük olmayan `state.json`, bozuk `settings.json`, ayardan düşmüş kimlik): Python durumu kendisi yeniden kurup
    ///   yazar; Rust yazamaz => [`ShutdownOutcome::Unanswered`] (akış Python gibi sürer, kapatma çağıranca tamamlanmalı).
    fn shutdown_unanswered(&mut self, sid: &str) -> ShutdownOutcome {
        if let Some(why) = self.python_shutdown_raises(sid) {
            self.push_err("steward_quota_stop_failed", sid, &why);
            return ShutdownOutcome::Raised(why);
        }
        let why = "Rust yanıtı yok, Python başarılı olurdu (bozuk durum/ayar dosyası ya da ayardan düşmüş kimlik): kapatma yazılmadı";
        self.push_err("steward_quota_stop_unanswered", sid, why);
        ShutdownOutcome::Unanswered(why.to_string())
    }

    fn python_shutdown_raises(&self, sid: &str) -> Option<String> {
        if !cops_steward_core::identity::valid_steward_id(sid) {
            return Some(format!("ValueError: invalid steward id: {sid:?}"));
        }
        // py `steward_lock`: `os.makedirs(kök)` + `os.open(kök/.lock, O_RDWR|O_CREAT)`
        let root = self.reader.root(sid);
        if let Err(e) = std::fs::create_dir_all(&root) {
            return Some(format!("OSError: {}: {e}", root.display()));
        }
        // `.lock` yoksa Python onu oluştururdu (klasör yazılabilirse); açılışı OKUMA kipinde denenir (yeni dosya yazıcısı yok):
        // `NotFound` dışındaki hata (ENOTDIR, izin) Python'un `os.open(O_CREAT)` hatasıdır
        if let Err(e) = std::fs::File::open(root.join(".lock")) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Some(format!("OSError: {}/.lock: {e}", root.display()));
            }
        }
        // py `state["shutdown"].get("done")`: doğru değerli sözlük olmayan `shutdown` = `AttributeError`
        if let Ok(st) = self.reader.state(sid) {
            if let Some(v) = st.get("shutdown") {
                if cops_steward_core::pyc::truthy(v) && !v.is_object() {
                    return Some("AttributeError: state[\"shutdown\"] sözlük değil".into());
                }
            }
        }
        // py `save_settings(...enabled=off)`: `settings.json` var ama OKUNAMIYORSA (klasör, izin) `SettingsReadError`; bozuk METİN ise yedeklenip
        // varsayılanlardan yazılır (başarı: `Unanswered`). Durum klasörüne yazılamıyorsa `PermissionError`. (Python durumu o ana dek
        // yazmış olabilir, Rust HİÇBİR şey yazmaz.)
        let sp = self.state_dir.join("settings.json");
        if let Err(e) = std::fs::read_to_string(&sp) {
            if !matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData
            ) {
                return Some(format!("SettingsReadError: {}: {e}", sp.display()));
            }
        }
        {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::metadata(&self.state_dir).is_ok_and(|m| m.permissions().mode() & 0o200 == 0)
            {
                return Some(format!(
                    "PermissionError: {} yazılamıyor",
                    self.state_dir.display()
                ));
            }
        }
        None
    }

    /// py `usage_state.provider("claude")` -> `usage_from_entries`: taze, `available`, bayat değil girdi. Her hata (bozuk dosya/zaman damgası,
    /// biçim) `None` = çağıran `claude -p /usage`a düşer (py `except Exception: diag_log(...)`); hata metni kuyruğa yazılır.
    fn state_usage(&mut self, now: f64) -> Option<Usage> {
        let text = std::fs::read_to_string(self.state_dir.join("usage_state.json")).ok()?;
        let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&text) else {
            return None;
        };
        // py `get()`: `at = float(d.get("at") or 0)` ve `int(t - at)` (sonlu olmayan = istisna)
        match float_or_zero(d.get("at")) {
            Some(a) if a == 0.0 || (now - a).is_finite() => {}
            _ => return self.state_err("at"),
        }
        let provs = match d.get("providers") {
            None | Some(Value::Null) => return None,
            Some(v) if !cops_steward_core::pyc::truthy(v) => return None,
            Some(Value::Object(p)) => p,
            Some(_) => return self.state_err("providers"),
        };
        // py `get()`: BÜTÜN sağlayıcıların `ok_at`i `float(x or 0)` olmalı (biri bozuksa çağrının tamamı istisna).
        let mut claude: Option<(&Value, bool)> = None;
        for (name, res) in provs {
            let Value::Object(r) = res else { continue };
            let Some(ok_at) = float_or_zero(r.get("ok_at")) else {
                return self.state_err("ok_at");
            };
            if ok_at != 0.0 && !(now - ok_at).is_finite() {
                return self.state_err("ok_at");
            }
            let stale = ok_at == 0.0 || now - ok_at > USAGE_STALE_SECONDS;
            if name == "claude" {
                claude = Some((res, stale));
            }
        }
        let (res, stale) = claude?;
        let r = res.as_object()?;
        if !r
            .get("available")
            .is_some_and(cops_steward_core::pyc::truthy)
            || stale
        {
            return None;
        }
        let entries = r.get("entries").cloned().unwrap_or(Value::Null);
        let zones = self.zones.clone();
        let zone_of = move |n: &str| zones.zone_of(n);
        match quota::usage_from_entries(&entries, now, &zone_of) {
            Ok(Some(u)) => Some(u),
            Ok(None) => None,
            Err(e) => {
                self.errors
                    .push(format!("steward_quota_state_read_failed: {e:?}"));
                None
            }
        }
    }

    fn state_err(&mut self, what: &str) -> Option<Usage> {
        self.errors
            .push(format!("steward_quota_state_read_failed: {what}"));
        None
    }

    fn push_err(&mut self, ev: &str, sid: &str, msg: impl std::fmt::Display) {
        self.errors.push(format!("{ev} sid={sid}: {msg}"));
    }

    fn post_clock(&self) -> PostClock {
        let now = (self.clock)();
        PostClock {
            now,
            stamp: {
                use chrono::TimeZone;
                chrono::Local
                    .timestamp_opt(now as i64, 0)
                    .single()
                    .map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string())
                    .unwrap_or_default()
            },
            id_suffix: String::new(),
        }
    }
}

fn enabled_patch(sid: &str, value: &str) -> Patch {
    let mut fields = cops_state::Map::new();
    fields.insert("enabled".into(), Json::from(value));
    if sid == "default" {
        Patch {
            steward: Some(fields),
            ..Patch::default()
        }
    } else {
        Patch {
            stewards: vec![StewardsOp::Fields(sid.to_string(), fields)],
            ..Patch::default()
        }
    }
}

impl QuotaPorts for RealQuotaPorts {
    fn read_usage(&mut self, now: f64) -> Option<Usage> {
        if let Some(u) = self.state_usage(now) {
            return Some(u);
        }
        let exe = which_in(&self.path_env, "claude")?;
        let cwd = self.state_dir.join("steward").join("oneshot");
        std::fs::create_dir_all(&cwd).ok()?;
        let argv = vec![
            exe.to_string_lossy().into_owned(),
            "-p".into(),
            "/usage".into(),
            "--no-session-persistence".into(),
        ];
        let out = self.runner.run(&argv, &cwd, &self.env)?;
        let zones = self.zones.clone();
        let zone_of = move |n: &str| zones.zone_of(n);
        match quota::parse_usage(&out, now, &zone_of) {
            Ok(u) => u,
            Err(e) => {
                self.errors
                    .push(format!("steward_quota_poll_failed: {e:?}"));
                None
            }
        }
    }

    /// py `quota_config()`: `settings.steward_quota` (sözlük değilse `{}`).
    fn config(&mut self) -> Doc {
        match self
            .reader
            .settings()
            .ok()
            .and_then(|s| s.get("steward_quota").cloned())
        {
            Some(Json::Object(m)) => crate::convert::to_value(&Json::Object(m))
                .ok()
                .and_then(|v| match v {
                    Value::Object(o) => Some(o),
                    _ => None,
                })
                .unwrap_or_default(),
            _ => Doc::new(),
        }
    }

    /// py `steward_ids()` + `steward_config(sid)` (okunamayan kimlik atlanır).
    fn stewards(&mut self) -> Vec<Steward> {
        let Ok(settings) = self.reader.settings() else {
            return Vec::new();
        };
        settings
            .steward_ids()
            .into_iter()
            .filter_map(|sid| {
                let cfg = self.reader.config(&settings, &sid).ok()?;
                Some(Steward {
                    enabled: cfg.enabled,
                    reviewer: cfg.role == "reviewer",
                    scoped: cfg.brain_cli == "ucli",
                    sid,
                })
            })
            .collect()
    }

    fn shutdown_start(&mut self, sid: &str) -> ShutdownOutcome {
        let body = Json::Object(
            [("steward".to_string(), Json::from(sid))]
                .into_iter()
                .collect(),
        );
        let clock = self.post_clock();
        match handle_ctl(
            &self.docs,
            "/api/steward/shutdown",
            "",
            &body,
            &clock,
            &NoCtl,
        ) {
            None => self.shutdown_unanswered(sid),
            Some(r) if r.get("ok").and_then(Json::as_bool) == Some(false) => {
                // py `shutdown_start` yalnız `only` ile `ok:false` döner (burada verilmez): sonuç sözlük, akış sürer
                let why = r
                    .get("error")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string();
                self.push_err("steward_quota_stop_failed", sid, why);
                ShutdownOutcome::Done
            }
            Some(_) => ShutdownOutcome::Done,
        }
    }

    fn hard_candidates(&mut self, s: &Steward) -> Vec<Cand> {
        let prep = (|| -> Result<(cops_steward_core::types::Config, World), String> {
            let settings = self.reader.settings()?;
            let cfg = self.reader.config(&settings, &s.sid)?;
            let index = self.reader.ownership_index(&settings)?;
            // py `_owned_of(sid)`: `sw.load_state` bozuk/okunamayan durumda BOŞ döner (sert durdurma yine koşar); `?` ile atlamak
            // `final_limit`te o kimliğin oturumlarını açık bırakırdı
            let state = self.reader.state(&s.sid).unwrap_or_default();
            let world = self.reader.world(&s.sid, &cfg, &index, &state, Some(0));
            Ok((cfg, world))
        })();
        let (cfg, world) = match prep {
            Ok(p) => p,
            Err(e) => {
                self.push_err("steward_quota_stop_failed", &s.sid, e);
                return Vec::new();
            }
        };
        let Some(views) = self.host.views(&s.sid) else {
            self.push_err("steward_quota_stop_failed", &s.sid, "görünümler okunamadı");
            return Vec::new();
        };
        select_hard_candidates(s.scoped, &cfg.brain_name, &views, &world)
    }

    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String> {
        let r = self.host.stop_session(sid, name);
        if let Err(e) = &r {
            self.push_err(
                "steward_quota_hard_stop_failed",
                sid,
                format!("{name}: {e}"),
            );
        }
        r
    }

    /// py `steward_config(sid).enabled`.
    fn is_enabled(&mut self, sid: &str) -> bool {
        self.reader
            .settings()
            .and_then(|s| self.reader.config(&s, sid))
            .map(|c| c.enabled)
            .unwrap_or(false)
    }

    /// py `steward_config(sid)` ardından `save_settings(...enabled=on)`: yapılandırması okunamayan kimlik Python'da atlanır (`Err`).
    fn enable_steward(&mut self, sid: &str) -> Result<(), String> {
        let settings = self.reader.settings()?;
        self.reader.config(&settings, sid)?;
        setwrite::save(&self.docs, &enabled_patch(sid, "on")).ok_or_else(|| {
            "settings yazılamadı (bozuk dosya, kilit ya da yazım hatası)".to_string()
        })
    }

    fn notify_phone(&mut self, text: &str) {
        if let Some(n) = self.notifier.as_mut() {
            n(text);
            return;
        }
        if let Some(p) = ntfy::plan(&self.state_dir, "default", "", text, "") {
            ntfy::send(&p);
        }
    }

    /// py `_quota_idle_alarm` girdileri: (açık değnekçi, çalışan oturum, açık TODO'lu aktif proje). Herhangi bir hata = `Err` (py `return False`).
    fn idle_inputs(&mut self) -> Result<(i64, i64, i64), String> {
        let settings = self.reader.settings()?;
        let ids = settings.steward_ids();
        let mut enabled = 0i64;
        for sid in &ids {
            if self.reader.config(&settings, sid)?.enabled {
                enabled += 1;
            }
        }
        let running = self.host.running_sessions();
        let resolver = CwdResolver::snapshot(&self.state_dir)?;
        let cwd_of = resolver.as_fn();
        let mut open = 0i64;
        for sid in &ids {
            let projs = self.reader.projects(sid)?;
            let todo = TodoFs::new(&projs, &cwd_of);
            for (name, p) in &projs {
                if ACTIVE_PHASES.contains(&p.phase.as_str())
                    && todo.scan_todo(name, false).unwrap_or((0, 0)).0 > 0
                {
                    open += 1;
                }
            }
        }
        Ok((enabled, running, open))
    }
}
