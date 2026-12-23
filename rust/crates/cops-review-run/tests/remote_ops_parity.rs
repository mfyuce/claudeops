//! D9 işletim yüzü paritesi: `RemoteOps` (`remote_projects/host/driver/ready/copy_path/block_reason/local_owned_names`, `sweep_remote`,
//! `ask_remote_choice`, D8 HTTP kancaları, `export_findings`/`_export_remote`) Python kehanetiyle (`parity/remote_ops_golden.py` ->
//! `fixtures/remote_ops.json`) bire bir. Gerçek ağ/claude/agy YOK: sahte uzak host, sahte sahiplik ve soru deposu bir BELİRTİMDİR (JSON);
//! Python ve Rust aynı belirtimi kendi sahte port/io'suyla yorumlar (sanal saat). Karşılaştırılan: işlem dönüşleri, uzak çağrı günlüğü,
//! olaylar, tanılama, soru deposu çağrıları (`add/upsert/notify`), uzak dosya modeli, `findings.json`, sanal saat.
//! `open_remote` vektörlerinin Python karşılığı YOKTUR: golden'daki tanım bir belirtimdir (gerçek `_remote_rows` yardımcılarıyla).
mod common;
use common::*;
use cops_review_core::export::is_decision;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::guards::RemoteRuns;
use cops_review_run::remote::{
    owner_of, DeniedLog, ExportCfg, ExportFlow, OwnIndex, ProcTiming, RemoteOps, RemoteOwnership,
    RemoteProject, RemoteQuestion, RemoteQuestions, RemoteReviewIo,
};
use cops_review_run::slots::SlotConfig;
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/remote_ops.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/remote_ops.json")).unwrap()
}

fn jp(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn sstr(v: &Value, k: &str, d: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or(d).to_string()
}

// ── sahte sahiplik ve soru deposu ─────────────────────────────────────────────────────────────────────────────────────

struct SpecOwn {
    spec: Value,
}

impl RemoteOwnership for SpecOwn {
    fn index(&self) -> OwnIndex {
        let m = |k: &str| -> BTreeMap<String, String> {
            self.spec["own"][k]
                .as_object()
                .map(|o| {
                    o.iter()
                        .map(|(a, b)| (a.clone(), b.as_str().unwrap().to_string()))
                        .collect()
                })
                .unwrap_or_default()
        };
        OwnIndex {
            owners: m("owners"),
            hosts: m("hosts"),
        }
    }

    fn project(&self, sid: &str, name: &str) -> Option<RemoteProject> {
        if self.spec["proj_err"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s == sid))
        {
            return None;
        }
        let p = self.spec["projects"].get(sid)?.get(name)?;
        Some(RemoteProject {
            review_where: sstr(p, "review_where", ""),
            local_path: sstr(p, "local_path", ""),
            host: sstr(p, "host", ""),
        })
    }

    fn lang(&self, _sid: &str) -> String {
        sstr(&self.spec, "lang", "tr")
    }
}

struct SpecQ {
    spec: Value,
    log: Mutex<Vec<Value>>,
    added: Mutex<usize>,
    now: Mutex<f64>,
}

