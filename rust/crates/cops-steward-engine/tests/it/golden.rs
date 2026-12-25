//! C8b dilim 4: altın tick (`py/tests/steward_golden_tick.json`) UÇTAN UCA: disk belgeleri (settings/projects/state/
//! questions/ideas) + durum satırları + olgular -> `shadow_tick` (okuyucular + görünüm kurucu + `compose_tick`).
//! Girdiler Python `test_steward_multi._golden_*` yardımcılarının birebir Rust karşılığıdır; beklenen çıktı
//! `fixtures/golden_e2e.json` (`parity/golden_e2e.py`, gerçek `tick_once`; `py/tests/steward_golden_tick.json` sahte görünümlerle
//! tarihli oturumları proje oturumu saymadığı için doğrudan kullanılamaz).
//! 3 yapılandırma x 3 tick; tick zinciri state'i altın kaydın bir önceki state'inden alır (gölge tick state yazmaz).
use cops_steward_engine::reader::{Doc, Reader};
use cops_steward_engine::shadow::{shadow_tick, Sources};
use cops_steward_engine::views::LocalFacts;
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::path::Path;

const T0: f64 = 1_760_000_000.0;

struct Fake {
    rows: Vec<Doc>,
    facts: IndexMap<String, LocalFacts>,
}

impl Sources for Fake {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        Ok(self.rows.clone())
    }
    fn local_facts(&mut self, _rows: &[Doc]) -> IndexMap<String, LocalFacts> {
        self.facts.clone()
    }
}

