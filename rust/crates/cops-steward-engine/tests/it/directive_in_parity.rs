//! C8d dilim 44 (G5): `directive_in` Python `http_directive` (+ `_gate`, `_upper_model_gate`, `_brain_directive_blocks`/`_defer`, `_extension_park_note`,
//! `_no_work_directive_reopen`, kuyruklu yol + arka plan gövdesi, `_DID_DONE`), `http_directive_status` (+ teslim kaydı), `http_restart`, `http_stop`,
//! `human_stop_with_ho`, `http_handover` ile aynı sonucu, aynı port çağrı günlüklerini ve aynı durum + proje dosyalarını üretir
//! (`parity/directive_in_golden.py` -> `fixtures/directive_in_golden.json`; oracle = main'in `py/`si). Port sahteleri; dosyalar BİREBİR.
use cops_steward_core::store::Ask;
use cops_steward_engine::apply::DirectiveReq;
use cops_steward_engine::directive_in::{
    http_directive, http_directive_status, http_handover, http_restart, http_stop,
    human_stop_with_ho, run_queued, DirCtx, DirPorts, DirState,
};
use cops_steward_engine::gate::GateOwned;
use cops_steward_engine::localsess::LocalSess;
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tododoc::DocEnv;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const FILES: [&str; 10] = [
    "state.json",
    "questions.json",
    "log.jsonl",
    "projects.json",
    "deliveries.json",
    "PANIC",
    "stewards/aux/state.json",
    "stewards/aux/questions.json",
    "stewards/aux/log.jsonl",
    "stewards/aux/projects.json",
];
const PROJ: [&str; 10] = ["p1", "p2", "pd", "pn", "pb", "ph", "po", "pm", "pt", "ax"];

struct NoRemote;
impl RemoteIo for NoRemote {
    fn rows(&mut self, _h: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
        (json!({}), 0)
    }
}

#[derive(Default)]
struct Logs {
    ask: Vec<Value>,
    give: Vec<Value>,
    stop: Vec<Value>,
    ho: Vec<Value>,
    rstop: Vec<Value>,
    rswait: Vec<Value>,
    rho: Vec<Value>,
    rsess: Vec<Value>,
    notes: Vec<Value>,
    bg: Vec<Value>,
    dlg_open: Vec<Value>,
    recent: Vec<Value>,
    threads: Vec<Value>,
}

struct Fake<'a> {
    spec: &'a Value,
    dir: &'a Path,
    sid: String,
    now: f64,
    qn: &'a mut u64,
    un: &'a mut u64,
    logs: Logs,
    pending: Vec<(String, Value)>,
    io: NoRemote,
}

