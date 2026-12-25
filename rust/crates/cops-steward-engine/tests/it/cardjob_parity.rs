//! C8d dilim 43 (G2): `cardjob` Python `web_steward` kart işi (`summarize_card`, `refresh_card`, `refresh_due_cards`, `_run_cards_job`,
//! `card_tick`, `cards_round`, `_running_names_for`, `http_cards`, `http_cards_refresh`) ile aynı dönüş değerini, aynı tek seferlik model
//! çağrı günlüğünü (cli/model/prompt/cwd/timeout), aynı tanı olaylarını, aynı uzak okuma günlüğünü ve aynı `cards/*.json` + `log.jsonl`
//! dosyalarını üretir (`parity/cardjob_golden.py` -> `fixtures/cardjob_golden.json`). Model ve uzak host SAHTE; yerel belge başları GERÇEK
//! dosyalardan okunur (Python da aynı dosyaları okur); `git` yamalı.
use cops_steward_core::cards::RawCard;
use cops_steward_core::pyc;
use cops_steward_core::types::Config;
use cops_steward_engine::cardjob::{
    card_tick, cards_round, http_cards, http_cards_refresh, refresh_card, refresh_due_cards,
    remote_running_listing, run_cards_job, running_names_for, summarize_card, CardCtx, CardLock,
    CardModel, CardPorts, DueOpts, FsLocal, LiveName, ModelError, RefreshOpts,
};
use cops_steward_engine::gate::GateEnv;
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tododoc::DocEnv;
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const LOCAL: [&str; 8] = ["a1", "a2", "a3", "a5", "a7", "a8", "x1", "a9"];
const TRACKED: [&str; 2] = ["log.jsonl", "stewards/aux/log.jsonl"];

struct FakeModel {
    choices: HashMap<String, Vec<String>>,
    defaults: HashMap<String, String>,
    script: Vec<Value>,
    log: Vec<Value>,
    steward: String,
}

impl CardModel for FakeModel {
    fn model_choices(&mut self, cli: &str) -> Vec<String> {
        self.log.push(json!(["choices", cli]));
        self.choices.get(cli).cloned().unwrap_or_default()
    }
    fn default_model(&mut self, cli: &str) -> String {
        self.log.push(json!(["default", cli]));
        self.defaults.get(cli).cloned().unwrap_or_default()
    }
    fn oneshot(
        &mut self,
        cli: &str,
        prompt: &str,
        model: &str,
        cwd: &str,
        timeout: f64,
    ) -> Result<Option<String>, ModelError> {
        self.log.push(json!([
            "oneshot",
            cli,
            model,
            prompt,
            cwd.replace(&self.steward, "<S>"),
            timeout
        ]));
        let r = if self.script.len() > 1 {
            self.script.remove(0)
        } else {
            self.script[0].clone()
        };
        let arg = r[1].as_str().unwrap_or("").to_string();
        match r[0].as_str().unwrap() {
            "err" => Err(ModelError::Oneshot(arg)),
            "boom" => Err(ModelError::Other(format!(
                "RuntimeError({})",
                pyc::repr_str(&arg)
            ))),
            "none" => Ok(None),
            _ => Ok(Some(arg)),
        }
    }
}

struct Fake {
    now: f64,
    status: HashMap<String, Value>,
    gets: HashMap<String, Vec<(Value, u16)>>,
    get_log: Vec<Value>,
}

impl RemoteIo for Fake {
    fn rows(&mut self, _h: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn status_fresh(&mut self, h: &str) -> Option<Map<String, Value>> {
        // py `_host_fresh(st)` (REMOTE_STALE_SECONDS = 60) ve geri çekilmede değil
        let st = self.status.get(h)?.as_object()?.clone();
        if !st.get("ok").is_some_and(pyc::truthy) {
            return None;
        }
        let last = st.get("last_ok_at").and_then(Value::as_f64).unwrap_or(0.0);
        (last != 0.0 && self.now - last <= 60.0).then_some(st)
    }
    fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
        (json!({"ok": false}), 0)
    }
    fn get_raw(&mut self, host: &str, path: &str, params: &Value, t: f64) -> (Value, u16) {
        self.get_log.push(json!([host, path, params, t]));
        let q = self
            .gets
            .entry(params["path"].as_str().unwrap_or("").to_string())
            .or_default();
        if q.len() > 1 {
            return q.remove(0);
        }
        q.first().cloned().unwrap_or((json!({}), 0))
    }
}

