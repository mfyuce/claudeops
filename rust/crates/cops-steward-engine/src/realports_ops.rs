//! Dilim 77 (R1-04): sahibin bir kimliği İŞLETMESİ için gereken POST uçları, `cops-stewardd` yüzünde: `answer`, `ask`, `directive`,
//! `restart`, `stop`, `handover`, `idea/export`, `tick` ve `tour` (elle) ve telefon sayfasının cevabı (`POST /q/<id>`). Karar ve akış
//! [`crate::qa_in`], [`crate::directive_in`], [`crate::ideaexport`]tedir; burası onları GERÇEK kapılara bağlar.
//!
//! Koşul: `--apply` + `--wire-sess` ([`Ops`] yoksa hepsi eskisi gibi Python'a), kimliğin bayrağı `rust` ve kilidi bu süreçte.
//! - Oturum eylemleri kimliğin tick kilidi altındadır (Python `_ctx(sid).lock`); anlık görüntü kilit ALINDIKTAN sonra kurulur.
//! - Durdurma yalnız TAM oturum adıyla, tick'in kullandığı `SessionSvc` kill kuralından; devir aynı [`SessOps::act_handover`]. Hedef
//!   adı motorun kapısından (`directive_in::gate`) geçer.
//! - `Pass` yalnız hiçbir şey yazılmadan: uzak host'lu hedef (uzak yaşam döngüsü Rust'ta yok), okunamayan durum ya da süreç listesi. Yazdıktan sonra düşen iş `Partial`.
//!
//! Python'dan bilinçli farklar: durdurma her zaman tam adla (Python taban ada da çözer); yeniden başlatma eski sürecin çıktığını
//! görmeden yönergeyi göndermez; teslim kaydı ayrı dosyada (`directive_in::ENGINE_DELIVERIES_FILE`); beynin `session_busy` denetimi
//! durum dökümünden değil canlı taramadan; `answer_gate` eklentisi yok = `ask_gate` kapalı düşer.
use crate::apply::{DirectiveReq, Effects};
use crate::callers::{real_now, CwdResolver, ExportInputs, SystemClock};
use crate::directive_in::{
    delivery_put, directive_status, http_directive, http_handover, http_restart, http_stop,
    run_queued, DirCtx, DirPorts, DirState,
};
use crate::engine::{flag_of, Engine};
use crate::gate::{locate, GateOwned};
use crate::ideaexport::{idea_export, ExportCtx};
use crate::localsess::LocalSess;
use crate::persist::GitCli;
use crate::qa_in::{
    find_question_in, http_answer, http_ask, known_sids, question_page, JobRedSeen, QaCtx, QaPorts,
};
use crate::reader::Reader;
use crate::realfx::{DirectivePorts, ModelOf, RealEffects, SessOps};
use crate::realports_brain::with_tick_lock;
use crate::realports_get::RuntimeBook;
use crate::remotesess::RemoteIo;
use crate::shadowdb::ShadowRow;
use crate::storewrite::{urandom_hex, StoreWriter};
use crate::tickloop::TickReport;
use crate::tododoc::DocEnv;
use cops_ep_steward::post::EngineOut;
use cops_review_run::localcopy;
use cops_state::roster::Roster;
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::pyc;
use cops_steward_core::types::{Project, Question, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const TICK_PATH: &str = "/api/steward/tick";
pub const TOUR_PATH: &str = "/api/steward/tour";
const EXPORT_PATH: &str = "/api/steward/idea/export";
const QA_PATHS: [&str; 2] = ["/api/steward/answer", "/api/steward/ask"];
const SESSION_PATHS: [&str; 4] = [
    "/api/steward/directive",
    "/api/steward/restart",
    "/api/steward/stop",
    "/api/steward/handover",
];
/// py `BG_SHELL_REPORT_SECONDS`.
const BG_SHELL_REPORT_SECONDS: f64 = 1800.0;
/// Elle tick ve tur için en uzun bekleme (`copsd::engine_proxy` 600 sn bekler).
const TICK_WAIT: Duration = Duration::from_secs(540);

/// Yol burada mı sunuluyor (kimliğin durumuna bağlı istisnalar: modül başı).
pub fn serves(path: &str) -> bool {
    path == TICK_PATH
        || path == TOUR_PATH
        || path == EXPORT_PATH
        || QA_PATHS.contains(&path)
        || SESSION_PATHS.contains(&path)
}

/// Yerel oturum okumaları (gerçek: [`LiveProbe`]).
pub trait Probe {
    /// Çalışan yerel oturumlar; `None` = süreç listesi okunamadı ("oturum yok" SAYILMAZ).
    fn sessions(&mut self) -> Option<Vec<LocalSess>>;
    fn busy(&mut self, s: &LocalSess) -> bool;
    /// `subagent_active_for(...) and not _shell_only_stale(...)`.
    fn background(&mut self, s: &LocalSess) -> bool;
    fn long_shells(&mut self, live: &[LocalSess]) -> Vec<(String, String, f64)>;
    /// `open_dialog_reason` ("" = yok).
    fn dialog_reason(&mut self, s: &LocalSess) -> String;
    /// `strip_ansi(tmux_capture(name))`.
    fn pane(&mut self, name: &str) -> String;
}

/// [`crate::live::LiveFacts`] üzerinden.
pub struct LiveProbe(pub crate::live::LiveFacts);

impl Probe for LiveProbe {
    fn sessions(&mut self) -> Option<Vec<LocalSess>> {
        let s = cops_procscan::find_sessions(self.0.scan_config(), cops_procscan::CpuMode::Skip);
        if s.diag.proc_root_error.is_some() || s.diag.sessions_dir_error.is_some() {
            return None;
        }
        Some(
            s.sessions
                .into_iter()
                .map(|s| LocalSess {
                    name: s.name,
                    cli: s.cli,
                    cwd: s.cwd,
                    sid: s.sid,
                    pid: s.pid,
                })
                .collect(),
        )
    }
    fn busy(&mut self, s: &LocalSess) -> bool {
        self.0.busy(s, real_now())
    }
    fn background(&mut self, s: &LocalSess) -> bool {
        let now = real_now();
        self.0
            .background_active(&s.name, &s.cli, &s.cwd, s.sid.as_deref(), now)
            && !self.0.shell_only_stale(s, now)
    }
    fn long_shells(&mut self, live: &[LocalSess]) -> Vec<(String, String, f64)> {
        let mut tree = crate::tickside::ProcFsTree::from_procscan(self.0.scan_config());
        let who: Vec<(String, i64)> = live
            .iter()
            .map(|s| (s.name.clone(), i64::from(s.pid)))
            .collect();
        crate::tickside::long_bg_shells(&mut tree, &who, BG_SHELL_REPORT_SECONDS, real_now())
    }
    fn dialog_reason(&mut self, s: &LocalSess) -> String {
        crate::localsess::Local::open_dialog_reason(&mut self.0, s)
    }
    fn pane(&mut self, name: &str) -> String {
        crate::localsess::Local::capture_plain(&mut self.0, name).unwrap_or_default()
    }
}

/// `_main_model_effort` açık değerle: (oturum, model, effort) -> kullanılacak (model, effort).
pub type AskedModel = Arc<dyn Fn(&str, &str, &str) -> (String, String)>;

/// Bir kimliğin istek başına kurulan kapıları.
pub struct OpsParts {
    /// Ayar + dünya + host tazeliği (`cfg.brain_name` dolu).
    pub gate: GateOwned,
    /// Tick'in kullandığı uygulayıcı: gönderim, bildirim, iş türü kataloğu.
    pub fx: RealEffects,
    pub dir: Box<dyn DirectivePorts>,
    pub sess: Box<dyn SessOps>,
    pub probe: Box<dyn Probe>,
    pub io: Box<dyn RemoteIo>,
    pub asked_model: AskedModel,
    /// `_project_cli(ad)`.
    pub cli_of: Box<dyn Fn(&str) -> String>,
}

/// Kimlik için kapılar; `None` = şu an kurulamıyor (istek yazılmadan Python'a).
pub type OpsFactory = Arc<dyn Fn(&str) -> Option<OpsParts> + Send + Sync>;

/// Ana döngüye elle tick ya da tur isteği (kaynakları orada). `claimed`i önce alan kazanır: istemcinin vazgeçtiği istek
/// sonradan koşmaz.
pub struct TickAsk {
    pub sid: String,
    /// `tour`: tick yerine beyne tur ([`crate::manualtour`]).
    pub tour: bool,
    claimed: Arc<AtomicBool>,
    reply: Sender<Value>,
}

impl TickAsk {
    /// İsteği koşmak üzere al; `false` = istemci vazgeçti, KOŞMA.
    pub fn claim(&self) -> bool {
        !self.claimed.swap(true, Ordering::SeqCst)
    }
    pub fn answer(&self, v: Value) {
        let _ = self.reply.send(v);
    }
}

/// `cops-stewardd` HTTP yüzünün işletme uçları (süreç ömürlü; klon ucuz).
#[derive(Clone)]
pub struct Ops {
    pub state_dir: PathBuf,
    pub book: Arc<RuntimeBook>,
    pub make: OpsFactory,
    /// Elle tick kanalı; `None` = `tick` Python'a.
    pub ticks: Option<Arc<Mutex<Sender<TickAsk>>>>,
    dirs: DirState,
    red: Arc<Mutex<JobRedSeen>>,
}

/// `POST /q/<id>` sonucu.
#[derive(Debug, PartialEq)]
pub enum Page {
    Html(u16, String),
    /// Soru bu motorun değil; hiçbir şey yazılmadı.
    Pass,
    /// Yazılmış olabilir.
    Partial,
}

/// İstek anlık görüntüsü.
struct Snap {
    parts: OpsParts,
    projects: IndexMap<String, Project>,
    owned: Map<String, Value>,
    cwd: CwdResolver,
}

fn to_reply(path: &str, r: Result<Value, String>) -> EngineOut {
    match r.and_then(|v| Json::parse(&v.to_string()).map_err(|e| format!("{e:?}"))) {
        Ok(j) => EngineOut::Reply(j),
        Err(e) => {
            eprintln!("cops-stewardd: POST {path}: {e}");
            EngineOut::Partial
        }
    }
}

/// py `public_base()`.
fn public_base(dir: &Path) -> String {
    let url = std::fs::read_to_string(dir.join("tunnel_url.txt")).unwrap_or_default();
    let url = url.trim();
    if url.starts_with("http") {
        url.to_string()
    } else {
        String::new()
    }
}

impl Ops {
    pub fn new(
        state_dir: PathBuf,
        book: Arc<RuntimeBook>,
        make: OpsFactory,
        ticks: Option<Sender<TickAsk>>,
    ) -> Ops {
        Ops {
            state_dir,
            book,
            make,
            ticks: ticks.map(|t| Arc::new(Mutex::new(t))),
            dirs: DirState::for_engine(),
            red: Arc::default(),
        }
    }

    /// Bayrak `rust` ve kilit bu süreçte.
    fn ours(&self, sid: &str) -> bool {
        self.book.holds(sid) && flag_of(&self.state_dir, sid) == Engine::Rust
    }

    fn snap(&self, sid: &str) -> Option<Snap> {
        let reader = Reader::new(&self.state_dir);
        let projects = reader.projects(sid).ok()?;
        let owned = reader
            .state(sid)
            .ok()?
            .get("owned")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        Some(Snap {
            cwd: CwdResolver::snapshot(&self.state_dir).ok()?,
            parts: (self.make)(sid)?,
            projects,
            owned,
        })
    }

    /// `sid`: isteğin kimliği; çağıran bayrağı ve kilidi denetledi.
    pub fn post(&self, sid: &str, path: &str, body: &Json) -> EngineOut {
        let Ok(data) = crate::convert::to_value(body) else {
            return EngineOut::Pass;
        };
        if path == TICK_PATH || path == TOUR_PATH {
            return self.main_loop(sid, path);
        }
        if SESSION_PATHS.contains(&path) {
            // süren tick bitene dek beklenmiş olabilir: kimlik bu arada devredildiyse dokunulmaz
            return with_tick_lock(sid, || match self.ours(sid) {
                true => self.session(sid, path, &data),
                false => EngineOut::Pass,
            });
        }
        match path {
            EXPORT_PATH => self.export(sid, &data),
            _ if QA_PATHS.contains(&path) => self.qa_post(sid, path, &data),
            _ => EngineOut::Pass,
        }
    }

    // ── soru/cevap ───────────────────────────────────────────────────────────────────────────────────────────────────

    fn with_qa<R>(
        &self,
        sid: &str,
        brain: bool,
        f: impl FnOnce(&QaCtx<'_>, &mut QaPorts<'_>) -> R,
    ) -> Option<R> {
        let Snap {
            parts,
            projects,
            owned,
            cwd,
        } = self.snap(sid)?;
        let OpsParts {
            gate, fx, mut io, ..
        } = parts;
        let fx = RefCell::new(fx);
        let known = known_sids(&Reader::new(&self.state_dir));
        let base = public_base(&self.state_dir);
        let cfg_of = |_: &str| gate.cfg.clone();
        let env_of = |_: &str| DocEnv {
            world: &gate.world,
            remote_actions: gate.cfg.remote_actions,
            known_hosts: &gate.known_hosts,
            owned: &owned,
        };
        let cwd_of = |n: &str| cwd.resolve(n);
        let index_host = |p: &str| gate.world.host_of(p).to_string();
        let host_of = |p: &str| locate(p, &projects, &gate.world);
        let ctx = QaCtx {
            dir: &self.state_dir,
            sid,
            now: real_now(),
            cfg_of: &cfg_of,
            env_of: &env_of,
            cwd_of: &cwd_of,
            index_host: &index_host,
            host_of: &host_of,
            public_base: &base,
            known_sids: &known,
        };
        let mut notify = |_: &str, t: &str| fx.borrow_mut().notify(t);
        let mut diag = |ev: &str, v: Value| eprintln!("cops-stewardd: {ev}: {v}");
        let mut hex = urandom_hex;
        let mut auto_detail = |q: &Question, _: &str| fx.borrow_mut().auto_detail(&q.id);
        let mut directive = |r: &DirectiveReq| -> Result<Value, String> {
            Ok(Effects::give_directive(&mut *fx.borrow_mut(), r))
        };
        let mut job_kinds = |_: &str| fx.borrow_mut().job_kinds();
        let mut review_where = |q: &Question, s: &str| self.review_where(q, s);
        let mut after_answer = || {}; // `/ws` yayınını copsd vekili yapar
                                      // RED belleğini yalnız beynin cevabı kullanır; sahibin cevabı onu beklemez
        let mut unused = JobRedSeen::default();
        let mut shared = brain.then(|| self.red.lock().unwrap_or_else(|e| e.into_inner()));
        let mut ports = QaPorts {
            io: &mut *io,
            git: &mut GitCli,
            notify: &mut notify,
            diag: &mut diag,
            hex: &mut hex,
            auto_detail: &mut auto_detail,
            answer_gate: None,
            directive: &mut directive,
            job_kinds: &mut job_kinds,
            review_where: &mut review_where,
            after_answer: &mut after_answer,
            job_red: match shared.as_mut() {
                Some(g) => g,
                None => &mut unused,
            },
        };
        let out = f(&ctx, &mut ports);
        Some(out)
    }

    /// py `apply_review_where_answer` (cevap kaydedildikten sonra, kilit dışında).
    fn review_where(&self, q: &Question, sid: &str) {
        let home = cops_state::paths::home_env()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (choice, path) = localcopy::parse_answer(&q.answer, &home);
        let find = |n: &str| localcopy::find_local_copy(n, &localcopy::DEFAULT_ROOTS, &home);
        let store = StoreWriter::new(&self.state_dir, sid);
        if let Err(e) = store.apply_review_where(q, (choice, &path), &find, real_now()) {
            eprintln!("cops-stewardd: review_where {}: {e}", q.id);
        }
    }

    fn qa_post(&self, sid: &str, path: &str, data: &Value) -> EngineOut {
        let answer = path == QA_PATHS[0];
        let brain = data.get("actor").and_then(Value::as_str) == Some("brain");
        let r = self.with_qa(sid, brain, |c, p| match answer {
            true => http_answer(c, p, data),
            false => http_ask(c, p, data),
        });
        r.map_or(EngineOut::Pass, |r| to_reply(path, r))
    }

    /// `POST /q/<id>`: yetki yalnız sorunun kendi anahtarı (panel token'ı buraya iletilmez; formun adresi anahtarı taşır). Soru başka
    /// motorun kimliğindeyse `Pass`.
    pub fn question_answer(&self, qid: &str, key: &str, sid: &str, answer: &str) -> Page {
        let known = known_sids(&Reader::new(&self.state_dir));
        let asked = pyc::strip(sid);
        if !asked.is_empty() && !known.iter().any(|s| s == asked) {
            return Page::Pass;
        }
        let (found, q) = find_question_in(&self.state_dir, &known, qid, key, asked);
        let Some(q) = q.filter(|_| self.ours(&found)) else {
            return Page::Pass;
        };
        let form = json!({"answer": answer});
        let out = self.with_qa(&found, false, |c, p| {
            question_page(c, p, &q.id, key, false, Some(&form), &found, None)
        });
        match out {
            None => Page::Pass,
            Some(Ok((code, html))) => Page::Html(code, html),
            Some(Err(e)) => {
                eprintln!("cops-stewardd: POST /q/{}: {e}", q.id);
                Page::Partial
            }
        }
    }

    // ── fikir dışa aktarma ─────────────────────────────────────────────────────────────────────────────────────────────

    fn export(&self, sid: &str, data: &Value) -> EngineOut {
        let Ok(inp) = ExportInputs::load(&self.state_dir, sid, &SystemClock) else {
            return EngineOut::Pass;
        };
        let Some(Snap {
            mut parts, owned, ..
        }) = self.snap(sid)
        else {
            return EngineOut::Pass;
        };
        let env = DocEnv {
            world: &parts.gate.world,
            remote_actions: parts.gate.cfg.remote_actions,
            known_hosts: &parts.gate.known_hosts,
            owned: &owned,
        };
        let cwd_of = |n: &str| inp.cwd.resolve(n);
        let writer = StoreWriter::new(&self.state_dir, sid);
        let ctx = ExportCtx {
            env: &env,
            writer: &writer,
            sid,
            observe: inp.observe,
            stamp: &inp.stamp,
            now: inp.now,
            cwd_of: &cwd_of,
        };
        to_reply(EXPORT_PATH, Ok(idea_export(&ctx, &mut *parts.io, data)))
    }

    // ── oturum eylemleri (kimlik kilidi altında) ────────────────────────────────────────────────────────────────────────

    fn session(&self, sid: &str, path: &str, data: &Value) -> EngineOut {
        let Some(mut snap) = self.snap(sid) else {
            return EngineOut::Pass;
        };
        let name = match data.get("name") {
            Some(v) if pyc::truthy(v) => pyc::strip(&pyc::str_of(v)).to_string(),
            _ => String::new(),
        };
        if !locate(&name, &snap.projects, &snap.parts.gate.world).is_empty()
            || snap.parts.probe.sessions().is_none()
        {
            return EngineOut::Pass;
        }
        let (r, queued) =
            self.with_dir(sid, snap, path == SESSION_PATHS[1], |c, st, p| match path {
                "/api/steward/directive" => http_directive(c, st, p, data),
                "/api/steward/restart" => http_restart(c, st, p, data),
                "/api/steward/stop" => http_stop(c, p, data),
                _ => http_handover(c, p, data),
            });
        for (did, data) in queued {
            self.start_queued(sid, &did, data);
        }
        to_reply(path, r)
    }

    fn with_dir<R>(
        &self,
        sid: &str,
        snap: Snap,
        restart: bool,
        f: impl FnOnce(&DirCtx<'_>, &mut DirState, &mut dyn DirPorts) -> R,
    ) -> (R, Vec<(String, Value)>) {
        let Snap {
            parts,
            projects,
            owned,
            cwd,
        } = snap;
        let OpsParts {
            gate,
            fx,
            dir,
            sess,
            probe,
            io,
            asked_model,
            cli_of,
        } = parts;
        let env = DocEnv {
            world: &gate.world,
            remote_actions: gate.cfg.remote_actions,
            known_hosts: &gate.known_hosts,
            owned: &owned,
        };
        let cwd_of = |n: &str| cwd.resolve(n);
        let now = real_now();
        let ctx = DirCtx {
            dir: &self.state_dir,
            sid,
            now,
            gate: &gate,
            env: &env,
            cwd_of: &cwd_of,
        };
        let mut ports = OpsPorts {
            ops: self,
            sid,
            gate: &gate,
            projects,
            fx,
            dir,
            sess,
            probe,
            io,
            asked_model,
            cli_of,
            restart,
            queued: Vec::new(),
        };
        let mut st = self.dirs.clone();
        let r = f(&ctx, &mut st, &mut ports);
        (r, ports.queued)
    }

    fn delivery_failed(&self, sid: &str, did: &str, data: &Value, reason: &str) {
        let now = real_now();
        let kw = [
            ("status", json!("failed")),
            ("reason", json!(reason)),
            ("done_at", json!(now)),
        ];
        delivery_put(&self.state_dir, now, &self.dirs, did, &kw);
        let name = data.get("name").map(pyc::str_of).unwrap_or_default();
        StoreWriter::new(&self.state_dir, sid).log(
            "directive_failed",
            vec![
                ("name", Json::from(name.as_str())),
                ("reason", Json::from(reason)),
            ],
            now,
        );
    }

    /// py `_queue_directive` iş parçacığı. İş sessizce ölmez: koşamayan ya da düşen teslim `failed` olur.
    fn start_queued(&self, sid: &str, did: &str, data: Value) {
        let (me, s, d, body) = (self.clone(), sid.to_string(), did.to_string(), data.clone());
        let spawned = std::thread::Builder::new()
            .name(format!("directive-{did}"))
            .spawn(move || {
                let run = || with_tick_lock(&s, || me.deliver(&s, &d, &body));
                let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
                if let Err(why) = out.unwrap_or(Err("crashed")) {
                    me.delivery_failed(&s, &d, &body, why);
                }
            });
        if spawned.is_err() {
            self.delivery_failed(sid, did, &data, "no_thread");
        }
    }

    fn deliver(&self, sid: &str, did: &str, data: &Value) -> Result<(), &'static str> {
        if !self.ours(sid) {
            return Err("engine_changed");
        }
        let mut snap = self.snap(sid).ok_or("state_unreadable")?;
        snap.parts.probe.sessions().ok_or("sessions_unreadable")?;
        self.with_dir(sid, snap, false, |c, st, p| run_queued(c, st, p, did, data));
        Ok(())
    }

    /// `GET /api/steward/directive/status`; `None` = kayıt bu motorda yok (Python'a).
    pub fn delivery_status(&self, raw_query: &str) -> Option<Value> {
        let id = cops_ep_steward::store::param(raw_query, "id").unwrap_or_default();
        let cwd = CwdResolver::snapshot(&self.state_dir).ok()?;
        directive_status(
            &self.state_dir,
            real_now(),
            &|n: &str| cwd.resolve(n),
            &self.dirs,
            &id,
        )
    }

    // ── elle tick / tur ──────────────────────────────────────────────────────────────────────────────────────────────────────

    fn main_loop(&self, sid: &str, path: &str) -> EngineOut {
        let Some(tx) = &self.ticks else {
            return EngineOut::Pass;
        };
        let (reply, got) = std::sync::mpsc::channel();
        let claimed = Arc::new(AtomicBool::new(false));
        let ask = TickAsk {
            sid: sid.to_string(),
            tour: path == TOUR_PATH,
            claimed: claimed.clone(),
            reply,
        };
        let sent = tx.lock().unwrap_or_else(|e| e.into_inner()).send(ask);
        if sent.is_err() {
            return EngineOut::Pass;
        }
        wait_main(path, &got, &claimed, TICK_WAIT)
    }
}

fn wait_main(path: &str, got: &Receiver<Value>, claimed: &AtomicBool, wait: Duration) -> EngineOut {
    match got.recv_timeout(wait) {
        Ok(v) => to_reply(path, Ok(v)),
        Err(RecvTimeoutError::Timeout) if !claimed.swap(true, Ordering::SeqCst) => to_reply(
            path,
            Ok(
                json!({"ok": false, "code": "engine_busy", "error": "the steward engine is busy; the request was not run"}),
            ),
        ),
        // koşuyor ya da koşarken düştü
        Err(_) => EngineOut::Partial,
    }
}

/// Ana döngüdeki tick'in `tick_once` biçimindeki yanıtı. Uygulanmayan tick (`precheck`, kapalı kimlik) `ok: false`.
pub fn tick_reply(row: &ShadowRow, rep: &TickReport) -> Value {
    let list = |t: &str| serde_json::from_str::<Vec<Value>>(t).unwrap_or_default();
    let planned = list(&row.actions);
    let applied = rep.state == "applied";
    let mut started = 0;
    let actions: Vec<Value> = rep
        .results
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let res = &r["result"];
            if matches!(r["kind"].as_str(), Some("start" | "no_work_reopen"))
                && res.get("started") != Some(&Value::Bool(false))
            {
                started += 1;
            }
            let reason = planned
                .get(i)
                .filter(|a| a.get("kind") == r.get("kind") && a.get("name") == r.get("name"))
                .and_then(|a| a.get("reason"))
                .cloned()
                .unwrap_or_else(|| json!(""));
            json!({"kind": r["kind"], "name": r["name"], "reason": reason,
                "ok": res.get("ok").is_some_and(pyc::truthy),
                "detail": res.get("error").filter(|e| pyc::truthy(e)).cloned().unwrap_or_else(|| json!(""))})
        })
        .collect();
    let dry: Vec<Value> = if applied {
        list(&row.dry)
            .iter()
            .map(|a| json!({"kind": a["kind"], "name": a["name"], "reason": a["reason"], "dry": true}))
            .collect()
    } else {
        Vec::new()
    };
    let error = if !rep.error.is_empty() {
        rep.error.clone()
    } else if !row.error.is_empty() {
        row.error.clone()
    } else if let Some(why) = rep.state.strip_prefix("precheck:") {
        why.to_string()
    } else if !applied {
        let why = if row.skipped.is_empty() {
            rep.state.as_str()
        } else {
            row.skipped.as_str()
        };
        format!("tick not applied: {why}")
    } else {
        String::new()
    };
    json!({"ok": error.is_empty(), "error": error, "actions": actions, "dry": dry, "mode": row.mode, "at": row.at,
        "started": started})
}