impl RemoteQuestions for SpecQ {
    fn load(&self, sid: &str) -> Result<Vec<RemoteQuestion>, String> {
        if self.spec["q_err"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s == sid))
        {
            return Err("questions.json okunamadı".into());
        }
        Ok(self.spec["questions"]
            .get(sid)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|q| RemoteQuestion {
                        id: sstr(q, "id", ""),
                        project: sstr(q, "project", ""),
                        status: sstr(q, "status", "open"),
                        created_at: q.get("created_at").and_then(Value::as_f64).unwrap_or(0.0),
                        source: sstr(q, "source", "reviewer-where"),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    fn add(
        &self,
        sid: &str,
        project: &str,
        text: &str,
        options: &[&str],
    ) -> Result<RemoteQuestion, String> {
        if self.spec["add_fail"].as_bool().unwrap_or(false) {
            return Err("boom".into());
        }
        let n = {
            let mut a = lock(&self.added);
            *a += 1;
            *a
        };
        lock(&self.log).push(json!([
            "add",
            sid,
            project,
            text,
            "reviewer-where",
            options
        ]));
        Ok(RemoteQuestion {
            id: format!("qnew{n}"),
            project: project.into(),
            status: "open".into(),
            created_at: *lock(&self.now),
            source: "reviewer-where".into(),
        })
    }

    fn mark_asked(&self, sid: &str, project: &str) -> Result<(), String> {
        lock(&self.log).push(json!(["upsert", sid, project, "ask"]));
        if self.spec["upsert_fail"].as_bool().unwrap_or(false) {
            return Err("upsert".into());
        }
        Ok(())
    }

    fn notify(&self, sid: &str, q: &RemoteQuestion) {
        if self.spec["notifier"].as_bool() == Some(false) {
            return;
        }
        lock(&self.log).push(json!(["notify", sid, q.id]));
    }
}

// ── sahte uzak host (remote_parity.rs ile AYNI anlam; + uzak dosya modeli) ────────────────────────────────────────────

struct SpecIo {
    w: Value,
    now0: f64,
    mono0: f64,
    t: Mutex<f64>,
    calls: Mutex<Vec<Value>>,
    events: Mutex<Vec<Value>>,
    diag: Mutex<Vec<Value>>,
    counters: Mutex<HashMap<String, usize>>,
    ref_n: Mutex<usize>,
    files: Mutex<BTreeMap<String, String>>,
    own: Arc<SpecOwn>,
    denied: DeniedLog,
}

fn matches(m: Option<&Value>, args: &Value) -> bool {
    m.and_then(Value::as_object)
        .is_none_or(|m| m.iter().all(|(k, v)| args.get(k) == Some(v)))
}

impl SpecIo {
    fn t(&self) -> f64 {
        *lock(&self.t)
    }

    /// Uzak okuma sırasında sahip bulguyu reddeder (golden `World.reject_on_read`).
    fn reject_on_read(&self, path: &str) {
        let Some(spec) = self.w.get("reject_on_read").filter(|s| !s.is_null()) else {
            return;
        };
        if path != "/api/files/read" {
            return;
        }
        let file = spec["path"].as_str().unwrap();
        let mut data: Value =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        for fid in spec["ids"].as_array().unwrap() {
            data[fid.as_str().unwrap()]["state"] = json!("rejected");
        }
        std::fs::write(file, serde_json::to_string(&data).unwrap()).unwrap();
    }

    fn pick(&self, kind: &str, path: &str, args: &Value) -> (Json, u16) {
        self.reject_on_read(path);
        let rules = self
            .w
            .get(kind)
            .and_then(|k| k.get(path))
            .and_then(Value::as_array);
        for (i, rule) in rules.into_iter().flatten().enumerate() {
            if !matches(rule.get("match"), args) {
                continue;
            }
            let r: Value = if let Some(seq) = rule.get("seq").and_then(Value::as_array) {
                let key = format!("{kind}|{path}|{i}");
                let mut c = lock(&self.counters);
                let n = c.entry(key).or_insert(0);
                let item = seq[(*n).min(seq.len() - 1)].clone();
                *n += 1;
                item
            } else if let Some(bt) = rule.get("by_time").and_then(Value::as_array) {
                let t = self.t();
                let mut cur = None;
                for e in bt {
                    if e["from"].as_f64().unwrap() <= t {
                        cur = Some(e["resp"].clone());
                    }
                }
                cur.unwrap_or_else(|| bt[0]["resp"].clone())
            } else {
                rule["resp"].clone()
            };
            return (jp(&r[0]), r[1].as_u64().unwrap() as u16);
        }
        if self.w.get("files").is_some_and(|f| !f.is_null()) {
            let p = args.get("path").and_then(Value::as_str).unwrap_or("");
            if kind == "get" && path == "/api/files/read" {
                return match lock(&self.files).get(p) {
                    Some(t) => (jp(&json!({"ok": true, "text": t})), 200),
                    None => (jp(&json!({"ok": false, "code": "files_not_found"})), 404),
                };
            }
            if kind == "post" && path == "/api/files/write" {
                let mut f = lock(&self.files);
                if f.contains_key(p) || args.get("create").is_some_and(|c| c != &json!(false)) {
                    f.insert(p.to_string(), args["content"].as_str().unwrap().to_string());
                    return (jp(&json!({"ok": true})), 200);
                }
                return (jp(&json!({"ok": false, "error": "nofile"})), 404);
            }
        }
        if kind == "post" {
            (jp(&json!({"ok": true})), 200)
        } else {
            (jp(&json!({"ok": false, "error": "no rule"})), 404)
        }
    }

    fn record(&self, m: &str, host: &str, path: &str, args: Value, timeout: f64) {
        lock(&self.calls)
            .push(json!({"m": m, "host": host, "path": path, "args": args, "timeout": timeout}));
    }
}

fn fields_json(fields: &[(String, Json)]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(k, v)| (k.clone(), to_json(v)))
            .collect(),
    )
}

