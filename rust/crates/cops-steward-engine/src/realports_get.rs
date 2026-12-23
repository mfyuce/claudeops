//! Dilim 75: `cops-ep-steward::getports::GetPorts`in GERÇEK uygulaması (`cops-stewardd` HTTP yüzü: `state`, `list`, `projects`, `summary`,
//! `jobs`, `services`, `file`, `context`, `cards`, `review/lessons`). SALT OKUMA: belgeler [`Reader::read_only`] ile okunur.
//!
//! [`RealGetPorts`] İSTEK BAŞINA kurulur ([`factory`]): canlı tarama ve belge sayımları bir istekte en çok bir kez yapılır, istekler
//! arasında bayat veri taşınmaz. Süreç belleği (`StewardContext`) iki yerdedir: `recent` = [`crate::tickpost::recent_of`],
//! `last_tick`/`idle_why` = [`RuntimeBook`] (tick döngüsü yazar). Bilinmeyen her şey `None` = istek Python'a:
//! - kimlik bu süreçte tutulmuyor, bayrağı `rust` değil ya da henüz tick koşmadı ([`GetPorts::runtime`]);
//! - uzak projeli kimlikte host önbelleği yok (`--wire-sess` verilmedi): durum dökümündeki satırların tazeliği bilinemez;
//! - `cards_busy`: kart işini bugün yalnız Python koşturur, kilidi başka süreçtedir.
//!
//! Python ile bilinçli farklar: `ctx.conflicts` son tick'ten değil istek anındaki sahiplik indeksinden; `remote_hosts.<host>.api`
//! hep `null` (bu süreç `session/facts` yetenek yoklaması yapmıyor = Python'un "henüz yoklanmadı"sı).
use crate::callers::CwdResolver;
use crate::engine::{flag_of, Engine};
use crate::live::LiveFacts;
use crate::reader::{Doc, Reader};
use crate::realports::RealRemoteIo;
use crate::shadowdb::ShadowRow;
use crate::storewrite::StoreWriter;
use crate::tickloop::TickReport;
use crate::todofs::TodoFs;
use cops_ep_steward::getports::{GetPorts, LiveSession, Runtime};
use cops_hosts::health::{health_view, host_fresh, Breaker};
use cops_procscan::{find_sessions, CpuMode, Session};
use cops_providers::Cli;
use cops_state::{Json, Map};
use cops_steward_core::report;
use cops_steward_core::types::World;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// py `_git_short` zaman aşımı ve satır sınırı.
const GIT_TIMEOUT: Duration = Duration::from_secs(5);
const GIT_LINES: usize = 20;

fn js(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

fn wall_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// ── süreç belleği ────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct TickNote {
    last_tick: Map,
    idle_why: Json,
}

/// py `StewardContext.last_tick` + `idle_why`, kimlik başına (yalnız motorun kilidini tuttuğu kimlikler) ve şu an kilidi bu süreçte
/// olan kimlikler (POST yüzünün kapısı, [`crate::realports_post`]).
#[derive(Default)]
pub struct RuntimeBook(Mutex<HashMap<String, TickNote>>, Mutex<HashSet<String>>);

impl RuntimeBook {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, TickNote>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Bir tick bitti. `idle_why` hesaplanamadıysa önceki değer kalır (Python gibi).
    pub fn note(&self, trigger: &str, row: &ShadowRow, rep: &TickReport) {
        // kuru eylemler yalnız uygulanan tick'te `would:` olarak kaydedildi
        let dry = if rep.state == "applied" {
            serde_json::from_str::<Vec<Value>>(&row.dry).map_or(0, |v| v.len())
        } else {
            0
        };
        let error = if !rep.error.is_empty() {
            rep.error.as_str()
        } else if !row.error.is_empty() {
            row.error.as_str()
        } else {
            rep.state.strip_prefix("precheck:").unwrap_or("")
        };
        let mut last_tick = Map::new();
        last_tick.insert("at".into(), Json::Float(row.at));
        last_tick.insert("trigger".into(), Json::from(trigger));
        last_tick.insert("actions".into(), Json::Int(rep.results.len() as i64));
        last_tick.insert("dry".into(), Json::Int(dry as i64));
        last_tick.insert("error".into(), Json::from(error));
        let why = row
            .idle_why
            .as_deref()
            .and_then(|t| Json::parse(t).ok())
            .map(|by| {
                let mut m = Map::new();
                m.insert("at".into(), Json::Float(row.at));
                m.insert("by".into(), by);
                Json::Object(m)
            });
        let mut book = self.lock();
        let idle_why = why
            .or_else(|| book.get(&row.sid).map(|n| n.idle_why.clone()))
            .unwrap_or_else(Json::object);
        book.insert(
            row.sid.clone(),
            TickNote {
                last_tick,
                idle_why,
            },
        );
    }

