//! D9: uzak kolun işletim yüzü (Python `web_review.py` 1908-2090 + `web_steward.RemoteReviewDriver` fabrikası): `remote_projects`,
//! `remote_host`, `remote_driver`, `remote_ready`, `remote_copy_path`, `remote_block_reason`, `local_owned_names`, `sweep_remote`,
//! `ask_remote_choice` ve D8 `HttpHost` kancalarının gerçek gövdesi (`remote_denied`, `remote_verify`), `RemoteRuns` uygulaması.
//!
//! Dış dünya iki PORT trait'inde: [`RemoteOwnership`] (`ownership()` indeksi + `sw.load_projects(sid)`) ve [`RemoteQuestions`]
//! (`sw.load_questions/add_question/upsert_project` + sahibe bildirim). İkisi de `cops-steward-core`a BAĞLANMADAN dışarıdan gelir:
//! copsdev gerçek uygulamayı (steward çekirdeği + ayar) yazar, burada yalnız davranış sözleşmesi ve Python paritesi vardır.
//! Uzak G/Ç [`RemoteReviewIo`]. Bir `RemoteOps` BİR reviewer kimliğinin `Runner`ına bağlıdır (`Reviewer` gibi).
//!
//! Bilinçli farklar (Python'a göre): (1) `_REMOTE_FN is None` = [`RemoteOps::with_wired`]`(false)` (üretimde hep bağlı);
//! (2) Python `ownership()` hatayı `{}` yapar, port bunu kendisi yapar ([`RemoteOwnership::index`] hata dönmez);
//! (3) süpürücü yuva/iş kaydına bakarken `running_keys()` yuva kilidi DIŞINDA okunur (iş kaydı yalnız yuva tutarken vardır, yarış yok).
use super::{
    named_rows, remote_denied, ProxyVerifyIo, RemoteReviewDriver, RemoteReviewIo, RemoteVerifyCfg,
    REVIEW_SESSION_PREFIX,
};
use crate::guards::RemoteRuns;
use crate::localcopy::eligible;
use crate::runner::Runner;
use cops_state::json::{Json, Map};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// `SWEEP_EVERY_SECONDS`.
pub const SWEEP_EVERY_SECONDS: f64 = 600.0;
/// `ASK_RETRY_SECONDS`: cevabı tanınmayan "nerede review" sorusu en erken bu kadar sonra yeniden sorulur.
pub const ASK_RETRY_SECONDS: f64 = 24.0 * 3600.0;
/// `review_remote.ASK_SOURCE`.
pub const ASK_SOURCE: &str = "reviewer-where";
/// `review_remote.OPTIONS` (`OPT_LOCAL`, `OPT_REMOTE`, `OPT_OFF`).
pub const ASK_OPTIONS: [&str; 3] = ["Yerel kopya", "Uzak", "Vazgeç"];

/// `("rvw_" + project)[:48]`: uzak review oturumunun adı.
pub fn session_name(project: &str) -> String {
    format!("{REVIEW_SESSION_PREFIX}{project}")
        .chars()
        .take(48)
        .collect()
}

/// `review_remote.ask_text(project, host, lang)`.
pub fn ask_text(project: &str, host: &str, lang: &str) -> String {
    if lang == "en" {
        return format!(
            "Project {project} runs on remote host {host}. Where should the reviewer work on it: a LOCAL COPY \
(git pull --ff-only before each review, never writes to the remote), REMOTE (runs on the remote host; needs the \
driver and the remote-action gates) or skip it (no review)? You can also reply with the local clone's absolute path."
        );
    }
    format!(
        "{project} projesi {host} uzak host'unda. Reviewer üzerinde nerede çalışsın: YEREL KOPYA (her review \
öncesi git pull --ff-only, uzağa yazılmaz), UZAK (uzak host'ta çalışır; sürücü ve uzak eylem kapıları gerekir) ya da vazgeç \
(review yok)? Yerel kopyanın mutlak yolunu da yazabilirsin."
    )
}

/// `ownership()`in uzak kolun okuduğu iki haritası: `owners` {proje: sahip kimlik}, `hosts` {proje: uzak host}.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnIndex {
    pub owners: BTreeMap<String, String>,
    pub hosts: BTreeMap<String, String>,
}

