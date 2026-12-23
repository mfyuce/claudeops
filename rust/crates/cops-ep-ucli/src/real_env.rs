//! [`UcliEnv`]in GERÇEK uygulaması: `cops-providers` okuyucuları (onay defteri, `checks` kaydı, model kaynakları, ucli
//! sohbet dizinleri) ve `cops-state` oturum kayıtları. Hiçbir şey yazmaz. Ağ/alt süreç [`ModelSources`]in `ModelIo`sundadır
//! (testte sahte).

use crate::compare::FileRow;
use crate::metrics::Row;
use crate::{to_py, IoAsk, Raised, RunOut, UcliEnv};
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::pyjson::Py;
use cops_providers::real::approval::{ApprovalStore, INDEX_MAX_BYTES};
use cops_providers::real::{checks, fsio, pathexec};
use cops_providers::settings::Settings;
use cops_providers::ucli::{self, InstructionsCheck};
use cops_providers::{approval, ChatTurn, Live, LiveProbe, ModelSources, Paths};
use cops_state::instances::Instances;
use cops_state::Json;
use cops_state::StateDocs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

type SettingsFn = Box<dyn Fn() -> Settings + Send + Sync>;

/// Mod dosyası okuma sınırı (Python sınırsız).
const MODE_FILE_MAX_BYTES: u64 = 8 * 1024 * 1024;

pub struct RealUcliEnv {
    paths: Paths,
    settings: SettingsFn,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    probe: Arc<dyn LiveProbe + Send + Sync>,
    models: Arc<ModelSources>,
    docs: Arc<StateDocs>,
    approvals: ApprovalStore,
    env_vars: Option<std::collections::BTreeMap<String, String>>,
    /// Test: sürdürmeyi gerçekten başlatmak yerine çağrıyı kaydeder.
    resume_hook: Option<ResumeHook>,
    /// PROC-07 taraması (`find_sessions`); `None` = hiç canlı oturum görülmez (çağıran üretimde MUTLAKA verir).
    scan: Option<cops_procscan::Config>,
    /// Test: `/proc` yerine sabit `(cli, ad)` listesi.
    live_override: Option<Vec<(String, String)>>,
}

/// `(run_key, approval_id)` alan sürdürme başlatıcısı.
pub type ResumeHook = Arc<dyn Fn(&str, &str) + Send + Sync>;

fn is_executable_file(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn wall_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl RealUcliEnv {
    /// `models`: süreç başına TEK [`ModelSources`] (önbellek süreç geneline aittir). `docs`: oturum kayıtlarının
    /// (`instances`) belge deposu.
    pub fn new(
        paths: Paths,
        probe: Arc<dyn LiveProbe + Send + Sync>,
        models: Arc<ModelSources>,
        docs: Arc<StateDocs>,
    ) -> RealUcliEnv {
        let path = paths.settings_json();
        RealUcliEnv {
            approvals: ApprovalStore::new(&paths),
            settings: Box::new(move || {
                Settings::from_json(&std::fs::read_to_string(&path).unwrap_or_default())
            }),
            clock: Box::new(wall_now),
            env_vars: None,
            resume_hook: None,
            scan: None,
            live_override: None,
            paths,
            probe,
            models,
            docs,
        }
    }

    /// Süreç ortamı yerine sabit ortam (test).
    pub fn with_env_vars(
        mut self,
        vars: std::collections::BTreeMap<String, String>,
    ) -> RealUcliEnv {
        self.env_vars = Some(vars);
        self
    }

    /// Test: PROC-07 `/proc` taraması yerine bu canlı oturumları görür.
    pub fn with_live_sessions(mut self, live: Vec<(String, String)>) -> RealUcliEnv {
        self.live_override = Some(live);
        self
    }

    /// PROC-07 için süreç taraması yapılandırması.
    pub fn with_scan(mut self, cfg: cops_procscan::Config) -> RealUcliEnv {
        self.scan = Some(cfg);
        self
    }

    /// Sürdürme başlatıcısını değiştirir (test): gerçek koşucu çalışmaz.
    pub fn with_resume_hook(mut self, hook: ResumeHook) -> RealUcliEnv {
        self.resume_hook = Some(hook);
        self
    }

    fn metrics_db(&self) -> Option<rusqlite::Connection> {
        let path = format!("{}/ucli_metrics.db", self.paths.claudeops_dir);
        if !std::path::Path::new(&path).exists() {
            return None;
        }
        let c = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        c.busy_timeout(std::time::Duration::from_secs(10)).ok()?;
        Some(c)
    }

    pub fn with_clock(mut self, f: impl Fn() -> f64 + Send + Sync + 'static) -> RealUcliEnv {
        self.clock = Box::new(f);
        self
    }

    fn live<'a>(&'a self, settings: &'a Settings) -> Live<'a> {
        Live {
            settings,
            paths: &self.paths,
            probe: &*self.probe,
            clock: Clock {
                now: (self.clock)(),
                zone: Zone::Local,
            },
        }
    }

    fn process_cwd() -> String {
        std::env::current_dir().map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned())
    }
}