    /// Kilidi bu süreçte olan kimlikler (tur başında, `Owner::sync` sonrası).
    pub fn set_held(&self, sids: HashSet<String>) {
        *self.1.lock().unwrap_or_else(|e| e.into_inner()) = sids;
    }

    /// Kimliğin motor kilidi bu süreçte mi.
    pub fn holds(&self, sid: &str) -> bool {
        self.1
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(sid)
    }

    /// Kimlik artık bu süreçte değil (bayrak Python'a döndü ya da kilit yok).
    pub fn forget(&self, sid: &str) {
        self.lock().remove(sid);
    }

    fn get(&self, sid: &str) -> Option<TickNote> {
        self.lock().get(sid).cloned()
    }
}

// ── uzak host önbelleği ──────────────────────────────────────────────────────────────────────────────────────────────

/// Bir host'un önbellekteki hâli.
#[derive(Debug, Clone, Default)]
pub struct HostSeen {
    /// `hosts.get_host(host) is not None`.
    pub known: bool,
    /// `_host_fresh(_remote.status(host))`.
    pub fresh: bool,
    /// `_backing_off(host, now)`.
    pub backing_off: bool,
    /// `sessions` + `closed` satırları.
    pub rows: Vec<Value>,
}

/// Uzak host poller önbelleği (ağa GİTMEZ).
pub trait RemoteReads: Send + Sync {
    /// py `_remote_running_listing(world)`.
    fn running(&self, world: &World) -> Vec<Doc>;
    /// py `remote_health(hosts)`.
    fn health(&self, hosts: &[String]) -> Value;
    /// Host'un kaydı ve önbellek satırları; `None` = bilinmiyor (istek Python'a).
    fn seen(&self, _host: &str) -> Option<HostSeen> {
        None
    }
}

/// `LiveWire`in federasyonu üzerinden okuma ([`crate::live_wire::LiveWire::remote_reads`]).
pub struct FedReads {
    pub fed: Arc<cops_hosts::Federation>,
    pub rt: tokio::runtime::Handle,
    pub breaker: Arc<Breaker>,
}

impl RemoteReads for FedReads {
    fn running(&self, world: &World) -> Vec<Doc> {
        let mut io = RealRemoteIo::new(self.fed.clone(), self.rt.clone(), self.breaker.clone());
        crate::cardjob::remote_running_listing(world, &mut io)
    }

    fn health(&self, hosts: &[String]) -> Value {
        let now = wall_now();
        let book = &self.fed.book;
        let rows: Doc = hosts
            .iter()
            .map(|h| {
                let row = health_view(
                    book.cached(h).as_ref(),
                    book.last_ok_at(h),
                    book.last_try_at(h),
                    self.breaker.backing_off(h, now),
                    None,
                    now,
                );
                (h.clone(), row)
            })
            .collect();
        Value::Object(rows)
    }

    fn seen(&self, host: &str) -> Option<HostSeen> {
        let now = wall_now();
        let st = self.fed.book.cached(host);
        Some(HostSeen {
            known: self.fed.source.load().iter().any(|h| h.name == host),
            fresh: host_fresh(st.as_ref(), self.fed.book.last_ok_at(host), now),
            backing_off: self.breaker.backing_off(host, now),
            rows: st.map_or_else(Vec::new, |s| {
                s.sessions.iter().chain(&s.closed).cloned().collect()
            }),
        })
    }
}

// ── kapılar ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Süreç ömürlü bağlam (istekler paylaşır).
pub struct GetEnv {
    pub state_dir: PathBuf,
    pub home: String,
    pub scan: cops_procscan::Config,
    pub tmux: cops_tmux::Tmux,
    pub book: Arc<RuntimeBook>,
    /// `None` = uzak önbellek yok: uzak projeli kimliğin `state`i Python'a.
    pub remote: Option<Arc<dyn RemoteReads>>,
}

