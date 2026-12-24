//! B2: yerel oturum kapılarının GERÇEK uygulamaları ([`RealDirectivePorts`] = `realfx::DirectivePorts`, [`RealSessOps`] = `realfx::SessOps`,
//! [`HookTour`] = `tourrun::TourPorts`). `Local` (okuma/gönderim) zaten [`crate::live::LiveFacts`]ta. Açma/kapatma YENİ KOPYA DEĞİL:
//! `cops-session-svc::SessionSvc` (copsd `session_hook`un taşınan çekirdeği; `Kind::Start`/`Kind::Stop`, öldürme `cops-ep-session` kill kuralı,
//! `pkill`/süreç ağacı YOK). Beyin açma/kapama `realports_brain` (BrainControl) üzerinden [`TourHooks`]a takılır.
//!
//! Gerçek olanlar: `running`/`live_sessions` (`find_sessions`), `session_waiting` (`owner_dialog`), `proc_born` (`/proc/<pid>/stat` starttime ->
//! epoch, psutil `create_time` eşi, 2 hane), `live_ho_done` (jsonl + `needs_ho`, son yazım 5 dk içindeyse false), durdurma + çıkış bekleme
//! (`_stop_exact_and_wait`, 15 sn), `ensure_running` (canlı varsa dokunma; yoksa `SessionSvc` `Kind::Start` + tmux ekranından hazır bekleme).
//! KANCA ile verilenler (motor `World`/ayar/instances durumu ister, bu crate'te saf karşılığı yok): proje eşlemesi ([`SessHooks::same_project`]),
//! jsonl yolu, `_main_model_effort`, `--resume`/devir/aşırı bağlam kararı ([`ResumePolicy`]), başlatma gövdesi (`_launch_kwargs`), `_act("handover")`,
//! kart/etiket işleri. `Kind::Start`/`Kind::Stop` Rust'ta karşılanmayan biçimde (`None`: ucli, dolu `cli_opts`, ucli alt ajan ilişkisi) AÇIK hata
//! döner (`start_python_only`/`stop_python_only`), sessizce başarılı sayılmaz. Anahtar KAPALI, bağ yok (copsdev).
use crate::localsess::LocalSess;
use crate::realfx::{DirectivePorts, SessOps};
use crate::realports_brain::{wait_ready_with, READY_MIN_SECONDS, READY_TIMEOUT_SECONDS};
use crate::tourrun::TourPorts;
use cops_procscan::{owner_dialog, CpuMode};
use cops_providers::Cli;
use cops_session_svc::{Kind, SessionSvc};
use cops_state::Json;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::Arc;

/// py `STOP_GONE_SECONDS`.
pub const STOP_GONE_SECONDS: f64 = 15.0;
/// py `_live_ho_done`: yazımı son 5 dk içinde olan oturum boşta değil, devir bitti sayılmaz.
pub const HO_IDLE_SECONDS: f64 = 300.0;

type Doc = Map<String, Value>;
type SameProjectFn = Box<dyn FnMut(&str, &str) -> bool + Send>;
type JsonlFn = Box<dyn FnMut(&LocalSess) -> Option<PathBuf> + Send>;
type ModelEffortFn = Box<dyn FnMut(&str, &str) -> (String, String) + Send>;
type ResumeFn = Box<dyn FnMut(&str, bool) -> ResumePolicy + Send>;
type BackgroundFn = Box<dyn FnMut(&LocalSess) -> bool + Send>;
type StartRefusalFn = Box<dyn FnMut(&str, bool) -> Option<Value> + Send>;
type NoteStartFn = Box<dyn FnMut(&str, bool) + Send>;
type HandoverFn = Box<dyn FnMut(&str, &str) -> Value + Send>;

/// `--resume`/devir/aşırı bağlam kararı sonucu (py `_ensure_running` başı: `_resume_lacks_ho` / `_resume_ho_done` / `_oversized_resume`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResumePolicy {
    /// Taze açılsın mı (karar sonrası).
    pub fresh: bool,
    /// Eski konuşma devirsiz kapanmış: önce o konuşmayla açılıp devir alınır (yanıtta `ho_on_open`).
    pub ho_on_open: bool,
    /// Aşırı bağlam token'ı (0 = yok; yanıtta `big_context_tokens`).
    pub big_context: u64,
}