impl RemoteReviewIo for SpecIo {
    fn post(&self, host: &str, path: &str, body: Json, timeout: f64) -> (Json, u16) {
        let args = to_json(&body);
        self.record("post", host, path, args.clone(), timeout);
        self.pick("post", path, &args)
    }

    fn get(&self, host: &str, path: &str, params: &[(&str, &str)], timeout: f64) -> (Json, u16) {
        let args = Value::Object(
            params
                .iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect(),
        );
        self.record("get", host, path, args.clone(), timeout);
        self.pick("get", path, &args)
    }

    fn status(&self, host: &str) -> Option<Json> {
        let sched = self.w.get("status")?.get(host)?.as_array()?;
        let t = self.t();
        let mut cur = None;
        for e in sched {
            if e["from"].as_f64().unwrap() <= t {
                cur = Some(e);
            }
        }
        let doc = &cur?["doc"];
        if doc.is_null() {
            return None;
        }
        let mut d = doc.as_object().unwrap().clone();
        let age = d
            .shift_remove("age")
            .and_then(|a| a.as_f64())
            .unwrap_or(0.0);
        d.entry("ok").or_insert(json!(true));
        if !d.contains_key("last_ok_at") {
            d.insert("last_ok_at".into(), json!(self.now0 + t - age));
        }
        Some(jp(&Value::Object(d)))
    }

    fn host_known(&self, host: &str) -> bool {
        match self.w.get("hosts").and_then(Value::as_array) {
            Some(h) => h.iter().any(|x| x == host),
            None => host == "h1",
        }
    }

    fn remote_actions(&self, sid: &str) -> bool {
        match self.w.get("remote_actions") {
            Some(Value::Object(o)) => o
                .get(sid)
                .or_else(|| o.get("*"))
                .map(|v| v.as_bool().unwrap_or(true))
                .unwrap_or(true),
            Some(v) => v.as_bool().unwrap_or(true),
            None => true,
        }
    }

    fn backing_off(&self, host: &str, now: f64) -> bool {
        self.w
            .get("backing_off")
            .and_then(|b| b.get(host))
            .and_then(Value::as_f64)
            .is_some_and(|u| self.now0 + u > now)
    }

    fn remote_ref(&self, _host: &str, _name: &str) -> (String, String) {
        let default = json!([["", ""]]);
        let seq = self
            .w
            .get("remote_ref")
            .unwrap_or(&default)
            .as_array()
            .unwrap();
        let mut n = lock(&self.ref_n);
        let r = &seq[(*n).min(seq.len() - 1)];
        *n += 1;
        (
            r[0].as_str().unwrap().to_string(),
            r[1].as_str().unwrap().to_string(),
        )
    }

    /// Gerçek uygulayıcının kuralı: `remote_projects().get(project)[0]`, yoksa `default` (ops.rs `owner_of`).
    fn owner_of(&self, project: &str) -> String {
        owner_of(&*self.own, project)
    }

