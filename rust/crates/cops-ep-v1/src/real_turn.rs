//! Gerçek [`TurnIo`] (`/v1` ve ileride `orch` için): ekran (`Pane::capture`), transkript (`Live::last_exchange`,
//! `Live::discover_live_sid`) ve saat/uyku (`Pane::monotonic/sleep`) olguları. Bağ yok; kimse kurmuyor.

use crate::real_host::V1Env;
use cops_providers::py_re;
use cops_providers::pyjson::Py;
use cops_providers::tui::{strip_ansi, Pane};
use cops_providers::{Cli, Diag, Live, LiveSnapshot};
use cops_turns::TurnIo;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

/// `is_busy_now`in yakaladığı geçmiş satırı (Python `tmux_capture(name, lines=8)`).
pub const BUSY_CAPTURE_LINES: u32 = 8;

pub struct PaneTurnIo<'a, P: Pane> {
    pub pane: &'a P,
    pub live: &'a Live<'a>,
    pub cli: Cli,
    pub name: &'a str,
    pub cwd: &'a str,
    /// `live_snapshot` (yalnız sid yokken).
    pub snapshot: Option<&'a LiveSnapshot>,
    /// `cancel` olayı; yoksa hiç iptal yok.
    pub cancel: Option<&'a AtomicBool>,
    /// Keşif için süreç taraması ve keşfedilen kimliğin kaydı; `None` = ikisi de yok (codex/copilot'ta kimlik bulunamaz).
    pub env: Option<&'a dyn V1Env>,
    busy: BusyMatcher,
}

/// `is_busy_now`: son 8 satır, `strip_ansi`, desen arama (desen önbellekli); capture başarısızsa `false`.
#[derive(Default)]
pub struct BusyMatcher {
    re: RefCell<Option<(String, Option<fancy_regex::Regex>)>>,
}

impl BusyMatcher {
    pub fn busy_now<P: Pane>(&self, pane: &P, name: &str, pattern: &str) -> bool {
        match pane.capture(name, BUSY_CAPTURE_LINES) {
            None => false,
            Some(text) => self.matches(pattern, &strip_ansi(&text)),
        }
    }

    /// Derlenemeyen desen = eşleşme yok (Python `re.error` fırlatırdı; desenler sağlayıcı sabitleri, oluşmaz).
    fn matches(&self, pattern: &str, text: &str) -> bool {
        let mut slot = self.re.borrow_mut();
        if slot.as_ref().is_none_or(|(p, _)| p != pattern) {
            *slot = Some((
                pattern.to_string(),
                py_re::compile(pattern, |t| t.to_string()).ok(),
            ));
        }
        slot.as_ref()
            .and_then(|(_, r)| r.as_ref())
            .is_some_and(|r| r.is_match(text).unwrap_or(false))
    }
}

impl<'a, P: Pane> PaneTurnIo<'a, P> {
    pub fn new(
        pane: &'a P,
        live: &'a Live<'a>,
        cli: Cli,
        name: &'a str,
        cwd: &'a str,
        snapshot: Option<&'a LiveSnapshot>,
        cancel: Option<&'a AtomicBool>,
    ) -> Self {
        PaneTurnIo {
            pane,
            live,
            cli,
            name,
            cwd,
            snapshot,
            cancel,
            env: None,
            busy: BusyMatcher::default(),
        }
    }

    /// `diag_log(event, name=, <key>=)`.
    fn log(&self, event: &'static str, key: &'static str, value: &str) {
        let text = |s: &str| Py::Str(s.to_string()).to_value();
        self.pane.diag(&Diag {
            event,
            fields: vec![("name", text(self.name)), (key, text(value))],
        });
    }
}