fn sstr(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

impl DirPorts for Fake<'_> {
    fn status_payload(&mut self) -> Value {
        let p = &self.spec["payload"];
        if p.as_object().is_some_and(|m| !m.is_empty()) {
            p.clone()
        } else {
            json!({})
        }
    }
    fn live_sessions(&mut self, name: &str) -> Result<Vec<LocalSess>, String> {
        Ok(self.spec["live"]
            .get(name)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|d| LocalSess {
                        name: sstr(&d["name"]),
                        cli: "claude".into(),
                        cwd: String::new(),
                        sid: None,
                        pid: d["pid"].as_u64().unwrap() as u32,
                    })
                    .collect()
            })
            .unwrap_or_default())
    }
    fn subagent_active(&mut self, s: &LocalSess) -> Result<bool, String> {
        Ok(self.spec["sub"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str() == Some(&s.name)))
    }
    fn long_bg_shells(&mut self, live: &[LocalSess]) -> Vec<(String, String, f64)> {
        self.logs.bg.push(json!(live
            .iter()
            .map(|x| x.name.clone())
            .collect::<Vec<_>>()));
        self.spec["bg"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| (sstr(&t[0]), sstr(&t[1]), t[2].as_f64().unwrap()))
            .collect()
    }
    fn running_exists(&mut self, name: &str) -> bool {
        self.spec["running"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str() == Some(name))
    }
    fn instance_exists(&mut self, name: &str) -> bool {
        self.spec["inst"].get(name).is_some()
    }
    fn fleet_has(&mut self, name: &str) -> bool {
        self.spec["fleet"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str() == Some(name))
    }
    fn name_host(&mut self, name: &str) -> String {
        self.spec["hosts"]
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }
    fn quota_blocks(&mut self, _name: &str) -> bool {
        self.spec["quota"].as_bool().unwrap()
    }
    fn ask(&mut self, data: &Value) -> Result<Value, String> {
        self.logs.ask.push(json!([data, self.sid]));
        let mut hx = |k: usize| {
            *self.qn += 1;
            format!("{:0width$x}", *self.qn, width = 2 * k)
        };
        let (q, _k) = StoreWriter::new(self.dir, &self.sid).add_question_ex(
            Ask {
                project: data["project"].as_str().unwrap(),
                text: data["text"].as_str().unwrap(),
                source: data["source"].as_str().unwrap(),
                options: &data["options"],
                routine: false,
                detail: "",
            },
            self.now,
            &mut hx,
        )?;
        Ok(json!({"ok": true, "id": q.id}))
    }
    fn give_directive(
        &mut self,
        project: &cops_steward_core::types::Project,
        req: &DirectiveReq,
        model: &str,
        effort: &str,
    ) -> Result<Value, String> {
        self.logs.give.push(json!([
            project.name,
            project.phase,
            req.text,
            model,
            effort,
            req.start_if_stopped,
            req.reason,
            req.session_name,
            self.sid,
            req.actor,
            req.verify
        ]));
        let g = &self.spec["give"];
        let spec = match g.as_array() {
            Some(a) => a[self.logs.give.len() - 1].clone(),
            None => g.clone(),
        };
        if let Some(m) = spec.as_str().and_then(|s| s.strip_prefix("raise:")) {
            return Err(format!("RuntimeError: {m}"));
        }
        Ok(spec)
    }
    fn recent_dry(&mut self, entry: Value) {
        self.logs.recent.push(entry);
    }
    fn notify(&mut self, text: &str) -> bool {
        self.logs.notes.push(json!([self.sid, text]));
        true
    }
    fn hex(&mut self, n: usize) -> String {
        *self.un += 1;
        format!("{:0width$x}", *self.un, width = 2 * n)
    }
    fn start_queued(&mut self, did: &str, data: &Value) {
        self.logs.threads.push(json!(format!("directive-{did}")));
        self.pending.push((did.to_string(), data.clone()));
    }
    fn remote_io(&mut self) -> &mut dyn RemoteIo {
        &mut self.io
    }
    fn dialog_stuck(&mut self, name: &str) -> Option<(String, String)> {
        self.spec["dlg_stuck"]
            .get(name)
            .map(|d| (sstr(&d["kind"]), sstr(&d["head"])))
    }
    fn dialog_still_open(&mut self, name: &str) -> bool {
        self.logs.dlg_open.push(json!(name));
        self.spec["dlg_open"].as_bool().unwrap()
    }
    fn dialog_reason(&mut self, s: &LocalSess) -> String {
        sstr(&self.spec["dlg_reason"][s.pid.to_string()])
    }
    fn remote_question_open(&mut self, host: &str, name: &str, actor: &str) -> Option<String> {
        self.logs.rsess.push(json!([host, name, actor, "stop"]));
        let rq = &self.spec["rq"];
        if rq.is_null() {
            return None;
        }
        let open = rq["open"].as_bool().unwrap_or(false);
        let waiting = rq["waiting_for"].as_str().unwrap_or("");
        (open || !waiting.is_empty()).then(|| sstr(&rq["name"]))
    }
    fn remote_waiting(&mut self, host: &str, name: &str, actor: &str) -> Option<(String, String)> {
        self.logs.rsess.push(json!([host, name, actor, "stop"]));
        let rq = &self.spec["rq"];
        let waiting = sstr(&rq["waiting_for"]);
        (!waiting.is_empty()).then(|| (sstr(&rq["name"]), waiting))
    }
    fn session_waiting(&mut self, s: &LocalSess) -> String {
        sstr(&self.spec["waiting"][&s.name])
    }
    fn act_stop(&mut self, name: &str) -> Value {
        self.logs.stop.push(json!(name));
        self.spec["stop_res"].clone()
    }
    fn act_handover(&mut self, name: &str, extra: &str) -> Value {
        self.logs.ho.push(json!([name, extra]));
        self.spec["ho_res"].clone()
    }
    fn remote_stop(&mut self, name: &str, host: &str, actor: &str) -> Value {
        self.logs.rstop.push(json!([name, host, actor]));
        self.spec["rstop"].clone()
    }
    fn remote_stop_and_wait(&mut self, name: &str, host: &str, actor: &str) -> Option<Value> {
        self.logs.rswait.push(json!([name, host, actor]));
        let r = &self.spec["rswait"];
        (!r.is_null()).then(|| r.clone())
    }
    fn remote_handover(&mut self, name: &str, host: &str, actor: &str) -> Value {
        self.logs.rho.push(json!([name, host, actor]));
        self.spec["rho"].clone()
    }
}

