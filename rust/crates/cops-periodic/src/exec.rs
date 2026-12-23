//! C7 dilim 5: devredilmiş işlerin Rust yürütücüsü (`run_job` + `tick`). Python `run_job` sözleşmesi: durum alanları (`last_start/last_end/last_ok/
//! fail_streak/last_msg/last_notify`), süreçler arası `periodic_light.lock` flock (Python CLI/servisle aynı kilit), 6 saatlik hata bildirimi.
//! Durum Rust'ın DB'sine VE `periodic_state.json`a (yalnız bu işin anahtarı, Python `_save_job_state` kilidiyle) yazılır: `/api/status`
//! `orphan_summary` ve Python okuyucuları aynı dosyadan okumaya devam eder. Yalnız yürütücüsü hazır işler devredilebilir ([`READY`]).
use crate::api::disk_used_pct;
use crate::handover::rust_due;
use crate::orphan::{self, Deps};
use crate::schedule::Env;
use crate::state::State;
use cops_procscan::leftovers::tmux_probe;
use cops_state::fsutil::{atomic_write_json, atomic_write_text, FileLock};
use cops_state::json::{Json, Map};
use cops_state::StateDir;
use std::collections::HashSet;
use std::os::fd::AsRawFd;

/// Rust yürütücüsü olan işler. Devir yalnız bunlara izin verir (yürütücüsüz iş devredilirse HİÇ koşmaz).
pub const READY: [&str; 6] = [
    orphan::NAME,
    crate::model_watch::NAME,
    crate::host_probe::NAME,
    crate::usage_refresh::NAME,
    crate::memory_prv::NAME,
    crate::disk_clean::NAME,
];

/// Yürütücüsü ve bağı yazılmış ama [`READY`]de OLMAYAN iş: `chat_backup`. Gerekçe: devir kararı gerçek panelle elle denemeye bağlı (copsdev).
/// Bütün `Hooks` adımları Rust'ta var (`stage_dumps` Dilim 12; `raw_to_remote`/`upload_files`/tgz budama 13; `ingest_remote_archives` 14;
/// `remote_pull` 15; gerçek panel aktarımı copsd `chat_hooks`, `07908ea0`), ama `PanelTransport` yalnız sahte sunucuda sınandı. Bağ kurulamazsa
/// ya da bir adım `Unsupported` verirse Python kapalıyken Rust yedek almaz (sessiz kayıp), bu yüzden READY'ye girmez (`docs/rs-periodic.md`
/// Dilim 16). Yürütücü yine de [`exec_chat_backup`] ile doğrudan çağrılıp sınanabilir.
pub const CHAT_BACKUP: &str = "chat_backup";
pub const WIRED_NOT_READY: [&str; 1] = [CHAT_BACKUP];

/// Hafif işler Python `periodic_light.lock`, ağır işler (`memory_prv`, `disk_clean`, `chat_backup`) `periodic.lock` kullanır:
/// aynı sınıftaki Python işiyle çift koşu olmasın.
fn is_light(job: &str) -> bool {
    crate::config::defaults().light.iter().any(|j| j == job)
}

/// Sağlayıcı adı -> model kimlikleri.
pub type ModelFetch = Box<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// Dış bağımlılığı olan işlerin gerçek bağları (copsd/CLI verir; `cops-providers`/HTTP bağımlılığı bu crate'e girmesin).
/// Bağı olmayan iş koşmaz (`NotReady`): sessizce boş koşmaktansa görünür hata.
#[derive(Default)]
pub struct Hooks {
    /// Sağlayıcı adı -> model kimlikleri (Python `provider.model_choices()`); boş = sağlayıcı yanıt vermedi.
    pub model_fetch: Option<ModelFetch>,
    /// Adres yoklayıcı ve adres kuralı (`cops-hosts`).
    pub host_probe: Option<crate::host_probe::HostProbeHooks>,
    /// Kullanım okuyucuları (`cops-providers`/`cops-ep-session`) ve yalıtım dizini.
    pub usage: Option<crate::usage_refresh::UsageHooks>,
    /// `memory_prv` + `disk_clean` bağı (gerçek ev/`/tmp`/`/proc`/süreç kapıları). `None` = iş koşmaz (`NotReady`).
    pub heavy: Option<HeavyHooks>,
    /// `chat_backup` bağı ([`WIRED_NOT_READY`]).
    pub chat_backup: Option<ChatHooks>,
}