fn tracked(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = TRACKED.iter().map(|s| s.to_string()).collect();
    if let Ok(rd) = std::fs::read_dir(d.join("steward/cards")) {
        for e in rd.flatten() {
            v.push(format!("cards/{}", e.file_name().to_string_lossy()));
        }
    }
    v
}

fn read(d: &Path, f: &str) -> String {
    std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default()
}

fn write_or_remove(d: &Path, f: &str, t: &str) {
    let p = d.join("steward").join(f);
    if t.is_empty() {
        let _ = std::fs::remove_file(&p);
    } else {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }
}

fn apply_docs(root: &Path, ops: &Value) {
    for (d, v) in ops.as_object().unwrap() {
        let p = root.join(d);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        match v {
            Value::Null => {
                let _ = std::fs::remove_file(&p);
            }
            Value::String(t) => std::fs::write(&p, t).unwrap(),
            _ => panic!("docs op"),
        }
    }
}

/// Uzak okuma günlüğü: `serde_json` (`float_roundtrip` kapalı) uzun ondalıkları 1 ULP kaydırabilir; zaman aşımı alanı (4.) 1e-9 payla
/// karşılaştırılır, kalanı birebir.
fn assert_gets(got: &Value, want: &Value, name: &str) {
    let (g, w) = (got.as_array().unwrap(), want.as_array().unwrap());
    assert_eq!(g.len(), w.len(), "{name}: uzak okuma sayisi");
    for (i, (a, b)) in g.iter().zip(w).enumerate() {
        for k in 0..3 {
            assert_eq!(a[k], b[k], "{name}: uzak okuma {i}.{k}");
        }
        let (x, y) = (a[3].as_f64().unwrap(), b[3].as_f64().unwrap());
        assert!(
            (x - y).abs() < 1e-9,
            "{name}: uzak okuma {i} zaman asimi {x} != {y}"
        );
    }
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn cardjob_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/cardjob_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    let mut expect: HashMap<String, String> = HashMap::new();
    for (f, t) in g["seed"].as_object().unwrap() {
        write_or_remove(d, f, t.as_str().unwrap());
        if TRACKED.contains(&f.as_str()) {
            expect.insert(f.clone(), t.as_str().unwrap().to_string());
        }
    }
    let rdir = tempfile::tempdir().unwrap();
    let root: PathBuf = std::fs::canonicalize(rdir.path()).unwrap();
    for p in LOCAL {
        std::fs::create_dir_all(root.join(p)).unwrap();
    }
    apply_docs(&root, &g["seed_docs"]);
    let steward = d.join("steward").to_string_lossy().into_owned();
    let cwds: HashMap<String, String> = LOCAL
        .iter()
        .map(|p| {
            let dir = if *p == "a5" { "a5-missing" } else { p };
            (p.to_string(), root.join(dir).to_string_lossy().into_owned())
        })
        .collect();
    let known: HashSet<String> = ["node_a", "node_b"].iter().map(|s| s.to_string()).collect();
    let lock = CardLock::new();

    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let kind = c["kind"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        for (f, t) in c["pre"].as_object().unwrap() {
            write_or_remove(d, f, t.as_str().unwrap());
            expect.insert(f.clone(), t.as_str().unwrap().to_string());
        }
        apply_docs(&root, &c["docs"]);
        let cf = &c["cfg"];
        let sid = match kind {
            "due" | "http_refresh" | "http_cards" | "running" => c["args"]["sid"].as_str().unwrap(),
            _ => "default",
        };
        let store = StoreWriter::new(d, sid);
        let reader = store.reader();
        let settings = reader.settings().unwrap();
        let mk_cfg = |sid: &str| -> Config {
            let mut cfg = reader.config(&settings, "default").unwrap();
            cfg.sid = sid.into();
            cfg.mode = "act".into();
            cfg.brain_name = "degnekci".into();
            cfg.lang = cf["lang"].as_str().unwrap().into();
            cfg.remote_actions = cf["actions"].as_bool().unwrap();
            cfg.card_cli = cf["cli"].as_str().unwrap().into();
            cfg.card_model = cf["model"].as_str().unwrap().into();
            cfg.cards_per_tick = cf["per_tick"].as_i64().unwrap();
            cfg.card_max_age_hours = cf["max_age"].as_i64().unwrap();
            cfg.card_refresh = cf["refresh"].as_bool().unwrap();
            cfg
        };
        let cfg = mk_cfg(sid);
        let index = reader.ownership_index(&settings).unwrap();
        let state = reader.state(sid).unwrap_or_default();
        let world = reader.world(sid, &cfg, &index, &state, None);
        let owned = Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: cfg.remote_actions,
            known_hosts: &known,
            owned: &owned,
        };
        let projects = reader.projects(sid).unwrap();
        let nhost: HashMap<String, String> = c["nhost"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect();
        let cwd_of = |n: &str| cwds.get(n).cloned().unwrap_or_default();
        let name_host = |n: &str| nhost.get(n).cloned().unwrap_or_default();
        let running: BTreeSet<String> = c["running"][sid]
            .as_array()
            .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
            .unwrap_or_default();
        let running_names = || running.clone();
        let step = c["args"]["step"].as_bool().unwrap_or(false);
        let tcell = Cell::new(now);
        let clock = || {
            let v = tcell.get();
            if step {
                tcell.set(v + 2.34);
            }
            v
        };
        let mono_cell = Cell::new(c["mono"][0].as_f64().unwrap());
        let mono_step = c["mono"][1].as_f64().unwrap();
        let mono = || {
            mono_cell.set(mono_cell.get() + mono_step);
            mono_cell.get()
        };
        let ctx = CardCtx {
            store: &store,
            cfg: &cfg,
            env: &env,
            projects: &projects,
            cwd_of: &cwd_of,
            project_cwd: &cwd_of,
            name_host: &name_host,
            running_names: &running_names,
            clock: &clock,
            mono: &mono,
        };
        let gits: HashMap<String, (Vec<String>, f64)> = c["gits"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), (str_list(&v[0]), v[1].as_f64().unwrap())))
            .collect();
        let git = |cwd: &str| -> (Vec<String>, f64) {
            if cwd.is_empty() {
                return (vec![], 0.0);
            }
            let base = Path::new(cwd)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            gits.get(&base).cloned().unwrap_or((vec![], 0.0))
        };
        let mut local = FsLocal { git: &git };
        let mut model = FakeModel {
            choices: [
                (
                    "claude",
                    vec!["claude-haiku-4-5", "claude-sonnet-5-5", "claude-haiku-3-5"],
                ),
                ("agy", vec!["gemini-3-flash", "gemini-3-pro"]),
                ("codex", vec![]),
                ("copilot", vec![]),
                ("shell", vec![]),
                ("ucli", vec!["x-haiku-1"]),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect()))
            .collect(),
            defaults: [
                ("claude", "claude-sonnet-5-5"),
                ("agy", "gemini-3-flash"),
                ("codex", "gpt-9"),
                ("copilot", "cp"),
                ("shell", ""),
                ("ucli", "u1"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
            script: c["script"].as_array().unwrap().clone(),
            log: vec![],
            steward: steward.clone(),
        };
        let mut io = Fake {
            now,
            status: c["status"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            gets: c["gets"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_array()
                            .unwrap()
                            .iter()
                            .map(|x| (x[0].clone(), x[1].as_u64().unwrap() as u16))
                            .collect(),
                    )
                })
                .collect(),
            get_log: vec![],
        };
        let mut checked: HashMap<String, f64> = c["checked"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_f64().unwrap()))
            .collect();
        let mut diag: Vec<Value> = vec![];
        let mut diagf = |ev: &str, v: Value| {
            let n = v
                .get("name")
                .or_else(|| v.get("sid"))
                .and_then(Value::as_str)
                .unwrap_or("");
            diag.push(json!([ev, n]));
        };
        let held = c["lock"]
            .as_bool()
            .unwrap()
            .then(|| lock.try_acquire().unwrap());
        let args = &c["args"];
        let got: Value = {
            let mut ports = CardPorts {
                model: &mut model,
                io: &mut io,
                local: &mut local,
                diag: &mut diagf,
                remote_checked: &mut checked,
            };
            let res = |r: Result<Value, String>| r.unwrap_or_else(|e| json!({"raised": e}));
            match kind {
                "summarize" => {
                    let raw: RawCard = serde_json::from_value(args["raw"].clone()).unwrap();
                    let pname = args["pname"].as_str().unwrap();
                    let r = summarize_card(&ctx, &mut ports, &raw, pname, projects.get(pname));
                    res(r.map(|(parsed, meta)| {
                        json!([
                            parsed.map(Value::Object).unwrap_or(Value::Null),
                            meta.to_value()
                        ])
                    }))
                }
                "refresh" => {
                    let kw = args["kw"].as_object().unwrap();
                    let mut opts = RefreshOpts::default();
                    if let Some(w) = kw.get("cwd") {
                        opts.cwd = cwds[w.as_str().unwrap()].clone();
                    }
                    if let Some(r) = kw.get("reason") {
                        opts.reason = r.as_str().unwrap().into();
                    }
                    if kw.get("rawof").is_some() {
                        let cw = cwds[kw["rawname"].as_str().unwrap()].clone();
                        opts.raw = Some(ports.local.raw_card(&cw));
                    } else if let Some(r) = kw.get("raw") {
                        opts.raw = Some(serde_json::from_value(r.clone()).unwrap());
                    }
                    res(refresh_card(
                        &ctx,
                        &mut ports,
                        args["name"].as_str().unwrap(),
                        opts,
                    ))
                }
                "due" => {
                    let a = args["a"].as_object().unwrap();
                    let mut o = DueOpts::default();
                    if let Some(l) = a.get("limit") {
                        o.limit = Some(l.as_i64().unwrap());
                    }
                    if let Some(l) = a.get("remote_limit") {
                        o.remote_limit = l.as_i64().unwrap();
                    }
                    if let Some(l) = a.get("remote_budget") {
                        o.remote_budget = l.as_f64().unwrap();
                    }
                    res(refresh_due_cards(&ctx, &mut ports, &o).map(Value::from))
                }
                "lock" => {
                    let mut ran: Vec<Value> = vec![];
                    let mut sink = |_: &str, _: Value| {};
                    let busy_after;
                    let ok = {
                        let crash = name == "lock_job_crash_logged_and_released";
                        let mut job = |_d: &mut dyn FnMut(&str, Value)| -> Result<(), String> {
                            ran.push(json!("ran"));
                            if crash {
                                Err("RuntimeError('iş patladı')".into())
                            } else {
                                Ok(())
                            }
                        };
                        let r = run_cards_job(&lock, &mut *ports.diag, &mut job);
                        busy_after = lock.is_locked();
                        let _ = &mut sink;
                        r
                    };
                    if name == "lock_job_crash_logged_and_released" {
                        json!([[ok, busy_after], ran])
                    } else {
                        json!([ok, ran])
                    }
                }
                "tick" => {
                    let sids = str_list(&args["sids"]);
                    let recuse: HashMap<String, i64> = args["recuse"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
                        .collect();
                    let cfgs: Vec<Config> = sids.iter().map(|s| mk_cfg(s)).collect();
                    let refs: Vec<&Config> = cfgs.iter().collect();
                    let mut rd: Vec<Value> = vec![];
                    let mut refresh = |cfg: &Config,
                                       limit: Option<i64>,
                                       _d: &mut dyn FnMut(&str, Value)|
                     -> Result<Vec<Value>, String> {
                        rd.push(json!([cfg.sid, limit]));
                        if cfg.sid == "bad" {
                            return Err("RuntimeError('kimlik kırıldı')".into());
                        }
                        let have = recuse.get(&cfg.sid).copied().unwrap_or(1);
                        let n = limit.map_or(have, |l| l.min(have));
                        Ok((0..n).map(|_| json!({"ok": true})).collect())
                    };
                    let r = if args["round"].as_bool().unwrap() {
                        cards_round(&lock, &refs, &mut *ports.diag, &mut refresh)
                    } else {
                        card_tick(&lock, &cfg, &mut *ports.diag, &mut refresh)
                    };
                    json!([r, rd])
                }
                "running" => {
                    let live: Vec<LiveName> = str_list(&c["live"])
                        .iter()
                        .map(|n| LiveName::new(n))
                        .collect();
                    let inst: HashMap<String, String> = c["inst"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .filter_map(|(k, v)| {
                            v["blueprint"].as_str().map(|b| (k.clone(), b.to_string()))
                        })
                        .collect();
                    let bp = |n: &str| inst.get(n).cloned();
                    let none: HashSet<String> = HashSet::new();
                    let genv = GateEnv {
                        sid,
                        cfg: &cfg,
                        role: "",
                        world: &world,
                        projects: &projects,
                        known_hosts: &known,
                        fresh_auto: &none,
                        fresh_human: &none,
                        blueprint_of: &bp,
                        now,
                    };
                    let listing = remote_running_listing(&world, &mut *ports.io);
                    let remote: Vec<String> = listing
                        .iter()
                        .map(|r| r["name"].as_str().unwrap_or("").to_string())
                        .collect();
                    let names = running_names_for(&genv, &live, &remote);
                    json!({"names": names.into_iter().collect::<Vec<_>>(),
                           "listing": listing.into_iter().map(Value::Object).collect::<Vec<_>>()})
                }
                "http_cards" => http_cards(&ctx, &lock),
                "http_refresh" => http_cards_refresh(&ctx, &mut ports, &lock, &args["data"]),
                other => panic!("kind {other}"),
            }
        };
        drop(held);
        assert_eq!(got, c["res"], "{name}: sonuc");
        assert_eq!(Value::Array(diag), c["diag"], "{name}: tani");
        assert_eq!(
            Value::Array(model.log),
            c["model_log"],
            "{name}: model cagrilari"
        );
        assert_gets(&Value::Array(io.get_log), &c["gets_log"], name);
        assert_eq!(
            serde_json::to_value(&checked).unwrap(),
            c["checked_after"],
            "{name}: uzak denetim sirasi"
        );
        for (f, t) in c["files"].as_object().unwrap() {
            expect.insert(f.clone(), t.as_str().unwrap().to_string());
        }
        for f in tracked(d) {
            assert_eq!(
                read(d, &f),
                expect.get(&f).cloned().unwrap_or_default(),
                "{name}: {f}"
            );
        }
        for (f, t) in &expect {
            assert_eq!(&read(d, f), t, "{name}: {f} (beklenen)");
        }
    }
}