/// `/api/start` gövdesi kancası: (ad, model, effort, fresh).
pub type StartBodyFn = Box<dyn FnMut(&str, &str, &str, bool) -> Value + Send>;

/// Motor durumuna bağlı kararlar (kancalar).
pub struct SessHooks {
    /// `session_name`in `target` (oturum ya da PROJE adı) projesine ait olup olmadığı (`_project_for_session` + blueprint/taban ad kuralı).
    pub same_project: SameProjectFn,
    /// BOŞTAKİ oturumun KENDİ konuşmasının jsonl yolu (süreç kaydı `idle` + `jsonl_path_for`); bilinmiyorsa `None`.
    pub jsonl_of: JsonlFn,
    /// `subagent_active_for`: oturumun arka plan işi var mı; bilinmiyorsa `true`.
    pub background_active: BackgroundFn,
    /// `_start_refusal(name, sid, exact)`: şu an başlatılamayacaksa ret belgesi.
    pub start_refusal: StartRefusalFn,
    /// `_start_backoff_note(name, ok)`.
    pub note_start: NoteStartFn,
    /// `_main_model_effort(project, cfg, name, "", model, effort)`.
    pub main_model_effort: ModelEffortFn,
    /// `--resume`/devir/aşırı bağlam kararı.
    pub resume_policy: ResumeFn,
    /// `/api/start` gövdesi (`name`, `model`, `effort`, `fresh` + kayıtlı `cli`/`permission_mode`; dolu `cli_opts` Rust'ta açılmaz).
    pub start_body: StartBodyFn,
    /// `_act("handover", name, extra=)`.
    pub act_handover: HandoverFn,
    /// `sw.mark_card_stale(project)`.
    pub mark_card_stale: Box<dyn FnMut(&str) + Send>,
    /// `"periodic" in labels.labels_of(project)`.
    pub has_periodic_label: Box<dyn FnMut(&str) -> bool + Send>,
    /// `state["ho_pending"][real] = time.time()` (açılışta devir sonrası motor `respawn`ı tetikler; `sw.steward_lock` altında).
    pub note_ho_pending: Box<dyn FnMut(&str) + Send>,
    /// `brain_start(cfg, fresh=True)`.
    pub brain_start_fresh: Box<dyn FnMut() -> Value + Send>,
    /// `time.sleep` (test: sahte).
    pub sleeper: Box<dyn FnMut(f64) + Send>,
}

/// `Kind::Start`/`Kind::Stop` çalıştırıcı (gerçek: [`SessionSvc`]; testte sahte). `None` = Rust'ta karşılanmıyor (Python'a bırakılırdı).
pub trait SessRunner: Send + Sync {
    fn run(&self, kind: Kind, body: &Json) -> Option<(u16, Json)>;
}

impl SessRunner for SessionSvc {
    fn run(&self, kind: Kind, body: &Json) -> Option<(u16, Json)> {
        SessionSvc::run(self, kind, body)
    }
}

/// Yerel oturum taraması (gerçek: `find_sessions`; testte sahte).
pub type ScanFn = Box<dyn Fn() -> Vec<LocalSess> + Send>;

/// Ortak gerçek ortam.
struct Core {
    svc: Arc<dyn SessRunner>,
    scan_fn: ScanFn,
    scan: cops_procscan::Config,
    tmux: cops_tmux::Tmux,
    hooks: SessHooks,
}

/// Gerçek tarama: `find_sessions(CpuMode::Skip)`.
pub fn real_scan(cfg: cops_procscan::Config) -> ScanFn {
    Box::new(move || {
        cops_procscan::find_sessions(&cfg, CpuMode::Skip)
            .sessions
            .into_iter()
            .map(|s| LocalSess {
                name: s.name,
                cli: s.cli,
                cwd: s.cwd,
                sid: s.sid,
                pid: s.pid,
            })
            .collect()
    })
}

fn to_json(v: &Value) -> Option<Json> {
    Json::parse(&serde_json::to_string(v).ok()?).ok()
}

fn from_json(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap_or(Value::Null)
}

fn err_doc(code: &str, msg: &str) -> Value {
    json!({"ok": false, "error": msg, "code": code})
}

impl Core {
    fn sessions(&self) -> Vec<LocalSess> {
        (self.scan_fn)()
    }

    /// py `_running(name)` (TAM ad).
    fn running(&self, name: &str) -> Option<LocalSess> {
        self.sessions().into_iter().find(|s| s.name == name)
    }