    fn now(&self) -> f64 {
        self.now0 + self.t()
    }

    fn clock(&self) -> f64 {
        self.mono0 + self.t()
    }

    fn sleep(&self, secs: f64) {
        *lock(&self.t) += secs;
    }

    fn log_event(&self, sid: &str, event: &str, fields: Vec<(String, Json)>) {
        lock(&self.events).push(json!([event, sid, fields_json(&fields)]));
    }

    fn diag(&self, event: &str, fields: Vec<(String, Json)>) {
        lock(&self.diag).push(json!([event, fields_json(&fields)]));
    }

    fn denied_log(&self) -> &DeniedLog {
        &self.denied
    }

    fn proc_timing(&self) -> ProcTiming {
        ProcTiming::default()
    }
}

// ── işlemler ────────────────────────────────────────────────────────────────────────────────────────────────────────

struct Ctx<'a> {
    io: Arc<SpecIo>,
    own: Arc<SpecOwn>,
    ops: RemoteOps,
    store: ReviewStore,
    findings_path: std::path::PathBuf,
    spec: &'a Value,
    now0: f64,
}

fn findings_map(c: &Ctx) -> Map {
    match Json::parse(&rd(&c.findings_path).unwrap_or_else(|| "{}".into())) {
        Ok(Json::Object(m)) => m,
        _ => Map::new(),
    }
}

fn do_op(c: &Ctx, op: &Value) -> Value {
    let s = |k: &str| op[k].as_str().unwrap_or("").to_string();
    let at = || c.now0 + op["at"].as_f64().unwrap_or(0.0);
    let lang = sstr(c.spec, "lang", "tr");
    match s("op").as_str() {
        "advance" => {
            c.io.sleep(op["secs"].as_f64().unwrap());
            Value::Null
        }
        "remote_projects" => Value::Object(
            c.ops
                .remote_projects(None)
                .into_iter()
                .map(|(n, (sid, p))| (n, json!([sid, p.review_where, p.local_path, p.host])))
                .collect(),
        ),
        "remote_host" => json!(c.ops.remote_host(&s("project"), None)),
        "is_remote" => json!(c.ops.is_remote(&s("project"))),
        "ready" => {
            let (ok, msg) = c.ops.remote_ready(&s("project"), None);
            json!([ok, msg])
        }
        "copy_path" => json!(c.ops.remote_copy_path(&s("name"), None)),
        "block" => json!(c.ops.remote_block_reason(&s("project"), None)),
        "local_owned" => json!(c.ops.local_owned_names(None)),
        "owner_of" => json!(owner_of(&*c.own, &s("project"))),
        "sweep" => json!(c.ops.sweep_remote(at(), None)),
        "ask" => match c.ops.ask_remote_choice(&lang, at(), None) {
            Ok(v) => json!(v),
            Err(e) => json!({ "err": e }),
        },
        "lock" => json!(c.ops.runner().try_review_lock()),
        "unlock" => {
            c.ops.runner().unlock_review();
            Value::Null
        }
        "active" => {
            c.ops.runner().slots().adopt(&s("key"), &s("mode"));
            Value::Null
        }
        "inactive" => {
            c.ops.runner().slots().release(&s("key"));
            Value::Null
        }
        "open_remote" => json!(c.ops.open_remote()),
        "http_denied" => c
            .ops
            .http_remote_denied(&s("project"), &s("rhost"))
            .map_or(Value::Null, |j| to_json(&j)),
        "http_verify" => {
            let data = findings_map(c);
            let rows: Vec<Map> = op["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| {
                    let id = i.as_str().unwrap();
                    let mut m = data[id].as_object().unwrap().clone();
                    m.insert("id".into(), Json::from(id));
                    m
                })
                .collect();
            c.ops
                .http_remote_verify("default", &s("project"), &s("rhost"), &rows)
                .map_or(Value::Null, |j| to_json(&j))
        }
        "export" => {
            let states_v: Vec<String> = op["states"]
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
                .unwrap_or_else(|| vec!["approved".into()]);
            let states: Vec<&str> = states_v.iter().map(String::as_str).collect();
            let only_kind = op["only"].as_str().unwrap_or("").to_string();
            let only_dec = |m: &Map| is_decision(m);
            let only_plain = |m: &Map| !is_decision(m);
            let only: Option<&dyn Fn(&Map) -> bool> = match only_kind.as_str() {
                "decision" => Some(&only_dec),
                "plain" => Some(&only_plain),
                _ => None,
            };
            let cfg = ExportCfg {
                sid: sstr(op, "sid", "default"),
                lang,
            };
            match c.ops.export_findings(
                &c.store,
                &cfg,
                &s("project"),
                &s("fname"),
                at(),
                &s("by"),
                &states,
                only,
                &s("note"),
            ) {
                ExportFlow::Done(j) => to_json(&j),
                ExportFlow::Local => json!("LOCAL"),
                ExportFlow::Python => panic!("Python'a bırakıldı (beklenmiyor)"),
            }
        }
        other => panic!("bilinmeyen işlem {other}"),
    }
}