/// `memory_prv` ve `disk_clean` bağları. Bütün kökler verilir (testte geçici dizinler; gerçek bağ [`HeavyHooks::system`]).
pub struct HeavyHooks {
    /// `~` (roster.tsv, `~/.<ad>-docs.git`, cargo kökleri).
    pub home: std::path::PathBuf,
    /// `disk_clean` scratchpad kökü `<tmp_root>/claude-<uid>`.
    pub tmp_root: std::path::PathBuf,
    pub proc_root: std::path::PathBuf,
    pub uid: u32,
    pub memory_sys: Box<dyn crate::memory_prv::Sys + Send + Sync>,
    pub disk_sys: Box<dyn crate::disk_clean::Sys + Send + Sync>,
    pub disk_pct: Box<dyn Fn() -> Option<i64> + Send + Sync>,
}

impl HeavyHooks {
    /// Gerçek makine: ev, `/tmp`, `/proc`, gerçek uid, `RealSys`, `statvfs("/")`.
    pub fn system(home: &std::path::Path) -> Self {
        HeavyHooks {
            home: home.to_path_buf(),
            tmp_root: "/tmp".into(),
            proc_root: "/proc".into(),
            uid: crate::disk_clean::real_uid(),
            memory_sys: Box::new(crate::memory_prv::RealSys),
            disk_sys: Box::new(crate::disk_clean::RealSys),
            disk_pct: Box::new(crate::disk_clean::real_disk_pct),
        }
    }
}

/// `chat_backup` bağı: `Env`in dışarıdan gelen kısmı + `Sys` + ağ/arşiv/döküm kancaları.
pub struct ChatHooks {
    pub home: String,
    pub repo_dir: String,
    pub hostname: String,
    pub sys: Box<dyn crate::chat_backup_run::Sys + Send + Sync>,
    pub hooks: Box<dyn crate::chat_backup_run::Hooks + Send + Sync>,
}

impl ChatHooks {
    /// Gerçek makine: `RealSys` (ortam miras) + `LocalDump` (yerel `stage_dumps` Rust'ta; uzak adımlar `Unsupported`: `raw_remote`/uzak arşiv varken iş Rust'ta koşmaz).
    pub fn system(home: &str, repo_dir: &str) -> Self {
        ChatHooks {
            home: home.into(),
            repo_dir: repo_dir.into(),
            hostname: system_hostname(),
            sys: Box::new(crate::chat_backup_run::RealSys::default()),
            hooks: Box::new(crate::chat_dump::LocalDump::for_home(home)),
        }
    }
}

/// Python `socket.gethostname()`.
pub fn system_hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: tampon 256 bayt; `gethostname` en çok `len` bayt yazar.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return String::new();
    }
    let n = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..n]).into_owned()
}
pub const NOTIFY_COOLDOWN_S: f64 = 6.0 * 3600.0;

#[derive(Debug, PartialEq)]
pub struct JobResult {
    pub ok: bool,
    pub msg: String,
    pub applied: bool,
}

#[derive(Debug, PartialEq)]
pub enum ExecError {
    NotReady(String),
    NotOwned,
    Busy,
    /// Rust'ın bilmediği/Python'un farklı davranacağı kenar: HİÇBİR şey yazılmadı, durum/kayıt değişmedi (Python'a bırakılır).
    Unsupported(String),
    Io(String),
}
impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecError::NotReady(j) => write!(f, "{j}: Rust yürütücüsü yok"),
            ExecError::NotOwned => write!(f, "iş Rust'ta değil (önce `cops periodic handover`)"),
            ExecError::Busy => write!(f, "başka bir süreçte periyodik iş çalışıyor (flock)"),
            ExecError::Unsupported(j) => write!(
                f,
                "{j}: Rust bu kenarı bilmiyor, hiçbir şey yazılmadı (Python'a bırakıldı)"
            ),
            ExecError::Io(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for ExecError {}

/// Python `_acquire_proc_lock(light=True)`: `<dizin>/periodic_light.lock` üzerinde `LOCK_EX|LOCK_NB`. Dosya kapanınca düşer.
fn proc_lock(dir: &StateDir, light: bool) -> Result<std::fs::File, ExecError> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = dir.join(if light {
        "periodic_light.lock"
    } else {
        "periodic.lock"
    });
    cops_state::paths::guard_write(&p);
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&p)
        .map_err(|e| ExecError::Io(e.to_string()))?;
    // SAFETY: geçerli fd.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(ExecError::Busy);
    }
    Ok(f)
}