    /// py `_live_sessions(name, sid)`: tam ad eşleşirse o; yoksa aynı projeye çözülenler.
    fn live_sessions(&mut self, target: &str) -> Vec<LocalSess> {
        if let Some(s) = self.running(target) {
            return vec![s];
        }
        let all = self.sessions();
        all.into_iter()
            .filter(|s| s.name != target && (self.hooks.same_project)(target, &s.name))
            .collect()
    }

    fn waiting(&self, s: &LocalSess) -> String {
        if s.cli != "claude" {
            return String::new();
        }
        owner_dialog::session_waiting_for(&self.scan, s.pid)
    }

    /// py `_act("stop", name)`: `exact` = TAM oturum adı (`Kind::Stop` exact kolu), değilse `force` (proje adı çözümü planlayıcıda).
    fn stop(&self, name: &str, exact: bool) -> Value {
        let mut b = json!({"name": name, "lang": "tr"});
        b[if exact { "exact" } else { "force" }] = Value::Bool(true);
        let Some(j) = to_json(&b) else {
            return err_doc("stop_bad_body", "stop gövdesi kurulamadı");
        };
        match self.svc.run(Kind::Stop, &j) {
            Some((_, r)) => from_json(&r),
            None => err_doc(
                "stop_python_only",
                &format!("{name}: bu durdurma Rust'ta karşılanmıyor (ucli alt ajan ilişkisi ya da düz kol); durdurulmadı"),
            ),
        }
    }

    /// py `_stop_exact_and_wait`: `None` = durdu ve çıktı.
    fn stop_exact_and_wait(&mut self, session: &str, target: &str) -> Option<Value> {
        let res = self.stop(session, true);
        if !res.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
            return Some(res);
        }
        let mut waited = 0.0;
        loop {
            if self.live_sessions(target).is_empty() {
                return None;
            }
            if waited >= STOP_GONE_SECONDS {
                return Some(err_doc(
                    "stop_not_gone",
                    &format!("{session}: durduruldu ama süreç çıkmadı; fresh açılmadı"),
                ));
            }
            (self.hooks.sleeper)(0.5);
            waited += 0.5;
        }
    }

    /// py `_proc_born(pid)`: `/proc/<pid>/stat` starttime -> epoch (psutil `create_time`), 2 hane; bilinmiyorsa 0.
    fn proc_born(&self, pid: u32) -> f64 {
        let procfs = cops_procscan::procfs::ProcFs::new(&self.scan.proc_root, self.scan.uid);
        let (Some(p), Some(boot)) = (procfs.own(pid), procfs.boot_time()) else {
            return 0.0;
        };
        let Some(st) = p.stat() else { return 0.0 };
        let t = st.starttime as f64 / self.scan.clk_tck as f64 + boot as f64;
        (t * 100.0).round() / 100.0
    }

    /// py `_live_ho_done(s)`: süreç kaydı boşta, KENDİ konuşması RFH ile bitmiş, arka plan işi yok; bilinmiyor/hata = false.
    fn live_ho_done(&mut self, s: &LocalSess) -> bool {
        if s.cli != "claude" {
            return false;
        }
        let Some(path) = (self.hooks.jsonl_of)(s).filter(|p| p.is_file()) else {
            return false;
        };
        let age = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
            .map(|d| d.as_secs_f64());
        if age.is_none_or(|a| a < HO_IDLE_SECONDS) {
            return false;
        }
        cops_procscan::needs_ho::has_real_user_turn(&path).value
            && cops_procscan::needs_ho::handover_done(&path).value
            && !(self.hooks.background_active)(s)
    }

    /// py `_ensure_running` yerel kolu: L2 `manual`/`api_blocked`/geri çekilme kapıları `start_refusal` kancasında.
    fn ensure_running(
        &mut self,
        target: &str,
        model: &str,
        effort: &str,
        fresh: bool,
        exact: bool,
    ) -> Value {
        let live = if exact {
            self.running(target).into_iter().collect()
        } else {
            self.live_sessions(target)
        };
        if let Some(s) = live.first() {
            (self.hooks.note_start)(target, true); // geç görünen oturum: eski "başlatılamadı" kaydı artık geçersiz
            return json!({"ok": true, "started": false, "cli": s.cli});
        }
        if let Some(refused) = (self.hooks.start_refusal)(target, exact) {
            return refused;
        }
        let policy = (self.hooks.resume_policy)(target, fresh);
        let body = (self.hooks.start_body)(target, model, effort, policy.fresh);
        let Some(j) = to_json(&body) else {
            return err_doc("start_bad_body", "başlatma gövdesi kurulamadı");
        };
        let res = match self.svc.run(Kind::Start, &j) {
            Some((_, r)) => from_json(&r),
            None => err_doc(
                "start_python_only",
                &format!("{target}: bu açılış Rust'ta karşılanmıyor (ucli ya da dolu cli_opts); açılmadı"),
            ),
        };
        let ok = res.get("ok").is_some_and(cops_steward_core::pyc::truthy);
        (self.hooks.note_start)(target, ok);
        if !ok {
            return res;
        }
        let name = res
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(target)
            .to_string();
        let cli = res
            .get("cli")
            .and_then(Value::as_str)
            .unwrap_or("claude")
            .to_string();
        let provider = Cli::parse(&cli);
        let tmux = self.tmux.clone();
        // saat = istenen uykuların toplamı (gerçek uykuda duvar saatine eşit; testte sahte uyku hızlıdır)
        let slept = std::rc::Rc::new(std::cell::Cell::new(0.0_f64));
        let (clk, slp) = (slept.clone(), slept.clone());
        let sleeper = &mut self.hooks.sleeper;
        let ready = wait_ready_with(
            READY_TIMEOUT_SECONDS,
            READY_MIN_SECONDS,
            &mut || {
                if !tmux.has_session(&name).unwrap_or(false) {
                    return None;
                }
                tmux.capture_plain(&name, 20).ok()
            },
            &|text| provider.screen_busy(text),
            &mut || clk.get(),
            &mut |s| {
                slp.set(slp.get() + s);
                sleeper(s)
            },
        );
        let mut out = Doc::new();
        out.insert("ok".into(), Value::Bool(true));
        out.insert("started".into(), Value::Bool(true));
        out.insert("ready".into(), Value::Bool(ready));
        out.insert("cli".into(), Value::String(cli));
        out.insert("name".into(), Value::String(name));
        if policy.ho_on_open {
            // py: açılışta devir al (`_local_handover`), başarılıysa `ho_pending[gerçek ad]`; yanıttaki bayrak devrin başarısı
            let real = {
                let live = self.live_sessions(target);
                if live.len() == 1 {
                    live[0].name.clone()
                } else {
                    target.to_string()
                }
            };
            let h = (self.hooks.act_handover)(&real, "");
            let ok = h.get("ok").is_some_and(cops_steward_core::pyc::truthy);
            if ok {
                (self.hooks.note_ho_pending)(&real);
            }
            out.insert("ho_on_open".into(), Value::Bool(ok));
        }
        if policy.big_context > 0 {
            out.insert("big_context_tokens".into(), Value::from(policy.big_context));
        }
        Value::Object(out)
    }
}