fn read(d: &Path, f: &str) -> Option<String> {
    std::fs::read_to_string(d.join("steward").join(f)).ok()
}

fn docs_snap(root: &Path) -> Map<String, Value> {
    let mut m = Map::new();
    for p in PROJ {
        let rel = format!("{p}/TODO.md");
        let v = match std::fs::read(root.join(&rel)) {
            Ok(b) => Value::String(String::from_utf8_lossy(&b).into_owned()),
            Err(_) => Value::Null,
        };
        m.insert(rel, v);
    }
    m
}

fn put(d: &Path, f: &str, v: &Value) {
    let p = d.join("steward").join(f);
    match v {
        Value::Null => {
            let _ = std::fs::remove_file(&p);
        }
        Value::String(t) => {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, t).unwrap();
        }
        _ => panic!("dosya degeri"),
    }
}

fn put_doc(root: &Path, f: &str, v: &Value) {
    let p = root.join(f);
    match v {
        Value::Null => {
            let _ = std::fs::remove_file(&p);
        }
        Value::String(t) => std::fs::write(&p, t).unwrap(),
        _ => panic!("doc degeri"),
    }
}

#[test]
fn directive_in_matches_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/directive_in_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    std::fs::write(d.join("settings.json"), g["settings"].to_string()).unwrap();
    std::fs::write(d.join("steward/services.json"), g["services"].to_string()).unwrap();
    let mut expect: HashMap<String, Value> = HashMap::new();
    for (f, t) in g["seed"].as_object().unwrap() {
        put(d, f, t);
        expect.insert(f.clone(), t.clone());
    }
    let rdir = tempfile::tempdir().unwrap();
    let root: PathBuf = std::fs::canonicalize(rdir.path()).unwrap();
    for p in PROJ {
        std::fs::create_dir_all(root.join(p)).unwrap();
    }
    let mut docs_expect: Map<String, Value> = Map::new();
    for (f, t) in g["seed_docs"].as_object().unwrap() {
        put_doc(&root, f, t);
        docs_expect.insert(f.clone(), t.clone());
    }
    let cwds: HashMap<String, String> = PROJ
        .iter()
        .map(|p| (p.to_string(), root.join(p).to_string_lossy().into_owned()))
        .collect();
    let cwd_of = |p: &str| cwds.get(p).cloned().unwrap_or_default();
    let (mut qn, mut un) = (0u64, 0u64);
    let mut state = DirState::new();

    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        let spec = &c["spec"];
        for (f, t) in c["pre"].as_object().unwrap() {
            put(d, f, t);
            expect.insert(f.clone(), t.clone());
        }
        for (f, t) in c["pre_docs"].as_object().unwrap() {
            put_doc(&root, f, t);
            docs_expect.insert(f.clone(), t.clone());
        }
        if spec["fresh_proc"].as_bool().unwrap() {
            state = DirState::new();
        }
        let args = &c["args"];
        let sid = args["sid"].as_str().unwrap_or("default").to_string();
        let store = StoreWriter::new(d, "default");
        let reader = store.reader();
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, &sid).unwrap();
        let sc = &spec["cfg"];
        cfg.sid = sid.clone();
        cfg.lang = sc
            .get(format!("lang_{sid}"))
            .and_then(Value::as_str)
            .unwrap_or(if sid == "aux" { "en" } else { "tr" })
            .into();
        cfg.mode = sc["mode"].as_str().unwrap_or("act").into();
        cfg.brain_name = "degnekci".into();
        cfg.remote_actions = sc["remote_actions"].as_bool().unwrap_or(false);
        cfg.drain = sc["drain"].as_bool().unwrap_or(false);
        cfg.role = sc["role"].as_str().unwrap_or("steward").into();
        cfg.enabled = sc["enabled"].as_bool().unwrap_or(true);
        let index = reader.ownership_index(&settings).unwrap();
        let st = reader.state(&sid).unwrap_or_default();
        let world = reader.world(&sid, &cfg, &index, &st, None);
        let known_hosts: HashSet<String> =
            spec["known"].as_array().unwrap().iter().map(sstr).collect();
        let fresh: HashSet<String> = spec["fresh"].as_array().unwrap().iter().map(sstr).collect();
        let blueprints: HashMap<String, String> = spec["inst"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), sstr(&v["blueprint"])))
            .collect();
        let gate = GateOwned {
            sid: sid.clone(),
            cfg: cfg.clone(),
            role: cfg.role.clone(),
            world: world.clone(),
            known_hosts: known_hosts.clone(),
            fresh_auto: fresh.clone(),
            fresh_human: fresh.clone(),
            blueprints,
        };
        let owned = Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: cfg.remote_actions,
            known_hosts: &known_hosts,
            owned: &owned,
        };
        let ctx = DirCtx {
            dir: d,
            sid: &sid,
            now,
            gate: &gate,
            env: &env,
            cwd_of: &cwd_of,
        };
        let mut fake = Fake {
            spec,
            dir: d,
            sid: sid.clone(),
            now,
            qn: &mut qn,
            un: &mut un,
            logs: Logs::default(),
            pending: vec![],
            io: NoRemote,
        };
        let wrap = |r: Result<Value, String>| match r {
            Ok(v) => v,
            Err(e) => json!({"exc": e}),
        };
        let got: Value = match c["kind"].as_str().unwrap() {
            "directive" => wrap(http_directive(&ctx, &mut state, &mut fake, &args["data"])),
            "many" => {
                for i in 0..args["n"].as_u64().unwrap() {
                    let data = json!({"name": "p1", "text": format!("toplu {i}"), "queue": true});
                    wrap(http_directive(&ctx, &mut state, &mut fake, &data));
                }
                Value::Null
            }
            "status" => http_directive_status(&ctx, &mut state, args["id"].as_str().unwrap_or("")),
            "restart" => wrap(http_restart(&ctx, &mut state, &mut fake, &args["data"])),
            "stop" => wrap(http_stop(&ctx, &mut fake, &args["data"])),
            "handover" => wrap(http_handover(&ctx, &mut fake, &args["data"])),
            "human_stop" => human_stop_with_ho(&ctx, &mut fake, args["name"].as_str().unwrap())
                .unwrap_or(Value::Null),
            k => panic!("{k}"),
        };
        let mut bg = Vec::new();
        while !fake.pending.is_empty() {
            let (did, data) = fake.pending.remove(0);
            run_queued(&ctx, &mut state, &mut fake, &did, &data);
            bg.push(json!(fake.logs.give.len()));
        }
        assert_eq!(got, c["res"], "{name}: sonuc");
        assert_eq!(Value::Array(bg), c["bg"], "{name}: arka plan");
        let l = &fake.logs;
        for (key, have) in [
            ("ask", &l.ask),
            ("give", &l.give),
            ("stop", &l.stop),
            ("ho", &l.ho),
            ("rstop", &l.rstop),
            ("rswait", &l.rswait),
            ("rho", &l.rho),
            ("rsess", &l.rsess),
            ("notes", &l.notes),
            ("shells", &l.bg),
            ("dlg_open", &l.dlg_open),
            ("recent", &l.recent),
            ("threads", &l.threads),
        ] {
            assert_eq!(Value::Array(have.clone()), c[key], "{name}: {key}");
        }
        for (f, t) in c["files"].as_object().unwrap() {
            expect.insert(f.clone(), t.clone());
        }
        for f in FILES {
            let want = expect.get(f).cloned().unwrap_or(Value::Null);
            let have = read(d, f).map_or(Value::Null, Value::String);
            assert_eq!(have, want, "{name}: {f}");
        }
        for (f, t) in c["docs"].as_object().unwrap() {
            docs_expect.insert(f.clone(), t.clone());
        }
        assert_eq!(docs_snap(&root), docs_expect, "{name}: proje dosyalari");
        assert_eq!(
            state.deliveries().len() as u64,
            c["n_deliv"].as_u64().unwrap(),
            "{name}: teslim sayisi"
        );
        let deliveries = state.deliveries();
        let ids: Vec<&String> = deliveries.keys().collect();
        let mut got_ids: Vec<Value> = Vec::new();
        if let Some(f) = ids.first() {
            got_ids.push(json!(f));
        }
        if let Some(l) = ids.last() {
            got_ids.push(json!(l));
        }
        assert_eq!(Value::Array(got_ids), c["deliv_ids"], "{name}: teslim ids");
        let dd: Vec<Value> = state
            .did_done_keys()
            .into_iter()
            .map(|(a, b)| json!([a, b]))
            .collect();
        assert_eq!(Value::Array(dd), c["did_done"], "{name}: did_done");
    }
}