impl GetEnv {
    pub fn new(
        home: &str,
        state_dir: &Path,
        tmux: cops_tmux::Tmux,
        book: Arc<RuntimeBook>,
        remote: Option<Arc<dyn RemoteReads>>,
    ) -> GetEnv {
        GetEnv {
            state_dir: state_dir.to_path_buf(),
            home: home.to_string(),
            scan: cops_procscan::Config::for_dirs(Path::new(home), state_dir),
            tmux,
            book,
            remote,
        }
    }
}

/// İstek başına kapı kurucusu (`httpface::Ctx::plus`).
pub type PortsFactory = Arc<dyn Fn() -> Box<dyn GetPorts> + Send + Sync>;

pub fn factory(env: GetEnv) -> PortsFactory {
    let env = Arc::new(env);
    Arc::new(move || -> Box<dyn GetPorts> { Box::new(RealGetPorts::new(env.clone())) })
}

/// Proje adı -> (açık TBD, açık TODO).
type Counts = HashMap<String, (Option<i64>, Option<i64>)>;

pub struct RealGetPorts {
    env: Arc<GetEnv>,
    reader: Reader,
    scan: OnceLock<Option<Vec<Session>>>,
    counts: Mutex<HashMap<String, Arc<Counts>>>,
}

impl RealGetPorts {
    pub fn new(env: Arc<GetEnv>) -> RealGetPorts {
        RealGetPorts {
            reader: Reader::read_only(&env.state_dir),
            env,
            scan: OnceLock::new(),
            counts: Mutex::new(HashMap::new()),
        }
    }

    /// `find_sessions(measure_cpu=False)`; `/proc` ya da `sessions/` listelenemediyse `None` ("oturum yok" sayılmaz).
    fn sessions(&self) -> Option<&[Session]> {
        self.scan
            .get_or_init(|| {
                let scan = find_sessions(&self.env.scan, CpuMode::Skip);
                let failed =
                    scan.diag.proc_root_error.is_some() || scan.diag.sessions_dir_error.is_some();
                (!failed).then_some(scan.sessions)
            })
            .as_deref()
    }

    /// Kimliğin bütün projeleri BİR kez sayılır (`state` hepsini sorar; klasör çözücü proje başına yeniden kurulmaz).
    fn counts(&self, sid: &str) -> Arc<Counts> {
        let mut all = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = all.get(sid) {
            return c.clone();
        }
        let mut out = Counts::new();
        // okunamayan çözücü/projeler = sayı yok (Python her projede istisnayı yutar, anahtar eklenmez)
        if let (Ok(projects), Ok(resolver)) = (
            self.reader.projects(sid),
            CwdResolver::snapshot(&self.env.state_dir),
        ) {
            let cwd_of = resolver.as_fn();
            let fs = TodoFs::new(&projects, &cwd_of);
            for n in projects.keys() {
                out.insert(n.clone(), (fs.open_tbd(n), fs.open_work(n, false)));
            }
        }
        let out = Arc::new(out);
        all.insert(sid.to_string(), out.clone());
        out
    }

    fn world(&self, sid: &str) -> Option<World> {
        let settings = self.reader.settings().ok()?;
        let cfg = self.reader.config(&settings, sid).ok()?;
        let index = self.reader.ownership_index(&settings).ok()?;
        let state = self.reader.state(sid).ok()?;
        Some(self.reader.world(sid, &cfg, &index, &state, None))
    }

    /// py `_note_conflicts`: kimliğin projelerinden başka kimlikte de görünenler, ada göre.
    fn conflicts(&self, sid: &str) -> Option<Vec<Json>> {
        let settings = self.reader.settings().ok()?;
        let index = self.reader.ownership_index(&settings).ok()?;
        let projects = self.reader.projects(sid).ok()?;
        let mut mine: Vec<&String> = projects
            .keys()
            .filter(|n| index.conflicts.contains_key(n.as_str()))
            .collect();
        mine.sort();
        Some(mine.into_iter().map(|n| Json::from(n.as_str())).collect())
    }
}

impl GetPorts for RealGetPorts {
    fn live(&self) -> Option<Vec<LiveSession>> {
        Some(
            self.sessions()?
                .iter()
                .map(|s| LiveSession {
                    name: s.name.clone(),
                    cwd: s.cwd.clone(),
                    sid: s.sid.clone(),
                    cli: s.cli.clone(),
                    model: s.model.clone(),
                })
                .collect(),
        )
    }

