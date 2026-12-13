//! `POST /api/context` Y6 kuru koşusu: AYNI senaryo önce Python `web._context` (arama/süreç yoklamaları sabitlenmiş, tmux
//! soketi test soketi, bekleme 0,6 sn), sonra Rust `do_context`; yanıt JSON'u eşit olmalı ve pane'in aldığı baytlar aynı.
//! Kapsanan dallar: başarı, `not_running`, `unsupported`, `no_tmux`, `busy`, `masked`, `mask_unknown`, `parse_failed`.
//! (`send_failed` gerçek tmux'ta tetiklenemez: parola kapısı ve gönderim arasında açılan hata penceresi; birim sınaması yok.)
mod common;
use common::*;
use cops_ep_state::pyjson;
use cops_ep_term::context::do_context;
use cops_ep_term::resolve::{Live, Probe};
use cops_ep_term::Term;
use cops_state::Json;
use cops_tmux::Tmux;
use std::time::Duration;

struct Fake {
    tmux: Tmux,
    found: bool,
    cli: &'static str,
    backed: bool,
    busy: Option<bool>,
}
impl Probe for Fake {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(if self.found {
            vec![Live {
                name: "s".into(),
                pid: 1,
                cli: self.cli.into(),
            }]
        } else {
            vec![]
        })
    }
    fn registered(&self, _: &str) -> bool {
        false
    }
    fn tmux_backed(&self, _: u32) -> bool {
        self.backed
    }
    fn has_session(&self, n: &str) -> bool {
        self.tmux.has_session(n).unwrap_or(false)
    }
    fn busy(&self, _: &str, _: &str) -> Option<bool> {
        self.busy
    }
}

const GOOD: &str = "bash -c 'while IFS= read -r l; do if [ \"$l\" = \"/context\" ]; then printf \"  claude - 12k/200k tokens (6%%)\\n  Messages: 5k tokens (2.5%%)\\n\"; fi; done'";
const MASKED: &str = "bash -c 'read -s l; sleep 60'";

struct Case {
    label: &'static str,
    pane: &'static str,
    kill: bool,
    found: bool,
    cli: &'static str,
    backed: bool,
    busy: Option<bool>,
    lang: &'static str,
    want_reason: Option<&'static str>,
}

fn cases() -> Vec<Case> {
    let c = |label, pane, want_reason| Case {
        label,
        pane,
        kill: false,
        found: true,
        cli: "claude",
        backed: true,
        busy: None,
        lang: "tr",
        want_reason,
    };
    vec![
        c("ok", GOOD, None),
        Case {
            lang: "en",
            ..c("ok_en", GOOD, None)
        },
        Case {
            found: false,
            ..c("not_running", GOOD, None)
        },
        Case {
            found: false,
            lang: "en",
            ..c("not_running_en", GOOD, None)
        },
        Case {
            cli: "codex",
            ..c("unsupported", GOOD, Some("unsupported"))
        },
        Case {
            backed: false,
            ..c("no_tmux", GOOD, Some("no_tmux"))
        },
        Case {
            busy: Some(true),
            ..c("busy", GOOD, Some("busy"))
        },
        Case {
            busy: Some(false),
            ..c("not_busy", GOOD, None)
        },
        c("masked", MASKED, Some("masked")),
        Case {
            kill: true,
            ..c("mask_unknown", GOOD, Some("mask_unknown"))
        },
        c("parse_failed", "cat", Some("parse_failed")),
    ]
}

const PY: &str = r#"
import types
from claudeops.commands import web as w
sc = json.loads(sys.stdin.read())
w.CONTEXT_SETTLE_SECONDS = 0.6
ns = types.SimpleNamespace(name="s", cli=sc["cli"], pid=1, cwd="", sid=None)
w._find_running_for_action = lambda n: ("exact", [ns]) if sc["found"] else ("none", [])
w._fleet_status = lambda: {}
w.is_tmux_backed = lambda pid: sc["backed"]
w._is_busy_cached = lambda s: sc["busy"]
sys.stdout.write(json.dumps(w._context("s", sc["lang"])))
"#;

fn setup(s: &Server, c: &Case, sink: &str) {
    let _ = s.tmux.kill_session("s");
    // pane'e giden baytları da karşılaştırmak için çıktıyı `tee` ile değil ekranla izliyoruz: ekran yeterli ve kararlı
    let _ = sink;
    s.spawn("s", c.pane);
    wait_until(|| s.tmux.has_session("s").unwrap_or(false), "oturum");
    std::thread::sleep(Duration::from_millis(400));
    if c.kill {
        let _ = s.tmux.kill_session("s");
    }
}

#[test]
fn rust_matches_python_for_every_branch() {
    let env = Env::new();
    for c in cases() {
        let s = Server::new();
        setup(&s, &c, "");
        let stdin = pyjson::dumps(
            &Json::parse(&format!(
                r#"{{"cli": "{}", "found": {}, "backed": {}, "busy": {}, "lang": "{}"}}"#,
                c.cli,
                c.found,
                c.backed,
                match c.busy {
                    None => "null",
                    Some(true) => "true",
                    Some(false) => "false",
                },
                c.lang
            ))
            .unwrap(),
        );
        let py = Json::parse(&env.py(Some(&s), PY, &stdin)).unwrap();
        let screen_py = if c.kill { String::new() } else { s.screen("s") };

        setup(&s, &c, "");
        let t = Term::new(
            Box::new(Fake {
                tmux: s.tmux.clone(),
                found: c.found,
                cli: c.cli,
                backed: c.backed,
                busy: c.busy,
            }),
            s.tmux.clone(),
        );
        let rs = do_context(&t, "s", c.lang == "en", Duration::from_millis(600));
        let screen_rs = if c.kill { String::new() } else { s.screen("s") };

        assert!(
            py.py_eq(&rs),
            "{}\n python: {}\n rust:   {}",
            c.label,
            pyjson::dumps(&py),
            pyjson::dumps(&rs)
        );
        assert_eq!(screen_py, screen_rs, "{}: pane içeriği farklı", c.label);
        match c.want_reason {
            Some(r) => assert_eq!(
                rs.get("reason").and_then(Json::as_str),
                Some(r),
                "{}: beklenen dal tetiklenmedi",
                c.label
            ),
            None if c.found => assert_eq!(
                rs.get("available").and_then(Json::as_bool),
                Some(true),
                "{}: başarı beklenirdi: {}",
                c.label,
                pyjson::dumps(&rs)
            ),
            None => assert_eq!(rs.get("code").and_then(Json::as_str), Some("not_running")),
        }
    }
}
