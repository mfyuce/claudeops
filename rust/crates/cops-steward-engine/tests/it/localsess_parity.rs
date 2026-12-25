//! C8d dilim 24: `localsess` (yerel tmux oturumu, giriş kutusunda yazılı metin, açık diyalog reddi) Python `_box_has_typed_input` /
//! `_dialog_refusal` / `is_tmux_backed` kararlarıyla aynı (`parity/localsess_golden.py`; pane/diyalog girdileri sahte, karar gerçek).
use cops_steward_engine::apply::Effects;
use cops_steward_engine::localsess::{Local, LocalSess};
use cops_steward_engine::realfx::RealEffects;
use serde_json::Value;

struct Fake {
    sess: Option<LocalSess>,
    backed: bool,
    pane: Option<String>,
    reason: String,
}

impl Local for Fake {
    fn session(&mut self, name: &str) -> Option<LocalSess> {
        self.sess.clone().filter(|s| s.name == name)
    }
    fn tmux_backed(&mut self, _pid: u32) -> bool {
        self.backed
    }
    fn pane_ansi(&mut self, _name: &str) -> Option<String> {
        self.pane.clone()
    }
    fn open_dialog_reason(&mut self, _s: &LocalSess) -> String {
        self.reason.clone()
    }
}

#[test]
fn local_reads_match_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/localsess_golden.json")).unwrap();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("steward")).unwrap();
        let sess = c["sess"].as_object().map(|s| LocalSess {
            name: s["name"].as_str().unwrap().into(),
            cli: s["cli"].as_str().unwrap().into(),
            cwd: s["cwd"].as_str().unwrap().into(),
            sid: s["sid"].as_str().map(str::to_string),
            pid: s["pid"].as_u64().unwrap() as u32,
        });
        let fake = Fake {
            sess,
            backed: c["backed"].as_bool().unwrap(),
            pane: c["pane"].as_str().map(str::to_string),
            reason: c["reason"].as_str().unwrap().into(),
        };
        let mut fx = RealEffects::new(
            dir.path(),
            "default",
            "",
            Default::default(),
            Box::new(|| 1_700_000_000.0),
            Box::new(|_| "00".into()),
        )
        .with_local(Box::new(fake));
        assert_eq!(
            fx.local_tmux_session(name),
            c["local_tmux"].as_bool().unwrap(),
            "{name}: tmux"
        );
        assert_eq!(
            fx.box_has_typed_input(name),
            c["typed"].as_bool().unwrap(),
            "{name}: typed"
        );
        let refusal = fx.dialog_refusal(name);
        assert_eq!(
            refusal.clone().unwrap_or(Value::Null),
            c["refusal"],
            "{name}: refusal"
        );
        let log = std::fs::read_to_string(dir.path().join("steward/log.jsonl")).unwrap_or_default();
        let want_has = c["refusal"].is_object();
        assert_eq!(
            log.contains("send_refused_dialog"),
            want_has,
            "{name}: log var mı"
        );
        if want_has {
            let line = log
                .lines()
                .find(|l| l.contains("send_refused_dialog"))
                .unwrap();
            let v: Value = serde_json::from_str(line).unwrap();
            assert_eq!(v["name"], name);
            assert_eq!(v["reason"], c["reason"]);
        }
    }
}
