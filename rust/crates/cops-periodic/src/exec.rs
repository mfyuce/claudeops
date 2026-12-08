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
use cops_state::fsutil::{atomic_write_json, FileLock};
use cops_state::json::{Json, Map};
use cops_state::StateDir;
use std::collections::HashSet;
use std::os::fd::AsRawFd;

/// Rust yürütücüsü olan işler. Devir yalnız bunlara izin verir (yürütücüsüz iş devredilirse HİÇ koşmaz).
pub const READY: [&str; 4] = [
    orphan::NAME,
    crate::model_watch::NAME,
    crate::host_probe::NAME,
    crate::usage_refresh::NAME,
];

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
    Io(String),
}
impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecError::NotReady(j) => write!(f, "{j}: Rust yürütücüsü yok"),
            ExecError::NotOwned => write!(f, "iş Rust'ta değil (önce `cops periodic handover`)"),
            ExecError::Busy => write!(f, "başka bir süreçte periyodik iş çalışıyor (flock)"),
            ExecError::Io(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for ExecError {}

/// Python `_acquire_proc_lock(light=True)`: `<dizin>/periodic_light.lock` üzerinde `LOCK_EX|LOCK_NB`. Dosya kapanınca düşer.
fn proc_lock(dir: &StateDir) -> Result<std::fs::File, ExecError> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = dir.join("periodic_light.lock");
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
    let _lock = proc_lock(dir)?;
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