/// `realfx::DirectivePorts` gerçek uygulaması.
pub struct RealDirectivePorts {
    core: Core,
}

impl RealDirectivePorts {
    pub fn new(
        svc: Arc<SessionSvc>,
        scan: cops_procscan::Config,
        tmux: cops_tmux::Tmux,
        hooks: SessHooks,
    ) -> Self {
        Self::with_runner(svc, real_scan(scan.clone()), scan, tmux, hooks)
    }

    /// Çalıştırıcı ve tarama enjekte edilir (test).
    pub fn with_runner(
        svc: Arc<dyn SessRunner>,
        scan_fn: ScanFn,
        scan: cops_procscan::Config,
        tmux: cops_tmux::Tmux,
        hooks: SessHooks,
    ) -> Self {
        RealDirectivePorts {
            core: Core {
                svc,
                scan_fn,
                scan,
                tmux,
                hooks,
            },
        }
    }
}

impl DirectivePorts for RealDirectivePorts {
    fn live_sessions(&mut self, target: &str) -> Vec<LocalSess> {
        self.core.live_sessions(target)
    }
    fn running(&mut self, name: &str) -> Option<LocalSess> {
        self.core.running(name)
    }
    fn session_waiting(&mut self, s: &LocalSess) -> bool {
        !self.core.waiting(s).is_empty()
    }
    fn live_ho_done(&mut self, s: &LocalSess) -> bool {
        self.core.live_ho_done(s)
    }
    fn start_refusal(&mut self, target: &str) -> Option<Value> {
        (self.core.hooks.start_refusal)(target, false)
    }
    fn stop_exact_and_wait(&mut self, name: &str, target: &str) -> Option<Value> {
        self.core.stop_exact_and_wait(name, target)
    }
    fn main_model_effort(&mut self, project: &str, target: &str) -> (String, String) {
        (self.core.hooks.main_model_effort)(project, target)
    }
    fn ensure_running(&mut self, target: &str, model: &str, effort: &str, fresh: bool) -> Value {
        self.core
            .ensure_running(target, model, effort, fresh, false)
    }
    fn proc_born(&mut self, pid: u32) -> f64 {
        self.core.proc_born(pid)
    }
}