/// Python `_save_job_state`: yalnız bu işin girdisini taze dosyaya işler.
fn mirror_state_json(dir: &StateDir, job: &str, entry: &Map) -> Result<(), String> {
    let path = dir.join("periodic_state.json");
    let _l =
        FileLock::exclusive(&dir.join("periodic_state.json.lock")).map_err(|e| e.to_string())?;
    let mut cur =
        crate::state_json(dir).map_err(|_| "periodic_state.json okunamadı".to_string())?;
    cur.insert(job.to_string(), Json::Object(entry.clone()));
    atomic_write_json(&path, &Json::Object(cur), Some(0o600)).map_err(|e| e.to_string())
}

fn push_metrics(dir: &StateDir, job: &str, ms: f64, ok: bool, ts: f64) {
    let Ok(db) = cops_metrics::Store::open(&dir.join("metrics.db")) else {
        return;
    };
    let mk = |key: &str, unit: &str, value: f64| cops_metrics::Point {
        name: format!("job.{job}"),
        key: key.into(),
        owner: String::new(),
        unit: unit.into(),
        ts,
        value,
        meta: None,
    };
    let _ = db.insert(&[
        mk("ms", "ms", (ms * 10.0).round() / 10.0),
        mk("ok", "bool", f64::from(u8::from(ok))),
    ]);
}

/// Gerçek bağımlılıklarla tek koşu (canlı makine). `apply=false`: plan, hiçbir şey yazılmaz.
pub fn run_job(
    dir: &StateDir,
    state: &State,
    job: &str,
    apply: bool,
) -> Result<JobResult, ExecError> {
    run_job_with(dir, state, job, apply, None)
}

/// `sock_dir`: yardımcı tmux soket dizinini geçersiz kılar (testler gerçek `/tmp/tmux-<uid>`a dokunmasın).
pub fn run_job_with(
    dir: &StateDir,
    state: &State,
    job: &str,
    apply: bool,
    sock_dir: Option<std::path::PathBuf>,
) -> Result<JobResult, ExecError> {
    run_job_hooks(dir, state, job, apply, sock_dir, &Hooks::default())
}

/// [`run_job_with`] + gerçek bağlar.
pub fn run_job_hooks(
    dir: &StateDir,
    state: &State,
    job: &str,
    apply: bool,
    sock_dir: Option<std::path::PathBuf>,
    hooks: &Hooks,
) -> Result<JobResult, ExecError> {
    if !READY.contains(&job) {
        return Err(ExecError::NotReady(job.into()));
    }
    let owners = state.owners().map_err(|e| ExecError::Io(e.to_string()))?;
    if !owners.contains_key(job) {
        return Err(ExecError::NotOwned);
    }
    let _lock = proc_lock(dir, is_light(job))?;
    let now = cops_state::now();
    let mut st = state
        .get(job)
        .map_err(|e| ExecError::Io(e.to_string()))?
        .unwrap_or_default();
    if apply {
        st.insert("last_start".into(), Json::Float(now));
    }
    let not_ready = |what: &str| ExecError::NotReady(format!("{job}: {what} bağı yok"));
    let res = match job {
        crate::model_watch::NAME => {
            let fetch = hooks
                .model_fetch
                .as_ref()
                .ok_or_else(|| not_ready("sağlayıcı"))?;
            crate::model_watch::exec(dir, fetch.as_ref(), apply, now)
        }
        crate::host_probe::NAME => {
            let h = hooks
                .host_probe
                .as_ref()
                .ok_or_else(|| not_ready("host yoklama"))?;
            crate::host_probe::exec(dir, h, apply, now)
        }
        crate::usage_refresh::NAME => {
            let h = hooks
                .usage
                .as_ref()
                .ok_or_else(|| not_ready("kullanım okuma"))?;
            crate::usage_refresh::exec(dir, h, apply)
        }
        crate::memory_prv::NAME => {
            let h = hooks
                .heavy
                .as_ref()
                .ok_or_else(|| not_ready("memory_prv"))?;
            exec_memory_prv(dir, h, apply)?
        }
        crate::disk_clean::NAME => {
            let h = hooks
                .heavy
                .as_ref()
                .ok_or_else(|| not_ready("disk_clean"))?;
            let cfg = job_cfg(dir, &owners, job)?;
            exec_disk_clean(dir, h, &cfg, &mut st, apply, now)?
        }
        _ => exec_orphan(dir, &mut st, apply, now, sock_dir)?,
    };
    if apply {
        let end = cops_state::now();
        st.insert("last_end".into(), Json::Float(end));
        st.insert("last_ok".into(), Json::Bool(res.ok));
        let streak = if res.ok {
            0
        } else {
            st.get("fail_streak").and_then(Json::as_i64).unwrap_or(0) + 1
        };
        st.insert("fail_streak".into(), Json::Int(streak));
        st.insert(
            "last_msg".into(),
            Json::Str(res.msg.chars().take(300).collect()),
        );
        notify_failure(dir, job, &res, &mut st, end);
        state
            .put(job, &st)
            .map_err(|e| ExecError::Io(e.to_string()))?;
        mirror_state_json(dir, job, &st).map_err(ExecError::Io)?;
        push_metrics(dir, job, (end - now) * 1000.0, res.ok, end);
    }
    Ok(res)
}

