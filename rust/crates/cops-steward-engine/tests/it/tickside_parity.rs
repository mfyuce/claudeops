//! C8d dilim 40 (G1): `tickside` Python `_shell_command`/`bg_shells`/`long_bg_shells`/`_passive_scan_inner`/`_shutdown_tick_inner`
//! (+ `_shutdown_blockers`) ve `_quota_skip_waiting` ile aynı sonucu, aynı ntfy metinlerini, aynı eylem çağrılarını ve aynı durum
//! dosyalarını üretir (`parity/tickside_golden.py` -> `fixtures/tickside_golden.json`). Süreç ağacı SAHTE; dosyalar BİREBİR.
use cops_steward_core::types::{Action, SessionView};
use cops_steward_engine::apply::{apply, ApplyCfg};
use cops_steward_engine::realfx::RealEffects;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tickside::{
    bg_shell_running, bg_shells, long_bg_shells, passive_scan, quota_skip_waiting, shell_command,
    shutdown_tick, ProcChild, ProcTree, ShutdownIn, SideCtx, SidePorts,
};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

const FILES: [&str; 6] = [
    "state.json",
    "questions.json",
    "ideas.json",
    "log.jsonl",
    "projects.json",
    "jobs.json",
];

struct FakeTree {
    tree: HashMap<i64, Vec<ProcChild>>,
}

impl FakeTree {
    fn from(v: &Value) -> FakeTree {
        let mut tree = HashMap::new();
        for (pid, kids) in v.as_object().unwrap() {
            let kids = kids
                .as_array()
                .unwrap()
                .iter()
                .map(|k| {
                    let err = k.get("err").and_then(Value::as_str).unwrap_or("");
                    ProcChild {
                        name: (err != "name").then(|| k["name"].as_str().unwrap().to_string()),
                        argv: (err != "cmdline").then(|| {
                            k["argv"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|a| a.as_str().unwrap().to_string())
                                .collect()
                        }),
                        create_time: (err != "create_time").then(|| k["ct"].as_f64().unwrap()),
                    }
                })
                .collect();
            tree.insert(pid.parse().unwrap(), kids);
        }
        FakeTree { tree }
    }
}

impl ProcTree for FakeTree {
    fn children(&mut self, pid: i64) -> Result<Vec<ProcChild>, String> {
        self.tree
            .get(&pid)
            .cloned()
            .ok_or_else(|| "gone".to_string())
    }
}

fn read(d: &Path, f: &str) -> String {
    std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default()
}

/// Beklenen dosya metinleri: listelenenler güncellenir, HEPSİ karşılaştırılır.
fn check_files(d: &Path, expect: &mut HashMap<String, String>, files: &Value, ctx: &str) {
    for (f, t) in files.as_object().unwrap() {
        expect.insert(f.clone(), t.as_str().unwrap().to_string());
    }
    for f in FILES {
        assert_eq!(
            read(d, f),
            expect.get(f).cloned().unwrap_or_default(),
            "{ctx}: {f}"
        );
    }
}

fn views_of(v: &Value) -> Vec<SessionView> {
    serde_json::from_value(v.clone()).unwrap()
}