/// `realfx::SessOps` gerçek uygulaması.
pub struct RealSessOps {
    core: Core,
}

impl RealSessOps {
    pub fn new(
        svc: Arc<SessionSvc>,
        scan: cops_procscan::Config,
        tmux: cops_tmux::Tmux,
        hooks: SessHooks,
    ) -> Self {
        Self::with_runner(svc, real_scan(scan.clone()), scan, tmux, hooks)
    }

    /// Çalıştırıcı ve tarama enjekte edilir (test).
    pub fn with_runner(
        svc: Arc<dyn SessRunner>,
        scan_fn: ScanFn,
        scan: cops_procscan::Config,
        tmux: cops_tmux::Tmux,
        hooks: SessHooks,
    ) -> Self {
        RealSessOps {
            core: Core {
                svc,
                scan_fn,
                scan,
                tmux,
                hooks,
            },
        }
    }
}

impl SessOps for RealSessOps {
    fn running(&mut self, name: &str) -> Option<LocalSess> {
        self.core.running(name)
    }
    fn session_waiting(&mut self, s: &LocalSess) -> String {
        self.core.waiting(s)
    }
    fn resolved_local_name(&mut self, name: &str) -> String {
        let live = self.core.live_sessions(name);
        if live.len() == 1 {
            live[0].name.clone()
        } else {
            name.to_string()
        }
    }
    fn act_handover(&mut self, name: &str, extra: &str) -> Value {
        (self.core.hooks.act_handover)(name, extra)
    }
    fn act_stop(&mut self, name: &str, exact: bool) -> Value {
        self.core.stop(name, exact)
    }
    fn brain_start_fresh(&mut self) -> Value {
        (self.core.hooks.brain_start_fresh)()
    }
    fn main_model_effort(&mut self, project: &str, name: &str) -> (String, String) {
        (self.core.hooks.main_model_effort)(project, name)
    }
    fn ensure_running_fresh_exact(&mut self, name: &str, model: &str, effort: &str) -> Value {
        self.core.ensure_running(name, model, effort, true, true)
    }
    fn mark_card_stale(&mut self, project: &str) {
        (self.core.hooks.mark_card_stale)(project);
    }
    fn has_periodic_label(&mut self, project: &str) -> bool {
        (self.core.hooks.has_periodic_label)(project)
    }
}

/// `TourPorts` kancaları (beyin açma/durdurma `realports_brain::BrainControl`, madde zenginleştirme/kurtarma motor durumu ister).
pub struct TourHooks {
    pub brain_start: Box<dyn FnMut() -> Value + Send>,
    pub notools_recover: Box<dyn FnMut() -> Option<Value> + Send>,
    pub enrich: Box<dyn FnMut(&Doc) -> Doc + Send>,
    pub attach_backlog: Box<dyn FnMut(&mut Doc) + Send>,
    pub waiting_refusal: Box<dyn FnMut() -> Option<Value> + Send>,
    pub stop_brain: Box<dyn FnMut() -> Value + Send>,
}

/// `tourrun::TourPorts` kanca uygulaması.
pub struct HookTour(pub TourHooks);

impl TourPorts for HookTour {
    fn brain_start(&mut self) -> Value {
        (self.0.brain_start)()
    }
    fn notools_recover(&mut self) -> Option<Value> {
        (self.0.notools_recover)()
    }
    fn enrich(&mut self, item: &Doc) -> Doc {
        (self.0.enrich)(item)
    }
    fn attach_backlog(&mut self, item: &mut Doc) {
        (self.0.attach_backlog)(item);
    }
    fn waiting_refusal(&mut self) -> Option<Value> {
        (self.0.waiting_refusal)()
    }
    fn stop_brain(&mut self) -> Value {
        (self.0.stop_brain)()
    }
}