/// `steward.Project`in uzak kolun okuduğu alanları.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteProject {
    /// "", "ask", "local", "remote", "off".
    pub review_where: String,
    pub local_path: String,
    /// `Project.host` (soru metninde geçer).
    pub host: String,
}

/// Sahiplik indeksi + proje kayıtları (Python: `web_review.ownership()` + `sw.load_projects(sid)`).
pub trait RemoteOwnership: Send + Sync {
    /// `ownership()`: okuma hatası = boş indeks (Python `except Exception: {}`).
    fn index(&self) -> OwnIndex;
    /// `sw.load_projects(sid).get(name)`; okuma hatası ya da kayıt yok = `None`.
    fn project(&self, sid: &str, name: &str) -> Option<RemoteProject>;
    /// `steward_config(sid).lang` (`getattr(cfg, "lang", "tr")`).
    fn lang(&self, _sid: &str) -> String {
        "tr".into()
    }
}

/// `steward.Question`in uzak kolun okuduğu alanları.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteQuestion {
    pub id: String,
    pub project: String,
    /// "open" ya da cevaplanmış.
    pub status: String,
    pub created_at: f64,
    pub source: String,
}

/// Soru deposu (Python: `sw.load_questions/add_question/upsert_project` + `set_notifier` bildiricisi).
pub trait RemoteQuestions: Send + Sync {
    /// `sw.load_questions(paths_for(sid))` (tüm kaynaklar); `Err` = Python istisnası (çağıran boş sayar).
    fn load(&self, sid: &str) -> Result<Vec<RemoteQuestion>, String>;
    /// `sw.add_question(project, text, source=ASK_SOURCE, options=<options>, paths=paths_for(sid))`. `Err` çağırana yayılır.
    fn add(
        &self,
        sid: &str,
        project: &str,
        text: &str,
        options: &[&str],
    ) -> Result<RemoteQuestion, String>;
    /// `sw.upsert_project(project, paths=paths_for(sid), review_where="ask")`; `Err` yutulur.
    fn mark_asked(&self, sid: &str, project: &str) -> Result<(), String>;
    /// `_NOTIFY_FN(sid, q)` (bildirici bağlı değilse hiçbir şey yapmaz; hata yutulur).
    fn notify(&self, sid: &str, q: &RemoteQuestion);
}

fn idx_or<'a>(
    own: &dyn RemoteOwnership,
    idx: Option<&'a OwnIndex>,
    hold: &'a mut Option<OwnIndex>,
) -> &'a OwnIndex {
    match idx {
        Some(i) => i,
        None => hold.insert(own.index()),
    }
}

/// `remote_projects(idx)`: {ad: (sahip kimlik, proje)}: tek sahipli, uzak `host`'lu projeler (sahip kararı `review_where` burada).
pub fn remote_projects(
    own: &dyn RemoteOwnership,
    idx: Option<&OwnIndex>,
) -> BTreeMap<String, (String, RemoteProject)> {
    let mut hold = None;
    let idx = idx_or(own, idx, &mut hold);
    let mut out = BTreeMap::new();
    for name in idx.hosts.keys() {
        let Some(sid) = idx.owners.get(name).filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Some(p) = own.project(sid, name) {
            out.insert(name.clone(), (sid.clone(), p));
        }
    }
    out
}

/// `RemoteReviewDriver._owner()`: `remote_projects().get(project)[0]`, yoksa `default`. Gerçek `RemoteReviewIo::owner_of` bunu kullanır.
pub fn owner_of(own: &dyn RemoteOwnership, project: &str) -> String {
    remote_projects(own, None)
        .get(project)
        .map_or_else(|| "default".to_string(), |e| e.0.clone())
}

/// Uzak kolun işletim yüzü (bir reviewer kimliği için).
pub struct RemoteOps {
    own: Arc<dyn RemoteOwnership>,
    questions: Arc<dyn RemoteQuestions>,
    io: Arc<dyn RemoteReviewIo>,
    runner: Arc<Runner>,
    wired: bool,
    background: bool,
    swept_at: Mutex<HashMap<String, f64>>,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Kilit düşünce bırakılır (süpürücü panik etse bile `_REVIEW_LOCK` takılı kalmaz).
struct ReviewLock<'a>(&'a Runner);

