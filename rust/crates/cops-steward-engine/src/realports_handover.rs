//! B2: `SessHooks::act_handover` GERÇEK uygulaması (py `_act("handover", real, lang=, extra=)` = `web._handover`, `exact` yok).
//! Motor ad çözümünü (`resolved_local_name`), açık sorular notunu (`handover_questions_note`) ve reddedilen devrin geri alınmasını
//! (`_undo_refused_handover`) zaten yapar (`realfx/sessact.rs`); BURASI yalnız "canlı oturuma devir mesajını yaz" kolu: planlayıcı
//! kapıları + model/effort düşürme + gönderim `cops-ep-session::apply_handover` (TEK kopya), dış dünya [`HandoverIo`] gerçek
//! uygulamasında ([`RealHandoverIo`]): tmux `TmuxPane` (`cops-providers`), canlı model/effort ve önbellek zamanı `Live`
//! ([`crate::live::LiveFacts::with_live`]), `claude_defaults::preserved` (iki canlı geçişi saran tek tutamaç), gönderim sonrası
//! `submit_pending` (`cops-ep-session::real_host::submit_pending_with`, tek kopya).
//!
//! Python istisnası yerine `{"ok": false, "error": <repr>}` döner (motor `_act` istisnasını yakalamaz; sonraki tick yeniden dener).
//! `_scan_invalidate` (tick içi tarama önbelleği) motor `World` durumudur: bu kapanış her çağrıda TAZE tarar, önbelleği düşürmek
//! çağıranın (copsdev) işidir. Anahtar KAPALI, bağ yok.
use crate::live::LiveFacts;
use cops_ep_session::handover_apply::{
    apply_handover, count_compact_summaries, Guard, HandoverIo, SessionFacts,
};
use cops_ep_session::ho_stop::{PyExc, R};
use cops_ep_session::real_host::submit_pending_with;
use cops_ep_session::{Ctx, Proc};
use cops_procscan::{find_sessions, owner_dialog, Config, CpuMode, Session};
use cops_providers::claude_defaults::{self, Preserved};
use cops_providers::real::diaglog::DiagLog;
use cops_providers::real::pane::TmuxPane;
use cops_providers::tui::Pane;
use cops_providers::{Cli, DismissOutcome, SwitchOutcome};
use cops_state::{Json, StateDir, StateDocs};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

/// py `tmux_submit_pending` varsayılanları.
const SUBMIT_TRIES: u32 = 3;
const SUBMIT_WAIT: f64 = 1.0;

/// `claude_defaults.preserved()` tutamacını `RealHandoverIo` yuvasına koyar; düşünce yuva boşalır (geri yükleme `Preserved` düşünce).
struct Hold<'s, 'a> {
    slot: &'s RefCell<Option<Rc<Preserved<'a>>>>,
}

impl Drop for Hold<'_, '_> {
    fn drop(&mut self) {
        self.slot.borrow_mut().take();
    }
}

/// Gerçek `HandoverIo`: bir `apply_handover` çağrısı boyunca yaşar (tarama sonucu tek kez alınır).
pub struct RealHandoverIo<'a> {
    live: &'a LiveFacts,
    pane: &'a TmuxPane,
    diag: DiagLog,
    sessions: Vec<Session>,
    held: RefCell<Option<Rc<Preserved<'a>>>>,
}

impl<'a> RealHandoverIo<'a> {
    pub fn new(live: &'a LiveFacts, pane: &'a TmuxPane, sessions: Vec<Session>) -> Self {
        let diag = DiagLog::from_env(live.paths(), &cops_providers::real::Env::process());
        RealHandoverIo {
            live,
            pane,
            diag,
            sessions,
            held: RefCell::new(None),
        }
    }

    fn cli_of(&self, name: &str) -> Cli {
        self.sessions
            .iter()
            .find(|s| s.name == name)
            .map_or(Cli::Claude, |s| Cli::parse(&s.cli))
    }

    fn now() -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
}

fn sid_of(sid: Option<&str>) -> Option<&str> {
    sid.filter(|s| !s.is_empty())
}

