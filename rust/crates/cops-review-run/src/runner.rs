//! D4: koşu yürütücüsü (Python `web_review.py` `run_job` 1489, `_execute` 1111, `cancel_key` 461, `_terminate` 444).
//!
//! Python koşu başına 4 iş parçacığı (`review-<key>`, `-hb-`, `-follow-{out,err}-`) açar; burada koşu başına TEK `std::thread` ve
//! 0,2 sn adımlı tek döngü (kalp atışı + dosya izleme + çıkış/zaman aşımı/iptal) vardır. Yalnız BAĞIMSIZ kip (Python'un
//! `detached` yolu: `/bin/sh -c _DETACH_SH`, çıktı `<ts>.stdout/.stderr`, çıkış kodu `<ts>.rc`) uygulanır; eski boru yolu YOK.
//! Uzak kol (D9): `ReviewSettings::remote_driver` sürücü verirse `run_remote` (`RemoteReviewProc.communicate`), sonuç `finish` ile ORTAK. Süreç sinyali yalnız kendi `setsid` grubumuza gider. Anahtar KAPALI: bu modül hiçbir yola bağlı değil.
use crate::adopt::{adoptable, recover_restart_report, AdoptedProc, Saved};
use crate::argv::clean_env;
use crate::argv::mask_jail;
use crate::env::{ReviewEnv, ReviewSettings, SIGKILL, SIGTERM};
use crate::evren_scale::EvrenScale;
use crate::fsx::{self, Utf8Stream};
use crate::iolog::{Clock, IoLog};
use crate::job::{plan_job_argv, BudgetCfg, JobCfg, JobHost, JobInput, UcliProbe};
use crate::lesson::write_lesson;
use crate::outcome::{local_minute, outcome, timeout_secs, Lesson, OutcomeIn};
use crate::redact_guard::redaction_matches_python;
use crate::remote::proc::default_report_ok;
use crate::remote::{CommOutcome, RemoteReviewDriver, RemoteReviewProc};
use crate::secret::{EnvPairs, Secret};
use crate::selfverify::SvState;
use crate::slots::{slots_for, SlotConfig, SlotTable};
use crate::text::{
    claude_usage_event, derive_text, extract_text, io_path_for, partial_turn_text, read_text,
    remove_streams, stream_paths, tail, usage_line, write_error_log, write_report,
};
use cops_review_core::paths::{draft_path, effort_for, finding_paths, partial_path, review_path};
use cops_review_core::planner::pair_key;
use cops_review_core::py;
use cops_review_core::store::ReviewStore;
use cops_review_core::targets::{claude_is_subscription, ReviewConfig, ReviewTarget, UCLI_MODES};
use cops_state::fsutil::atomic_write_text;
use cops_state::json::{Json, Map};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// `steward.Config`in koşucunun okuduğu alanları (Python `getattr(cfg, ad, varsayılan)` varsayılanları `Default`ta).
#[derive(Debug, Clone, PartialEq)]
pub struct RunCfg {
    pub review: ReviewConfig,
    pub budget: BudgetCfg,
    pub review_agy_allow: String,
    pub review_agy_jail: bool,
    pub review_slots: String,
    /// Python `getattr` yedeği "off" (`steward.Config` varsayılanı "on": çağıran açıkça verir).
    pub review_evren_autoscale: String,
}

impl Default for RunCfg {
    fn default() -> Self {
        RunCfg {
            review: ReviewConfig::default(),
            budget: BudgetCfg::default(),
            review_agy_allow: String::new(),
            review_agy_jail: true,
            review_slots: String::new(),
            review_evren_autoscale: "off".into(),
        }
    }
}

impl RunCfg {
    pub fn job_cfg(&self) -> JobCfg {
        JobCfg {
            budget: self.budget.clone(),
            review_claude_effort: self.review.review_claude_effort.clone(),
            review_codex_effort: self.review.review_codex_effort.clone(),
            review_copilot_effort: self.review.review_copilot_effort.clone(),
            claude_is_subscription: claude_is_subscription(&self.review),
            review_agy_allow: self.review_agy_allow.clone(),
            review_agy_jail: self.review_agy_jail,
        }
    }
}

pub struct RunOpts<'a> {
    pub project: &'a str,
    pub cwd: &'a str,
    pub target: &'a ReviewTarget,
    pub lang: &'a str,
    pub manual: bool,
}

/// `run_job` dönüşü (`{"ok", "busy", "error", "key", "file", "argv", "thread"}`). `deferred`: Rust bu koşuyu SÜRDÜRMEZ
/// (uzak kol D9, belirsiz Unicode maskeleme): durum belgelerine dokunulmadı, çağıran Python yoluna bırakır.
#[derive(Debug, Default)]
pub struct RunResult {
    pub ok: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub deferred: Option<String>,
    pub key: String,
    pub file: String,
    pub argv: Vec<String>,
    pub handle: Option<std::thread::JoinHandle<()>>,
}

/// `recover_on_start` sonucu.
#[derive(Debug, Default)]
pub struct Recovered {
    /// `partial` yapılan çift sayısı (Python dönüş değeri).
    pub partial: usize,
    /// Sahiplenilen çiftler (izleyici iş parçacığı çalışıyor).
    pub adopted: Vec<String>,
    /// Maskeleme Python'dan ayrışabileceği için `running` BIRAKILAN çiftler (Python sahiplenir).
    pub deferred: Vec<String>,
    pub handles: Vec<JoinHandle<()>>,
}

/// `_Job`: iptal edilebilir koşu kaydı.
pub struct Job {
    pub key: String,
    pub sid: String,
    pub prompt: String,
    pub locked: bool,
    pub manual: bool,
    cancelled: AtomicBool,
    /// Çalışan çocuğun pid'i (= pgid); `None` = henüz açılmadı YA DA biçildi (sinyal gitmez, pid yeniden kullanılamaz).
    pid: Mutex<Option<u32>>,
    /// D9: uzak koşunun sahte süreci (`job.proc` uzak karşılığı); `None` = yerel koşu YA DA uzak süreç henüz kurulmadı.
    /// İptal `abort()` çağırır (pid yok: `killpg` dokunmaz).
    remote: Mutex<Option<Arc<RemoteReviewProc>>>,
}