/// Python `load_config()[job]` + `_name` (periodic.json + varsayılanlar + Rust sahip kaydı).
fn job_cfg(dir: &StateDir, owners: &crate::config::Owners, job: &str) -> Result<Json, ExecError> {
    let raw = crate::handover::read_raw(dir).map_err(|e| ExecError::Io(e.to_string()))?;
    let mut cfg = crate::config::load_config(&raw, owners)
        .get(job)
        .cloned()
        .ok_or_else(|| ExecError::Io(format!("{job}: iş ayarı yok")))?;
    cfg.insert("_name".into(), Json::Str(job.into()));
    Ok(Json::Object(cfg))
}

fn unsupported(job: &str) -> ExecError {
    ExecError::Unsupported(job.into())
}

/// `memory_prv`: Python `run_memory_prv`. İşaretler `settings.json` `memory_prv_public` (yok = boş). Okunamayan/tanınmayan ayar `Unsupported`.
fn exec_memory_prv(dir: &StateDir, h: &HeavyHooks, apply: bool) -> Result<JobResult, ExecError> {
    let marks = match std::fs::read_to_string(dir.join("settings.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(_) => return Err(unsupported(crate::memory_prv::NAME)),
        Ok(t) if t.trim().is_empty() => Default::default(),
        Ok(t) => {
            let doc = Json::parse(&t).map_err(|_| unsupported(crate::memory_prv::NAME))?;
            let raw = match &doc {
                Json::Object(m) => m.get("memory_prv_public"),
                _ => None,
            };
            crate::memory_prv::marks_from_json(raw)
                .map_err(|_| unsupported(crate::memory_prv::NAME))?
        }
    };
    let cx = crate::memory_prv::Ctx {
        sys: &*h.memory_sys,
        home: h.home.clone(),
    };
    let r = crate::memory_prv::run_memory_prv(&cx, apply, &marks)
        .map_err(|_| unsupported(crate::memory_prv::NAME))?;
    Ok(JobResult {
        ok: r.ok,
        msg: r.msg,
        applied: r.applied,
    })
}

fn result_of(j: &Json, apply: bool) -> JobResult {
    let ok = j.get("ok").is_some_and(Json::truthy);
    let msg = match j.get("msg") {
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    };
    let applied = match j.get("applied") {
        Some(Json::Bool(b)) => *b,
        _ => apply,
    };
    JobResult { ok, msg, applied }
}

/// `disk_clean`: Python `run_disk_clean`; `st` (bu işin girdisi) `detail` ile YERİNDE güncellenir. Günlük `<durum dizini>/disk_cleanup.jsonl`.
fn exec_disk_clean(
    dir: &StateDir,
    h: &HeavyHooks,
    cfg: &Json,
    st: &mut Map,
    apply: bool,
    now: f64,
) -> Result<JobResult, ExecError> {
    // canlı oturum taraması aynı ev ve `/proc` köklerini kullanır (testte geçici dizinler)
    let mut scan = cops_procscan::Config::for_dirs(&h.home, dir.root());
    scan.proc_root.clone_from(&h.proc_root);
    let live = || crate::disk_clean::live_session_ids(&scan);
    let ctx = crate::disk_clean::Ctx {
        sys: &*h.disk_sys,
        home: h.home.clone(),
        tmp_root: h.tmp_root.clone(),
        proc_root: h.proc_root.clone(),
        uid: h.uid,
        log: Some(dir.join("disk_cleanup.jsonl")),
        disk_pct: &*h.disk_pct,
        compilers: None,
        held: None,
        stamp: None,
        live: &live,
    };
    let name = crate::disk_clean::NAME;
    let mut slot = Map::new();
    slot.insert(name.into(), Json::Object(st.clone()));
    let mut state = Json::Object(slot);
    let out = crate::disk_clean::run_disk_clean(&ctx, cfg, apply, now, &mut state)
        .map_err(|_| unsupported(name))?;
    if let Json::Object(m) = state {
        if let Some(Json::Object(e)) = m.get(name) {
            *st = e.clone();
        }
    }
    Ok(result_of(&out, apply))
}

/// `chat_backup` (READY DEĞİL, bkz. [`WIRED_NOT_READY`]): Python `run_chat_backup` + `run_job`un manifest sarmalı. Manifest `periodic_manifest.json`dan
/// okunur (durum girdisinde manifest varsa o öncelikli), başarılı uygulamada geri yazılır ve `st`den ayrılır (Python `_split_manifest`).
/// `Unsupported`: HİÇBİR şey yazılmaz (manifest/durum/repo değişmez), çağıran işi Python'a bırakır.
pub fn exec_chat_backup(
    dir: &StateDir,
    h: &ChatHooks,
    cfg: &Json,
    st: &mut Map,
    apply: bool,
) -> Result<JobResult, ExecError> {
    let mpath = dir.join("periodic_manifest.json");
    let mut entry = st.clone();
    let has_manifest = entry.get("manifest").is_some_and(Json::truthy);
    if !has_manifest {
        match std::fs::read_to_string(&mpath) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Ok(manifest_unreadable(&mpath)),
            Ok(t) => match Json::parse(&t) {
                Ok(m @ Json::Object(_)) => {
                    entry.insert("manifest".into(), m);
                }
                _ => return Ok(manifest_unreadable(&mpath)),
            },
        }
    }
    let root = dir.root().to_string_lossy().into_owned();
    let env = crate::chat_backup::Env {
        home: h.home.clone(),
        claudeops_dir: root.clone(),
        repo_dir: h.repo_dir.clone(),
        hostname: h.hostname.clone(),
        // Python `_steward_review_sources`: reviewer, default (STEWARD_DIR/stewards/<sid>/reviews, default = STEWARD_DIR/reviews).
        steward_reviews: vec![
            format!("{root}/steward/stewards/reviewer/reviews"),
            format!("{root}/steward/reviews"),
        ],
    };
    let ctx = crate::chat_backup_run::Ctx {
        sys: &*h.sys,
        hooks: &*h.hooks,
        env: &env,
    };
    let mut slot = Map::new();
    slot.insert(CHAT_BACKUP.into(), Json::Object(entry));
    let mut state = Json::Object(slot);
    let out = crate::chat_backup_run::run_chat_backup(&ctx, cfg, apply, &mut state)
        .map_err(|_| unsupported(CHAT_BACKUP))?;
    let mut res = result_of(&out, apply);
    if let Json::Object(mut m) = state {
        if let Some(Json::Object(mut e)) = m.shift_remove(CHAT_BACKUP) {
            if apply {
                if let Some(man) = e.get("manifest").cloned() {
                    // ASCII kaçışlı (Python `json.dumps` varsayılanı).
                    let text = ascii_escaped(&man.to_indented());
                    match atomic_write_text(&mpath, &text, Some(0o600)) {
                        Ok(()) => {
                            e.shift_remove("manifest");
                        }
                        Err(err) => {
                            // Python: yazılamazsa manifest girdide kalır (kaybolmasın).
                            res.msg = format!("{} | manifest yazılamadı: {err}", res.msg);
                        }
                    }
                }
            } else {
                e.shift_remove("manifest");
            }
            *st = e;
        }
    }
    Ok(res)
}