impl UcliEnv for RealUcliEnv {
    fn settings(&self) -> Settings {
        (self.settings)()
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    fn service_models(&self, settings: &Settings, service: &str, key: &str) -> Vec<String> {
        self.models.service_models(settings, service, key)
    }

    fn instructions_check(&self, cwd: &str) -> InstructionsCheck {
        ucli::instructions_check(&*self.probe, cwd)
    }

    fn approval_index(&self) -> Vec<(String, Py)> {
        fsio::read_bytes(&self.approvals.index_path(), INDEX_MAX_BYTES)
            .and_then(|raw| approval::parse_index(&raw))
            .unwrap_or_default()
    }

    fn approval_pending(&self, run_key: &str, now: f64) -> Vec<Py> {
        self.approvals.pending(run_key, Some(now))
    }

    fn load_checks(&self) -> Result<Py, String> {
        let path = checks::registry_path(&self.paths.ucli_checks_root(), "")?;
        checks::load_registry(&path)
    }

    fn instance(&self, name: &str) -> Option<Py> {
        Instances::new(&self.docs).get(name).as_ref().map(to_py)
    }

    fn state_dir_for(&self, cwd: &str) -> String {
        let proc_cwd = Self::process_cwd();
        let realpath = |p: &str| pathexec::realpath(p, &proc_cwd);
        let root = self.paths.ucli_state_write_root(&realpath);
        ucli::state_dir_for(&root, &realpath(cwd))
    }

    fn read_mode_file(&self, path: &str) -> Option<Vec<u8>> {
        // `open(path)`: bağlantı izlenir; normal dosya dışı (FIFO bloklamasın) okunamaz sayılır
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MODE_FILE_MAX_BYTES {
            return None;
        }
        let mut data = Vec::new();
        file.take(MODE_FILE_MAX_BYTES + 1)
            .read_to_end(&mut data)
            .ok()?;
        (data.len() as u64 <= MODE_FILE_MAX_BYTES).then_some(data)
    }

    fn is_dir(&self, path: &str) -> bool {
        !path.contains('\0') && std::path::Path::new(path).is_dir()
    }

    fn list_chat_sessions(&self, cwd: &str) -> Result<Vec<String>, Raised> {
        let settings = self.settings();
        let dirs = self.live(&settings).chat_session_dirs(cwd);
        // `glob.glob(d/*.jsonl)`: gizli ad (`.` ile başlayan) eşleşmez; dizin okuma sırası korunur (eşit zamanda
        // sıralama kararlıdır, `sort(reverse=True)` gibi)
        let mut found: Vec<(f64, String)> = Vec::new();
        for d in &dirs {
            let Ok(entries) = std::fs::read_dir(d) else {
                continue;
            };
            for entry in entries.flatten() {
                let file = entry.file_name();
                let Some(file) = file.to_str() else {
                    continue;
                };
                let Some(stem) = file.strip_suffix(".jsonl") else {
                    continue;
                };
                if file.starts_with('.') {
                    continue;
                }
                let meta = std::fs::metadata(entry.path())
                    .map_err(|e| Raised(cops_providers::real::oserr::class_name(&e).to_string()))?;
                let mtime = meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9;
                found.push((mtime, stem.to_string()));
            }
        }
        found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut names: Vec<String> = Vec::new();
        for (_, n) in found {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        Ok(names)
    }

    fn chat_history(&self, cwd: &str, session: &str) -> Option<Vec<ChatTurn>> {
        let settings = self.settings();
        self.live(&settings).read_chat_history(cwd, session)
    }

    fn env_var(&self, name: &str) -> Option<String> {
        match &self.env_vars {
            Some(m) => m.get(name).cloned(),
            None => std::env::var(name).ok(),
        }
    }

    fn metrics_samples(&self, name: &str, since: f64, limit: i64) -> Vec<Row> {
        let Some(c) = self.metrics_db() else {
            return Vec::new();
        };
        let Ok(mut st) = c.prepare(
            "SELECT session,ts,rss_kib,cpu_pct,io_r,io_w,procs,disk_b FROM samples WHERE session=?1 AND ts>=?2 \
             ORDER BY ts DESC LIMIT ?3",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map(rusqlite::params![name, since, limit], |r| {
            let mut row: Row = Default::default();
            for (i, slot) in row.iter_mut().enumerate() {
                *slot = value_json(r.get_ref(i)?);
            }
            Ok(row)
        }) else {
            return Vec::new();
        };
        let mut out: Vec<Row> = Vec::new();
        for r in rows {
            match r {
                Ok(r) => out.push(r),
                Err(_) => return Vec::new(), // `except sqlite3.Error: rows = []`
            }
        }
        out.reverse();
        out
    }

    fn metrics_sessions(&self) -> Vec<(Json, Json, Json)> {
        let Some(c) = self.metrics_db() else {
            return Vec::new();
        };
        let Ok(mut st) = c.prepare(
            "SELECT session, MAX(ts), COUNT(*) FROM samples GROUP BY session ORDER BY MAX(ts) DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map([], |r| {
            Ok((
                value_json(r.get_ref(0)?),
                value_json(r.get_ref(1)?),
                value_json(r.get_ref(2)?),
            ))
        }) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for r in rows {
            match r {
                Ok(r) => out.push(r),
                Err(_) => return Vec::new(),
            }
        }
        out
    }

    fn ask_root(&self) -> String {
        self.paths.ucli_ask_root()
    }

    fn write_json(&self, path: &str, doc: &Json, mode: u32) -> Result<(), Raised> {
        cops_state::fsutil::atomic_write_json(std::path::Path::new(path), doc, Some(mode))
            .map_err(|e| Raised(cops_providers::real::oserr::class_name(&e).to_string()))
    }

    fn write_text(&self, path: &str, text: &str, mode: u32) -> Result<(), Raised> {
        cops_state::fsutil::atomic_write_text(std::path::Path::new(path), text, Some(mode))
            .map_err(|e| Raised(cops_providers::real::oserr::class_name(&e).to_string()))
    }

    fn make_dir(&self, path: &str, mode: u32) -> Result<(), Raised> {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(mode)
            .create(path)
            .map_err(|e| Raised(cops_providers::real::oserr::class_name(&e).to_string()))
    }

    fn lock(&self, path: &str) -> Result<Box<dyn std::any::Any>, Raised> {
        cops_state::fsutil::FileLock::acquire(std::path::Path::new(path))
            .map(|l| Box::new(l) as Box<dyn std::any::Any>)
            .map_err(|e| Raised(cops_providers::real::oserr::class_name(&e).to_string()))
    }

    fn audit_append(&self, line: &str) -> Result<(), Raised> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let root = self.paths.ucli_checks_root();
        let map =
            |e: std::io::Error| Raised(cops_providers::real::oserr::class_name(&e).to_string());
        self.make_dir(&root, 0o700)?;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(format!("{root}/audit.jsonl"))
            .map_err(map)?;
        f.write_all(format!("{line}\n").as_bytes()).map_err(map)
    }

    fn checks_root(&self) -> String {
        self.paths.ucli_checks_root()
    }

    fn ucli_binary(&self) -> String {
        let over = self.settings().provider_bin("ucli");
        if !over.is_empty() {
            return over;
        }
        if let Some(e) = self.env_var("UCLI_BIN").filter(|s| !s.is_empty()) {
            return e;
        }
        let own = format!("{}/bin/ucli", self.paths.repo_dir);
        if std::path::Path::new(&own).is_file() {
            return own;
        }
        if let Some(path) = self.env_var("PATH") {
            for d in path.split(':').filter(|d| !d.is_empty()) {
                let cand = std::path::Path::new(d).join("ucli");
                if is_executable_file(&cand) {
                    return cand.to_string_lossy().into_owned();
                }
            }
        }
        for profile in ["release", "debug"] {
            let cand = format!(
                "{}/work/projects/tmp/unified-cli/target/{profile}/ucli",
                self.paths.home
            );
            if std::path::Path::new(&cand).is_file() {
                return cand;
            }
        }
        String::new()
    }

    fn run_ucli(
        &self,
        argv: &[String],
        timeout_secs: f64,
        capture: bool,
    ) -> Result<RunOut, String> {
        use cops_providers::real::process::{run, Capture, RunError, Spec};
        let cap = if capture {
            Capture::Bounded(64 * 1024 * 1024)
        } else {
            Capture::Discard
        };
        let env = match &self.env_vars {
            Some(m) => {
                cops_providers::real::Env::fixed(m.iter().map(|(k, v)| (k.clone(), v.clone())))
            }
            None => cops_providers::real::Env::process(),
        };
        let spec = Spec {
            argv,
            cwd: None,
            env: &env,
            timeout: std::time::Duration::from_secs_f64(timeout_secs),
            stdout: cap,
            stderr: cap,
        };
        match run(&spec) {
            Ok(o) => Ok(RunOut {
                code: o.code,
                stdout: o.stdout,
                stderr: o.stderr,
            }),
            Err(RunError::Spawn(e)) | Err(RunError::Io(e)) => {
                Err(cops_providers::real::oserr::class_name(&e).to_string())
            }
            Err(RunError::Timeout) => Err("TimeoutExpired".into()),
            Err(RunError::Overflow) => Err("MemoryError".into()),
        }
    }

    fn remove_file(&self, path: &str) {
        let _ = std::fs::remove_file(path);
    }

    fn chmod(&self, path: &str, mode: u32) -> Result<(), Raised> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| Raised(cops_providers::real::oserr::class_name(&e).to_string()))
    }

    fn local_stamp(&self) -> String {
        chrono::Local::now()
            .format("%Y-%m-%dT%H:%M:%S%z")
            .to_string()
    }

    fn compare_files(&self, since: f64) -> Result<Vec<FileRow>, Raised> {
        let real = |p: &str| {
            std::fs::canonicalize(p)
                .map_or_else(|_| p.to_string(), |c| c.to_string_lossy().into_owned())
        };
        let usage = self.paths.ucli_usage_dir();
        let other = format!("{usage}/other");
        let mut out = Vec::new();
        for (base, source) in [(usage, "claude"), (other, "other")] {
            let mut found: Vec<(String, String)> = Vec::new();
            for d in self.paths.usage_read_dirs(&base, &real) {
                let Ok(entries) = std::fs::read_dir(&d) else {
                    continue;
                };
                for e in entries.flatten() {
                    if let Some(n) = e.file_name().to_str() {
                        found.push((n.to_string(), format!("{d}/{n}")));
                    }
                }
            }
            found.sort();
            for (n, p) in found {
                let Some(name) = n.strip_suffix(".jsonl") else {
                    continue;
                };
                let Ok(meta) = std::fs::metadata(&p) else {
                    continue; // `os.path.isfile` / `getmtime` hatası
                };
                if !meta.is_file() {
                    continue;
                }
                if since != 0.0 && (meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9) < since {
                    continue;
                }
                let s = crate::scan::scan_file(&p)?;
                let usd = (source == "claude").then(|| {
                    cops_review_core::report::usage_cost_usd(
                        &p,
                        "",
                        0.0,
                        cops_providers::cost::CACHE_1H_WRITE_MULT,
                    )
                    .unwrap_or(0.0)
                });
                out.push(FileRow {
                    session: name.to_string(),
                    source,
                    model: s.model,
                    tasks: s.tasks,
                    requests: s.requests,
                    wait_s: s.wait_s,
                    span_s: s.span_s,
                    tokens: s.tokens,
                    usd,
                });
            }
        }
        Ok(out)
    }
    fn approval_answer(
        &self,
        run_key: &str,
        approval_id: &str,
        decision: &str,
        edited: Option<&Py>,
        note: &str,
    ) -> Result<Result<(), String>, Raised> {
        self.approvals
            .answer(run_key, approval_id, decision, edited, note, None)
            .map(|r| r.map_err(str::to_string))
            .map_err(|e| Raised(e.class.to_string()))
    }

    fn start_resume(&self, run_key: &str, approval_id: &str) {
        if let Some(hook) = &self.resume_hook {
            hook(run_key, approval_id);
            return;
        }
        let approvals = self.approvals.clone();
        let (run_key, approval_id) = (run_key.to_string(), approval_id.to_string());
        let vars = self.env_vars.clone();
        let paths = self.paths.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("ucli-resume-{run_key}"))
            .spawn(move || {
                let env = match vars {
                    Some(v) => cops_providers::real::Env::fixed(v),
                    None => cops_providers::real::Env::process(),
                };
                let diag = cops_providers::real::diaglog::DiagLog::from_env(&paths, &env);
                let runner = cops_providers::real::resume::ResumeRunner {
                    env: &env,
                    approvals: &approvals,
                    diag: &diag,
                };
                runner.resume(
                    &run_key,
                    &approval_id,
                    cops_providers::real::resume::RESUME_TIMEOUT,
                    None,
                );
            });
        // iş parçacığı açılamazsa kayıt `suspended`te kalır (cevap yazıldı, sürdürme başlamadı): yeniden cevaplanabilir
        drop(spawned);
    }

    fn live_session_exists(&self, cli: &str, name: &str) -> Result<bool, Raised> {
        if let Some(live) = &self.live_override {
            return Ok(live.iter().any(|(c, n)| c == cli && n == name));
        }
        let Some(cfg) = &self.scan else {
            return Ok(false);
        };
        let scan = cops_procscan::find_sessions(cfg, cops_procscan::CpuMode::Skip);
        if let Some(e) = scan.diag.proc_root_error {
            return Err(Raised(e));
        }
        Ok(scan
            .sessions
            .iter()
            .any(|s| s.cli == cli && s.name == name))
    }

    fn io_chat_once(&self, req: &IoAsk) -> Result<Py, String> {
        use cops_providers::real::oneshot::{ChatRequest, OneShot};
        let settings = (self.settings)();
        let catalog = cops_providers::ModelCatalog::default();
        let providers = cops_providers::Providers {
            settings: &settings,
            catalog: &catalog,
            paths: &self.paths,
            probe: &*self.probe,
        };
        let env = match &self.env_vars {
            Some(v) => cops_providers::real::Env::fixed(v.clone()),
            None => cops_providers::real::Env::process(),
        };
        let diag = cops_providers::real::diaglog::DiagLog::from_env(&self.paths, &env);
        let shot = OneShot {
            providers: &providers,
            env: &env,
            approvals: &self.approvals,
            diag: &diag,
        };
        let mut r = ChatRequest::new(&req.cwd, &req.prompt);
        r.session = req.session.as_deref();
        r.model = req.model.as_deref();
        r.endpoint = req.endpoint.as_deref();
        r.api_key_env = &req.api_key_env;
        r.api_key = req.api_key.clone();
        r.timeout = 90.0;
        shot.chat_once(&r).map_err(|e| e.to_string())
    }
}

fn value_json(v: rusqlite::types::ValueRef<'_>) -> Json {
    use rusqlite::types::ValueRef as V;
    match v {
        V::Null => Json::Null,
        V::Integer(i) => Json::Int(i),
        V::Real(f) => Json::Float(f),
        V::Text(t) => Json::Str(String::from_utf8_lossy(t).into_owned()),
        V::Blob(_) => Json::Null,
    }
}