impl Job {
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Fail {
    Err(String),
    Defer(String),
}

impl From<String> for Fail {
    fn from(s: String) -> Self {
        Fail::Err(s)
    }
}

/// `run_job` hazırlık sonucu.
struct Built {
    argv: Vec<String>,
    env: EnvPairs,
    path: String,
    agy_log_dir: String,
    /// `JobArgv::jail_home` (boş = kafes yok).
    jail_home: String,
    prompt: String,
    /// Koşu klasörü: yerel koşuda çağıranın verdiği; uzak koşuda sürücünün uzak klasörü (Python `cwd = rdrv.cwd()`).
    cwd: String,
    /// D9: uzak koşu (yerel süreç, anahtar, taslak dosyası YOK).
    remote: Option<RemoteRun>,
}

/// Uzak koşu girdisi: sürücü + `effort` (`target.effort or cfg.review_evren_effort or "medium"`).
struct RemoteRun {
    drv: Arc<RemoteReviewDriver>,
    effort: String,
}

struct ExecIn {
    project: String,
    target: ReviewTarget,
    argv: Vec<String>,
    env: EnvPairs,
    cwd: String,
    path: String,
    started: f64,
    agy_log_dir: String,
    jail_home: String,
    timeout_minutes: f64,
    remote: Option<RemoteRun>,
}

/// `run_with`/`run_remote` çıktısı: sonuç yazımının (`finish`) girdisi.
struct Done {
    out: String,
    err: String,
    rc: Rc,
    timed_out: bool,
    /// Akış izleyicisi Python'dan ayrışabilir metin gördü (yalnız yerel).
    diverged: bool,
    agy_before: BTreeSet<String>,
    /// Bağımsız kip: `<ts>.stdout|.stderr|.rc` dosyaları sonuçtan sonra silinir (uzak koşuda yok).
    detached: bool,
}

enum Ending {
    Finished,
    /// `Runner::abandon_all` (servis kapanışı): sonuç YAZILMADI, süreç ÖLDÜRÜLMEDİ, kayıt `running` kalır; sonraki açılış
    /// `recover_on_start` ile sahiplenir. Taşınan `Child` (varsa) `Runner::orphans`a girer (zombi biçilsin).
    Abandoned(Option<Child>),
    /// Çıktı Rust maskelemesinin Python'dan ayrışabileceği metin içeriyor: sonuç YAZILMADI, kayıt `running` + akış dosyaları
    /// yerinde kalır (Python `recover_on_start` sahiplenir).
    LeftToPython(String),
}

pub struct Runner {
    pub(crate) env: Arc<dyn ReviewEnv>,
    pub(crate) store: Arc<ReviewStore>,
    pub(crate) sid: String,
    slots: Arc<SlotTable>,
    scale: EvrenScale,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    /// `_REVIEW_LOCK`: tek iş kipinde süreç geneli koşu kilidi.
    review_lock: AtomicBool,
    /// D5: servis kapanışı (`abandon_all`): koşu döngüleri sonuç yazmadan çıkar, süreçler ÖLDÜRÜLMEZ.
    abandon: AtomicBool,
    orphans: Mutex<Vec<Child>>,
    /// D5: self doğrulama iş parçacığı kaydı (`_SELF_VERIFY`, `_SELF_VERIFY_RESERVED`).
    pub(crate) sv: Mutex<SvState>,
}

/// `UcliProbe` bağdaştırıcısı (ikili başına bayrak desteği + effort).
pub(crate) struct Probe<'a> {
    pub(crate) s: &'a dyn ReviewSettings,
    pub(crate) bin: &'a str,
}

impl UcliProbe for Probe<'_> {
    fn supports(&self, flag: &str) -> bool {
        self.s.supports_flag(self.bin, flag)
    }
    fn reasoning_effort(&self, model: &str, level: &str) -> Option<String> {
        self.s.reasoning_effort(model, level)
    }
}

/// `_tail(s)`: maskele + son 300 karakter.
fn tail_msg(s: &str) -> String {
    tail(s, &[])
}

fn fields(v: Vec<(&str, Json)>) -> Map {
    v.into_iter().map(|(k, j)| (k.to_string(), j)).collect()
}

/// Süreç türü: kendi başlattığımız çocuk ya da restart'tan önce başlamış (sahiplenilen) süreç.
enum Proc {
    Own(Child),
    Adopted(AdoptedProc),
}

/// Çıkış kodu (`None` = hiç kod yok).
type Rc = Option<i64>;

fn exit_code(st: &ExitStatus) -> Option<i64> {
    st.code()
        .map(i64::from)
        .or_else(|| st.signal().map(|s| -i64::from(s)))
}

fn root_str(store: &ReviewStore) -> String {
    store.paths.root.to_string_lossy().into_owned()
}

impl Runner {
    pub fn new(env: Arc<dyn ReviewEnv>, store: Arc<ReviewStore>, sid: &str) -> Arc<Runner> {
        Runner::with_slots(env, store, sid, Arc::new(SlotTable::new()))
    }

    /// Python `_ACTIVE` süreç geneli (kimlikler arası) tek tablodur: birden çok reviewer kimliği AYNI `slots` ile kurulursa
    /// yuva sayımı, proje çakışması ve `claude=0` kuralı kimlikler arası tutarlı kalır.
    pub fn with_slots(
        env: Arc<dyn ReviewEnv>,
        store: Arc<ReviewStore>,
        sid: &str,
        slots: Arc<SlotTable>,
    ) -> Arc<Runner> {
        Arc::new(Runner {
            env,
            store,
            sid: sid.to_string(),
            slots,
            scale: EvrenScale::new(),
            jobs: Mutex::new(HashMap::new()),
            review_lock: AtomicBool::new(false),
            abandon: AtomicBool::new(false),
            orphans: Mutex::new(Vec::new()),
            sv: Mutex::new(SvState::default()),
        })
    }

    pub fn slots(&self) -> &SlotTable {
        &self.slots
    }

    pub fn scale(&self) -> &EvrenScale {
        &self.scale
    }

    /// `running_keys()`.
    pub fn running_keys(&self) -> Vec<String> {
        let mut v: Vec<String> = lock(&self.jobs).keys().cloned().collect();
        v.sort();
        v
    }

    /// `running_keys(sid)` + iş kaydının `manual` bayrağı (D7 tick: "havuzda yok" iptalinden elle koşu muaf). Anahtara göre sıralı.
    pub fn running_jobs(&self, sid: &str) -> Vec<(String, bool)> {
        let mut v: Vec<(String, bool)> = lock(&self.jobs)
            .iter()
            .filter(|(_, j)| sid.is_empty() || j.sid == sid)
            .map(|(k, j)| (k.clone(), j.manual))
            .collect();
        v.sort();
        v
    }

    /// `busy_keys()`: çalışan ya da başlamakta olan tüm işler (iş kayıtları + yuva kayıtları).
    pub fn busy_keys(&self) -> Vec<String> {
        self.slots.busy_keys(&self.running_keys())
    }