#[test]
fn http_cards_refresh_busy_lock_never_runs_the_job() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("steward")).unwrap();
    let store = StoreWriter::new(dir.path(), "default");
    let lock = CardLock::new();
    let guard = lock.try_acquire().unwrap();
    assert!(lock.is_locked());
    assert!(lock.try_acquire().is_none());
    let mut crashed = vec![];
    let mut diag = |ev: &str, _: Value| crashed.push(ev.to_string());
    let ran = run_cards_job(&lock, &mut diag, &mut |_| panic!("iş koşmamalı"));
    assert!(!ran);
    drop(guard);
    assert!(!lock.is_locked());
    // iş paniği = `steward_card_job_crashed`, kilit bırakılır
    let ran = run_cards_job(&lock, &mut diag, &mut |_| panic!("kırıldı"));
    assert!(ran);
    assert_eq!(crashed, ["steward_card_job_crashed"]);
    assert!(!lock.is_locked());
    let _ = store;
}

#[test]
fn read_doc_head_is_text_mode_and_char_capped() {
    use cops_steward_engine::cardjob::read_doc_head;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::write(p.join("a.md"), "  \r\nbir\r\niki\rüç\n\n").unwrap();
    assert_eq!(read_doc_head(p.to_str().unwrap(), "a.md"), "bir\niki\nüç");
    std::fs::write(p.join("b.md"), "ş".repeat(2000)).unwrap();
    assert_eq!(
        read_doc_head(p.to_str().unwrap(), "b.md").chars().count(),
        1500
    );
    std::fs::write(p.join("c.md"), b"ok \xff\xfe son").unwrap();
    assert_eq!(
        read_doc_head(p.to_str().unwrap(), "c.md"),
        "ok \u{fffd}\u{fffd} son"
    );
    assert_eq!(read_doc_head(p.to_str().unwrap(), "yok.md"), "");
    std::fs::create_dir(p.join("dir.md")).unwrap();
    assert_eq!(read_doc_head(p.to_str().unwrap(), "dir.md"), "");
}

#[test]
fn real_git_log_on_a_temp_repo() {
    use cops_steward_engine::cardjob::git_recent_real;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().to_str().unwrap();
    // `.git` yok: git hiç çalıştırılmaz
    assert_eq!(git_recent_real(p), (vec![], 0.0));
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-C", p])
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_AUTHOR_DATE", "2026-01-02T03:04:05Z")
            .env("GIT_COMMITTER_DATE", "2026-01-02T03:04:05Z")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    if !run(&["init", "-q"]) {
        return; // git yok: bu ortamda sınanamaz
    }
    std::fs::write(dir.path().join("f"), "x").unwrap();
    assert!(run(&["add", "f"]));
    assert!(run(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "ilk is"
    ]));
    let (lines, last) = git_recent_real(p);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].ends_with(" 2026-01-02 ilk is"), "{lines:?}");
    assert_eq!(last, 1767323045.0);
}