    fn remote_running(&self, sid: &str) -> Option<Vec<Json>> {
        let world = self.world(sid)?;
        if world.hosts.is_empty() {
            return Some(Vec::new());
        }
        let rows = self.env.remote.as_ref()?.running(&world);
        Some(rows.into_iter().map(|r| js(&Value::Object(r))).collect())
    }

    fn open_tbd(&self, sid: &str, project: &str) -> Option<i64> {
        self.counts(sid).get(project)?.0
    }

    fn open_work(&self, sid: &str, project: &str) -> Option<i64> {
        self.counts(sid).get(project)?.1
    }

    fn remote_health(&self, hosts: &[String]) -> Option<Json> {
        Some(js(&self.env.remote.as_ref()?.health(hosts)))
    }

    fn brain_running(&self, brain: &str) -> Option<bool> {
        Some(self.sessions()?.iter().any(|s| s.name == brain))
    }

    fn runtime(&self, sid: &str) -> Option<Runtime> {
        let note = self.env.book.get(sid)?;
        if flag_of(&self.env.state_dir, sid) != Engine::Rust {
            return None;
        }
        let store = StoreWriter::new(&self.env.state_dir, sid);
        Some(Runtime {
            last_tick: note.last_tick,
            recent: crate::tickpost::recent_of(&store).iter().map(js).collect(),
            idle_why: note.idle_why,
            conflicts: self.conflicts(sid)?,
        })
    }

    fn cards_busy(&self) -> Option<bool> {
        None
    }

    fn git_short(&self, cwd: &str) -> Option<String> {
        Some(git_short(cwd, GIT_TIMEOUT))
    }

    fn last_exchange(&self, cli: &str, cwd: &str, sid: Option<&str>) -> Option<Json> {
        let live = LiveFacts::new(
            self.env.scan.clone(),
            &self.env.home,
            &self.env.state_dir.to_string_lossy(),
            self.env.tmux.clone(),
        );
        let ex = live.with_live(wall_now(), |l| l.last_exchange(Cli::parse(cli), cwd, sid));
        let mut m = Map::new();
        if let Some(e) = ex {
            m.insert("user".into(), js(&e.user.to_value()));
            m.insert("assistant".into(), js(&e.assistant.to_value()));
        }
        Some(Json::Object(m))
    }

    fn summary_text(&self, sid: &str, date: &str, lang: &str) -> Option<String> {
        let state = self.reader.state(sid).ok()?;
        let questions = self.reader.questions(sid).ok()?;
        let ideas = self.reader.ideas(sid).ok()?;
        let log = std::fs::read(self.reader.root(sid).join("log.jsonl")).unwrap_or_default();
        let entries = report::log_entries_for_date(&log, date);
        let orphans = crate::ticktail::orphan_summary(&self.env.state_dir);
        Some(report::summary_text(
            date,
            lang,
            &state,
            &questions,
            &ideas,
            &entries,
            orphans.as_ref(),
        ))
    }

    fn today(&self) -> String {
        chrono::Local::now().format("%Y-%m-%d").to_string()
    }
}

/// py `_git_short`: `git status --short --branch`, en çok 20 satır; çıkış koduna BAKILMAZ, zaman aşımı/UTF-8 dışı/hata = `""`.
/// Çıktı ayrı iş parçacığında okunur: çok dosyalı depoda boru dolup git'i kilitlemesin.
fn git_short(cwd: &str, timeout: Duration) -> String {
    let child = Command::new("git")
        .args(["-C", cwd, "status", "--short", "--branch"])
        .env("GIT_OPTIONAL_LOCKS", "0") // salt okuma: index tazelenip yazılmasın
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return String::new();
    };
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let ok = out.read_to_end(&mut buf).is_ok();
            let _ = tx.send(ok.then_some(buf));
        });
    }
    let got = rx.recv_timeout(timeout);
    if got.is_err() {
        #[allow(clippy::disallowed_methods)] // yalnız burada başlatılan git çocuğu (zaman aşımı)
        let _ = child.kill();
    }
    let _ = child.wait();
    let text = got
        .ok()
        .flatten()
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();
    cops_state::pycompat::strip(&text)
        .lines()
        .take(GIT_LINES)
        .collect::<Vec<_>>()
        .join("\n")
}
