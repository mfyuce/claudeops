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
use cops_ep_session::handover_apply::apply_handover;
use cops_ep_session::ho_stop::PyExc;
use cops_ep_session::{Ctx, Proc};
use cops_procscan::Config;
use cops_procscan::{find_sessions, owner_dialog, CpuMode};
use cops_providers::real::diaglog::DiagLog;
use cops_providers::real::pane::TmuxPane;
use cops_providers::Cli;
pub use cops_session_svc::handover_io::RealHandoverIo;
use cops_state::{Json, StateDir, StateDocs};
use serde_json::{json, Value};

fn sid_of(sid: Option<&str>) -> Option<&str> {
    sid.filter(|s| !s.is_empty())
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
        let host_tmux = tmux.clone();
        let host_session =
            move |pid: u32, name: &str| host_tmux.host_pane(pid, name).map(|h| h.session);
        let tmux_backed = move |pid: u32| tmux.is_tmux_backed(pid);
        let has_conversation = |cli: &str| Cli::parse(cli).has_conversation();
        let open_dialog = |p: &Proc| {
            owner_dialog::open_dialog_reason_strict(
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
            host_session: &host_session,
            has_conversation: &has_conversation,
            open_dialog: &open_dialog,
            compact_command: &|_| None,
            has_jsonl: &|_, _| false,
            first_permission_mode: &none_s,
            prepare_input: &prepare,
            handover_message: &message,
        };
        let diag = DiagLog::from_env(self.live.paths(), &cops_providers::real::Env::process());
        let io = RealHandoverIo::new(self.live.refs(), &self.pane, diag, sessions);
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
