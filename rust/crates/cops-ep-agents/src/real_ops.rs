//! [`AgentOps`]in GERÇEK uygulaması: `cops-ep-session` + `cops-tmux` üzerine (kopya yok).
//!
//! * `stop` = `Host::scan` ile TAM ad çözümü (`name == p.name`; ön ek/taban YOK) + `apply_stop(exact=true)`: kilit içinde
//!   yeniden çözüm (`_recheck_targets`), belirsiz/boş ise HİÇBİR kill; yalnız yeniden çözülen pid'ler `Host::kill`
//!   (`kill_session_and_parent`; `pkill`/süreç ağacı/`/proc` ağacı YOK); kilit sonrası `Host::parent_closed`.
//! * `send` = Python `_term_input(exact=True, auto=True)`: tam ad, tmux destekli, oturum var, (isteğe bağlı) açık diyalog
//!   reddi, `MaskGuard::RefuseMasked` ile `send_text` (maskeli/bilinmeyen pane'e GÖNDERME). Metin argv'ye girmez.

use crate::write::{AgentOps, StopErr};
use cops_ep_session::{apply_stop, Call, Host, Plan, Proc};
use cops_state::Json;
use cops_tmux::{MaskGuard, Tmux, TmuxError};
use std::time::Duration;

type DialogFn<'a> = Box<dyn Fn(&Proc) -> String + 'a>;
type NotifyFn<'a> = Box<dyn Fn() + 'a>;

pub struct RealAgentOps<'a> {
    host: &'a dyn Host,
    tmux: Tmux,
    settle: Duration,
    open_dialog: Option<DialogFn<'a>>,
    notify: Option<NotifyFn<'a>>,
}

impl<'a> RealAgentOps<'a> {
    /// `host`: gerçek uygulamada `RealHost` (`apply_stop` ile aynı kilit/kill yolu); `tmux`: `Tmux::cops()`.
    pub fn new(host: &'a dyn Host, tmux: Tmux) -> RealAgentOps<'a> {
        RealAgentOps {
            host,
            tmux,
            settle: Duration::ZERO,
            open_dialog: None,
            notify: None,
        }
    }

    /// Metinle Enter arası bekleme (`provider.input_settle_delay()`).
    pub fn with_settle(mut self, settle: Duration) -> Self {
        self.settle = settle;
        self
    }

    /// `open_dialog_reason(cli, cwd, sid, pid)`: boş olmayan = açık diyalog, gönderme (`question_open`).
    pub fn with_open_dialog(mut self, f: impl Fn(&Proc) -> String + 'a) -> Self {
        self.open_dialog = Some(Box::new(f));
        self
    }

    /// `web_ws.notify_status_changed`.
    pub fn with_notify(mut self, f: impl Fn() + 'a) -> Self {
        self.notify = Some(Box::new(f));
        self
    }

    /// Tam adlı canlı süreç: `Err(kod)` = yok / belirsiz.
    fn resolve_exact(&self, name: &str) -> Result<Proc, &'static str> {
        let mut hits: Vec<Proc> = self
            .host
            .scan()
            .into_iter()
            .filter(|p| p.name == name)
            .collect();
        match hits.len() {
            0 => Err("not_running"),
            1 => Ok(hits.remove(0)),
            _ => Err("ambiguous_name"),
        }
    }
}

impl AgentOps for RealAgentOps<'_> {
    fn send(&self, name: &str, text: &str) -> Result<(), String> {
        if name.is_empty() {
            return Err("not_running".into());
        }
        let p = self.resolve_exact(name)?;
        if !self.tmux.is_tmux_backed(p.pid) {
            return Err("not_tmux_backed".into());
        }
        if !matches!(self.tmux.has_session(&p.name), Ok(true)) {
            return Err("term_session_gone".into());
        }
        if let Some(f) = &self.open_dialog {
            if !f(&p).is_empty() {
                return Err("question_open".into());
            }
        }
        match self
            .tmux
            .send_text(&p.name, text, self.settle, MaskGuard::RefuseMasked)
        {
            Ok(()) => Ok(()),
            Err(TmuxError::Masked | TmuxError::MaskUnknown) => Err("term_mask_blocked".into()),
            Err(_) => Err("term_session_gone".into()),
        }
    }

    fn stop(&self, name: &str) -> Result<(), StopErr> {
        if name.is_empty() {
            return Err(StopErr::NotRunning);
        }
        // `_stop(exact=True)`: tam ad yoksa `no_exact_match` (Python); burada çağıranın "çalışıyor" ön denetimi var,
        // yine de yoksa HİÇBİR şey öldürülmez.
        let p = match self.resolve_exact(name) {
            Ok(p) => p,
            Err("not_running") => return Err(StopErr::Failed("no_exact_match".into())),
            Err(e) => return Err(StopErr::Failed(e.into())),
        };
        let plan = Plan {
            calls: vec![Call::Kill {
                pid: p.pid,
                name: p.name.clone(),
            }],
            reply: Json::Null,
            implemented: true,
            undo: None,
        };
        let applied = apply_stop(self.host, "tr", &plan, name, true);
        let ok = applied.reply.get("ok") == Some(&Json::Bool(true));
        if ok {
            return Ok(());
        }
        let e = applied
            .reply
            .get("error")
            .and_then(Json::as_str)
            .unwrap_or("stop failed")
            .to_string();
        if e == "not_running" {
            Err(StopErr::NotRunning)
        } else {
            Err(StopErr::Failed(e))
        }
    }

    fn notify_status_changed(&self) {
        if let Some(f) = &self.notify {
            f();
        }
    }
}