impl Drop for ReviewLock<'_> {
    fn drop(&mut self) {
        self.0.unlock_review();
    }
}

/// Süpürülüyor işareti düşünce kalkar (`finally: _SWEEPING.discard`).
struct SweepMark<'a>(&'a Runner, &'a str);

impl Drop for SweepMark<'_> {
    fn drop(&mut self) {
        self.0.slots().end_sweep(self.1);
    }
}

impl RemoteOps {
    pub fn new(
        own: Arc<dyn RemoteOwnership>,
        questions: Arc<dyn RemoteQuestions>,
        io: Arc<dyn RemoteReviewIo>,
        runner: Arc<Runner>,
    ) -> RemoteOps {
        RemoteOps {
            own,
            questions,
            io,
            runner,
            wired: true,
            background: true,
            swept_at: Mutex::new(HashMap::new()),
            handles: Mutex::new(Vec::new()),
        }
    }

    /// `_REMOTE_FN is not None`: sürücü bağlı mı (üretimde hep bağlı; yalnız parite vektörleri kapatır).
    pub fn with_wired(mut self, wired: bool) -> RemoteOps {
        self.wired = wired;
        self
    }

    /// `_REVIEW_BACKGROUND`: uzak doğrulama arka plan iş parçacığında koşar (varsayılan evet; testler kapatır).
    pub fn with_background(mut self, background: bool) -> RemoteOps {
        self.background = background;
        self
    }

    pub fn io(&self) -> &Arc<dyn RemoteReviewIo> {
        &self.io
    }

    pub fn ownership(&self) -> &Arc<dyn RemoteOwnership> {
        &self.own
    }

    pub fn wired(&self) -> bool {
        self.wired
    }

    /// Bağlı kimliğin koşucusu.
    pub fn runner(&self) -> &Arc<Runner> {
        &self.runner
    }

    /// Başlatılan arka plan doğrulama iş parçacıklarını alır (testler `join` eder).
    pub fn take_handles(&self) -> Vec<JoinHandle<()>> {
        std::mem::take(&mut *lock(&self.handles))
    }

    pub fn remote_projects(
        &self,
        idx: Option<&OwnIndex>,
    ) -> BTreeMap<String, (String, RemoteProject)> {
        remote_projects(&*self.own, idx)
    }

    /// `remote_host(project, idx)`: sahip `review_where=remote` seçtiyse projenin uzak host'u, değilse "".
    pub fn remote_host(&self, project: &str, idx: Option<&OwnIndex>) -> String {
        let mut hold = None;
        let idx = idx_or(&*self.own, idx, &mut hold);
        match remote_projects(&*self.own, Some(idx)).get(project) {
            Some((_, p)) if p.review_where == "remote" => {
                idx.hosts.get(project).cloned().unwrap_or_default()
            }
            _ => String::new(),
        }
    }

    /// `remote_driver(project)`: `run_job` için uzak sürücü ya da `None` (yerel proje / `remote` seçilmemiş / sürücü bağlı değil).
    pub fn remote_driver(&self, project: &str) -> Option<Arc<RemoteReviewDriver>> {
        let host = self.remote_host(project, None);
        if host.is_empty() || !self.wired {
            return None;
        }
        Some(Arc::new(RemoteReviewDriver::new(
            self.io.clone(),
            project,
            &host,
        )))
    }

    /// `remote_driver(project) is not None` (`ReviewSettings::is_remote`).
    pub fn is_remote(&self, project: &str) -> bool {
        self.remote_driver(project).is_some()
    }

    /// `remote_ready(project, idx)`: uzak projede koşudan ÖNCE sürücü bağlı mı, kapılar ve uzak klasör tamam mı.
    pub fn remote_ready(&self, project: &str, idx: Option<&OwnIndex>) -> (bool, String) {
        let host = self.remote_host(project, idx);
        if host.is_empty() {
            return (true, String::new());
        }
        if !self.wired {
            return (false, "remote review driver is not wired".into());
        }
        RemoteReviewDriver::new(self.io.clone(), project, &host).ready()
    }

    /// `remote_copy_path(name, idx)`: uzak projenin review edilebilir YEREL kopyası (sahip `local` seçti ve yol git deposu); yoksa "".
    pub fn remote_copy_path(&self, name: &str, idx: Option<&OwnIndex>) -> String {
        match remote_projects(&*self.own, idx).get(name) {
            Some((_, p)) if eligible(&p.review_where, &p.local_path) => p.local_path.clone(),
            _ => String::new(),
        }
    }