/// P3-01: devir gittikten sonra kapatma izi yazılamazsa panel Durdur `None` (düz öldürme) DEĞİL `handover_failed` alır.
#[test]
fn human_stop_record_failure_is_handover_failed() {
    if !crate::in_own_process() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    // `state.json` yerinde dizin: okuma da yazım da düşer (disk dolu/izin benzeri)
    std::fs::create_dir_all(d.join("steward/state.json")).unwrap();
    std::fs::write(d.join("settings.json"), "{}").unwrap();
    std::fs::write(
        d.join("steward/projects.json"),
        r#"{"p1": {"name": "p1", "phase": "planned"}}"#,
    )
    .unwrap();
    let spec = json!({"live": {"p1": [{"name": "p120261215", "pid": 101}]}, "hosts": {}, "ho_res": {"ok": true}});
    let store = StoreWriter::new(d, "default");
    let reader = store.reader();
    let settings = reader.settings().unwrap();
    let mut cfg = reader.config(&settings, "default").unwrap();
    cfg.enabled = true;
    cfg.mode = "act".into();
    cfg.brain_name = "degnekci".into();
    let index = reader.ownership_index(&settings).unwrap();
    let world = reader.world("default", &cfg, &index, &Map::new(), None);
    let none = HashSet::new();
    let gate = GateOwned {
        sid: "default".into(),
        cfg: cfg.clone(),
        role: cfg.role.clone(),
        world: world.clone(),
        known_hosts: none.clone(),
        fresh_auto: none.clone(),
        fresh_human: none.clone(),
        blueprints: HashMap::new(),
    };
    let owned = Map::new();
    let env = DocEnv {
        world: &world,
        remote_actions: false,
        known_hosts: &none,
        owned: &owned,
    };
    let ctx = DirCtx {
        dir: d,
        sid: "default",
        now: 1700000000.0,
        gate: &gate,
        env: &env,
        cwd_of: &|_| String::new(),
    };
    let (mut qn, mut un) = (0u64, 0u64);
    let mut fake = Fake {
        spec: &spec,
        dir: d,
        sid: "default".into(),
        now: 1700000000.0,
        qn: &mut qn,
        un: &mut un,
        logs: Logs::default(),
        pending: vec![],
        io: NoRemote,
    };
    let r = human_stop_with_ho(&ctx, &mut fake, "p1").expect("None = düz öldürme");
    assert_eq!(
        (&r["ok"], &r["code"], &r["suggest"]),
        (&json!(false), &json!("handover_failed"), &json!("force"))
    );
    assert_eq!(fake.logs.ho.len(), 1);
    assert!(fake.logs.stop.is_empty());
}