impl<P: Pane> TurnIo for PaneTurnIo<'_, P> {
    type Exchange = cops_providers::chat::Exchange;

    fn now(&self) -> f64 {
        self.pane.monotonic()
    }
    fn sleep(&self, secs: f64) {
        self.pane.sleep(secs);
    }
    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::SeqCst))
    }
    fn push_check(&self) -> Option<String> {
        None
    }
    fn discover_live_sid(&self) -> Option<String> {
        let scan = || self.env.and_then(|e| e.scan().ok());
        self.live.discover_live_sid(self.cwd, self.snapshot?, &scan)
    }
    fn live_sid_discovered(&self, sid: &str) {
        self.log("live_sid_discovered", "sid", sid);
    }
    fn live_sid_unknown(&self, shared: bool) {
        let text = |s: &str| Py::Str(s.to_string()).to_value();
        self.pane.diag(&Diag {
            event: "live_sid_unknown",
            fields: vec![
                ("name", text(self.name)),
                ("cli", text(self.cli.name())),
                ("shared", shared.into()),
            ],
        });
    }
    fn last_exchange(&self, sid: Option<&str>) -> Option<Self::Exchange> {
        self.live.last_exchange(self.cli, self.cwd, sid)
    }
    fn reply_marker(&self, sid: Option<&str>) -> Option<String> {
        self.live.reply_marker_text(self.cli, self.cwd, sid)
    }
    fn remember_live_sid(&self, sid: &str) {
        if let Some(env) = self.env {
            env.remember_live_sid(self.name, sid);
        }
    }
    fn busy_now(&self, pattern: &str) -> bool {
        self.busy.busy_now(self.pane, self.name, pattern)
    }
    fn dialog_open(&self, sid: Option<&str>) -> bool {
        self.env
            .is_some_and(|e| local_dialog_open(e, self.cli, self.name, self.cwd, sid))
    }
    fn assistant(ex: &Self::Exchange) -> String {
        match &ex.assistant {
            Py::Str(s) => s.clone(),
            _ => String::new(),
        }
    }
}

/// `turns._dialog_open` (yerel), [`V1Env::open_dialog`] üzerinden: turda keşfedilen `sid` taramadakinin yerine geçer. Tarama
/// olmazsa `true` (sonraki yoklamayı bekle); kapanmış oturumda yalnız transkripte bakılır.
pub fn local_dialog_open(
    env: &dyn V1Env,
    cli: Cli,
    name: &str,
    cwd: &str,
    sid: Option<&str>,
) -> bool {
    if cli != Cli::Claude {
        return false;
    }
    let Ok(all) = env.scan() else {
        return true;
    };
    let mut s =
        all.into_iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| cops_procscan::Session {
                name: name.to_string(),
                cwd: cwd.to_string(),
                cli: cli.name().to_string(),
                ..Default::default()
            });
    s.sid = sid.map(String::from);
    !env.open_dialog(&s).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cops_providers::tui::{Key, PaneSendError};
    use cops_providers::Diag;

    struct Screen(Option<String>, std::cell::Cell<u32>);
    impl Pane for Screen {
        fn send_text(&self, _: &str, _: &str, _: f64) -> Result<(), PaneSendError> {
            unreachable!()
        }
        fn send_key(&self, _: &str, _: Key) -> Result<(), PaneSendError> {
            unreachable!()
        }
        fn capture(&self, _: &str, lines: u32) -> Option<String> {
            self.1.set(lines);
            self.0.clone()
        }
        fn monotonic(&self) -> f64 {
            0.0
        }
        fn sleep(&self, _: f64) {}
        fn diag(&self, _: &Diag) {}
    }

    #[test]
    fn busy_strips_ansi_and_captures_eight_lines() {
        let m = BusyMatcher::default();
        let s = Screen(
            Some("\x1b[1mesc to\x1b[0m interrupt".into()),
            Default::default(),
        );
        assert!(m.busy_now(&s, "x", "esc to interrupt"));
        assert_eq!(s.1.get(), 8);
        assert!(!m.busy_now(&s, "x", "never here"));
    }

    #[test]
    fn capture_failure_and_bad_pattern_are_not_busy() {
        let m = BusyMatcher::default();
        assert!(!m.busy_now(&Screen(None, Default::default()), "x", "a"));
        let s = Screen(Some("a(".into()), Default::default());
        assert!(!m.busy_now(&s, "x", "a("));
    }
}