impl HandoverIo for RealHandoverIo<'_> {
    fn wall(&self) -> f64 {
        Self::now()
    }
    fn monotonic(&self) -> f64 {
        self.pane.monotonic()
    }
    fn sleep(&self, secs: f64) {
        self.pane.sleep(secs);
    }
    fn diag(&self, event: &str, fields: Vec<(&'static str, Value)>) {
        self.diag.log(event, &fields);
    }
    fn session_facts(&self, p: &Proc) -> SessionFacts {
        let s = self.sessions.iter().find(|s| s.pid == p.pid);
        SessionFacts {
            sid: s.and_then(|s| s.sid.clone()),
            model: s.and_then(|s| s.model.clone()),
            effort: s.and_then(|s| s.effort.clone()),
        }
    }
    fn setting(&self, key: &str) -> Json {
        std::fs::read_to_string(self.live.paths().settings_json())
            .ok()
            .and_then(|t| Json::parse(&t).ok())
            .and_then(|j| j.get(key).cloned())
            .unwrap_or(Json::Null)
    }
    fn preserve_defaults(&self) -> Box<dyn Guard + '_> {
        let p = claude_defaults::preserved(self.pane, self.live.paths());
        *self.held.borrow_mut() = Some(Rc::new(p));
        Box::new(Hold { slot: &self.held })
    }
    fn live_model(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<u32>,
    ) -> R<String> {
        Ok(self.live.with_live(Self::now(), |l| {
            l.live_or_spawn_model(cli, cwd, sid_of(sid), fallback, pid.map(i64::from))
        }))
    }
    fn live_effort(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<u32>,
    ) -> R<String> {
        Ok(self.live.with_live(Self::now(), |l| {
            l.live_or_spawn_effort(cli, cwd, sid_of(sid), fallback, pid.map(i64::from))
        }))
    }
    fn last_request_epoch(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        pid: Option<u32>,
    ) -> R<Option<f64>> {
        Ok(self.live.with_live(Self::now(), |l| {
            l.last_request_epoch(Cli::parse(cli), cwd, sid_of(sid), pid.map(i64::from))
        }))
    }
    fn apply_model_switch(&self, name: &str, target: &str) -> R<SwitchOutcome> {
        let cli = self.cli_of(name);
        let held = self.held.borrow().clone();
        Ok(match held {
            Some(h) => cli.apply_live_model_switch(self.pane, name, target, &h),
            // tutamaç yalnız claude'da alınır; diğer cli'ler canlı geçiş yapmaz (`Unsupported`)
            None => SwitchOutcome::Unsupported,
        })
    }
    fn apply_effort_switch(&self, name: &str, target: &str) -> R<SwitchOutcome> {
        let cli = self.cli_of(name);
        let held = self.held.borrow().clone();
        Ok(match held {
            Some(h) => cli.apply_live_effort_switch(self.pane, name, target, &h),
            None => SwitchOutcome::Unsupported,
        })
    }
    fn dismiss_stray_dialog(&self, name: &str) -> R<DismissOutcome> {
        Ok(self.cli_of(name).dismiss_stray_dialog(self.pane, name))
    }
    fn send_keys(&self, name: &str, text: &str, settle: f64) -> bool {
        self.pane.send_text(name, text, settle).is_ok()
    }
    fn submit_pending(&self, name: &str, text: &str) -> bool {
        submit_pending_with(
            self.pane.tmux(),
            name,
            text,
            SUBMIT_TRIES,
            SUBMIT_WAIT,
            &|secs| self.pane.sleep(secs),
            &|event, fields| {
                self.diag.log(event, fields);
            },
        )
    }
    fn jsonl_path(&self, cwd: &str, sid: Option<&str>) -> Option<String> {
        self.live
            .with_live(Self::now(), |l| l.jsonl_path_for(cwd, sid_of(sid)))
    }
    fn count_compact_summaries(&self, path: &str) -> usize {
        count_compact_summaries(Path::new(path))
    }
}