fn catching(f: impl FnOnce()) -> Option<String> {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    std::panic::set_hook(prev);
    r.err().map(|e| {
        let m = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        m.chars().take(1500).collect()
    })
}

fn expect_same(name: &str, tag: &str, got: &Value, want: &Value) {
    assert!(
        same(got, want),
        "{name}: {tag}\n got {}\nwant {}",
        serde_json::to_string_pretty(got).unwrap(),
        serde_json::to_string_pretty(want).unwrap()
    );
}

fn run_vec(fx: &Value, v: &Value, d: &std::path::Path) {
    let name = v["name"].as_str().unwrap();
    let l = Lay { d: d.to_path_buf() };
    let root = l.d.to_str().unwrap().to_string();
    reset(&l, &json!({}));
    let _ = std::fs::remove_dir_all(l.d.join("fs"));
    let spec: Value = serde_json::from_str(&v["in"].to_string().replace("{ROOT}", &root)).unwrap();
    if let Some(fs) = spec["fs"].as_object() {
        for (rel, kind) in fs {
            let p = l.d.join("fs").join(rel);
            if kind == "dir" {
                std::fs::create_dir_all(&p).unwrap();
            } else {
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, "gitdir: x\n").unwrap();
            }
        }
    }
    std::fs::create_dir_all(l.steward()).unwrap();
    let findings_path = l.steward().join("findings.json");
    if spec["findings"].is_object() {
        std::fs::write(
            &findings_path,
            serde_json::to_string_pretty(&spec["findings"]).unwrap(),
        )
        .unwrap();
    }
    let w = world(&l, &[], 1.0, Some(1.0), None);
    let own = Arc::new(SpecOwn { spec: spec.clone() });
    let now0 = fx["now"].as_f64().unwrap();
    let io = Arc::new(SpecIo {
        w: spec.clone(),
        now0,
        mono0: fx["mono"].as_f64().unwrap(),
        t: Mutex::new(0.0),
        calls: Mutex::new(Vec::new()),
        events: Mutex::new(Vec::new()),
        diag: Mutex::new(Vec::new()),
        counters: Mutex::new(HashMap::new()),
        ref_n: Mutex::new(0),
        files: Mutex::new(
            spec["files"]
                .as_object()
                .map(|o| {
                    o.iter()
                        .map(|(k, x)| (k.clone(), x.as_str().unwrap().to_string()))
                        .collect()
                })
                .unwrap_or_default(),
        ),
        own: own.clone(),
        denied: DeniedLog::new(),
    });
    let q = Arc::new(SpecQ {
        spec: spec.clone(),
        log: Mutex::new(Vec::new()),
        added: Mutex::new(0),
        now: Mutex::new(now0),
    });
    let ops = RemoteOps::new(own.clone(), q.clone(), io.clone(), w.runner.clone())
        .with_wired(spec["wired"].as_bool().unwrap_or(true))
        .with_background(false);
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = ReviewStore::new(docs, ReviewPaths::at(l.steward()));
    let c = Ctx {
        io: io.clone(),
        own,
        ops,
        store,
        findings_path: findings_path.clone(),
        spec: &spec,
        now0,
    };
    let mut results = Vec::new();
    for op in spec["ops"].as_array().unwrap() {
        results.push(norm(&do_op(&c, op), &root));
    }
    for h in c.ops.take_handles() {
        h.join().unwrap();
    }
    let py = &v["py"];
    let want = py["results"].as_array().unwrap();
    for (i, (g, w)) in results.iter().zip(want).enumerate() {
        expect_same(name, &format!("işlem {i} ({})", spec["ops"][i]["op"]), g, w);
    }
    assert_eq!(results.len(), want.len(), "{name}: işlem sayısı");
    expect_same(
        name,
        "çağrılar",
        &norm(&json!(lock(&io.calls).clone()), &root),
        &py["calls"],
    );
    // olaylar: sahip/ops olayları `io`dan, koşucunun doğrulama olayları ayar kancasından (aynı vektörde ikisi birden olmaz)
    let mut events = lock(&io.events).clone();
    for (e, f) in w.settings.events.lock().unwrap().iter() {
        events.push(json!([e, "default", to_json(f)]));
    }
    expect_same(name, "olaylar", &norm(&json!(events), &root), &py["events"]);
    expect_same(
        name,
        "tanılama",
        &json!(lock(&io.diag).clone()),
        &py["diag"],
    );
    expect_same(
        name,
        "soru deposu",
        &norm(&json!(lock(&q.log).clone()), &root),
        &py["qlog"],
    );
    expect_same(
        name,
        "uzak dosyalar",
        &json!(lock(&io.files).clone()),
        &py["files"],
    );
    let fnd = if spec["findings"].is_object() {
        norm(
            &find_norm(&serde_json::from_str::<Value>(&rd(&findings_path).unwrap()).unwrap()),
            &root,
        )
    } else {
        json!({})
    };
    expect_same(name, "bulgular", &fnd, &py["findings"]);
    expect_same(name, "sanal saat", &json!(io.t()), &py["t"]);
    let held = |k: &str| spec["ops"].as_array().unwrap().iter().any(|o| o["op"] == k);
    assert!(
        !w.runner.review_locked() || held("lock"),
        "{name}: kilit sızdı"
    );
    // süpürme işareti (`_SWEEPING`) sızmadı: etkin iş kaydı bırakılmadıysa her uzak projeye yuva alınabilir
    if !held("active") {
        let cfg = SlotConfig::from_spec("evren=9");
        for p in spec["own"]["hosts"]
            .as_object()
            .into_iter()
            .flat_map(|h| h.keys())
        {
            let key = format!("{p}|evren/zz");
            w.runner
                .slots()
                .take(&key, p, "evren", &cfg)
                .unwrap_or_else(|e| panic!("{name}: {p} süpürme işareti sızdı: {e}"));
            w.runner.slots().release(&key);
        }
    }
}

