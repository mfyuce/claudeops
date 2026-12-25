//! C8d dilim 31: `quotaguard::QuotaGuard` (poll/stop/reopen/idle alarm/restore/tick) Python kota bekçisiyle aynı çağrı sırası, `quota.json`,
//! günlük ve bellek durumunu üretir (`parity/quota_golden.py`; kullanım okuma/kapatma/durdurma/ayar yazma/bildirim sahte kapı).
use cops_steward_core::quota::Usage;
use cops_steward_engine::quotaguard::{Cand, QuotaGuard, QuotaPorts, ShutdownOutcome, Steward};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

struct Fake {
    usage: Option<Usage>,
    cfg: Map<String, Value>,
    en: HashMap<String, bool>,
    views: HashMap<String, Vec<Value>>,
    idle: (i64, i64, i64),
    calls: Vec<Value>,
}

const SIDS: [&str; 5] = ["default", "b", "u", "rev", "z"];

impl QuotaPorts for Fake {
    fn read_usage(&mut self, _now: f64) -> Option<Usage> {
        self.usage.clone()
    }
    fn config(&mut self) -> Map<String, Value> {
        self.cfg.clone()
    }
    fn stewards(&mut self) -> Vec<Steward> {
        SIDS.iter()
            .map(|s| Steward {
                sid: s.to_string(),
                enabled: self.en[*s],
                reviewer: *s == "rev",
                scoped: *s == "u",
            })
            .collect()
    }
    fn shutdown_start(&mut self, sid: &str) -> ShutdownOutcome {
        self.calls.push(json!(["shutdown_start", sid]));
        ShutdownOutcome::Done
    }
    fn hard_candidates(&mut self, s: &Steward) -> Vec<Cand> {
        let brain = if s.sid == "default" {
            "degnekci".to_string()
        } else {
            format!("br{}", s.sid)
        };
        self.views
            .get(&s.sid)
            .into_iter()
            .flatten()
            .filter(|v| {
                let n = v["name"].as_str().unwrap();
                n.starts_with('p') && (!s.scoped || (v["cli"] == "claude" && n != brain))
            })
            .map(|v| Cand {
                name: v["name"].as_str().unwrap().into(),
                waiting_for: v["waiting_for"].as_str().unwrap().into(),
                host: if v["host"] == "local" {
                    String::new()
                } else {
                    v["host"].as_str().unwrap().into()
                },
            })
            .collect()
    }
    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String> {
        self.calls.push(json!(["stop", sid, name, "quota-hard"]));
        Ok(())
    }
    fn is_enabled(&mut self, sid: &str) -> bool {
        self.en[sid]
    }
    fn enable_steward(&mut self, sid: &str) -> Result<(), String> {
        let patch = if sid == "default" {
            json!({"steward": {"enabled": "on"}})
        } else {
            json!({"stewards": {sid: {"enabled": "on"}}})
        };
        self.calls.push(json!(["save_settings", patch]));
        self.en.insert(sid.into(), true);
        Ok(())
    }
    fn notify_phone(&mut self, text: &str) {
        self.calls.push(json!(["notify", text]));
    }
    fn idle_inputs(&mut self) -> Result<(i64, i64, i64), String> {
        Ok(self.idle)
    }
}

fn usage(v: &Value) -> Option<Usage> {
    v.as_object().map(|o| Usage {
        week_pct: o["week_pct"].as_f64(),
        fable_pct: o["fable_pct"].as_f64(),
        session_pct: o["session_pct"].as_f64(),
        reset_ts: o["reset_ts"].as_f64(),
    })
}

#[test]
fn quota_guard_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../../fixtures/quota_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    let mut guard = QuotaGuard::default();
    let mut en: HashMap<String, bool> = [
        ("default", true),
        ("b", true),
        ("u", true),
        ("rev", true),
        ("z", false),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), *b))
    .collect();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        if let Some(e) = c["en"].as_object() {
            for (k, v) in e {
                en.insert(k.clone(), v.as_bool().unwrap());
            }
        }
        let before = en.clone();
        let mut fake = Fake {
            usage: usage(&c["usage"]),
            cfg: c["cfg"].as_object().unwrap().clone(),
            en: before,
            views: c["views"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_array().unwrap().clone()))
                .collect(),
            idle: {
                let i = c["idle"].as_array().unwrap();
                (
                    i[0].as_i64().unwrap(),
                    i[1].as_i64().unwrap(),
                    i[2].as_i64().unwrap(),
                )
            },
            calls: vec![],
        };
        for sid in c["human_off"].as_array().unwrap() {
            cops_steward_engine::storewrite::StoreWriter::new(d, sid.as_str().unwrap())
                .mark_human_off(true, now)
                .unwrap();
        }
        if c["restart"].as_bool().unwrap() {
            guard = QuotaGuard::default();
        }
        if c["tick"].as_bool().unwrap() {
            guard.tick(d, &mut fake, now);
        } else {
            guard.poll(d, &mut fake, now);
        }
        en = fake.en.clone();
        assert_eq!(
            Value::Array(fake.calls.clone()),
            c["calls"],
            "{name}: çağrılar"
        );
        let q = std::fs::read_to_string(d.join("steward/quota.json")).unwrap_or_default();
        assert_eq!(q, c["quota"].as_str().unwrap(), "{name}: quota.json");
        let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap_or_default();
        assert_eq!(log, c["logs"].as_str().unwrap(), "{name}: log");
        assert_eq!(guard.level, c["level"].as_i64().unwrap(), "{name}: level");
        assert_eq!(
            guard.ok_polls,
            c["ok_polls"].as_i64().unwrap(),
            "{name}: ok_polls"
        );
        assert_eq!(
            guard.closed,
            c["closed"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            "{name}: closed"
        );
        assert_eq!(
            guard.closed_at,
            c["closed_at"].as_f64().unwrap(),
            "{name}: closed_at"
        );
        let blocking = guard
            .decision
            .as_ref()
            .is_some_and(|d| matches!(d.action.as_str(), "drain" | "shutdown" | "stop"));
        assert_eq!(
            blocking,
            c["blocking"].as_bool().unwrap(),
            "{name}: blocking"
        );
        assert_eq!(
            guard.idle_alarm_at,
            c["idle_alarm_at"].as_f64().unwrap(),
            "{name}: idle_alarm_at"
        );
    }
}