// ── `DirPorts` ─────────────────────────────────────────────────────────────────────────────────────────────────────────

struct OpsPorts<'a> {
    ops: &'a Ops,
    sid: &'a str,
    gate: &'a GateOwned,
    projects: IndexMap<String, Project>,
    fx: RealEffects,
    dir: Box<dyn DirectivePorts>,
    sess: Box<dyn SessOps>,
    probe: Box<dyn Probe>,
    io: Box<dyn RemoteIo>,
    asked_model: AskedModel,
    cli_of: Box<dyn Fn(&str) -> String>,
    /// `restart`: durdurma sürecin çıkmasını da bekler.
    restart: bool,
    queued: Vec<(String, Value)>,
}

/// Uzak hedef [`Ops::session`]te elendi; buraya gelinirse hiçbir şey yapılmadan ret.
fn remote_unbound(host: &str) -> Value {
    json!({"ok": false, "code": "remote_unbound", "host": host,
        "error": "remote session actions are not available in the rust steward engine"})
}

impl OpsPorts<'_> {
    fn world(&self) -> &World {
        &self.gate.world
    }
}

impl DirPorts for OpsPorts<'_> {
    fn status_payload(&mut self) -> Value {
        // okunamayan liste: hedefin kendisi meşgul sayılmaz ama `live_sessions` de boştur; `Ops::session` bunu önceden eler
        let live = self.probe.sessions().unwrap_or_default();
        let rows: Vec<Value> = live
            .iter()
            .map(|s| json!({"name": s.name, "running": true, "busy": self.probe.busy(s)}))
            .collect();
        json!({"sessions": rows})
    }
    fn live_sessions(&mut self, name: &str) -> Result<Vec<LocalSess>, String> {
        Ok(self.dir.live_sessions(name))
    }
    fn subagent_active(&mut self, s: &LocalSess) -> Result<bool, String> {
        Ok(self.probe.background(s))
    }
    fn long_bg_shells(&mut self, live: &[LocalSess]) -> Vec<(String, String, f64)> {
        self.probe.long_shells(live)
    }
    fn running_exists(&mut self, name: &str) -> bool {
        self.dir.running(name).is_some()
    }
    fn instance_exists(&mut self, name: &str) -> bool {
        let docs = StateDocs::new(StateDir::at(&self.ops.state_dir));
        cops_state::instances::Instances::new(&docs)
            .load()
            .get(name)
            .is_some()
    }
    fn fleet_has(&mut self, name: &str) -> bool {
        let docs = StateDocs::new(StateDir::at(&self.ops.state_dir));
        let fleet = Roster::new(&docs).fleet_status();
        fleet.is_ok_and(|f| f.contains_key(name))
    }
    fn name_host(&mut self, name: &str) -> String {
        locate(name, &self.projects, self.world())
    }
    fn quota_blocks(&mut self, name: &str) -> bool {
        let file = self.ops.state_dir.join("steward").join("quota.json");
        crate::worldx::quota_blocking(&file)
            && (!crate::worldx::quota_scoped(&self.gate.cfg) || (self.cli_of)(name) == "claude")
    }
    fn ask(&mut self, data: &Value) -> Result<Value, String> {
        self.ops
            .with_qa(self.sid, false, |c, p| http_ask(c, p, data))
            .unwrap_or_else(|| Err("steward state unreadable".into()))
    }
    fn give_directive(
        &mut self,
        project: &Project,
        req: &DirectiveReq,
        model: &str,
        effort: &str,
    ) -> Result<Value, String> {
        let asked = (!model.is_empty() || !effort.is_empty()).then(|| {
            let rule = self.asked_model.clone();
            let target = if req.session_name.is_empty() {
                project.name.clone()
            } else {
                req.session_name.clone()
            };
            let (m, e) = (model.to_string(), effort.to_string());
            Box::new(move || rule(&target, &m, &e)) as ModelOf
        });
        Ok(self.fx.give_directive_as(project, req, asked))
    }
    fn recent_dry(&mut self, entry: Value) {
        let store = StoreWriter::new(&self.ops.state_dir, self.sid);
        crate::tickpost::remember_entry(&store, entry);
    }
    fn notify(&mut self, text: &str) -> bool {
        Effects::notify(&mut self.fx, text)
    }
    fn hex(&mut self, n: usize) -> String {
        urandom_hex(n)
    }
    fn start_queued(&mut self, did: &str, data: &Value) {
        self.queued.push((did.to_string(), data.clone()));
    }
    fn remote_io(&mut self) -> &mut dyn RemoteIo {
        &mut *self.io
    }
    fn dialog_stuck(&mut self, name: &str) -> Option<(String, String)> {
        let st = crate::sendfx::state()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.stuck.get(name).map(|d| (d.kind.clone(), d.head.clone()))
    }
    fn dialog_still_open(&mut self, name: &str) -> bool {
        if crate::sendfx::classify(&self.probe.pane(name)).is_some() {
            return true;
        }
        crate::sendfx::clear_stuck(name);
        false
    }
    fn dialog_reason(&mut self, s: &LocalSess) -> String {
        self.probe.dialog_reason(s)
    }
    fn remote_question_open(&mut self, _: &str, _: &str, _: &str) -> Option<String> {
        None
    }
    fn remote_waiting(&mut self, _: &str, _: &str, _: &str) -> Option<(String, String)> {
        None
    }
    fn session_waiting(&mut self, s: &LocalSess) -> String {
        self.sess.session_waiting(s)
    }
    fn act_stop(&mut self, name: &str) -> Value {
        if !self.restart {
            return self.sess.act_stop(name, true);
        }
        match self.dir.stop_exact_and_wait(name, name) {
            Some(refused) => refused,
            None => json!({"ok": true, "name": name}),
        }
    }
    fn act_handover(&mut self, name: &str, extra: &str) -> Value {
        self.sess.act_handover(name, extra)
    }
    fn remote_stop(&mut self, _: &str, host: &str, _: &str) -> Value {
        remote_unbound(host)
    }
    fn remote_stop_and_wait(&mut self, _: &str, host: &str, _: &str) -> Option<Value> {
        Some(remote_unbound(host))
    }
    fn remote_handover(&mut self, _: &str, host: &str, _: &str) -> Value {
        remote_unbound(host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// İstemcinin vazgeçtiği tick koşmaz; koşmakta olanın sonucu bilinmiyor (yinelenmez).
    #[test]
    fn abandoned_tick_is_never_run() {
        let (reply, got) = std::sync::mpsc::channel();
        let claimed = Arc::new(AtomicBool::new(false));
        let ask = TickAsk {
            sid: "default".into(),
            tour: false,
            claimed: claimed.clone(),
            reply,
        };
        let short = Duration::from_millis(5);
        let EngineOut::Reply(v) = wait_main(TICK_PATH, &got, &claimed, short) else {
            panic!("koşmadığı bilinen tick açık ret olmalı");
        };
        assert_eq!(v.get("code").and_then(Json::as_str), Some("engine_busy"));
        assert!(!ask.claim(), "vazgeçilen istek alınamaz");

        let claimed = Arc::new(AtomicBool::new(true));
        assert_eq!(
            wait_main(TICK_PATH, &got, &claimed, short),
            EngineOut::Partial
        );
        ask.answer(json!({"ok": true}));
        assert!(matches!(
            wait_main(TICK_PATH, &got, &claimed, short),
            EngineOut::Reply(_)
        ));
    }
}
