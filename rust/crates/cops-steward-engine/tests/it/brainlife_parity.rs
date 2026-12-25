//! C8d G8d: `brainlife` Python `web_steward.brain_start/brain_stop/brain_restart_for_stuck_input/http_brain` ile aynı
//! (`parity/brainlife_golden.py`): sonuç, ÇAĞRI SIRASI (trace: tarama, kilit, spawn, günlük, bildirim, durdurma, uyku) ve istisnalar.
use cops_steward_engine::brainlife::*;
use serde_json::{json, Map, Value};

fn golden() -> Value {
    serde_json::from_str(include_str!("../../fixtures/brainlife_golden.json")).unwrap()
}

struct Seq<T: Clone> {
    items: Vec<T>,
    default: T,
}

impl<T: Clone> Seq<T> {
    fn next(&mut self) -> T {
        if self.items.is_empty() {
            self.default.clone()
        } else if self.items.len() > 1 {
            self.items.remove(0)
        } else {
            self.items[0].clone()
        }
    }
}

fn seq<T: Clone>(sc: &Value, k: &str, default: T, f: impl Fn(&Value) -> T) -> Seq<T> {
    Seq {
        items: sc
            .get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(&f).collect())
            .unwrap_or_default(),
        default,
    }
}

struct Fake {
    sid: String,
    workspace: String,
    sc: Value,
    running: Seq<bool>,
    waiting: Seq<String>,
    ready: Seq<bool>,
    verify: Seq<bool>,
    note: Seq<bool>,
    stop: Seq<Value>,
    t: f64,
    tr: Vec<Value>,
}