    /// `remote_block_reason(project, idx)`: uzak proje review/havuz/export'a alınamıyorsa nedeni, değilse "".
    pub fn remote_block_reason(&self, project: &str, idx: Option<&OwnIndex>) -> String {
        let mut hold = None;
        let idx = idx_or(&*self.own, idx, &mut hold);
        if !idx.hosts.contains_key(project) {
            return String::new();
        }
        let ent = remote_projects(&*self.own, Some(idx));
        let wh = ent.get(project).map_or("", |e| e.1.review_where.as_str());
        match wh {
            "local" => {
                if self.remote_copy_path(project, Some(idx)).is_empty() {
                    "remote project: local copy path is missing or not a git repo (set local_path)"
                        .into()
                } else {
                    String::new()
                }
            }
            "remote" => {
                if self.wired {
                    String::new()
                } else {
                    "remote review driver is not wired".into()
                }
            }
            _ => "remote projects are not reviewed (v1)".into(),
        }
    }

    /// `local_owned_names(idx)`: havuza girebilecek proje adları: tek sahipli ve YEREL ya da sahibin yerel kopya seçtiği uzak proje.
    pub fn local_owned_names(&self, idx: Option<&OwnIndex>) -> Vec<String> {
        let mut hold = None;
        let idx = idx_or(&*self.own, idx, &mut hold);
        let mut out: Vec<String> = idx
            .owners
            .keys()
            .filter(|n| !idx.hosts.contains_key(*n))
            .cloned()
            .collect();
        for n in idx.hosts.keys() {
            if !self.remote_copy_path(n, Some(idx)).is_empty()
                || !self.remote_host(n, Some(idx)).is_empty()
            {
                out.push(n.clone());
            }
        }
        out.sort();
        out
    }

    /// `sweep_remote(now, idx)`: `remote` kipindeki her projede bu süreçte o projenin çalışan işi YOKSA uzaktaki yetim `rvw_<proje>`
    /// oturumunu kapatır (proje başına en çok `SWEEP_EVERY_SECONDS`te bir yoklama). Kapatılan projelerin listesi.
    pub fn sweep_remote(&self, now: f64, idx: Option<&OwnIndex>) -> Vec<String> {
        if !self.wired {
            return Vec::new();
        }
        // bir iş (elle başlatılan dahil) şimdi başlıyor/koşuyor: yarışma, atla
        if !self.runner.try_review_lock() {
            return Vec::new();
        }
        let _g = ReviewLock(&self.runner);
        let mut hold = None;
        let idx = idx_or(&*self.own, idx, &mut hold);
        let mut out = Vec::new();
        for name in self.remote_projects(Some(idx)).keys() {
            let host = self.remote_host(name, Some(idx));
            let last = lock(&self.swept_at)
                .get(name)
                .copied()
                .unwrap_or(-1_000_000_000.0);
            if host.is_empty() || now - last < SWEEP_EVERY_SECONDS {
                continue;
            }
            // yuva kipinde başka projelerin işi sürerken de süpürülür: bu proje o arada başlatılamaz
            if !self
                .runner
                .slots()
                .begin_sweep_if_idle(name, &self.runner.running_keys())
            {
                continue;
            }
            let _m = SweepMark(&self.runner, name);
            lock(&self.swept_at).insert(name.clone(), now);
            if RemoteReviewDriver::new(self.io.clone(), name, &host).sweep() {
                out.push(name.clone());
            }
        }
        out
    }

