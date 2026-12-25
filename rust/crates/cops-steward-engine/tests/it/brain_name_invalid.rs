//! Geçersiz `brain_name` ayarı (ör. '-' içeren) varsayılan `degnekci`ye DÜŞMEZ: beyin açma/kapama/yeniden açma açık hatayla
//! reddedilir, hiçbir oturum portuna (running/spawn/stop) dokunulmaz. Python: `sw.brain_name_error` (`py/tests/test_steward_brain_name.py`).
use cops_steward_engine::brainlife::*;
use serde_json::{json, Map, Value};

#[derive(Default)]
struct Fake {
    touched: Vec<String>,
}

impl BrainPorts for Fake {
    fn running(&mut self, n: &str) -> bool {
        self.touched.push(format!("running {n}"));
        true
    }
    fn session_waiting(&mut self, n: &str) -> String {
        self.touched.push(format!("waiting {n}"));
        String::new()
    }
    fn ensure_workspace(&mut self) -> Result<(), String> {
        self.touched.push("ensure_workspace".into());
        Ok(())
    }
    fn workspace(&mut self) -> String {
        "/nonexistent".into()
    }
    fn provider(&mut self, c: &str) -> Provider {
        Provider {
            cli: c.into(),
            default_model: String::new(),
            default_effort: String::new(),
            permission_modes: vec![],
        }
    }
    fn ucli_opts(&mut self, _: &str, _: &str) -> (Map<String, Value>, String, String) {
        (Map::new(), String::new(), String::new())
    }
    fn now(&mut self) -> f64 {
        0.0
    }
    fn record_instance(&mut self, n: &str, _: &str, _: &str, _: &str, _: &str, _: &str) {
        self.touched.push(format!("record {n}"));
    }
    fn spawn_locked(&mut self, r: &SpawnReq) -> Result<String, SpawnErr> {
        self.touched.push(format!("spawn {}", r.name));
        Ok("x".into())
    }
    fn mark_started(&mut self, n: &str, _: &str, _: &str, _: &str, _: &str) {
        self.touched.push(format!("mark {n}"));
    }
    fn wait_ready(&mut self, n: &str, _: &str) -> bool {
        self.touched.push(format!("ready {n}"));
        true
    }
    fn scan_invalidate(&mut self) {}
    fn log_event(&mut self, _: &str, _: Vec<(&str, Value)>) {}
    fn verify_mcp(&mut self, _: f64) -> bool {
        true
    }
    fn notify(&mut self, _: &str) {}
    fn close_note(&mut self) -> bool {
        self.touched.push("close_note".into());
        false
    }
    fn act_stop(&mut self, n: &str) -> Value {
        self.touched.push(format!("stop {n}"));
        json!({"ok": true})
    }
    fn sleep(&mut self, _: f64) {}
}

fn cfg(name: &str) -> BrainCfg {
    BrainCfg {
        sid: "default".into(),
        role: "steward".into(),
        enabled: true,
        brain_name: name.into(),
        brain_cli: "claude".into(),
        brain_model: String::new(),
        brain_effort: String::new(),
        brain_permission: String::new(),
    }
}

#[test]
fn invalid_name_is_refused_everywhere_and_touches_nothing() {
    for bad in ["deg-nekci", "a b", "ad!", "degnekci/"] {
        let c = cfg(bad);
        let mut p = Fake::default();
        let s = brain_start(&c, &mut p, true, false).unwrap();
        assert_eq!(s["ok"], json!(false), "{bad}");
        assert!(s["error"].as_str().unwrap().contains("invalid brain_name"));
        assert_eq!(brain_stop(&c, &mut p)["ok"], json!(false));
        let r = brain_restart_for_stuck_input(&c, &mut p).unwrap();
        assert_eq!(r["ok"], json!(false));
        assert!(p.touched.is_empty(), "{bad}: {:?}", p.touched);
    }
}

#[test]
fn valid_name_still_reaches_ports() {
    let c = cfg("degnekci_x1");
    let mut p = Fake::default();
    let _ = brain_stop(&c, &mut p);
    assert_eq!(
        p.touched.first().map(String::as_str),
        Some("running degnekci_x1")
    );
}