#[test]
fn remote_ops_match_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let base = tempfile::tempdir().unwrap();
    let only = std::env::var("REMOTE_OPS_ONLY").ok();
    let (mut n, mut ops) = (0, 0);
    let mut bad = Vec::new();
    for v in fx["vectors"].as_array().unwrap() {
        if only
            .as_deref()
            .is_some_and(|o| !v["name"].as_str().unwrap().contains(o))
        {
            continue;
        }
        n += 1;
        ops += v["in"]["ops"].as_array().unwrap().len();
        if let Some(m) = catching(|| run_vec(&fx, v, base.path())) {
            bad.push(m);
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n----\n")
    );
    if only.is_none() {
        assert!(n >= 100, "vektör sayısı {n}");
        assert!(ops >= 150, "işlem sayısı {ops}");
    }
}

#[test]
fn fixture_never_carries_a_key() {
    let t = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fixtures/remote_ops.json"
    ))
    .unwrap();
    assert!(!t.contains("sk-DRYRUN") && !t.contains("UCLI_API_KEY"));
    // uzak yazımda/çağrıda/olayda ham gizli değer yok (yalnız yerel `findings.json` özgün metni tutar)
    let fx: Value = serde_json::from_str(&t).unwrap();
    let mut masked = 0;
    for v in fx["vectors"].as_array().unwrap() {
        let py = &v["py"];
        let seen = json!([
            py["results"],
            py["calls"],
            py["events"],
            py["files"],
            py["qlog"]
        ])
        .to_string();
        for raw in [
            "hunter2hunter2xx",
            "sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUV",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        ] {
            assert!(!seen.contains(raw), "{}: ham gizli değer sızdı", v["name"]);
        }
        masked += seen.matches("[REDACTED]").count();
    }
    assert!(masked >= 3, "maskeleme vektörleri çalışmadı ({masked})");
}

