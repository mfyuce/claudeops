//! `TickHost` gerçek uygulaması (docs/rs-c9.md bağlama listesi 2). Python karşılıkları: `web_review.project_cwd`
//! (`web_steward._project_cwd` çözücüsü), `available_models`, `rv.claude_catalog`, `_quota_blocking`
//! (`web_steward.quota_blocking`), `usage_state.provider`, `sw.log_event`, `remote_host/remote_ready/local_owned_names/
//! ask_remote_choice/sweep_remote` (hepsi `RemoteOps` delegesi).
//!
//! Hata davranışı Python'la aynı: okunamayan kaynak istisna değil boş/yanlış (model listesi boş, klasör "", kota engeli yok).
//! Gerçek durum kaynağı bu süreçte BULUNAMAYAN iki nokta `TODO(copsdev)` ile işaretlidir (canlı filo satırı, bellekteki taze
//! kota kararı).
use crate::settings::WireCore;
use cops_review_core::py;
use cops_review_run::gitrun::{Exec, RealExec};
use cops_review_run::remote::ops::RemoteOps;
use cops_review_run::tick::TickHost;
use cops_state::json::{Json, Map};
use cops_state::pycompat;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::worldx;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// `usage_state.STALE_SECONDS`.
pub const USAGE_STALE_SECONDS: f64 = 600.0;
/// Sahiplik indeksi + `instances.json` önbelleği (proje başına yeniden okuma tick'i dakikalara uzatırdı: 160 proje).
pub const INDEX_TTL: Duration = Duration::from_secs(5);

pub(crate) fn wall_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `float(x or 0)`; Python'un istisna verdiği değer `None`.
fn float_or_zero(v: Option<&Json>) -> Option<f64> {
    match v {
        Some(v) if v.truthy() => match v {
            Json::Bool(_) => Some(1.0),
            Json::Int(i) => Some(*i as f64),
            Json::BigInt(t) => t.parse::<f64>().ok().filter(|f| f.is_finite()),
            Json::Float(f) => Some(*f),
            Json::Str(s) => pycompat::parse_float(s),
            _ => None,
        },
        _ => Some(0.0),
    }
}

/// `usage_state.provider(name, now)`: `<dir>/usage_state.json` -> sağlayıcı kaydı + `age_secs` + `stale` (`ok_at` 10 dk'dan eski
/// ya da yok = bayat). Dosya yok/bozuk/nesne değil = `{}` (kayıt yok = `Ok(None)`); Python `float()` istisnası = `Err`.
pub fn usage_provider(dir: &Path, name: &str, now: f64) -> Result<Option<Json>, String> {
    let data = std::fs::read_to_string(dir.join("usage_state.json"))
        .ok()
        .and_then(|t| Json::parse(&t).ok())
        .and_then(|j| j.as_object().cloned())
        .unwrap_or_default();
    let bad = || "could not convert usage_state value to float".to_string();
    float_or_zero(data.get("at")).ok_or_else(bad)?;
    let mut found = None;
    match data.get("providers") {
        Some(v) if v.truthy() => {
            let provs = v
                .as_object()
                .ok_or_else(|| "'providers' object has no attribute 'items'".to_string())?;
            for (n, res) in provs {
                let Some(res) = res.as_object() else { continue };
                let ok_at = float_or_zero(res.get("ok_at")).ok_or_else(bad)?;
                let mut row = res.clone();
                let (age, stale) = if ok_at == 0.0 {
                    (Json::Null, true)
                } else {
                    let d = now - ok_at;
                    if !d.is_finite() {
                        return Err("cannot convert float infinity to integer".into());
                    }
                    (Json::Int(d.trunc() as i64), d > USAGE_STALE_SECONDS)
                };
                row.insert("age_secs".into(), age);
                row.insert("stale".into(), Json::Bool(stale));
                if n == name {
                    found = Some(Json::Object(row));
                }
            }
        }
        _ => {}
    }
    Ok(found)
}

fn usable(rec: &Json) -> bool {
    py::truthy(Some(rec)) && py::truthy(rec.get("available")) && !py::truthy(rec.get("stale"))
}