#[test]
fn tickside_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/tickside_golden.json")).unwrap();
    // ---- A) shell_command / bg_shells / long_bg_shells
    for c in g["shell_command"].as_array().unwrap() {
        let argv: Vec<String> = c["argv"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            shell_command(&argv),
            c["out"].as_str().unwrap(),
            "shell_command {argv:?}"
        );
    }
    let mut tree = FakeTree::from(&g["bg_tree"]);
    for c in g["bg"].as_array().unwrap() {
        let (pid, now) = (c["pid"].as_i64().unwrap(), c["now"].as_f64().unwrap());
        let got: Vec<Value> = bg_shells(&mut tree, pid, now)
            .into_iter()
            .map(|(a, b)| json!([a, b]))
            .collect();
        assert_eq!(Value::Array(got), c["shells"], "bg_shells {pid}");
        assert_eq!(
            bg_shell_running(&mut tree, pid, now),
            c["running"].as_bool().unwrap(),
            "running {pid}"
        );
    }
    for c in g["long"].as_array().unwrap() {
        let ss: Vec<(String, i64)> = c["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s[0].as_str().unwrap().to_string(), s[1].as_i64().unwrap()))
            .collect();
        let got: Vec<Value> = long_bg_shells(
            &mut tree,
            &ss,
            c["min_age"].as_f64().unwrap(),
            c["now"].as_f64().unwrap(),
        )
        .into_iter()
        .map(|(a, b, t)| json!([a, b, t]))
        .collect();
        assert_eq!(
            Value::Array(got),
            c["out"],
            "long_bg_shells {}",
            c["min_age"]
        );
    }

    // ---- ortak durum dizini
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    let mut expect: HashMap<String, String> = HashMap::new();
    for (f, t) in g["seed"].as_object().unwrap() {
        expect.insert(f.clone(), t.as_str().unwrap().to_string());
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let n = Rc::new(RefCell::new(g["seed_n"].as_u64().unwrap()));
    let now_cell = Rc::new(RefCell::new(0.0f64));
    let notes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
    let make_cfg = |store: &StoreWriter, sid: &str, lang: &str, enabled: bool| {
        let r = store.reader();
        let s = r.settings().unwrap();
        let mut cfg = r.config(&s, "default").unwrap();
        cfg.sid = sid.to_string();
        cfg.lang = lang.to_string();
        cfg.mode = "act".into();
        cfg.brain_name = "degnekci".into();
        cfg.enabled = enabled;
        cfg
    };

    // ---- B) passive_scan (gerçek apply + RealEffects)
    for c in g["passive"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let sid = c["sid"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        *now_cell.borrow_mut() = now;
        notes.borrow_mut().clear();
        let store = StoreWriter::new(d, sid);
        let cfg = make_cfg(&store, sid, c["lang"].as_str().unwrap(), false);
        let views = views_of(&c["views"]);
        let projects = store.reader().projects(sid).unwrap();
        let (n1, now1) = (n.clone(), now_cell.clone());
        let mut fx = RealEffects::new(
            d,
            sid,
            "",
            projects,
            Box::new(move || *now1.borrow()),
            Box::new(move |k| {
                *n1.borrow_mut() += 1;
                format!("{:0width$x}", *n1.borrow(), width = 2 * k)
            }),
        )
        .with_notifier({
            let notes = notes.clone();
            Box::new(move |t| {
                notes.borrow_mut().push(t.to_string());
                true
            })
        });
        let acfg = ApplyCfg {
            sid: sid.to_string(),
            lang: cfg.lang.clone(),
            brain_name: cfg.brain_name.clone(),
        };
        let changed = RefCell::new(0u32);
        let locked = c["locked"].as_bool().unwrap();
        let mut apply_fn = |a: &Action| {
            if locked {
                // Python'da `_apply` `LockTimeout` atar
                return json!({"ok": false, "code": "store_failed", "error": "LockTimeout('x')"});
            }
            apply(a, &acfg, &mut fx)
        };
        // ntfy metinlerini `RealEffects` bildiricisi toplar (kayıt eylemi `_notify` çağırır); yan adımın kendi bildirimi yok
        let mut notify = |_: &str| true;
        let mut status = || *changed.borrow_mut() += 1;
        let mut diag = |_: &str, _: Value| {};
        let got = passive_scan(
            &SideCtx {
                store: &store,
                cfg: &cfg,
                now,
            },
            &views,
            &mut SidePorts {
                apply: &mut apply_fn,
                notify: &mut notify,
                status_changed: &mut status,
                diag: &mut diag,
            },
        );
        assert_eq!(got, c["res"], "{name}: sonuc");
        assert_eq!(
            Value::from(notes.borrow().clone()),
            c["notes"],
            "{name}: ntfy"
        );
        assert_eq!(
            *changed.borrow() as u64,
            c["changed"].as_u64().unwrap(),
            "{name}: status_changed"
        );
        check_files(d, &mut expect, &c["files"], name);
    }

    // ---- C) shutdown_tick (betikli apply, gerçek blockers)
    for c in g["shutdown"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        for (f, t) in c["pre"].as_object().unwrap() {
            if !t.as_str().unwrap().is_empty() {
                std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
            }
        }
        notes.borrow_mut().clear();
        let store = StoreWriter::new(d, "default");
        let cfg = make_cfg(
            &store,
            "default",
            c["lang"].as_str().unwrap(),
            c["enabled"].as_bool().unwrap(),
        );
        let views = views_of(&c["views"]);
        let res_map = c["res"].clone();
        let applied: RefCell<Vec<Value>> = RefCell::new(vec![]);
        let mut apply_fn = |a: &Action| {
            applied.borrow_mut().push(json!([a.kind, a.name, a.reason]));
            res_map
                .get(format!("{}:{}", a.kind, a.name))
                .cloned()
                .unwrap_or(json!({"ok": true}))
        };
        let nt = notes.clone();
        let mut notify = move |t: &str| {
            nt.borrow_mut().push(t.to_string());
            true
        };
        let changed = RefCell::new(0u64);
        let mut status = || *changed.borrow_mut() += 1;
        let mut diag = |_: &str, _: Value| {};
        let pids: Result<HashMap<String, i64>, String> = if c["pids_err"].as_bool().unwrap() {
            Err("scan failed".into())
        } else {
            Ok(c["pids"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
                .collect())
        };
        let jobs = store.reader().jobs("default");
        let mut tree = FakeTree::from(&c["tree"]);
        let bp = |_: &str| None;
        let got = shutdown_tick(
            &SideCtx {
                store: &store,
                cfg: &cfg,
                now,
            },
            ShutdownIn {
                views: &views,
                jobs,
                pids,
                blueprint_of: &bp,
            },
            &mut tree,
            &mut SidePorts {
                apply: &mut apply_fn,
                notify: &mut notify,
                status_changed: &mut status,
                diag: &mut diag,
            },
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(got.unwrap_or(Value::Null), c["out"], "{name}: sonuc");
        assert_eq!(
            Value::Array(applied.borrow().clone()),
            c["applied"],
            "{name}: eylemler"
        );
        assert_eq!(
            Value::from(notes.borrow().clone()),
            c["notes"],
            "{name}: ntfy"
        );
        assert_eq!(
            *changed.borrow(),
            c["changed"].as_u64().unwrap(),
            "{name}: status_changed"
        );
        check_files(d, &mut expect, &c["files"], name);
    }

    // ---- D) _quota_skip_waiting
    for c in g["quota_skip"].as_array().unwrap() {
        let store = StoreWriter::new(d, "default");
        let v = views_of(&json!([c["view"]])).remove(0);
        quota_skip_waiting(&store, &v, c["now"].as_f64().unwrap());
        check_files(d, &mut expect, &c["files"], "quota_skip");
    }
}