impl BrainPorts for Fake {
    fn running(&mut self, name: &str) -> bool {
        let r = self.running.next();
        self.tr.push(json!(["running", name, r]));
        r
    }
    fn session_waiting(&mut self, name: &str) -> String {
        let r = self.waiting.next();
        self.tr.push(json!(["session_waiting", name, r]));
        r
    }
    fn ensure_workspace(&mut self) -> Result<(), String> {
        self.tr.push(json!(["ensure_workspace"]));
        if self.sc["ensure"] == "oserr" {
            Err("OSError".into())
        } else {
            Ok(())
        }
    }
    fn workspace(&mut self) -> String {
        self.workspace.clone()
    }
    fn provider(&mut self, brain_cli: &str) -> Provider {
        let known = ["claude", "agy", "codex", "copilot", "shell", "ucli"];
        let cli = if known.contains(&brain_cli) {
            brain_cli
        } else {
            "claude"
        };
        self.tr.push(json!(["provider", cli]));
        Provider {
            cli: cli.into(),
            default_model: format!("dm-{cli}"),
            default_effort: format!("de-{cli}"),
            permission_modes: self.sc["modes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m.as_str().unwrap().to_string())
                .collect(),
        }
    }
    fn ucli_opts(&mut self, model: &str, workspace: &str) -> (Map<String, Value>, String, String) {
        self.tr.push(json!(["ucli_opts", model, workspace]));
        let u = &self.sc["ucli"];
        (
            u[0].as_object().unwrap().clone(),
            u[1].as_str().unwrap().into(),
            u[2].as_str().unwrap().into(),
        )
    }
    fn now(&mut self) -> f64 {
        self.t += 1.0;
        self.tr.push(json!(["time", self.t]));
        self.t
    }
    fn record_instance(
        &mut self,
        name: &str,
        cwd: &str,
        cli: &str,
        model: &str,
        mode: &str,
        effort: &str,
    ) {
        self.tr.push(json!(["record_instance", name, {"blueprint": null, "cli": cli, "cwd": cwd, "effort": effort,
            "model": model, "origin": "steward", "permission_mode": mode}]));
    }
    fn spawn_locked(&mut self, r: &SpawnReq) -> Result<String, SpawnErr> {
        self.tr.push(json!(["guard", 60.0]));
        let sp = self.sc["spawn"].as_str().unwrap().to_string();
        if sp == "lock_timeout" {
            return Err(SpawnErr::Timeout("guard lock busy".into()));
        }
        self.tr.push(json!(["scan_invalidate"]));
        let mut kw = json!({"cli": r.cli, "cwd": r.cwd, "display": "DISP", "effort": r.effort, "force_new": r.fresh,
            "mcp_server": "SPEC", "model": r.model, "name": r.name, "permission_mode": r.mode});
        if let Some(o) = r.cli_opts {
            kw["cli_opts"] = o.map_or(Value::Null, |m| Value::Object(m.clone()));
        }
        self.tr.push(json!(["spawn", kw]));
        match sp.as_str() {
            "timeout" => Err(SpawnErr::Timeout("spawn slow".into())),
            "value" => Err(SpawnErr::Value("no key".into())),
            "other" => Err(SpawnErr::Other("RuntimeError".into())),
            s => Ok(s.split_once(':').unwrap().1.to_string()),
        }
    }
    fn mark_started(&mut self, name: &str, cli: &str, model: &str, mode: &str, effort: &str) {
        self.tr.push(json!(["mark_started", name, {"cli": cli, "effort": effort, "model": model, "permission_mode": mode}]));
    }
    fn wait_ready(&mut self, name: &str, cli: &str) -> bool {
        self.tr.push(json!(["wait_ready", name, cli]));
        self.ready.next()
    }
    fn scan_invalidate(&mut self) {
        self.tr.push(json!(["scan_invalidate"]));
    }
    fn log_event(&mut self, event: &str, fields: Vec<(&str, Value)>) {
        let m: Map<String, Value> = fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        self.tr.push(json!(["log", event, self.sid, m]));
    }
    fn verify_mcp(&mut self, since: f64) -> bool {
        let r = self.verify.next();
        self.tr.push(json!(["verify", since, r]));
        r
    }
    fn notify(&mut self, text: &str) {
        self.tr.push(json!(["notify", text]));
    }
    fn close_note(&mut self) -> bool {
        let r = self.note.next();
        self.tr.push(json!(["close_note", r]));
        r
    }
    fn act_stop(&mut self, name: &str) -> Value {
        let r = self.stop.next();
        self.tr
            .push(json!(["act_stop", "stop", name, "tr", true, r]));
        r
    }
    fn sleep(&mut self, secs: f64) {
        self.tr.push(json!(["sleep", secs as i64]));
    }
}

fn fake(c: &Value) -> Fake {
    let sc = c["scn"].clone();
    let b = |v: &Value| v.as_bool().unwrap();
    Fake {
        sid: c["cfg"]["sid"].as_str().unwrap().into(),
        workspace: c["workspace"].as_str().unwrap().into(),
        running: seq(&sc, "running", false, b),
        waiting: seq(&sc, "waiting", String::new(), |v| {
            v.as_str().unwrap().into()
        }),
        ready: seq(&sc, "ready", true, b),
        verify: seq(&sc, "verify", true, b),
        note: seq(&sc, "note", true, b),
        stop: seq(&sc, "stop", json!({"ok": true}), Value::clone),
        t: sc["t"].as_f64().unwrap(),
        sc,
        tr: vec![],
    }
}

fn cfg(c: &Value) -> BrainCfg {
    let g = |k: &str| c["cfg"][k].as_str().unwrap().to_string();
    BrainCfg {
        sid: g("sid"),
        role: g("role"),
        enabled: c["cfg"]["enabled"].as_bool().unwrap(),
        brain_name: g("brain_name"),
        brain_cli: g("brain_cli"),
        brain_model: g("brain_model"),
        brain_effort: g("brain_effort"),
        brain_permission: g("brain_permission"),
    }
}

#[test]
fn lifecycle_matches_python() {
    let g = golden();
    let mut n = 0;
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let (cf, mut f) = (cfg(c), fake(c));
        let op = c["op"].as_str().unwrap();
        let res: Result<Value, String> = match op {
            "start" => brain_start(&cf, &mut f, c["fresh"].as_bool().unwrap(), false),
            "stop" => Ok(brain_stop(&cf, &mut f)),
            "restart" => brain_restart_for_stuck_input(&cf, &mut f),
            _ => {
                let r = brain_control(op == "control_start", &cf, &mut f);
                r.map(|j| serde_json::from_str(&j.to_compact()).unwrap())
                    .ok_or_else(|| "exc".to_string())
            }
        };
        assert_eq!(
            Value::Array(f.tr.clone()),
            c["trace"],
            "{name}: çağrı sırası"
        );
        match (&res, c["exc"].as_str()) {
            (Err(_), Some(_)) => {}
            (Ok(v), None) => assert_eq!(v, &c["res"], "{name}: sonuç"),
            (r, e) => panic!("{name}: istisna uyuşmuyor {r:?} / {e:?}"),
        }
        n += 1;
    }
    assert!(n > 130, "{n}");
}