/// `ensure_ascii=False` JSON metnini `ensure_ascii=True` biçimine çevirir (ASCII dışı ve DEL yalnız dize içinde olabilir).
fn ascii_escaped(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c < '\u{7f}' {
            out.push(c);
        } else {
            for u in c.encode_utf16(&mut [0u16; 2]).iter() {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

/// `chat_backup` KURU koşu (Dilim 17 madde 3): `apply` SABİT `false`, bu yoldan uygulama erişilemez. Devir/READY gerekmez (iş Rust'a devredilmemiştir),
/// hiçbir şey yazılmaz: durum girdisi, manifest, depo, aynalar değişmez (`exec_chat_backup` `apply=false`ta `st`yi yalnız bellekte tutar). Yalnız
/// `Unsupported` sayacı (`State::note_unsupported`, Dilim 16 (a)) ve Python ile aynı plan iletisi.
pub fn chat_backup_dry(
    dir: &StateDir,
    state: &State,
    h: &ChatHooks,
) -> Result<JobResult, ExecError> {
    let owners = state.owners().map_err(|e| ExecError::Io(e.to_string()))?;
    let cfg = job_cfg(dir, &owners, CHAT_BACKUP)?;
    let mut st = state
        .get(CHAT_BACKUP)
        .map_err(|e| ExecError::Io(e.to_string()))?
        .unwrap_or_default();
    let r = exec_chat_backup(dir, h, &cfg, &mut st, false);
    if let Err(ExecError::Unsupported(j)) = &r {
        let n = state
            .note_unsupported(j, cops_state::now(), &r.as_ref().unwrap_err().to_string())
            .map_err(|e| ExecError::Io(e.to_string()))?;
        return Err(ExecError::Unsupported(format!("{j} (tekrar {n})")));
    }
    r
}

fn manifest_unreadable(p: &std::path::Path) -> JobResult {
    JobResult {
        ok: false,
        msg: format!("manifest okunamadı, yedek koşmadı: {}", p.display()),
        applied: false,
    }
}

fn notify_failure(dir: &StateDir, job: &str, res: &JobResult, st: &mut Map, now: f64) {
    if res.ok {
        st.shift_remove("last_notify");
        return;
    }
    let last = st.get("last_notify").and_then(Json::as_f64).unwrap_or(0.0);
    if now - last < NOTIFY_COOLDOWN_S {
        return;
    }
    let text: String = res.msg.chars().take(200).collect();
    if crate::notify::notify_phone(
        dir.root(),
        &format!("periodic {job}: HATA {text}"),
        "claudeops periyodik",
    ) {
        st.insert("last_notify".into(), Json::Float(now));
    }
}

fn pane_pids() -> HashSet<u32> {
    let o = std::process::Command::new("tmux")
        .args(["-L", "cops", "list-panes", "-a", "-F", "#{pane_pid}"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match o {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect(),
        Err(_) => HashSet::new(),
    }
}

fn exec_orphan(
    dir: &StateDir,
    st: &mut Map,
    apply: bool,
    now: f64,
    sock_override: Option<std::path::PathBuf>,
) -> Result<JobResult, ExecError> {
    let home = cops_state::paths::home_env()
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .ok_or_else(|| ExecError::Io("HOME yok".into()))?;
    let cfg = cops_procscan::Config::for_dirs(&home, dir.root());
    let known: HashSet<u32> = cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip)
        .sessions
        .iter()
        .map(|s| s.pid)
        .collect();
    let panes = pane_pids();
    let sock_dir = sock_override.unwrap_or_else(|| orphan::sock_dir_default(cfg.uid));
    let tmpdir = sock_dir
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    let mut probe = |n: &str| tmux_probe(&tmpdir, n);
    let sd = sock_dir.clone();
    let mut kill = |n: &str| orphan::kill_server_cmd(&sd, n);
    let root = dir.root().to_path_buf();
    let mut notify = |t: &str, ti: &str| crate::notify::notify_phone(&root, t, ti);
    let mut d = Deps {
        cfg: &cfg,
        known_pids: &known,
        panes: &panes,
        own_pid: std::process::id(),
        now,
        sock_dir,
        probe: &mut probe,
        kill_server: &mut kill,
        notify: &mut notify,
    };
    let r = orphan::run(&mut d, st, apply);
    Ok(JobResult {
        ok: r.ok,
        msg: r.msg,
        applied: r.applied,
    })
}

/// Zamanı gelen devredilmiş işleri koşturur; koşanların adları. Devir yoksa hiçbir şey yapmaz.
pub fn tick(dir: &StateDir, state: &State, now: f64) -> Vec<String> {
    tick_with(dir, state, now, &Hooks::default())
}

/// [`tick`] + gerçek bağlar.
pub fn tick_with(dir: &StateDir, state: &State, now: f64, hooks: &Hooks) -> Vec<String> {
    let env = Env {
        disk_used_pct: disk_used_pct(),
    };
    let mut ran = Vec::new();
    let Ok(owners) = state.owners() else {
        return ran;
    };
    for job in owners.keys() {
        if !READY.contains(&job.as_str()) {
            continue;
        }
        if rust_due(dir, state, job, now, &env).unwrap_or(false)
            && run_job_hooks(dir, state, job, true, None, hooks).is_ok()
        {
            ran.push(job.clone());
        }
    }
    ran
}