/// `_handover`ın gerçek ortamı (kapanışın sahibi): tarama yapılandırması, durum/ana dizin, tmux soketi, dil.
pub struct HandoverEnv {
    live: LiveFacts,
    pane: TmuxPane,
    docs: StateDocs,
    lang: String,
}

impl HandoverEnv {
    /// `home`/`state_dir`: `$HOME` ve claudeops durum dizini (`cfg` ile tutarlı); `tmux` canlıda `Tmux::cops()`.
    pub fn new(
        cfg: Config,
        home: &str,
        state_dir: &str,
        tmux: cops_tmux::Tmux,
        lang: &str,
    ) -> Self {
        HandoverEnv {
            live: LiveFacts::new(cfg, home, state_dir, tmux.clone()),
            pane: TmuxPane::new(tmux),
            docs: StateDocs::new(StateDir::at(state_dir)),
            lang: if lang == "en" {
                "en".into()
            } else {
                "tr".into()
            },
        }
    }

    /// `web._handover(name, lang, exact=False, extra=)`: ad zaten çözülmüş TAM ad (motor `resolved_local_name`).
    pub fn handover(&self, name: &str, extra: &str) -> Value {
        let cfg = self.live.scan_config();
        let sessions = find_sessions(cfg, CpuMode::Skip).sessions;
        let running: Vec<Proc> = sessions
            .iter()
            .map(|s| Proc {
                base: cops_procscan::session::base_name(&s.name).to_string(),
                name: s.name.clone(),
                pid: s.pid,
                cwd: s.cwd.clone(),
                cli: s.cli.clone(),
                sid: s.sid.clone().unwrap_or_default(),
                model: s.model.clone().unwrap_or_default(),
            })
            .collect();
        let tmux = self.pane.tmux().clone();
        let tmux_backed = move |pid: u32| tmux.is_tmux_backed(pid);
        let has_conversation = |cli: &str| Cli::parse(cli).has_conversation();
        let open_dialog = |p: &Proc| {
            owner_dialog::open_dialog_reason(
                cfg,
                &p.cli,
                &p.cwd,
                sid_of(Some(p.sid.as_str())),
                p.pid,
            )
        };
        let prepare = |cli: &str, t: &str| Cli::parse(cli).prepare_input(t).into_owned();
        let message = |lang: &str| handover_message(lang);
        let none_s = |_: &str| String::new();
        let none_s2 = |_: &str, _: &str| String::new();
        let ctx = Ctx {
            docs: &self.docs,
            lang: &self.lang,
            running: &running,
            display: "",
            default_model: &none_s,
            default_effort: &none_s,
            resolved_model: &none_s2,
            today: "",
            tmux_backed: &tmux_backed,
            has_conversation: &has_conversation,
            open_dialog: &open_dialog,
            compact_command: &|_| None,
            has_jsonl: &|_, _| false,
            first_permission_mode: &none_s,
            prepare_input: &prepare,
            handover_message: &message,
        };
        let io = RealHandoverIo::new(&self.live, &self.pane, sessions);
        let body = to_json(&json!({"name": name, "lang": self.lang}));
        match apply_handover(&ctx, &io, &body, extra) {
            Ok(v) => from_json(&v),
            Err(e) => json!({"ok": false, "error": exc_text(&e)}),
        }
    }
}

fn to_json(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

fn from_json(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap_or(Value::Null)
}

fn exc_text(e: &PyExc) -> String {
    e.repr()
}

/// `HANDOVER_MSG_DEFAULT` / `_EN` (`cops-ep-status` sabiti; parite testi Python sabitlerine karşı denetler).
pub fn handover_message(lang: &str) -> String {
    let both = from_json(&cops_ep_status::handover_msg());
    both.get(if lang == "en" { "en" } else { "tr" })
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// `SessHooks::act_handover` kancası. Kapanış `HandoverEnv`i sahiplenir.
/// `SessHooks::act_handover` türü (`(tam ad, açık sorular notu) -> yanıt`).
pub type HandoverHook = Box<dyn FnMut(&str, &str) -> Value + Send>;

pub fn act_handover_fn(env: HandoverEnv) -> HandoverHook {
    Box::new(move |name, extra| env.handover(name, extra))
}