#[test]
fn session_name_matches_driver_and_truncates() {
    use cops_review_run::remote::{session_name, RemoteReviewDriver};
    let spec = json!({});
    let io = Arc::new(SpecIo {
        w: spec.clone(),
        now0: 0.0,
        mono0: 0.0,
        t: Mutex::new(0.0),
        calls: Mutex::new(Vec::new()),
        events: Mutex::new(Vec::new()),
        diag: Mutex::new(Vec::new()),
        counters: Mutex::new(HashMap::new()),
        ref_n: Mutex::new(0),
        files: Mutex::new(BTreeMap::new()),
        own: Arc::new(SpecOwn { spec }),
        denied: DeniedLog::new(),
    });
    for p in ["proj", "x", &"p".repeat(60), &"ğ".repeat(60)] {
        let d = RemoteReviewDriver::new(io.clone(), p, "h1");
        assert_eq!(session_name(p), d.session);
        assert!(session_name(p).chars().count() <= 48);
        assert!(session_name(p).starts_with("rvw_"));
    }
}

/// `RemoteRuns` kancası geri dönüş bekçisine (`guards::open_runs`) bağlanır: açık uzak oturum kaydı `remote` listesinde görünür.
#[test]
fn open_runs_reports_open_remote_session() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let fx = fixture();
    let v = fx["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "open_remote: çalışan rvw oturumu açık sayılır")
        .unwrap();
    let base = tempfile::tempdir().unwrap();
    let l = Lay {
        d: base.path().to_path_buf(),
    };
    reset(&l, &json!({}));
    std::fs::create_dir_all(l.steward()).unwrap();
    let spec = v["in"].clone();
    let w = world(&l, &[], 1.0, Some(1.0), None);
    let own = Arc::new(SpecOwn { spec: spec.clone() });
    let io = Arc::new(SpecIo {
        w: spec.clone(),
        now0: fx["now"].as_f64().unwrap(),
        mono0: fx["mono"].as_f64().unwrap(),
        t: Mutex::new(0.0),
        calls: Mutex::new(Vec::new()),
        events: Mutex::new(Vec::new()),
        diag: Mutex::new(Vec::new()),
        counters: Mutex::new(HashMap::new()),
        ref_n: Mutex::new(0),
        files: Mutex::new(BTreeMap::new()),
        own: own.clone(),
        denied: DeniedLog::new(),
    });
    let q = Arc::new(SpecQ {
        spec: spec.clone(),
        log: Mutex::new(Vec::new()),
        added: Mutex::new(0),
        now: Mutex::new(0.0),
    });
    let ops = RemoteOps::new(own, q, io, w.runner.clone());
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = ReviewStore::new(docs, ReviewPaths::at(l.steward()));
    let o = cops_review_run::guards::open_runs(Some(&w.runner), &store, &ops);
    assert_eq!(o.remote, vec!["rvw_proj".to_string()]);
    assert!(!o.is_empty());
}