/// `copilot_quota_info(now)`in reset zamanı (`[1]`); taze/uygun kayıt yok ya da okuma hatası = `None`.
pub fn copilot_reset_at(dir: &Path, now: f64) -> Option<f64> {
    let rec = usage_provider(dir, "copilot", now).ok()??;
    if !usable(&rec) {
        return None;
    }
    let entries = rec.get("entries").cloned().unwrap_or(Json::Null);
    let entries = if py::truthy(Some(&entries)) {
        entries
    } else {
        Json::Array(Vec::new())
    };
    let at = py::num(rec.get("at"));
    cops_review_core::limits::parse_copilot_entries(
        &entries,
        now,
        if at == 0.0 { None } else { Some(at) },
    )
    .map(|i| i.1)
}

/// Kimliğin `steward` kökünden (`<dir>/steward` ya da `<dir>/steward/stewards/<sid>`) kimlik adı.
fn sid_of_root(dir: &Path, root: &str) -> Option<String> {
    let root = Path::new(root);
    if root == dir.join("steward") {
        return Some("default".into());
    }
    let parent = root.parent()?;
    if parent == dir.join("steward").join("stewards") {
        return Some(root.file_name()?.to_string_lossy().into_owned());
    }
    None
}

/// `sw.log_event(event, paths=<kimlik>, **fields)`: kök bilinen bir kimliğin köküyse engine `Reader::append_log` (Python ile aynı
/// satır biçimi, kilit, tekilleştirme, db aynası); değilse `<root>/log.jsonl`a yalın ekleme (`default_log_event`).
pub fn log_event_at(dir: &Path, root: &str, event: &str, fields: Vec<(String, Json)>) {
    let now = wall_now();
    match sid_of_root(dir, root) {
        Some(sid) => {
            let f: Vec<(&str, Json)> = fields
                .iter()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .collect();
            Reader::new(dir).append_log(&sid, event, f, now);
        }
        None => cops_review_run::env::default_log_event(root, event, &fields, now),
    }
}

#[derive(Default)]
struct Index {
    at: Option<Instant>,
    /// uzak host'lu proje adları
    hosts: HashMap<String, String>,
    /// `instances.json`: ad -> cwd
    cwd: HashMap<String, String>,
}

type CwdHook = Box<dyn Fn(&str) -> String + Send + Sync>;

/// `TickHost` gerçek uygulaması. `RemoteOps` (kimlik başına bir tane) ve `sid` (reviewer kimliği; soru dili ona göre) verilir.
pub struct WireTickHost {
    core: Arc<WireCore>,
    ops: Arc<RemoteOps>,
    sid: String,
    exec: Box<dyn Exec>,
    live_cwd: Option<CwdHook>,
    index: Mutex<Index>,
}

impl WireTickHost {
    /// `WireSettings::bind_remote(&ops)` ayrıca çağrılmalı (`is_remote/remote_driver` bu `ops` ile tutarlı kalsın; döngü, bkz.
    /// `settings.rs` modül belgesi).
    pub fn new(core: Arc<WireCore>, ops: Arc<RemoteOps>, sid: &str) -> WireTickHost {
        WireTickHost {
            core,
            ops,
            sid: sid.to_string(),
            exec: Box::new(RealExec::from_process_env()),
            live_cwd: None,
            index: Mutex::new(Index::default()),
        }
    }

    /// git kapısı (varsayılan: `RealExec::from_process_env`; testler sahte verir).
    pub fn with_exec(mut self, exec: Box<dyn Exec>) -> WireTickHost {
        self.exec = exec;
        self
    }

    /// `_project_cwd`in ilk basamağı: canlı filo satırı (`fleet_status`/`find_sessions`); dolu dönerse o kazanır. Varsayılan YOK.
    // TODO(copsdev): Python `_project_cwd` önce canlı filo satırına (`fleet_status`), instance kaydı yoksa `find_sessions()`a bakar;
    // bu crate'te canlı oturum listesi yok. Bağlanmazsa yalnız `instances.json` kaydı kullanılır (kayıtsız oturum klasörü "" çıkar).
    pub fn with_live_cwd(mut self, f: CwdHook) -> WireTickHost {
        self.live_cwd = Some(f);
        self
    }

    pub fn ops(&self) -> &Arc<RemoteOps> {
        &self.ops
    }

