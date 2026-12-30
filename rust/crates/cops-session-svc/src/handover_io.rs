//! `HandoverIo` GERÇEK uygulaması (`cops-steward-engine::realports_handover`tan TAŞINDI, davranış aynı; motor yeniden kullanır):
//! planlayıcı kapıları + model/effort düşürme + gönderim `cops-ep-session::apply_handover`/`apply_compact` (TEK kopya), dış dünya
//! burada: tmux `TmuxPane`, canlı model/effort ve önbellek zamanı `Live` ([`LiveRefs`]), `claude_defaults::preserved`
//! (iki canlı geçişi saran tek tutamaç), gönderim sonrası `submit_pending_with`. `cops-steward-core`a BAĞLANMAZ (copsd bağlar).
use cops_ep_session::handover_apply::{count_compact_summaries, Guard, HandoverIo, SessionFacts};
use cops_ep_session::ho_stop::R;
use cops_ep_session::real_host::submit_pending_with;
use cops_ep_session::send_gate;
use cops_ep_session::Proc;
use cops_procscan::Session;
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::claude_defaults::{self, Preserved};
use cops_providers::live::Live;
use cops_providers::probe::Paths;
use cops_providers::real::diaglog::DiagLog;
use cops_providers::real::pane::TmuxPane;
use cops_providers::real::RealProbe;
use cops_providers::settings::Settings;
use cops_providers::tui::Pane;
use cops_providers::{Cli, DismissOutcome, SwitchOutcome};
use cops_state::Json;
use serde_json::Value;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

/// `Live` bağlamının kurulduğu üç gerçek parça (motorda `LiveFacts`, copsd'de `SpawnRuntime`).
#[derive(Clone, Copy)]
pub struct LiveRefs<'a> {
    pub paths: &'a Paths,
    pub settings: &'a Settings,
    pub probe: &'a RealProbe,
}

impl LiveRefs<'_> {
    pub fn with_live<R>(&self, now: f64, f: impl FnOnce(&Live<'_>) -> R) -> R {
        f(&Live {
            settings: self.settings,
            paths: self.paths,
            probe: self.probe,
            clock: Clock {
                now,
                zone: Zone::Local,
            },
        })
    }
}

/// py `tmux_submit_pending` varsayılanları.
pub const SUBMIT_TRIES: u32 = 3;
/// py `tmux_submit_pending` `wait` (sn).
pub const SUBMIT_WAIT: f64 = 1.0;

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
    live: LiveRefs<'a>,
    pane: &'a TmuxPane,
    diag: DiagLog,
    sessions: Vec<Session>,
    held: RefCell<Option<Rc<Preserved<'a>>>>,
}

impl<'a> RealHandoverIo<'a> {
    pub fn new(
        live: LiveRefs<'a>,
        pane: &'a TmuxPane,
        diag: DiagLog,
        sessions: Vec<Session>,
    ) -> Self {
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
        std::fs::read_to_string(self.live.paths.settings_json())
            .ok()
            .and_then(|t| Json::parse(&t).ok())
            .and_then(|j| j.get(key).cloned())
            .unwrap_or(Json::Null)
    }
    fn preserve_defaults(&self) -> Box<dyn Guard + '_> {
        let p = claude_defaults::preserved(self.pane, self.live.paths);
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
    fn send_lock(&self, name: &str) -> Option<Box<dyn Guard + '_>> {
        send_gate::try_lock(Path::new(&self.live.paths.claudeops_dir), name)
            .map(|l| Box::new(l) as Box<dyn Guard>)
    }
    fn pane_refusal(&self, name: &str, cli: &str) -> &'static str {
        send_gate::pane_refusal(self.pane.tmux(), name, cli)
    }
}