    /// `_REVIEW_LOCK.acquire(blocking=False)`: uzak yetim süpürücüsü (`remote::ops`) tek iş kipi kilidine yarışmaz.
    pub fn try_review_lock(&self) -> bool {
        self.review_lock
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// `_REVIEW_LOCK.release()` ([`Runner::try_review_lock`] ile alınan kilidi bırakır).
    pub fn unlock_review(&self) {
        self.review_lock.store(false, Ordering::SeqCst);
    }

    /// `_REVIEW_LOCK.locked()`.
    pub fn review_locked(&self) -> bool {
        self.review_lock.load(Ordering::SeqCst)
    }

    fn update_pair(&self, project: &str, target: &ReviewTarget, f: Map) -> Result<(), String> {
        self.store
            .update_pair(project, target, f)
            .map(drop)
            .map_err(|e| e.to_string())
    }

    /// `cancel_key`: işi iptal işaretler; süreç açıksa grubuna SIGTERM (SIGKILL yükseltmesi koşu döngüsünde).
    pub fn cancel_key(&self, key: &str) -> bool {
        let job = lock(&self.jobs).get(key).cloned();
        let Some(job) = job else {
            return false;
        };
        job.cancelled.store(true, Ordering::SeqCst);
        // `None`: süreç henüz oluşmadı (açılır açılmaz `execute` öldürür) ya da biçildi (sinyal yok).
        if let Some(pid) = *lock(&job.pid) {
            self.env.killpg(pid, SIGTERM);
        }
        // Uzak koşu: gerçek süreç yok, uzak oturumu kapatır (Python `_killpg` -> `abort`). Kilit tutulmadan (ağ çağrısı).
        let remote = lock(&job.remote).clone();
        if let Some(r) = remote {
            r.abort();
        }
        true
    }

    /// `cancel_job(project, target)`.
    pub fn cancel_job(&self, project: &str, target: &ReviewTarget) -> bool {
        self.cancel_key(&pair_key(project, target))
    }

    /// D5 servis kapanışı: koşu döngüleri sonuç YAZMADAN çıkar ve süreçleri ÖLDÜRMEZ (kayıt `running` kalır; sonraki açılışta
    /// `recover_on_start` sahiplenir). Çağıran koşu iş parçacıklarının `JoinHandle`ını bekleyebilir.
    pub fn abandon_all(&self) {
        self.abandon.store(true, Ordering::SeqCst);
    }

    /// `abandon_all` ile bırakılan çocukların zombisini biçer (en çok `wait`; bitmeyen süreçler öldürülmez, listede kalır).
    /// Dönen: hâlâ yaşayan bırakılmış süreç sayısı.
    pub fn reap_orphans(&self, wait: Duration) -> usize {
        let end = Instant::now() + wait;
        loop {
            let left = {
                let mut g = lock(&self.orphans);
                g.retain_mut(|c| !matches!(c.try_wait(), Ok(Some(_)) | Err(_)));
                g.len()
            };
            if left == 0 || Instant::now() >= end {
                return left;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Testler: dışarıdan bir iş kaydı ekler (Python `wr._JOBS[key] = wr._Job(key)`; `verify_busy` vb. için).
    #[doc(hidden)]
    pub fn insert_job_for_test(&self, key: &str) {
        let job = Arc::new(Job {
            key: key.to_string(),
            sid: self.sid.clone(),
            prompt: String::new(),
            locked: false,
            manual: false,
            cancelled: AtomicBool::new(false),
            pid: Mutex::new(None),
            remote: Mutex::new(None),
        });
        lock(&self.jobs).insert(key.to_string(), job);
    }

    /// `_adopt`: sahiplenilen koşuyu bu sürecin iş/yuva kayıtlarına al (planlayıcı çift koşu açmasın, yuva sayılsın) ve
    /// izleyici iş parçacığını başlat.
    fn adopt(
        self: &Arc<Self>,
        cfg: &RunCfg,
        key: &str,
        rec: &Map,
        a: crate::adopt::Adoptable,
    ) -> Result<JoinHandle<()>, String> {
        let job = Arc::new(Job {
            key: key.to_string(),
            sid: self.sid.clone(),
            prompt: String::new(),
            locked: false,
            manual: py::truthy(rec.get("manual")),
            cancelled: AtomicBool::new(false),
            pid: Mutex::new(None),
            remote: Mutex::new(None),
        });
        lock(&self.jobs).insert(key.to_string(), job.clone());
        // yuva sınırı aşılsa bile kaydedilir: süreç zaten çalışıyor
        self.slots.adopt(key, &a.target.mode);
        let started = match py::num(rec.get("started_at")) {
            n if n != 0.0 => n,
            _ => self.env.now(),
        };
        let agy_dir = py::str_or_empty(rec.get("agy_log_dir"));
        let x = ExecIn {
            project: key.split('|').next().unwrap_or("").to_string(),
            target: a.target,
            argv: Vec::new(),
            env: Vec::new(),
            cwd: String::new(),
            path: a.path,
            started,
            agy_log_dir: if agy_dir.is_empty() {
                self.env.agy_log_dir()
            } else {
                agy_dir
            },
            jail_home: String::new(),
            timeout_minutes: cfg.budget.review_timeout_minutes,
            remote: None,
        };
        let me = Arc::clone(self);
        let proc = a.proc;
        std::thread::Builder::new()
            .name(format!("review-adopt-{key}"))
            .spawn(move || me.execute(&job, &x, Some(proc)))
            .map_err(|e| e.to_string())
    }

    /// `_mark_partial`: sahiplenilemeyen `running` çifti `partial` yap, diskte kalan raporu kurtar. Dönen: kurtarılan rapor yolu ya da "".
    fn mark_partial(&self, key: &str, error: &str) -> String {
        let Ok(_g) = self.store.lock() else {
            return String::new();
        };
        let Ok(mut hist) = self.store.load_history() else {
            return String::new();
        };
        let now = self.env.now();
        let mut run = Map::new();
        let saved = {
            let Some(rec) = hist
                .get_mut("pairs")
                .and_then(Json::as_object_mut)
                .and_then(|p| p.get_mut(key))
                .and_then(Json::as_object_mut)
            else {
                return String::new();
            };
            if !py::is_str(rec.get("status"), "running") {
                return String::new();
            }
            let saved = match recover_restart_report(rec) {
                Saved::Path(p) => p,
                Saved::Deferred => return String::new(),
            };
            rec.insert("status".into(), "partial".into());
            rec.insert("finished_at".into(), Json::Float(now));
            rec.insert("pid".into(), Json::Null);
            rec.insert("error".into(), error.into());
            if !saved.is_empty() {
                rec.insert("file".into(), saved.as_str().into());
            }
            run.insert("pair".into(), key.into());
            run.insert("status".into(), "partial".into());
            run.insert("at".into(), Json::Float(now));
            run.insert(
                "file".into(),
                rec.get("file").cloned().unwrap_or(Json::Null),
            );
            saved
        };
        if let Some(Json::Array(a)) = hist.get_mut("runs") {
            a.push(Json::Object(run));
        }
        let _ = self.store.save_history(&hist);
        saved
    }

    /// `recover_on_start`: servis yeniden başlayınca `running` kalan çiftler. Bağımsız başlatılmışsa (`detached`) SAHİPLENİLİR
    /// (süreç yaşıyorsa izlemeye devam, bittiyse dosyadaki çıktı işlenir; `cfg` gerekir); değilse (eski boru yolu, süreç ölmüştür)
    /// `partial` olur. Python'un yazdığı kayıt Rust'a, Rust'ın yazdığı Python'a aynı alanlarla okunur.
    pub fn recover_on_start(self: &Arc<Self>, cfg: Option<&RunCfg>) -> Result<Recovered, String> {
        let mut out = Recovered::default();
        let mut recovered: Vec<(String, String)> = Vec::new();
        let mut adopt: Vec<(String, Map, crate::adopt::Adoptable)> = Vec::new();
        let root = root_str(&self.store);
        let proc_root = self.env.proc_root();
        {
            let _g = self.store.lock().map_err(|e| e.to_string())?;
            let mut hist = self.store.load_history().map_err(|e| e.to_string())?;
            let busy = self.slots.busy_keys(&self.running_keys());
            let now = self.env.now();
            let mut runs: Vec<Map> = Vec::new();
            let pairs = hist
                .get_mut("pairs")
                .and_then(Json::as_object_mut)
                .ok_or("history[\"pairs\"] nesne değil")?;
            for (key, rec) in pairs.iter_mut() {
                let Some(rec) = rec.as_object_mut() else {
                    continue;
                };
                if !py::is_str(rec.get("status"), "running") || busy.contains(key) {
                    // bu süreçte CANLI ya da başlamakta olan iş: yarıda kalmış değil
                    continue;
                }
                if cfg.is_some() {
                    if let Some(a) = adoptable(rec, &proc_root) {
                        adopt.push((key.clone(), rec.clone(), a));
                        continue;
                    }
                }
                let saved = match recover_restart_report(rec) {
                    Saved::Path(p) => p,
                    Saved::Deferred => {
                        // belirsiz Unicode: kayıt `running` kalır, Python sahiplenir
                        out.deferred.push(key.clone());
                        continue;
                    }
                };
                rec.insert("status".into(), "partial".into());
                rec.insert("finished_at".into(), Json::Float(now));
                rec.insert("pid".into(), Json::Null);
                rec.insert("error".into(), "yeniden başlatma: koşu yarıda kaldı".into());
                if !saved.is_empty() {
                    rec.insert("file".into(), saved.as_str().into());
                    recovered.push((key.split('|').next().unwrap_or("").to_string(), saved));
                }
                let mut run = Map::new();
                run.insert("pair".into(), key.as_str().into());
                run.insert("status".into(), "partial".into());
                run.insert("at".into(), Json::Float(now));
                run.insert(
                    "file".into(),
                    rec.get("file").cloned().unwrap_or(Json::Null),
                );
                runs.push(run);
                out.partial += 1;
            }
            if out.partial > 0 {
                match hist.get_mut("runs") {
                    Some(Json::Array(a)) => a.extend(runs.into_iter().map(Json::Object)),
                    _ => return Err("history[\"runs\"] liste değil".into()),
                }
                self.store.save_history(&hist).map_err(|e| e.to_string())?;
            }
        }
        // kilit dışında: izleyici iş parçacığı kayıt yazar
        for (key, rec, a) in adopt {
            let cfg = cfg.expect("sahiplenme listesi yalnız cfg ile dolar");
            let (pid, probe) = (a.proc.pid, a.proc.clone());
            match self.adopt(cfg, &key, &rec, a) {
                Ok(h) => {
                    self.env.settings().log_event(
                        &root,
                        "review_adopted",
                        vec![
                            ("pair".into(), key.as_str().into()),
                            ("pid".into(), Json::Int(pid)),
                            ("alive".into(), Json::Bool(probe.alive())),
                        ],
                    );
                    out.adopted.push(key);
                    out.handles.push(h);
                }
                Err(e) => {
                    self.env.settings().log_event(
                        &root,
                        "review_adopt_failed",
                        vec![
                            ("pair".into(), key.as_str().into()),
                            ("error".into(), tail_msg(&e).into()),
                        ],
                    );
                    lock(&self.jobs).remove(&key);
                    self.slots.release(&key);
                    let saved = self.mark_partial(&key, "yeniden başlatma: sahiplenme başarısız");
                    if !saved.is_empty() {
                        recovered.push((key.split('|').next().unwrap_or("").to_string(), saved));
                    }
                }
            }
        }
        // bulgular kilit dışında (`add_findings` kendi kilidini alır)
        for (proj, path) in recovered {
            let text = read_text(&path);
            let parsed = cops_review_core::parse::parse_findings(&text);
            if let Err(e) = self.store.add_findings(&proj, &path, &parsed) {
                self.env.settings().log_event(
                    &root,
                    "review_findings_failed",
                    vec![
                        ("project".into(), proj.as_str().into()),
                        ("error".into(), tail_msg(&format!("{e:?}")).into()),
                    ],
                );
            }
        }
        Ok(out)
    }

    /// `run_job`: (proje, mod, model) çiftinin review'ını arka plan iş parçacığında başlatır; hemen döner.
    pub fn run_job(self: &Arc<Self>, cfg: &RunCfg, o: &RunOpts<'_>) -> RunResult {
        let (env, settings) = (&self.env, self.env.settings());
        let (project, target) = (o.project, o.target);
        // Uzak proje: sürücü varsa uzak kol (D9), yoksa Python yoluna bırakılır.
        let remote_drv = if settings.is_remote(project) {
            match settings.remote_driver(project) {
                Some(d) => Some(d),
                None => {
                    return RunResult {
                        deferred: Some("uzak projede review (D9): Python yoluna bırakıldı".into()),
                        ..Default::default()
                    };
                }
            }
        } else {
            None
        };
        let key = pair_key(project, target);
        let slot_cfg: SlotConfig = slots_for(
            &self.slots,
            &self.scale,
            &cfg.review_slots,
            &cfg.review_evren_autoscale,
            env.now(),
            settings.quota(),
        );
        let locked = slot_cfg.slots.is_empty();
        if locked
            && self
                .review_lock
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return RunResult {
                busy: true,
                error: Some("başka bir review çalışıyor".into()),
                ..Default::default()
            };
        }
        let slot = match self.slots.take(&key, project, &target.mode, &slot_cfg) {
            Ok(n) => n,
            Err(why) => {
                if locked {
                    self.review_lock.store(false, Ordering::SeqCst);
                }
                return RunResult {
                    busy: true,
                    error: Some(why),
                    ..Default::default()
                };
            }
        };
        let t0 = env.now();
        let release = |me: &Runner| {
            lock(&me.jobs).remove(&key);
            me.slots.release(&key);
            if locked {
                me.review_lock.store(false, Ordering::SeqCst);
            }
        };
        let built = self.prepare(cfg, o, slot as i64, t0, remote_drv.as_ref());
        let built = match built {
            Ok(b) => b,
            Err(Fail::Defer(why)) => {
                release(self);
                return RunResult {
                    deferred: Some(why),
                    ..Default::default()
                };
            }
            Err(Fail::Err(e)) => return self.start_failed(&key, project, target, t0, &e, release),
        };
        // Python: `update_pair(running)` -> `_Job` kaydı -> `update_pair(io_file)` -> thread.
        let head = env.project_head(&built.cwd).map_or(Json::Null, Json::Str);
        let r = self.update_pair(
            project,
            target,
            fields(vec![
                ("status", "running".into()),
                ("started_at", Json::Float(t0)),
                ("finished_at", Json::Null),
                ("file", Json::Null),
                ("error", Json::Null),
                ("label_seen", Json::Null),
                ("pid", Json::Null),
                ("head", head),
                ("manual", Json::Bool(o.manual)),
            ]),
        );
        if let Err(e) = r {
            return self.start_failed(&key, project, target, t0, &e, release);
        }
        let job = Arc::new(Job {
            key: key.clone(),
            sid: self.sid.clone(),
            prompt: built.prompt.clone(),
            locked,
            manual: o.manual,
            cancelled: AtomicBool::new(false),
            pid: Mutex::new(None),
            remote: Mutex::new(None),
        });
        lock(&self.jobs).insert(key.clone(), job.clone());
        let r = self.update_pair(
            project,
            target,
            fields(vec![("io_file", io_path_for(&built.path).into())]),
        );
        if let Err(e) = r {
            return self.start_failed(&key, project, target, t0, &e, release);
        }
        let x = ExecIn {
            project: project.to_string(),
            target: target.clone(),
            argv: built.argv.clone(),
            env: built.env,
            cwd: built.cwd.clone(),
            path: built.path.clone(),
            started: t0,
            agy_log_dir: built.agy_log_dir,
            jail_home: built.jail_home,
            timeout_minutes: cfg.budget.review_timeout_minutes,
            remote: built.remote,
        };
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name(format!("review-{key}"))
            .spawn(move || me.execute(&job, &x, None));
        match spawned {
            Ok(h) => RunResult {
                ok: true,
                key,
                file: built.path,
                argv: built.argv,
                handle: Some(h),
                ..Default::default()
            },
            Err(e) => self.start_failed(&key, project, target, t0, &e.to_string(), release),
        }
    }

    fn start_failed(
        &self,
        key: &str,
        project: &str,
        target: &ReviewTarget,
        t0: f64,
        err: &str,
        release: impl Fn(&Runner),
    ) -> RunResult {
        release(self);
        let _ = self.update_pair(
            project,
            target,
            fields(vec![
                ("status", "error".into()),
                ("started_at", Json::Float(t0)),
                ("finished_at", Json::Float(self.env.now())),
                ("error", tail_msg(err).into()),
            ]),
        );
        RunResult {
            error: Some(err.to_string()),
            key: key.to_string(),
            ..Default::default()
        }
    }

    /// `run_job` hazırlık kolları: istem, ucli bütçesi, mod başına argv + ortam, yan etkiler (agy HOME, claude güveni).
    fn prepare(
        &self,
        cfg: &RunCfg,
        o: &RunOpts<'_>,
        slot: i64,
        t0: f64,
        remote: Option<&Arc<RemoteReviewDriver>>,
    ) -> Result<Built, Fail> {
        if let Some(drv) = remote {
            return self.prepare_remote(cfg, o, t0, drv);
        }
        let (env, settings) = (&self.env, self.env.settings());
        let (project, target) = (o.project, o.target);
        let prompt = settings.build_prompt(project, o.cwd, o.lang, &target.lens)?;
        if !redaction_matches_python(&prompt) {
            return Err(Fail::Defer("istem belirsiz Unicode içeriyor".into()));
        }
        let reviews = self.store.paths.reviews.to_string_lossy().into_owned();
        let rpath = review_path(
            &reviews,
            project,
            target,
            &Json::Float(t0),
            &effort_for(&cfg.review, &target.mode, Some(target)),
            "",
        )
        .map_err(|e| e.to_string())?;
        let ucli = UCLI_MODES.contains(&target.mode.as_str());
        if ucli {
            if let Some(d) = Path::new(&rpath).parent() {
                std::fs::create_dir_all(d).map_err(|e| fsx::py_oserror(&e, None))?;
            }
        }
        let ucli_bin = if ucli {
            settings.ucli_binary()
        } else {
            String::new()
        };
        let probe = Probe {
            s: settings,
            bin: &ucli_bin,
        };
        let resolve = |cli: &str| settings.resolved_binary(cli);
        let empty = Secret::new("");
        let (ucli_key, anth_key) = match (target.mode.as_str(), claude_is_subscription(&cfg.review))
        {
            ("anthropic", _) | ("claude", false) => (empty.clone(), env.anthropic_key()),
            ("evren", _) => (env.ucli_key(), empty.clone()),
            _ => (empty.clone(), empty.clone()),
        };
        let agy_models = if target.mode == "agy" {
            settings.agy_models()
        } else {
            Vec::new()
        };
        let endpoint = if ucli {
            settings.ucli_endpoint()
        } else {
            String::new()
        };
        let akf = env.anthropic_key_file();
        let root = root_str(&self.store);
        let home = env.real_home();
        let rustup = format!("{home}/.rustup");
        let rustup_home = Path::new(&format!("{rustup}/toolchains"))
            .is_dir()
            .then_some(rustup);
        let agy_log_dir = env.agy_log_dir();
        let bwrap = if target.mode == "agy" {
            settings.bwrap()
        } else {
            None
        };
        let host = JobHost {
            resolved_binary: &resolve,
            ucli_binary: &ucli_bin,
            probe: &probe,
            endpoint: &endpoint,
            ucli_key: &ucli_key,
            anthropic_key: &anth_key,
            anthropic_key_file: &akf,
            agy_models: &agy_models,
            agy: settings.agy_effort(),
            bwrap: bwrap.as_deref(),
            root: &root,
            rustup_home: rustup_home.as_deref(),
            agy_log_dir: &agy_log_dir,
            real_agy_log_dir: &agy_log_dir,
        };
        let jcfg = cfg.job_cfg();
        let plan = plan_job_argv(
            &JobInput {
                cfg: &jcfg,
                cwd: o.cwd,
                target,
                prompt: &prompt,
                rpath: &rpath,
                lang: o.lang,
                slot,
            },
            &host,
        )?;
        // Yan etkiler (Python bunları argv kurarken yapar; hata kolları yukarıda `Err` olarak döndü).
        if let Some(h) = &plan.agy_home {
            let allow = cops_review_core::agy::agy_allow_list(&cfg.review_agy_allow);
            fsx::agy_home(&root, o.cwd, &allow, &home, slot, env.now())
                .map_err(|e| fsx::py_oserror(&e, None))?;
            debug_assert_eq!(h, &crate::job::agy_home_path(&root, slot));
        }
        if target.mode == "claude" && !jcfg.claude_is_subscription {
            let cdir = format!("{root}/claude_cfg");
            std::fs::create_dir_all(&cdir).map_err(|e| fsx::py_oserror(&e, None))?;
            fsx::ensure_claude_trust(&format!("{cdir}/.claude.json"), o.cwd)
                .map_err(|e| fsx::py_oserror(&e, None))?;
        }
        if !redaction_matches_python(&plan.prompt) {
            return Err(Fail::Defer("istem belirsiz Unicode içeriyor".into()));
        }
        let base = settings.base_env();
        let child_env = clean_env(&base, &plan.env_extra);
        Ok(Built {
            argv: plan.argv,
            env: child_env,
            path: rpath,
            agy_log_dir: plan.agy_log_dir,
            jail_home: plan.jail_home,
            prompt: plan.prompt,
            cwd: o.cwd.to_string(),
            remote: None,
        })
    }

    /// `run_job` uzak kolu (Python `rdrv is not None`): yalnız Evren, klasör sürücüden, istem EK YOK (taslak dosyası/`--allow-create-dir`
    /// yok), argv yalnız kayıt amaçlı `["remote-review", host, proje, model]`; yerel süreç, anahtar, ortam YOK.
    fn prepare_remote(
        &self,
        cfg: &RunCfg,
        o: &RunOpts<'_>,
        t0: f64,
        drv: &Arc<RemoteReviewDriver>,
    ) -> Result<Built, Fail> {
        let settings = self.env.settings();
        let (project, target) = (o.project, o.target);
        if target.mode != "evren" {
            return Err(Fail::Err(
                "uzak projede review yalnız evren (ucli) hedefleriyle koşar".into(),
            ));
        }
        let cwd = drv.cwd()?;
        let prompt = settings.build_prompt(project, &cwd, o.lang, &target.lens)?;
        if !redaction_matches_python(&prompt) {
            return Err(Fail::Defer("istem belirsiz Unicode içeriyor".into()));
        }
        // `str(target.effort or cfg.review_evren_effort or "medium")`
        let effort = [
            target.effort.as_str(),
            cfg.budget.review_evren_effort.as_str(),
        ]
        .into_iter()
        .find(|e| !e.is_empty())
        .unwrap_or("medium")
        .to_string();
        let reviews = self.store.paths.reviews.to_string_lossy().into_owned();
        let rpath = review_path(
            &reviews,
            project,
            target,
            &Json::Float(t0),
            &effort_for(&cfg.review, &target.mode, Some(target)),
            "",
        )
        .map_err(|e| e.to_string())?;
        Ok(Built {
            argv: vec![
                "remote-review".into(),
                drv.host.clone(),
                project.to_string(),
                target.model.clone(),
            ],
            env: Vec::new(),
            path: rpath,
            agy_log_dir: String::new(),
            jail_home: String::new(),
            prompt,
            cwd,
            remote: Some(RemoteRun {
                drv: Arc::clone(drv),
                effort,
            }),
        })
    }

    /// `_execute` (bağımsız kip): iş parçacığı gövdesi; her çıkışta iş kaydı + yuva + tek-iş kilidi bırakılır.
    fn execute(&self, job: &Arc<Job>, x: &ExecIn, adopt: Option<AdoptedProc>) {
        let clock: Clock = {
            let env = Arc::clone(&self.env);
            Arc::new(move || env.now())
        };
        let ucli = UCLI_MODES.contains(&x.target.mode.as_str());
        let mut live = IoLog::new(&io_path_for(&x.path), clock, ucli, adopt.is_some());
        let res = if x.remote.is_some() {
            self.run_remote(job, x, &mut live)
        } else {
            self.run_with(job, x, &mut live, adopt)
        };
        match res {
            Err(msg) => {
                // `except Exception`: çalıştırıcı asla `running` bırakıp ölmesin.
                let _ = self.update_pair(
                    &x.project,
                    &x.target,
                    fields(vec![
                        ("status", "error".into()),
                        ("finished_at", Json::Float(self.env.now())),
                        ("error", tail_msg(&msg).into()),
                    ]),
                );
            }
            Ok(Ending::LeftToPython(why)) => self.env.settings().log_event(
                &root_str(&self.store),
                "review_left_to_python",
                vec![
                    ("project".into(), x.project.as_str().into()),
                    ("model".into(), x.target.model.as_str().into()),
                    ("reason".into(), why.as_str().into()),
                ],
            ),
            Ok(Ending::Finished) => {}
            Ok(Ending::Abandoned(child)) => {
                if let Some(c) = child {
                    lock(&self.orphans).push(c);
                }
            }
        }
        live.close();
        lock(&self.jobs).remove(&job.key);
        self.slots.release(&job.key);
        if job.locked {
            self.review_lock.store(false, Ordering::SeqCst);
        }
    }

    /// Çocuk/sahiplenilen sürecin bitişi: `Some(çıkış kodu)`; bitince `job.pid` silinir (artık sinyal gitmez).
    fn reap(&self, job: &Job, p: &mut Proc) -> Option<Rc> {
        let mut g = lock(&job.pid);
        let done = match p {
            Proc::Own(c) => match c.try_wait() {
                Ok(Some(st)) => Some(exit_code(&st)),
                _ => None,
            },
            Proc::Adopted(a) => a.poll().map(Some),
        };
        if done.is_some() {
            *g = None;
        }
        done
    }

    /// Sinyal: kendi çocuğumuzda doğrudan; SAHİPLENİLENDE yalnız pid hâlâ aynı süreçse (başlangıç saati eşleşir) ve süreç
    /// grubunun lideriyse (`AdoptedProc::owns_group`), yoksa HİÇBİR şey gitmez (pid yeniden kullanımı).
    fn sig(&self, p: &Proc, pid: u32, sig: i32) -> bool {
        match p {
            Proc::Own(_) => self.env.killpg(pid, sig),
            Proc::Adopted(a) => a
                .signal_pid()
                .is_some_and(|q| q == pid && self.env.killpg(q, sig)),
        }
    }

    /// `_terminate`: SIGTERM, `kill_grace` içinde çocuk VE (kendi çocuğumuzda) grubun kalanı bitmezse SIGKILL (Python yalnız
    /// `sh` sarmalayıcıyı bekler: onu atlatan SIGTERM-yok-sayan torun orada kalırdı). Sahiplenilende grup taranmaz.
    fn terminate(&self, job: &Job, p: &mut Proc, pid: u32) -> Option<Rc> {
        let t = self.env.timing();
        self.sig(p, pid, SIGTERM);
        let mut st: Option<Rc> = None;
        let deadline = Instant::now() + t.kill_grace;
        loop {
            if st.is_none() {
                st = self.reap(job, p);
            }
            let group_gone = match p {
                Proc::Own(_) => !self.env.killpg(pid, 0),
                Proc::Adopted(_) => true,
            };
            if st.is_some() && group_gone {
                return st;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.sig(p, pid, SIGKILL);
        let end = Instant::now() + t.kill_wait;
        while st.is_none() && Instant::now() < end {
            st = self.reap(job, p);
            std::thread::sleep(Duration::from_millis(20));
        }
        st
    }

    /// Çocuk biçildikten sonra grupta kalan üyeler (`since` + `kill_grace`) dolunca SIGKILL'lenir.
    fn sweep_group(&self, pid: u32, since: Instant) {
        let deadline = since + self.env.timing().kill_grace;
        while self.env.killpg(pid, 0) {
            if Instant::now() >= deadline {
                self.env.killpg(pid, SIGKILL);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn run_with(
        &self,
        job: &Arc<Job>,
        x: &ExecIn,
        live: &mut IoLog,
        adopt: Option<AdoptedProc>,
    ) -> Result<Ending, String> {
        let env = &self.env;
        let t = &x.target;
        let ucli = UCLI_MODES.contains(&t.mode.as_str());
        let adopted = adopt.is_some();
        let agy_before: BTreeSet<String> = if t.mode == "agy" && !adopted {
            fsx::agy_log_names(&x.agy_log_dir)
        } else {
            BTreeSet::new()
        };
        if !job.prompt.is_empty() && !adopted {
            live.event("user", &job.prompt, "prompt");
        }
        if t.mode == "agy" && !adopted && x.jail_home.is_empty() {
            live.system(
                "UYARI: agy bwrap kafesi yok (bwrap kurulu değil ya da ayar kapalı): yasak yollar maskelenmedi, \
                 tek koruma istem metni + çıktı maskelemesi",
            );
            env.settings().log_event(
                &self.store.paths.root.to_string_lossy(),
                "review_agy_unmasked",
                vec![
                    ("project".into(), x.project.as_str().into()),
                    ("model".into(), t.model.as_str().into()),
                ],
            );
        }
        let (outp, errp, rcp) = stream_paths(&x.path);
        let (mut off_out, mut off_err) = (0u64, 0u64);
        let (mut proc, pid, pid_shown): (Proc, u32, String) = if let Some(a) = adopt {
            // Sahiplenme: süreç AÇILMAZ; dosyalar mevcut boyuttan izlenir (önceki kısım günlükte zaten var).
            let size = |p: &str| std::fs::metadata(p).map_or(0, |m| m.len());
            off_out = size(&outp);
            off_err = size(&errp);
            let pid = u32::try_from(a.pid).unwrap_or(0);
            let shown = a.pid.to_string();
            let proc = Proc::Adopted(a);
            if let Proc::Adopted(a) = &proc {
                // yalnız SAHİBİ olduğumuz grup iptal/zaman aşımı sinyali alır
                *lock(&job.pid) = a.signal_pid();
            }
            if job.cancelled() {
                self.sig(&proc, pid, SIGTERM);
            }
            live.system(&format!(
                "sahiplenildi (servis yeniden başladı): {} {}/{}, pid {shown}",
                x.project, t.mode, t.slug
            ));
            (proc, pid, shown)
        } else {
            // Süreç açma: Python'un `except OSError` bloğu (`süreç başlamadı`).
            let spawn = |argv: &[String]| -> std::io::Result<Child> {
                for fp in [&outp, &errp, &rcp] {
                    if std::fs::symlink_metadata(fp).is_ok() {
                        std::fs::remove_file(fp)?;
                    }
                }
                let open = |p: &str| {
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(p)
                };
                let (fo, fe) = (open(&outp)?, open(&errp)?);
                env.settings().before_spawn();
                env.spawn_detached(argv, &x.cwd, &x.env, fo, fe, &rcp)
            };
            // maske burada (iş parçacığında): büyük depoda tarama saniyeler sürebilir, çağıranı bekletmesin
            let masked = if x.jail_home.is_empty() {
                Ok(Cow::Borrowed(x.argv.as_slice()))
            } else {
                mask_jail(&x.argv, &x.jail_home, &x.cwd).map(Cow::Owned)
            };
            let spawned = masked.and_then(|argv| {
                spawn(&argv).map_err(|e| {
                    let fname = if Path::new(&x.cwd).is_dir() {
                        "/bin/sh"
                    } else {
                        x.cwd.as_str()
                    };
                    fsx::py_oserror(&e, Some(fname))
                })
            });
            let child = match spawned {
                Ok(c) => c,
                Err(msg) => {
                    live.system(&format!("süreç başlamadı: {msg}"));
                    self.update_pair(
                        &x.project,
                        t,
                        fields(vec![
                            ("status", "error".into()),
                            ("finished_at", Json::Float(env.now())),
                            ("error", format!("spawn: {msg}").into()),
                        ]),
                    )?;
                    return Ok(Ending::Finished);
                }
            };
            let pid = child.id();
            *lock(&job.pid) = Some(pid);
            if job.cancelled() {
                // süreç açılmadan gelen iptal (`cancel_key`): şimdi uygula
                env.killpg(pid, SIGTERM);
            }
            let mut target_rec = Map::new();
            for (k, v) in [
                ("mode", &t.mode),
                ("model", &t.model),
                ("slug", &t.slug),
                ("effort", &t.effort),
                ("lens", &t.lens),
            ] {
                target_rec.insert(k.into(), v.as_str().into());
            }
            self.update_pair(
                &x.project,
                t,
                fields(vec![
                    ("pid", Json::Int(i64::from(pid))),
                    ("detached", Json::Bool(true)),
                    ("proc_start", env.proc_start(pid).into()),
                    ("agy_log_dir", x.agy_log_dir.as_str().into()),
                    ("report", x.path.as_str().into()),
                    ("target", Json::Object(target_rec)),
                ]),
            )?;
            live.system(&format!(
                "başladı: {} {}/{}, pid {pid}. {}",
                x.project,
                t.mode,
                t.slug,
                if ucli {
                    "Çıktı canlı akar."
                } else {
                    "Çıktı iş bitince gelir."
                }
            ));
            (Proc::Own(child), pid, pid.to_string())
        };
        // ── izleme döngüsü: dosya izleme + kalp atışı + çıkış/zaman aşımı/iptal ──
        let timing = env.timing();
        let full = (x.timeout_minutes * 60.0).max(1.0);
        // sahiplenilen: KALAN süre (Python `wait_for`)
        let timeout = if adopted {
            (full - (env.now() - x.started)).max(1.0)
        } else {
            full
        };
        let begun = Instant::now();
        let mut next_beat = begun + timing.heartbeat;
        let mut fo = Follower::new(&outp, true).at(off_out);
        let mut fe = Follower::new(&errp, false).at(off_err);
        let (mut timed_out, mut term_at, mut killed) = (false, None::<Instant>, false);
        let status: Option<Rc> = loop {
            if self.abandon.load(Ordering::SeqCst) {
                return Ok(Ending::Abandoned(match proc {
                    Proc::Own(c) => Some(c),
                    Proc::Adopted(_) => None,
                }));
            }
            fo.follow(live);
            fe.follow(live);
            if let Some(st) = self.reap(job, &mut proc) {
                break Some(st);
            }
            let now = Instant::now();
            if now.duration_since(begun).as_secs_f64() >= timeout {
                timed_out = true;
                break self.terminate(job, &mut proc, pid);
            }
            if job.cancelled() && term_at.is_none() {
                term_at = Some(now);
            }
            if let Some(ta) = term_at {
                if !killed && now >= ta + timing.kill_grace {
                    // `_late`: SIGTERM'den `kill_grace` sonra hâlâ yaşıyorsa SIGKILL
                    killed = true;
                    if let Some(p) = *lock(&job.pid) {
                        self.sig(&proc, p, SIGKILL);
                    }
                }
            }
            if now >= next_beat {
                next_beat += timing.heartbeat;
                live.system(&format!(
                    "çalışıyor: {} sn, pid {pid_shown}",
                    (env.now() - x.started) as i64
                ));
            }
            std::thread::sleep(timing.step);
        };
        if matches!(proc, Proc::Own(_)) && (timed_out || term_at.is_some() || job.cancelled()) {
            self.sweep_group(pid, term_at.unwrap_or(Instant::now()));
        }
        fo.drain(live);
        fe.drain(live);
        let rc = status.flatten();
        let out = read_text(&outp);
        let err = read_text(&errp);
        self.finish(
            job,
            x,
            live,
            Done {
                out,
                err,
                rc,
                timed_out,
                diverged: fo.diverged || fe.diverged,
                agy_before,
                detached: true,
            },
        )
    }

    /// Uzak koşu (`_execute` içindeki "sahte/akışsız süreç" kolu): `RemoteReviewProc.communicate(timeout)` uzak oturumu sürer ve
    /// `(rapor, hata)` döner; yerel süreç, dosya izleme, `.rc` YOK. Zaman aşımı: `abort` + `wait` (= `_terminate`, iki kez durdurur)
    /// + ikinci `communicate` (eldeki kısmi metin). Sonuç yerel koşuyla AYNI yoldan (`finish`) yazılır.
    fn run_remote(&self, job: &Arc<Job>, x: &ExecIn, live: &mut IoLog) -> Result<Ending, String> {
        let env = &self.env;
        let t = &x.target;
        let r = x.remote.as_ref().ok_or("uzak sürücü yok")?;
        if !job.prompt.is_empty() {
            live.event("user", &job.prompt, "prompt");
        }
        if self.abandon.load(Ordering::SeqCst) {
            return Ok(Ending::Abandoned(None));
        }
        // İptal-öncesi sınama kancası: yerel koşuda süreç açılmadan hemen önce çağrılır, burada uzak oturum açılmadan önce.
        env.settings().before_spawn();
        let proc = Arc::new(RemoteReviewProc::new(
            Arc::clone(&r.drv),
            &t.model,
            &r.effort,
            &job.prompt,
            default_report_ok,
        ));
        *lock(&job.remote) = Some(Arc::clone(&proc));
        if job.cancelled() {
            // oturum açılmadan gelen iptal (`cancel_key`): şimdi uygula (`communicate` ilk satırda "aborted" döner)
            proc.abort();
        }
        // `pid=None` (gerçek süreç yok), `detached` alanları YOK (restart sonrası sahiplenme yok: kayıt `partial` olur)
        self.update_pair(&x.project, t, fields(vec![("pid", Json::Null)]))?;
        live.system(&format!(
            "başladı: {} {}/{}, pid None. Çıktı canlı akar.",
            x.project, t.mode, t.slug
        ));
        let timing = env.timing();
        let timeout = (x.timeout_minutes * 60.0).max(1.0);
        let mut next_beat = Instant::now() + timing.heartbeat;
        let abandon = &self.abandon;
        // `communicate` her yoklama turunda çağırır: kalp atışı (Python ayrı iş parçacığı) + servis kapanışı ("bırak" = true)
        let mut hook = || -> bool {
            if abandon.load(Ordering::SeqCst) {
                return true;
            }
            if Instant::now() >= next_beat {
                next_beat += timing.heartbeat;
                live.system(&format!(
                    "çalışıyor: {} sn, pid None",
                    (env.now() - x.started) as i64
                ));
            }
            false
        };
        let (mut out, mut err, mut timed_out) = (String::new(), String::new(), false);
        match proc.communicate(Some(timeout), &mut hook) {
            CommOutcome::Done(o, e) => (out, err) = (o, e),
            CommOutcome::TimedOut => {
                timed_out = true;
                proc.abort(); // `_terminate`: `_killpg` -> abort
                proc.wait(); // `proc.wait(grace)` -> abort (ikinci durdurma)
                if let CommOutcome::Done(o, e) = proc.communicate(None, &mut hook) {
                    (out, err) = (o, e);
                }
            }
            CommOutcome::Abandoned => return Ok(Ending::Abandoned(None)),
        }
        live.out(&out, false);
        live.feed_err(&err);
        let rc = proc.poll().map(i64::from);
        self.finish(
            job,
            x,
            live,
            Done {
                out,
                err,
                rc,
                timed_out,
                diverged: false,
                agy_before: BTreeSet::new(),
                detached: false,
            },
        )
    }

    /// `_execute`un sonuç kısmı (yerel ve uzak koşu ORTAK): çıktıdan metin/durum çıkarımı, rapor + ders + hata günlüğü + çift durumu.
    fn finish(
        &self,
        job: &Arc<Job>,
        x: &ExecIn,
        live: &mut IoLog,
        done: Done,
    ) -> Result<Ending, String> {
        let env = &self.env;
        let t = &x.target;
        let Done {
            out,
            err,
            rc,
            timed_out,
            diverged,
            agy_before,
            detached,
        } = done;
        // ── belirsiz Unicode: Rust maskelemesi Python'dan ayrışabilir, sonucu YAZMA ──
        let mut probe_text = format!("{out}\n{err}\n");
        for p in [draft_path(&x.path), partial_path(&x.path)]
            .into_iter()
            .chain(finding_paths(&x.path))
        {
            probe_text.push_str(&read_text(&p));
            probe_text.push('\n');
        }
        // JSON kaçışlı gövdeler (`\u6f22`) çözülünce belirsiz karakter doğurabilir: türetilen metinler de denetlenir.
        let (ext_text, ext_err) = extract_text(&t.mode, &out);
        for extra in [ext_text, ext_err, partial_turn_text(&out)] {
            probe_text.push_str(&extra);
            probe_text.push('\n');
        }
        if diverged || !redaction_matches_python(&probe_text) {
            return Ok(Ending::LeftToPython(
                "çıktı belirsiz Unicode içeriyor".into(),
            ));
        }
        // ── sonuç ──
        if t.mode == "claude" {
            claude_usage_event(&out).map_err(|e| e.0)?; // Python: yakalanmayan istisna -> dış except
        }
        let tmin = timeout_secs(x.timeout_minutes);
        let d = derive_text(&t.mode, &x.path, &out, timed_out, tmin, live);
        let learned = live.learned();
        let cancelled = job.cancelled();
        let now = env.now();
        let agy_log = if t.mode == "agy" {
            fsx::first_new_agy_log(&x.agy_log_dir, x.started, &agy_before)
        } else {
            String::new()
        };
        let copilot_reset = if t.mode == "copilot" {
            env.settings().copilot_reset(now)
        } else {
            None
        };
        let local: &(dyn Fn(f64) -> String + Sync) = &local_minute;
        let tkey = t.key();
        let oin = OutcomeIn {
            mode: &t.mode,
            model: &t.model,
            target_key: &tkey,
            path: &x.path,
            text: &d.text,
            recovered: d.recovered,
            out: &out,
            err: &err,
            jerr: &d.jerr,
            rc,
            cancelled,
            timed_out,
            timeout_secs: tmin,
            learned: &learned,
            now,
            copilot_reset,
            agy_log: &agy_log,
            local_fmt: local,
        };
        let o = outcome(&oin).map_err(|e| e.0)?;
        if let Some((p, ev)) = &o.usage {
            // yalnız sayılar; symlink izlenmez, atomik, 0600; hata yutulur
            let _ = atomic_write_text(Path::new(p), &usage_line(ev), Some(0o600));
        }
        if o.file.is_some() {
            write_report(&x.path, &d.text).map_err(|e| fsx::py_oserror(&e, None))?;
        }
        if let Some(n) = &o.capacity_note {
            self.scale.note_if_capacity(n, now);
        }
        if let Some(b) = &o.block {
            self.store
                .set_block(&b.key, b.until, &b.reason)
                .map_err(|e| e.to_string())?;
        }
        let root = root_str(&self.store);
        match o.lesson {
            Lesson::Write => {
                write_lesson(&**env, &root, &x.project, t, &o.status, &o.error, &learned)
            }
            Lesson::SkippedProvider => env.settings().log_event(
                &root,
                "review_lesson_skipped_provider",
                vec![
                    ("project".into(), x.project.as_str().into()),
                    ("model".into(), t.model.as_str().into()),
                    ("status".into(), o.status.as_str().into()),
                ],
            ),
            Lesson::None => {}
        }
        let ef = if o.write_error_log {
            write_error_log(
                &x.path, &o.status, &o.error, rc, timed_out, &d.jerr, &out, &err, &learned,
            )
        } else {
            String::new()
        };
        let f = o.fields(&ef);
        live.system(&format!(
            "bitti: {}{}{}",
            o.status,
            if o.error.is_empty() {
                String::new()
            } else {
                format!(" ({})", o.error)
            },
            o.file
                .as_ref()
                .map_or(String::new(), |p| format!("; dosya: {p}"))
        ));
        live.close();
        if let (Some(fs), true) = (&o.add_findings, o.file.is_some()) {
            // bulgular çift durumundan ÖNCE yazılır; ayrıştırma/depo hatası koşunun sonucunu bozmaz
            if let Err(e) = self.store.add_findings(&x.project, &x.path, fs) {
                env.settings().log_event(
                    &root,
                    "review_findings_failed",
                    vec![
                        ("project".into(), x.project.as_str().into()),
                        ("error".into(), tail_msg(&format!("{e:?}")).into()),
                    ],
                );
            }
        }
        self.update_pair(&x.project, t, f)?;
        if detached {
            remove_streams(&x.path);
        }
        Ok(Ending::Finished)
    }
}

/// `<ts>.stdout|.stderr` dosyasını sondan izler (`tail -f`): yeni baytlar artımlı UTF-8 çözülüp `IoLog`a beslenir.
struct Follower {
    path: String,
    is_out: bool,
    pos: u64,
    dec: Utf8Stream,
    prev: String,
    /// Belirsiz Unicode görüldü: bu akış artık `IoLog`a BESLENMEZ (Rust maskelemesi Python'dan ayrışabilir).
    diverged: bool,
}

impl Follower {
    fn new(path: &str, is_out: bool) -> Follower {
        Follower {
            path: path.to_string(),
            is_out,
            pos: 0,
            dec: Utf8Stream::default(),
            prev: String::new(),
            diverged: false,
        }
    }

    /// Okumaya `pos` baytından başla (sahiplenme: önceki kısım günlükte zaten var).
    fn at(mut self, pos: u64) -> Follower {
        self.pos = pos;
        self
    }

    fn feed(&mut self, live: &mut IoLog, txt: &str) {
        if txt.is_empty() {
            return;
        }
        // CRED_BACKSLASH `[^\n]{0,200}\\` parça sınırını aşabilir: önceki ~300 karakterle birlikte denetle.
        let window = format!("{}{txt}", self.prev);
        let keep: Vec<char> = window.chars().collect();
        self.prev = keep[keep.len().saturating_sub(300)..].iter().collect();
        if !redaction_matches_python(&window) {
            self.diverged = true;
        }
        if self.diverged {
            return;
        }
        if self.is_out {
            live.out(txt, true);
        } else {
            live.feed_err(txt);
        }
    }

    /// Şu an okunabilir her şeyi besler.
    fn follow(&mut self, live: &mut IoLog) {
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return;
        };
        if f.seek(SeekFrom::Start(self.pos)).is_err() {
            return;
        }
        let mut buf = vec![0u8; 65536];
        loop {
            match f.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    self.pos += n as u64;
                    let txt = self.dec.push(&buf[..n]);
                    self.feed(live, &txt);
                }
            }
        }
    }

    /// Süreç bitti: kalanı oku, çözücüyü bitir, stdout için `out_flush`.
    fn drain(&mut self, live: &mut IoLog) {
        self.follow(live);
        let rest = self.dec.finish();
        self.feed(live, &rest);
        if self.is_out && !self.diverged {
            live.out_flush();
        }
    }
}