    /// `ask_remote_choice(cfg, now, idx)`: sahip kararı bilinmeyen (`review_where` ""/"ask") uzak proje için SAHİBE tek soru açar
    /// (TBD#114): yerel kopya / uzak / vazgeç. Aynı anda en çok BİR açık soru; cevabı tanınmayan soru `ASK_RETRY_SECONDS` içinde
    /// yinelenmez. Açılan projeyi döner. `lang` = `getattr(cfg, "lang", "tr")`.
    pub fn ask_remote_choice(
        &self,
        lang: &str,
        now: f64,
        idx: Option<&OwnIndex>,
    ) -> Result<Option<String>, String> {
        let remotes = self.remote_projects(idx);
        let cands: Vec<&String> = remotes
            .iter()
            .filter(|(_, (_, p))| p.review_where.is_empty() || p.review_where == "ask")
            .map(|(n, _)| n)
            .collect();
        if cands.is_empty() {
            return Ok(None);
        }
        let mut qcache: HashMap<String, Vec<RemoteQuestion>> = HashMap::new();
        let mut questions = |sid: &str| -> Vec<RemoteQuestion> {
            qcache
                .entry(sid.to_string())
                .or_insert_with(|| {
                    self.questions
                        .load(sid)
                        .map(|v| v.into_iter().filter(|q| q.source == ASK_SOURCE).collect())
                        .unwrap_or_default()
                })
                .clone()
        };
        for (sid, _) in remotes.values() {
            if questions(sid).iter().any(|q| q.status == "open") {
                return Ok(None);
            }
        }
        for name in cands {
            let (sid, pj) = &remotes[name];
            let mine: Vec<RemoteQuestion> = questions(sid)
                .into_iter()
                .filter(|q| &q.project == name)
                .collect();
            let newest = mine.iter().map(|q| q.created_at).fold(f64::MIN, f64::max);
            if !mine.is_empty() && now - newest < ASK_RETRY_SECONDS {
                continue;
            }
            let q = self
                .questions
                .add(sid, name, &ask_text(name, &pj.host, lang), &ASK_OPTIONS)?;
            let _ = self.questions.mark_asked(sid, name);
            self.io.log_event(
                sid,
                "review_where_asked",
                vec![
                    ("project".into(), name.as_str().into()),
                    ("id".into(), q.id.as_str().into()),
                ],
            );
            self.questions.notify(sid, &q);
            return Ok(Some(name.clone()));
        }
        Ok(None)
    }

    /// D8 `HttpHost::remote_denied(project, rhost)`: `_remote_denied(project, "human", "review_verify", owner, rhost, rhost, None)`;
    /// `owner` = `ownership().owners[project] or "default"`. `Some` = Python'un red yanıtı.
    pub fn http_remote_denied(&self, project: &str, rhost: &str) -> Option<Json> {
        let owner = self
            .own
            .index()
            .owners
            .get(project)
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| "default".into());
        remote_denied(
            &*self.io,
            project,
            "human",
            "review_verify",
            &owner,
            rhost,
            rhost,
        )
    }

    /// D8 `HttpHost::remote_verify(sid, project, rhost, rows)`: `web_review.remote_verify(cfg, project, rhost, rows)` (kimliğin
    /// `Runner`ında, `ProxyVerifyIo` ile). Arka plan iş parçacığı kaydedilir ([`RemoteOps::take_handles`]).
    pub fn http_remote_verify(
        &self,
        sid: &str,
        project: &str,
        rhost: &str,
        rows: &[Map],
    ) -> Option<Json> {
        let cfg = RemoteVerifyCfg {
            sid: sid.to_string(),
            lang: self.own.lang(sid),
        };
        let mut out = self.runner.remote_verify(
            &cfg,
            project,
            rhost,
            rows,
            Arc::new(ProxyVerifyIo::new(self.io.clone())),
            self.background,
        );
        if let Some(h) = out.handle.take() {
            lock(&self.handles).push(h);
        }
        Some(out.json)
    }
}

impl RemoteRuns for RemoteOps {
    /// Açık uzak review oturumları: sahip `rvw_<proje>` adıyla uzak host'ta ÇALIŞAN satırı olan projeler (poller önbelleği; bayat host
    /// ya da önbellekte olmayan host sayılmaz: orada yetim oturumu `sweep_remote` kapatır). Aynı adlı birden çok çalışan satır da açık
    /// sayılır. Sıralı, tekrarsız.
    fn open_remote(&self) -> Vec<String> {
        let idx = self.own.index();
        let mut out: Vec<String> = Vec::new();
        for (project, host) in &idx.hosts {
            if host.is_empty() {
                continue;
            }
            let session = session_name(project);
            let Some(rows) = self.io.cached_rows(host) else {
                continue;
            };
            if !named_rows(&rows, &session).is_empty() && !out.contains(&session) {
                out.push(session);
            }
        }
        out.sort();
        out
    }
}