fn write(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

/// (ad, geçersiz kılmalar) -> (durum satırı, olgular); varsayılanlar `_view`.
struct V {
    name: &'static str,
    busy: bool,
    history: i64,
    ctx: Option<i64>,
    started: f64,
    activity: f64,
    model: &'static str,
    blueprint: &'static str,
    assistant: String,
}

fn v(name: &'static str) -> V {
    V {
        name,
        busy: false,
        history: 100,
        ctx: None,
        started: 1000.0,
        activity: 1000.0,
        model: "",
        blueprint: "",
        assistant: String::new(),
    }
}

fn golden_views(step: usize) -> Vec<V> {
    let old = T0 - 3.0 * 3600.0;
    let ho = if step > 0 {
        "devir\nREADY FOR HANDOVER"
    } else {
        "çalışıyorum"
    };
    let done = if step > 0 {
        "STEWARD-DONE-CONFIRMED: abc1234 kalan açık iş 0, kanıt"
    } else {
        ""
    };
    let mut vs = vec![
        V { history: 50, started: old, activity: T0 - 1200.0, ..v("degnekci") },
        V { history: 10, ctx: Some(410000), started: old, assistant: ho.into(), ..v("ncs20261019") },
        V { history: 1950, started: old, activity: T0 - 3600.0, ..v("wifi5gppr20261019") },
        V { busy: true, started: old, activity: T0 - 60.0, model: "claude-fable-5-1", ctx: Some(200000), ..v("zlkrn") },
        V { history: 1990, ctx: Some(900000), assistant: "STEWARD-ASK: Hangi baskı?\nSTEWARD-IDEA: yeni bir kitap".into(), ..v("egyptian20260917") },
        V {
            started: old,
            activity: T0 - 1800.0,
            assistant: "STEWARD-PLAN-READY\nSTEWARD-ROUTINE: Opus ne zaman açılsın?\nSTEWARD-BLOCKED: PDF yok".into(),
            ..v("a")
        },
        V { assistant: "STEWARD-ASK: beyin sorusu?".into(), ..v("degnekci_kitap") },
        V { blueprint: "kitap", started: old, activity: T0 - 4000.0, assistant: done.into(), ..v("kitap_1") },
        V { busy: true, started: old, activity: T0 - 100.0, ..v("ncs2x") },
    ];
    if step >= 2 {
        vs.retain(|x| x.name != "ncs20261019");
    }
    vs
}

fn status(vs: &[V]) -> (Vec<Doc>, IndexMap<String, LocalFacts>) {
    let mut rows = Vec::new();
    let mut facts = IndexMap::new();
    for x in vs {
        let mut r = json!({"name": x.name, "running": true, "cwd": "/nonexistent/x", "cli": "claude", "busy": x.busy,
                           "history_size": x.history, "tmux": true, "model": x.model});
        if !x.blueprint.is_empty() {
            r["instance"] = json!(true);
            r["blueprint"] = json!(x.blueprint);
        }
        rows.push(r.as_object().cloned().unwrap());
        facts.insert(
            x.name.to_string(),
            LocalFacts {
                last_assistant: x.assistant.clone(),
                last_activity: x.activity,
                context_tokens: x.ctx,
                started_at: x.started,
                ..LocalFacts::default()
            },
        );
    }
    (rows, facts)
}

fn golden_dir(root: &Path, cfg: &Value) {
    let mut c = json!({"enabled": true, "mode": "act", "done_handover": false});
    for (k, val) in cfg.as_object().unwrap() {
        c[k] = val.clone();
    }
    write(&root.join("settings.json"), &json!({"steward": c}));
    let p = |phase: &str, prio: i64, cad: i64, last: f64| {
        let mut d = json!({"phase": phase, "priority": prio, "cadence_minutes": cad});
        if last != 0.0 {
            d["last_visit"] = json!(last);
        }
        d
    };
    write(
        &root.join("steward/projects.json"),
        &json!({
            "ncs": p("planned", 2, 60, T0 - 7200.0),
            "ncs2": p("planning", 3, 60, 0.0),
            "wifi5gppr": p("planned", 1, 30, T0 - 3600.0),
            "zlkrn": p("planned", 2, 240, T0 - 600.0),
            "mkt": p("paused", 1, 60, 0.0),
            "a": p("planning", 4, 30, 0.0),
            "kitap": p("planned", 5, 60, 0.0),
        }),
    );
    let q = |id: &str,
             project: &str,
             text: &str,
             created: f64,
             answer: Option<(&str, f64)>,
             routine: bool,
             source: &str| {
        let mut d = json!({"id": id, "project": project, "text": text, "created_at": created, "source": source});
        if routine {
            d["routine"] = json!(true);
        }
        if let Some((a, at)) = answer {
            d["status"] = json!("answered");
            d["answer"] = json!(a);
            d["answered_at"] = json!(at);
        }
        d
    };
    write(
        &root.join("steward/questions.json"),
        &json!([
            q(
                "q1",
                "ncs",
                "ncs?",
                T0 - 500.0,
                Some(("evet", T0 - 100.0)),
                false,
                "ncs20261019"
            ),
            q(
                "q2",
                "egyptian20260917",
                "eg?",
                T0 - 500.0,
                Some(("A", T0 - 100.0)),
                false,
                "egyptian20260917"
            ),
            q(
                "q3",
                "mkt",
                "mkt?",
                T0 - 500.0,
                Some(("Aç", T0 - 100.0)),
                false,
                "mkt"
            ),
            q("q4", "a", "rutin?", T0 - 7200.0, None, true, "a"),
            q(
                "q5",
                "",
                "genel",
                T0 - 500.0,
                Some(("C", T0 - 50.0)),
                false,
                ""
            ),
            q(
                "q6",
                "yok",
                "kayıtsız kapalı",
                T0 - 500.0,
                Some(("D", T0 - 50.0)),
                false,
                "yok20261001"
            ),
        ]),
    );
    write(
        &root.join("steward/ideas.json"),
        &json!([{"id": "i1", "text": "fikir", "created_at": T0 - 100.0}]),
    );
}

fn golden() -> Vec<Value> {
    // `parity/golden_e2e.py`: gerçek `tick_once` çıktısı, görünümler gerçek `_collect_views` gibi blueprint türetir
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/golden_e2e.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn golden_tick_end_to_end() {
    let cfgs = [
        json!({"max_active": 4, "tour_minutes": 1}),
        json!({"max_active": 2, "max_starts_per_tick": 2, "stop_idle_minutes": 30, "tour_minutes": 1}),
        json!({"max_active": 6, "max_starts_per_tick": 3, "context_warn_tokens": 0, "history_min_age_minutes": 0}),
    ];
    let want = golden();
    assert_eq!(want.len(), 9);
    let mut fails = Vec::new();
    for (ci, cfg) in cfgs.iter().enumerate() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        golden_dir(root, cfg);
        let reader = Reader::new(root);
        for step in 0..3 {
            let i = ci * 3 + step;
            let state = if step == 0 {
                json!({"ho_pending": {"oldgone": T0 - 99999.0}})
            } else {
                want[i - 1]["state"].clone()
            };
            write(&root.join("steward/state.json"), &state);
            let (rows, facts) = status(&golden_views(step));
            let mut src = Fake { rows, facts };
            let row = shadow_tick(&reader, &mut src, "default", T0 + step as f64 * 1200.0);
            assert_eq!(row.error, "", "#{i}");
            let got: Value = serde_json::from_str(&row.actions).unwrap();
            let got: Vec<Value> = got
                .as_array()
                .unwrap()
                .iter()
                .map(|a| json!([a["kind"], a["name"], a["reason"], a["payload"]]))
                .collect();
            if Value::Array(got.clone()) != want[i]["actions"] {
                fails.push(format!(
                    "#{i}\n  altın: {}\n  rust:  {}",
                    want[i]["actions"],
                    Value::Array(got)
                ));
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}