    fn index(&self) -> std::sync::MutexGuard<'_, Index> {
        let mut g = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        if g.at.is_some_and(|t| t.elapsed() < INDEX_TTL) {
            return g;
        }
        let r = Reader::new(self.core.dir());
        // `_name_host`: bozuk ayar/indeks korumayı bozmasın, yerel say (boş)
        g.hosts = r
            .settings()
            .and_then(|s| r.ownership_index(&s))
            .map(|i| i.hosts.into_iter().collect())
            .unwrap_or_default();
        g.cwd = r
            .instance_index()
            .into_iter()
            .map(|(n, (cwd, _))| (n, cwd))
            .collect();
        g.at = Some(Instant::now());
        g
    }
}

impl TickHost for WireTickHost {
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>) {
        log_event_at(self.core.dir(), root, event, fields);
    }

    fn now(&self) -> f64 {
        wall_now()
    }

    /// `web_steward._project_cwd`: uzak host'lu proje = "" (yerel dosya sistemi ASLA); canlı satır; `instances.json` kaydı.
    fn project_cwd(&self, name: &str) -> String {
        if self.index().hosts.contains_key(name) {
            return String::new();
        }
        if let Some(c) = self
            .live_cwd
            .as_ref()
            .map(|f| f(name))
            .filter(|c| !c.is_empty())
        {
            return c;
        }
        self.index().cwd.get(name).cloned().unwrap_or_default()
    }

    fn remote_host(&self, project: &str) -> String {
        self.ops.remote_host(project, None)
    }

    fn remote_choice(&self, name: &str) -> Option<(String, String)> {
        self.ops
            .remote_projects(None)
            .get(name)
            .map(|(_, p)| (p.review_where.clone(), p.local_path.clone()))
    }

    fn remote_ready(&self, project: &str) -> (bool, String) {
        self.ops.remote_ready(project, None)
    }

    fn local_owned_names(&self) -> Vec<String> {
        self.ops.local_owned_names(None)
    }

    /// `available_models()`: (agy, Evren); her kaynak ayrı korunur (hata = boş liste; `ucli_live` hep sabit yedekle doludur).
    fn available_models(&self) -> (Vec<String>, Vec<String>) {
        (self.core.agy_models(), self.core.evren_models())
    }

    fn claude_catalog(&self) -> Map {
        self.core.claude_catalog()
    }

    /// `web_steward.quota_blocking()`: kota bekçisinin SON kararı `drain|shutdown|stop` mu. Python kararı bellekte tutar ve mod
    /// kapalıyken siler; burada kalıcı aynası `steward/quota.json` okunur ve `steward_quota.mode` `manual|auto` değilse engel yok sayılır
    /// (kapatılmış bekçinin bayat kararı reviewer'ı kilitlemesin).
    // TODO(copsdev): bellekteki taze karar (Python süreci) bir yoklama kadar önde olabilir; Rust süreci yalnız dosyayı görür
    // (engine `shadow.rs` ile aynı sınır).
    fn quota_blocking(&self) -> bool {
        let r = Reader::new(self.core.dir());
        let mode = r
            .settings()
            .ok()
            .and_then(|s| {
                s.get("steward_quota")
                    .and_then(|c| c.get("mode"))
                    .filter(|m| m.truthy())
                    .map(py::to_str)
            })
            .unwrap_or_else(|| "off".into());
        matches!(mode.as_str(), "manual" | "auto")
            && worldx::quota_blocking(&r.state_root().join("steward").join("quota.json"))
    }

    fn usage_provider(&self, name: &str, now: f64) -> Result<Option<Json>, String> {
        usage_provider(self.core.dir(), name, now)
    }

    /// `ask_remote_choice(cfg, now)`: `lang` = reviewer kimliğinin `steward_config(sid).lang`.
    fn ask_remote_choice(&self, now: f64) -> Result<Option<String>, String> {
        let lang = self.ops.ownership().lang(&self.sid);
        self.ops.ask_remote_choice(&lang, now, None)
    }

    fn sweep_remote(&self, now: f64) -> Result<Vec<String>, String> {
        Ok(self.ops.sweep_remote(now, None))
    }

    fn exec(&self) -> &dyn Exec {
        &*self.exec
    }
}
