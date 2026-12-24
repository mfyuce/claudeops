//! "devir + kapat" paritesi: AYNI vektörde Python (tests/probe_ho_stop.py: gerçek `web._stop_with_handover`, `_remote_stop_with_handover`,
//! `_remote_stop_row`, `_ho_stop_fail`, `_ho_stop_begin/_run/_status`, gerçek `turns.wait_for_reply` döngüsü, gerçek
//! `web_steward._remote_named_rows`; sanal saat, dış dünya yamalı) ile Rust `ho_stop` (sahte `HoStopIo` + `HoSpawn`; gerçek
//! `cops_turns::wait_for_reply`) dönen değerler, `_HO_STOP_JOBS` iç durumu, tanılama satırları (sırayla), port çağrı günlüğü ve son
//! sanal saat bakımından bayt bayt eşit olmalı. Gerçek süreç/tmux/ağ/canlı dizin YOK. Vektör = Python'un da, sahte Rust portlarının da
//! yorumladığı `spec` (JSON); `{"raise":"Tür: ileti"}` değeri o çağrıda Python istisnası fırlatır.
use cops_ep_session::ho_stop::{
    ho_stop_fail, remote_stop_row, remote_stop_with_handover, stop_with_handover,
    wait_local_via_turns, Code, HoProc, HoSpawn, HoStopIo, HoStopJob, HoStopJobs, HoStopReq, Kind,
    PyExc, R,
};
use cops_providers::LiveSnapshot;
use cops_state::{pycompat, Json};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::process::{Command, Stdio};

const PROBE: &str = include_str!("probe_ho_stop.py");

// ---- yardımcılar ----

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

/// Python `%g` (yalnız üssüz aralık).
fn g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let exp = x.abs().log10().floor() as i32;
    assert!((-4..6).contains(&exp), "g: üs biçimi desteklenmiyor: {x}");
    let decimals = (5 - exp).max(0) as usize;
    let s = format!("{x:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// `json.dumps(x, sort_keys=True, ensure_ascii=False)`.
fn sorted(j: &Json) -> Json {
    match j {
        Json::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut o = cops_state::Map::new();
            for k in keys {
                o.insert(k.clone(), sorted(&m[k]));
            }
            Json::Object(o)
        }
        Json::Array(a) => Json::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

fn pyb(b: bool) -> &'static str {
    if b {
        "True"
    } else {
        "False"
    }
}

fn pyopt(s: &Option<&str>) -> String {
    s.map_or("None".to_string(), String::from)
}

fn val(v: &Value) -> R<Value> {
    if let Some(r) = v.get("raise").and_then(Value::as_str) {
        let (ty, msg) = r.split_once(": ").unwrap_or((r, ""));
        return Err(PyExc::new(ty, msg));
    }
    Ok(v.clone())
}

// ---- Rust tarafı: sahte portlar ----

struct Fake {
    spec: Value,
    log: RefCell<Vec<String>>,
    t: Cell<f64>,
    waiting: Cell<bool>,
    cnt: RefCell<HashMap<String, usize>>,
    queue: RefCell<VecDeque<HoStopJob>>,
}

impl Fake {
    fn new(spec: Value) -> Fake {
        Fake {
            spec,
            log: RefCell::new(vec![]),
            t: Cell::new(0.0),
            waiting: Cell::new(false),
            cnt: RefCell::new(HashMap::new()),
            queue: RefCell::new(VecDeque::new()),
        }
    }
    fn l(&self, s: impl Into<String>) {
        self.log.borrow_mut().push(s.into());
    }
    fn nxt(&self, key: &str, lst: &Value) -> Value {
        let lst = lst.as_array().unwrap();
        let mut c = self.cnt.borrow_mut();
        let i = c.entry(key.to_string()).or_insert(0);
        let v = lst[(*i).min(lst.len() - 1)].clone();
        *i += 1;
        v
    }
    fn remote(&self) -> &Value {
        &self.spec["remote"]
    }
}

impl HoSpawn for Fake {
    fn spawn(&self, job: &HoStopJob) {
        self.l(format!(
            "thread|ho-stop-{}|{}|{}|{}|{}|exact={}|principal={}|daemon=True",
            job.name,
            job.key,
            job.host,
            job.name,
            job.lang,
            pyb(job.exact),
            pyopt(&job.principal.as_deref())
        ));
        self.queue.borrow_mut().push_back(job.clone());
    }
}

impl HoStopIo for Fake {
    fn monotonic(&self) -> f64 {
        5000.0 + self.t.get()
    }
    fn wall(&self) -> f64 {
        1700000000.0 + self.t.get()
    }
    fn sleep(&self, secs: f64) {
        if !self.waiting.get() {
            self.l(format!("sleep|{}", g(secs)));
        }
        self.t.set(self.t.get() + secs);
    }
    fn diag(&self, event: &str, fields: Vec<(&'static str, String)>) {
        let mut f = fields;
        f.sort();
        self.l(format!(
            "diag|{event}{}",
            f.iter()
                .map(|(k, v)| format!("|{k}={v}"))
                .collect::<String>()
        ));
    }
    fn human_stop_with_ho(&self, name: &str) -> R<Option<Json>> {
        self.l(format!("human_stop|{name}"));
        let v = val(&self.spec["human_stop"])?;
        Ok(if v.is_null() { None } else { Some(jv(&v)) })
    }
    fn find_running(&self, name: &str) -> R<(Kind, Vec<HoProc>)> {
        self.l(format!("find|{name}"));
        let f = val(&self.spec["find"])?;
        let kind = match f["kind"].as_str().unwrap() {
            "exact" => Kind::Exact,
            "unique_base" => Kind::UniqueBase,
            "ambiguous" => Kind::Ambiguous,
            _ => Kind::None,
        };
        let procs = f["procs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| HoProc {
                name: p["name"].as_str().unwrap().into(),
                pid: p["pid"].as_u64().unwrap() as u32,
                cli: p["cli"].as_str().unwrap().into(),
                cwd: p["cwd"].as_str().unwrap().into(),
                sid: p["sid"].as_str().map(String::from),
            })
            .collect();
        Ok((kind, procs))
    }
    fn has_conversation(&self, cli: &str) -> R<bool> {
        self.l(format!("has_conversation|{cli}"));
        let v = self.spec["has_conv"]
            .get(cli)
            .cloned()
            .unwrap_or(json!(true));
        Ok(val(&v)?.as_bool().unwrap())
    }
    fn is_tmux_backed(&self, pid: u32) -> R<bool> {
        self.l(format!("tmux_backed|{pid}"));
        Ok(val(&self.spec["tmux_backed"])?.as_bool().unwrap())
    }
    fn last_exchange(&self, p: &HoProc, sid: Option<&str>) -> R<Option<Json>> {
        let base = &self.spec["baseline"];
        if !self.waiting.get() {
            self.l(format!("last_exchange|{}|{}", p.cwd, pyopt(&sid)));
            let v = val(base)?;
            return Ok(if v.is_null() { None } else { Some(jv(&v)) });
        }
        let mut cur = base.clone();
        for e in self.spec["exchanges"].as_array().unwrap() {
            if e[0].as_f64().unwrap() <= self.t.get() {
                cur = e[1].clone();
            }
        }
        let v = val(&cur)?;
        Ok(if v.is_null() { None } else { Some(jv(&v)) })
    }
    fn reply_marker(&self, p: &HoProc, sid: Option<&str>) -> R<Option<String>> {
        if !self.waiting.get() {
            self.l(format!("reply_marker|{}|{}", p.cwd, pyopt(&sid)));
        }
        let mut cur = &self.spec["marker"];
        if self.waiting.get() {
            for e in self.spec["markers"].as_array().into_iter().flatten() {
                if e[0].as_f64().unwrap() <= self.t.get() {
                    cur = &e[1];
                }
            }
        }
        Ok(cur.as_str().map(String::from))
    }
    fn handover(&self, name: &str, lang: &str, exact: bool) -> R<Json> {
        self.l(format!("handover|{name}|{lang}|exact={}", pyb(exact)));
        Ok(jv(&val(&self.nxt("handover", &self.spec["handover"]))?))
    }
    fn snapshot_for_live_sid(&self, cwd: &str, _cli: &str) -> R<Option<LiveSnapshot>> {
        self.l(format!("snapshot_for_live_sid|{cwd}"));
        let live = self.spec["live_snapshot"].as_bool().unwrap();
        Ok(live.then(|| LiveSnapshot::Agy(Default::default())))
    }
    fn busy_pattern(&self, cli: &str) -> R<Option<String>> {
        self.l(format!("busy_pattern|{cli}"));
        Ok(self.spec["pattern"].as_str().map(String::from))
    }
    fn discover_live_sid(&self, p: &HoProc, _s: &LiveSnapshot) -> R<Option<String>> {
        self.l(format!("discover|{}", p.cwd));
        Ok(self.spec["discover"].as_str().map(String::from))
    }
    fn busy_now(&self, _name: &str, _pattern: &str) -> R<bool> {
        Ok(self.t.get() < self.spec["busy_until"].as_f64().unwrap())
    }
    fn wait_local(
        &self,
        p: &HoProc,
        baseline: &Json,
        live: Option<&LiveSnapshot>,
        timeout: f64,
        poll: f64,
        stable_polls: u32,
        marker: &str,
        baseline_marker: Option<&str>,
    ) -> R<Option<String>> {
        self.l(format!(
            "wait|{}|timeout={}|poll={}|stable={stable_polls}|marker={marker}|live={}|cancel=None|base={}",
            p.name,
            g(timeout),
            g(poll),
            pyb(live.is_some()),
            pyopt(&baseline_marker)
        ));
        self.waiting.set(true);
        let r = wait_local_via_turns(
            self,
            p,
            baseline,
            live,
            timeout,
            poll,
            stable_polls,
            marker,
            baseline_marker,
        );
        self.waiting.set(false);
        let r = r?;
        self.l(format!(
            "wait_done|{}|{}|t={:.3}",
            p.name,
            r.as_ref()
                .map_or("None".to_string(), |s| pycompat::repr_str(s)),
            self.t.get()
        ));
        Ok(r)
    }
    fn stop(&self, name: &str, lang: &str, exact: bool) -> R<Json> {
        self.l(format!("stop|{name}|{lang}|exact={}", pyb(exact)));
        Ok(jv(&val(&self.nxt("stop", &self.spec["stop"]))?))
    }
    fn remote_running_row(&self, host: &str, name: &str) -> R<(bool, Option<Json>)> {
        self.l(format!("remote_running_row|{host}|{name}"));
        let v = val(&self.nxt("rr", &self.remote()["running_row"]))?;
        let row = &v[1];
        Ok((
            v[0].as_bool().unwrap(),
            if row.is_null() { None } else { Some(jv(row)) },
        ))
    }
    fn remote_rows(&self, host: &str) -> R<Option<Vec<Json>>> {
        self.l(format!("remote_rows|{host}"));
        let v = val(&self.nxt("rows", &self.remote()["rows"]))?;
        Ok(v.as_array().map(|a| a.iter().map(jv).collect()))
    }
    fn fetch_exchange(&self, host: &str, name: &str, cli: &str) -> R<Option<Json>> {
        self.l(format!("fetch_exchange|{host}|{name}|{cli}"));
        let v = val(&self.spec["baseline"])?;
        Ok(if v.is_null() { None } else { Some(jv(&v)) })
    }
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> R<Json> {
        self.l(format!(
            "proxy|{path}|{host}|{}",
            sorted(&body).to_compact()
        ));
        let key = format!("proxy{path}");
        Ok(jv(&val(&self.nxt(&key, &self.remote()["proxy"][path]))?))
    }
    fn wait_remote(
        &self,
        host: &str,
        name: &str,
        cli: &str,
        baseline: &Json,
        timeout: f64,
        poll: f64,
        stable_polls: u32,
        marker: &str,
    ) -> R<Option<String>> {
        self.l(format!(
            "wait_remote|{host}|{name}|{cli}|{}|timeout={}|poll={}|stable={stable_polls}|marker={marker}|cancel=False|push=None",
            sorted(baseline).to_compact(),
            g(timeout),
            g(poll)
        ));
        let r = val(&self.nxt("wait", &self.remote()["wait"]))?;
        let adv = if r.is_null() {
            timeout
        } else {
            self.remote()["wait_advance"].as_f64().unwrap()
        };
        self.t.set(self.t.get() + adv);
        Ok(r.as_str().map(String::from))
    }
    fn bind_principal(&self, p: Option<&str>) {
        self.l(format!("bind|{}", pyopt(&p)));
    }
    fn emit_event(&self, path: &str, host: &str, name: &str, p: Option<&str>) {
        self.l(format!("emit|{path}|{host}|{name}|{}", pyopt(&p)));
    }
    fn notify_status_changed(&self) {
        self.l("notify");
    }
}

fn code_of(s: &str) -> Code {
    match s {
        "handover_failed" => Code::HandoverFailed,
        "handover_timeout" => Code::HandoverTimeout,
        "handover_unreadable" => Code::HandoverUnreadable,
        "ambiguous_sessions" => Code::AmbiguousSessions,
        other => panic!("bilinmeyen kod {other}"),
    }
}

fn opt(j: Option<Json>) -> Json {
    j.unwrap_or(Json::Null)
}

fn raised(e: PyExc) -> Json {
    let mut m = cops_state::Map::new();
    m.insert("raised".into(), Json::from(e.repr()));
    Json::Object(m)
}

fn rust_side(spec: &Value) -> Json {
    let fake = Fake::new(spec.clone());
    let jobs = HoStopJobs::new();
    let mut out: Vec<Json> = vec![];
    for s in spec["steps"].as_array().unwrap() {
        let str_of = |k: &str, d: &str| s.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
        let lang = str_of("lang", "tr");
        let timeout = s.get("timeout").and_then(Value::as_f64).unwrap_or(900.0);
        let exact = s.get("exact").and_then(Value::as_bool).unwrap_or(false);
        let r: Json = match s["op"].as_str().unwrap() {
            "begin" => {
                let (host, name) = (str_of("host", ""), str_of("name", ""));
                let principal = s.get("principal").and_then(Value::as_str);
                jobs.begin(
                    &fake,
                    &fake,
                    &HoStopReq {
                        host: &host,
                        name: &name,
                        lang: &lang,
                        exact,
                        principal,
                    },
                )
            }
            "run" => {
                let job = fake.queue.borrow_mut().pop_front().expect("kuyruk boş");
                jobs.run(&fake, &job);
                Json::Null
            }
            "run_direct" => {
                let (host, name) = (str_of("host", ""), str_of("name", ""));
                let job = HoStopJob {
                    key: format!("{host}:{name}"),
                    host,
                    name,
                    lang,
                    exact,
                    principal: s.get("principal").and_then(Value::as_str).map(String::from),
                };
                jobs.run(&fake, &job);
                Json::Null
            }
            "status" => jobs.status(&str_of("host", ""), &str_of("name", "")),
            "advance" => {
                fake.t.set(fake.t.get() + s["secs"].as_f64().unwrap());
                Json::Null
            }
            "local" => {
                match stop_with_handover(&fake, &str_of("name", ""), &lang, timeout, exact) {
                    Ok(r) => opt(r),
                    Err(e) => raised(e),
                }
            }
            "remote" => match remote_stop_with_handover(
                &fake,
                &str_of("host", ""),
                &str_of("name", ""),
                &lang,
                timeout,
            ) {
                Ok(r) => opt(r),
                Err(e) => raised(e),
            },
            "row" => match remote_stop_row(&fake, &str_of("host", ""), &str_of("name", "")) {
                Ok((code, row)) => {
                    Json::Array(vec![Json::from(code.map_or("", |c| c.as_str())), opt(row)])
                }
                Err(e) => raised(e),
            },
            "fail" => ho_stop_fail(&lang, &str_of("why", ""), code_of(&str_of("code", ""))),
            other => panic!("bilinmeyen op {other}"),
        };
        out.push(r);
    }
    let mut m = cops_state::Map::new();
    m.insert("out".into(), Json::Array(out));
    m.insert(
        "log".into(),
        Json::Array(fake.log.borrow().iter().cloned().map(Json::from).collect()),
    );
    m.insert("jobs".into(), jobs.dump());
    m.insert("queued".into(), Json::Int(fake.queue.borrow().len() as i64));
    m.insert("t".into(), Json::Float(fake.t.get()));
    Json::Object(m)
}

// ---- Python tarafı ----

fn oracle(spec: &Value) -> Json {
    let py = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let state = tmp.path().join("state");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    let prelude = "import sys, json, os\nsys.path.insert(0, sys.argv[1])\n";
    let mut child = Command::new("python3")
        .args(["-B", "-c", &format!("{prelude}{PROBE}")])
        .arg(py)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("PYTHONHASHSEED", "0")
        .env("HOME", &home)
        .env("CLAUDEOPS_DIR", &state)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("PYTHONUSERBASE", userbase)
        .env("CLAUDEOPS_STORE_BACKEND", "files")
        .current_dir(tmp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("python3");
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python hata:\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    Json::parse(String::from_utf8(o.stdout).unwrap().trim_end()).unwrap()
}

// ---- vektörler ----

const READY: &str = "READY FOR HANDOVER tamam";

fn row() -> Value {
    json!({"name": "alpha", "cli": "claude", "running": true})
}

fn base() -> Value {
    json!({
        "find": {"kind": "exact", "procs": [
            {"name": "alpha", "pid": 111, "cli": "claude", "cwd": "/w/a", "sid": "sid-a"}]},
        "tmux_backed": true,
        "has_conv": {"claude": true, "shell": false},
        "pattern": null,
        "live_snapshot": false,
        "discover": null,
        "baseline": {"user": "u0", "assistant": "eski"},
        "exchanges": [
            [10.0, {"user": "u1", "assistant": "calisiyor"}],
            [20.0, {"user": "u1", "assistant": READY}]],
        "busy_until": 0.0,
        "handover": [{"ok": true}],
        "stop": [{"ok": true, "result": ["killed"]}],
        "human_stop": null,
        "remote": {
            "running_row": [[true, row()]],
            "rows": [null],
            "proxy": {
                "/api/handover": [{"ok": true}],
                "/api/stop": [{"ok": true, "result": ["killed"]}]},
            "wait": [READY],
            "wait_advance": 5.0},
        "steps": [{"op": "local", "name": "alpha", "lang": "tr", "timeout": 900.0, "exact": false}]
    })
}

/// `over` üst düzey anahtarları değiştirir; `remote` bir seviye derin birleşir.
fn mk(tag: &str, over: Value) -> (String, Value) {
    let mut b = base();
    for (k, v) in over.as_object().unwrap() {
        if k == "remote" {
            for (rk, rv) in v.as_object().unwrap() {
                b["remote"][rk] = rv.clone();
            }
        } else {
            b[k] = v.clone();
        }
    }
    (tag.to_string(), b)
}

fn local(exact: bool, lang: &str, timeout: f64) -> Value {
    json!([{"op": "local", "name": "alpha", "lang": lang, "timeout": timeout, "exact": exact}])
}

fn remote(lang: &str, timeout: f64) -> Value {
    json!([{"op": "remote", "host": "node_b", "name": "alpha", "lang": lang, "timeout": timeout}])
}

fn begin(host: &str, name: &str, exact: bool, principal: Value) -> Value {
    json!({"op": "begin", "host": host, "name": name, "lang": "tr", "exact": exact, "principal": principal})
}

fn st(host: &str, name: &str) -> Value {
    json!({"op": "status", "host": host, "name": name})
}

fn run() -> Value {
    json!({"op": "run"})
}

fn no_ready() -> Value {
    json!([[10.0, {"user": "u1", "assistant": "calisiyor"}]])
}

fn ex_ready_at(t: f64) -> Value {
    json!([[t, {"user": "u1", "assistant": READY}]])
}

fn vectors() -> Vec<(String, Value)> {
    let nf = no_ready();
    let ambig = json!([row(), row(), {"name": "beta", "cli": "claude", "running": true}]);
    let mut v = vec![];
    // ---- yerel: devir + kapat ----
    v.push(mk("l-basari-devirli", json!({})));
    v.push(mk(
        "l-basari-en",
        json!({"steps": local(false, "en", 900.0)}),
    ));
    v.push(mk(
        "l-exact-basari",
        json!({"steps": local(true, "tr", 900.0)}),
    ));
    v.push(mk(
        "l-exact-unique_base-uygulanamaz",
        json!({"find": {"kind": "unique_base", "procs": [{"name": "alpha20261215", "pid": 5, "cli": "claude", "cwd": "/w", "sid": "s"}]},
               "steps": local(true, "tr", 900.0)}),
    ));
    v.push(mk(
        "l-unique_base-basari-cozulen-ad",
        json!({"find": {"kind": "unique_base", "procs": [{"name": "alpha20261215", "pid": 5, "cli": "claude", "cwd": "/w", "sid": "s"}]}}),
    ));
    v.push(mk(
        "l-kind-none",
        json!({"find": {"kind": "none", "procs": []}}),
    ));
    v.push(mk(
        "l-kind-ambiguous",
        json!({"find": {"kind": "ambiguous", "procs": [
            {"name": "a1", "pid": 1, "cli": "claude", "cwd": "/w", "sid": "s"},
            {"name": "a2", "pid": 2, "cli": "claude", "cwd": "/w", "sid": "s"}]}}),
    ));
    v.push(mk(
        "l-exact-ama-hedef-yok",
        json!({"find": {"kind": "exact", "procs": []}}),
    ));
    v.push(mk(
        "l-konusmasiz-kapi-tmux-sorulmaz",
        json!({"has_conv": {"claude": false}}),
    ));
    v.push(mk("l-tmuxsuz", json!({"tmux_backed": false})));
    v.push(mk("l-baseline-yok-tr", json!({"baseline": null})));
    v.push(mk(
        "l-baseline-yok-en",
        json!({"baseline": null, "steps": local(false, "en", 900.0)}),
    ));
    v.push(mk(
        "l-handover-hata-metinli",
        json!({"handover": [{"ok": false, "error": "tmux yok"}]}),
    ));
    v.push(mk(
        "l-handover-hata-en",
        json!({"handover": [{"ok": false, "error": "tmux yok"}], "steps": local(false, "en", 900.0)}),
    ));
    v.push(mk(
        "l-handover-hata-metinsiz",
        json!({"handover": [{"ok": false}]}),
    ));
    v.push(mk(
        "l-handover-hata-sayi",
        json!({"handover": [{"ok": false, "error": 5}]}),
    ));
    v.push(mk(
        "l-handover-ok-sifir-yanlis",
        json!({"handover": [{"ok": 0}]}),
    ));
    v.push(mk(
        "l-handover-ok-metin-dogru",
        json!({"handover": [{"ok": "evet"}]}),
    ));
    v.push(mk(
        "l-reask-ikinci-basari",
        json!({"exchanges": ex_ready_at(700.0)}),
    ));
    v.push(mk(
        "l-reask-handover-hata-zaman-asimi",
        json!({"exchanges": nf, "handover": [{"ok": true}, {"ok": false, "error": "x"}]}),
    ));
    v.push(mk("l-iki-bekleme-de-zaman-asimi", json!({"exchanges": nf})));
    v.push(mk(
        "l-zaman-asimi-en",
        json!({"exchanges": nf, "steps": local(false, "en", 900.0)}),
    ));
    v.push(mk(
        "l-timeout-3-saniye",
        json!({"exchanges": nf, "steps": local(false, "tr", 3.0)}),
    ));
    v.push(mk(
        "l-timeout-yarim",
        json!({"exchanges": nf, "steps": local(false, "tr", 0.5)}),
    ));
    v.push(mk(
        "l-timeout-30-ready-ikinci-pencerede",
        json!({"exchanges": ex_ready_at(21.0), "steps": local(false, "tr", 30.0)}),
    ));
    v.push(mk(
        "l-timeout-30-ready-ilk-pencerede",
        json!({"steps": local(false, "tr", 30.0)}),
    ));
    v.push(mk(
        "l-desen-mesgul-sonra-biter",
        json!({"pattern": "esc to interrupt", "busy_until": 30.0}),
    ));
    v.push(mk(
        "l-desen-hic-bitmez",
        json!({"pattern": "esc to interrupt", "busy_until": 100000.0, "steps": local(false, "tr", 30.0)}),
    ));
    v.push(mk(
        "l-desen-marker-yok",
        json!({"pattern": "esc", "exchanges": [[10.0, {"user": "u1", "assistant": "marker yok"}]], "steps": local(false, "tr", 30.0)}),
    ));
    v.push(mk(
        "l-sid-yok-snapshot-kesif",
        json!({"find": {"kind": "exact", "procs": [{"name": "alpha", "pid": 111, "cli": "claude", "cwd": "/w/a", "sid": null}]},
               "live_snapshot": true, "discover": "sid-9"}),
    ));
    v.push(mk(
        "l-sid-yok-snapshot-desteklenmiyor",
        json!({"find": {"kind": "exact", "procs": [{"name": "alpha", "pid": 111, "cli": "claude", "cwd": "/w/a", "sid": null}]},
               "live_snapshot": false, "discover": "sid-9"}),
    ));
    v.push(mk(
        "l-sid-yok-kesif-bulamaz",
        json!({"find": {"kind": "exact", "procs": [{"name": "alpha", "pid": 111, "cli": "claude", "cwd": "/w/a", "sid": null}]},
               "live_snapshot": true, "discover": null, "exchanges": nf, "steps": local(false, "tr", 6.0)}),
    ));
    v.push(mk(
        "l-sid-var-snapshot-sorulmaz",
        json!({"live_snapshot": true, "discover": "x"}),
    ));
    v.push(mk(
        "l-okunamaz-art-arda-bes",
        json!({"exchanges": [[4.0, null]]}),
    ));
    v.push(mk(
        "l-kisa-okunamaz-sonra-ready",
        json!({"exchanges": [[4.0, null], [6.0, {"user": "u1", "assistant": READY}]]}),
    ));
    v.push(mk(
        "l-marker-degisen-metin-kararli-olunca",
        json!({"exchanges": [
            [10.0, {"user": "u1", "assistant": "READY FOR HANDOVER a"}],
            [14.0, {"user": "u1", "assistant": "READY FOR HANDOVER b"}]]}),
    ));
    v.push(mk(
        "l-aninda-ready-degisim-yok",
        json!({"exchanges": [[0.0, {"user": "u0", "assistant": "eski"}]], "steps": local(false, "tr", 30.0)}),
    ));
    // aynı cevap ikinci kez: metin değişmez, işaret ilerler
    let same = json!({"user": "u0", "assistant": READY});
    for (id, markers) in [
        ("ilerler", json!([[10.0, "m2"]])),
        ("ayni", json!([])),
        ("kaybolur", json!([[4.0, null]])),
    ] {
        v.push(mk(
            &format!("l-ayni-cevap-isaret-{id}"),
            json!({"baseline": same, "exchanges": [], "marker": "m1", "markers": markers,
                   "steps": local(false, "tr", 30.0)}),
        ));
    }
    v.push(mk(
        "l-bekleme-istisna",
        json!({"exchanges": [[4.0, {"raise": "RuntimeError: okuma bozuk"}]]}),
    ));
    v.push(mk(
        "l-find-istisna",
        json!({"find": {"raise": "OSError: proc"}}),
    ));
    v.push(mk(
        "l-has_conversation-istisna",
        json!({"has_conv": {"claude": {"raise": "ValueError: sag"}}}),
    ));
    v.push(mk(
        "l-tmux-istisna",
        json!({"tmux_backed": {"raise": "OSError: tmux"}}),
    ));
    v.push(mk(
        "l-baseline-istisna",
        json!({"baseline": {"raise": "RuntimeError: jsonl"}}),
    ));
    v.push(mk(
        "l-handover-istisna",
        json!({"handover": [{"raise": "RuntimeError: ho"}]}),
    ));
    v.push(mk(
        "l-ikinci-handover-istisna",
        json!({"exchanges": nf, "handover": [{"ok": true}, {"raise": "RuntimeError: ho2"}]}),
    ));
    v.push(mk(
        "l-stop-istisna",
        json!({"stop": [{"raise": "RuntimeError: kill"}]}),
    ));
    v.push(mk(
        "l-stop-basarisiz-yine-handover-alani",
        json!({"stop": [{"ok": false, "error": "x"}]}),
    ));
    v.push(mk(
        "l-stop-handover-alani-yerinde-guncellenir",
        json!({"stop": [{"handover": false, "ok": true, "z": 1}]}),
    ));
    v.push(mk("l-stop-sozluk-degil", json!({"stop": [[1, 2]]})));
    v.push(mk(
        "l-unicode-ad",
        json!({"find": {"kind": "exact", "procs": [{"name": "üç-ğ", "pid": 7, "cli": "claude", "cwd": "/w/ç", "sid": "s"}]}}),
    ));
    // ---- _ho_stop_fail ----
    for code in [
        "handover_failed",
        "handover_timeout",
        "handover_unreadable",
        "ambiguous_sessions",
    ] {
        v.push(mk(
            &format!("fail-{code}"),
            json!({"steps": [
                {"op": "fail", "lang": "tr", "why": "", "code": code},
                {"op": "fail", "lang": "en", "why": "", "code": code},
                {"op": "fail", "lang": "tr", "why": "neden (x)", "code": code},
                {"op": "fail", "lang": "en", "why": "boom", "code": code},
                {"op": "fail", "lang": "fr", "why": "", "code": code}]}),
        ));
    }
    // ---- uzak ----
    v.push(mk("m-basari", json!({"steps": remote("tr", 900.0)})));
    v.push(mk("m-basari-en", json!({"steps": remote("en", 900.0)})));
    v.push(mk(
        "m-bayat-sonra-taze",
        json!({"remote": {"running_row": [[false, null], [false, null], [true, row()]]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-bayat-surekli-okunamaz",
        json!({"remote": {"running_row": [[false, null]]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-bayat-surekli-okunamaz-en",
        json!({"remote": {"running_row": [[false, null]]}, "steps": remote("en", 900.0)}),
    ));
    v.push(mk(
        "m-bayat-adas-belirsiz",
        json!({"remote": {"running_row": [[false, null]], "rows": [ambig]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-bayat-adas-belirsiz-en",
        json!({"remote": {"running_row": [[false, null]], "rows": [ambig]}, "steps": remote("en", 900.0)}),
    ));
    v.push(mk(
        "m-bayat-calismayan-adas-sayilmaz",
        json!({"remote": {"running_row": [[false, null]],
               "rows": [[row(), {"name": "alpha", "cli": "claude", "running": false}, {"name": "alpha", "running": 0}]]},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-bayat-satirlar-sonra-adas",
        json!({"remote": {"running_row": [[false, null]], "rows": [null, [row()], ambig]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-satir-yok-duz-durdurma",
        json!({"remote": {"running_row": [[true, null]]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-konusmasiz",
        json!({"remote": {"running_row": [[true, {"name": "alpha", "cli": "shell", "running": true}]]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-cli-yok-varsayilan",
        json!({"remote": {"running_row": [[true, {"name": "alpha", "running": true}]]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-cli-bos-varsayilan",
        json!({"remote": {"running_row": [[true, {"name": "alpha", "cli": "", "running": true}]]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-cli-sayi",
        json!({"remote": {"running_row": [[true, {"name": "alpha", "cli": 5, "running": true}]]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-baseline-yok",
        json!({"baseline": null, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-handover-hata",
        json!({"remote": {"proxy": {"/api/handover": [{"ok": false, "error": "cevrimdisi"}], "/api/stop": [{"ok": true}]}},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-handover-hata-metinsiz-en",
        json!({"remote": {"proxy": {"/api/handover": [{"ok": false}], "/api/stop": [{"ok": true}]}}, "steps": remote("en", 900.0)}),
    ));
    v.push(mk(
        "m-reask-ikinci-basari",
        json!({"remote": {"wait": [null, READY]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-reask-sirasinda-ikinci-adas",
        json!({"remote": {"wait": [null], "running_row": [[true, row()], [false, null]], "rows": [ambig]},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-reask-sirasinda-okunamaz",
        json!({"remote": {"wait": [null], "running_row": [[true, row()], [false, null]], "rows": [null]},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-reask-handover-hata",
        json!({"remote": {"wait": [null],
               "proxy": {"/api/handover": [{"ok": true}, {"ok": false, "error": "x"}], "/api/stop": [{"ok": true}]}},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-iki-bekleme-de-bos",
        json!({"remote": {"wait": [null]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-stop-oncesi-okunamaz",
        json!({"remote": {"running_row": [[true, row()], [false, null]], "rows": [null]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-stop-oncesi-adas",
        json!({"remote": {"running_row": [[true, row()], [false, null]], "rows": [ambig]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-stop-oncesi-adas-en",
        json!({"remote": {"running_row": [[true, row()], [false, null]], "rows": [ambig]}, "steps": remote("en", 900.0)}),
    ));
    v.push(mk(
        "m-stop-basarisiz",
        json!({"remote": {"proxy": {"/api/handover": [{"ok": true}], "/api/stop": [{"ok": false, "error": "x"}]}},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-stop-sozluk-degil",
        json!({"remote": {"proxy": {"/api/handover": [{"ok": true}], "/api/stop": [[1]]}}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-stop-handover-alani-guncellenir",
        json!({"remote": {"proxy": {"/api/handover": [{"ok": true}], "/api/stop": [{"handover": 0, "ok": true}]}},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-timeout-30-iki-bekleme",
        json!({"remote": {"wait": [null, null]}, "steps": remote("tr", 30.0)}),
    ));
    v.push(mk(
        "m-timeout-3",
        json!({"remote": {"wait": [null, READY]}, "steps": remote("tr", 3.0)}),
    ));
    v.push(mk(
        "m-uzun-bekleme-sonrasi-yeniden-yoklama",
        json!({"remote": {"wait_advance": 100.0, "running_row": [[true, row()], [false, null], [true, row()]]},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-satir-istisna",
        json!({"remote": {"running_row": [{"raise": "RuntimeError: host"}]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-satirlar-istisna-bayatken",
        json!({"remote": {"running_row": [[false, null]], "rows": [{"raise": "RuntimeError: rows"}]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-baseline-istisna",
        json!({"baseline": {"raise": "RuntimeError: fetch"}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-handover-istisna",
        json!({"remote": {"proxy": {"/api/handover": [{"raise": "OSError: ag"}], "/api/stop": [{"ok": true}]}},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-bekleme-istisna",
        json!({"remote": {"wait": [{"raise": "RuntimeError: bekle"}]}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-stop-istisna",
        json!({"remote": {"proxy": {"/api/handover": [{"ok": true}], "/api/stop": [{"raise": "OSError: kes"}]}},
               "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-has_conversation-istisna",
        json!({"has_conv": {"claude": {"raise": "ValueError: sag"}}, "steps": remote("tr", 900.0)}),
    ));
    v.push(mk(
        "m-satir-op-taze",
        json!({"steps": [{"op": "row", "host": "node_b", "name": "alpha"}]}),
    ));
    v.push(mk(
        "m-satir-op-bayat-sonra-taze-sleep-dizisi",
        json!({"remote": {"running_row": [[false, null], [false, null], [false, null], [true, null]]},
               "steps": [{"op": "row", "host": "node_b", "name": "alpha"}]}),
    ));
    v.push(mk(
        "m-satir-op-adas",
        json!({"remote": {"running_row": [[false, null]], "rows": [ambig]},
               "steps": [{"op": "row", "host": "node_b", "name": "alpha"}]}),
    ));
    v.push(mk(
        "m-satir-op-sureklibayat-bir-saniyelik-son-uyku",
        json!({"remote": {"running_row": [[false, null]]},
               "steps": [{"op": "advance", "secs": 0.5}, {"op": "row", "host": "node_b", "name": "alpha"}]}),
    ));
    // ---- iş tablosu ----
    v.push(mk(
        "j-ad-yok",
        json!({"steps": [begin("local", "", false, Value::Null), st("local", "")]}),
    ));
    v.push(mk(
        "j-yerel-basari",
        json!({"steps": [begin("local", "alpha", false, json!("p1")), st("local", "alpha"), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-kimliksiz-basari",
        json!({"steps": [begin("local", "alpha", false, Value::Null), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-ikinci-istek-already",
        json!({"steps": [begin("local", "alpha", false, json!("p1")), begin("local", "alpha", true, json!("p2")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-bitince-yeniden-baslar",
        json!({"steps": [begin("local", "alpha", false, Value::Null), run(), begin("local", "alpha", false, json!("p3")), st("local", "alpha"), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-temizlik-sinirda-kalir-sonra-silinir",
        json!({"steps": [begin("local", "alpha", false, Value::Null), run(),
                         {"op": "advance", "secs": 3600.0}, begin("local", "beta", false, Value::Null),
                         st("local", "alpha"),
                         {"op": "advance", "secs": 0.5}, begin("local", "gamma", false, Value::Null),
                         st("local", "alpha"), st("local", "beta")]}),
    ));
    v.push(mk(
        "j-bekleyen-is-temizlenmez",
        json!({"steps": [begin("local", "alpha", false, Value::Null), {"op": "advance", "secs": 5000.0},
                         begin("local", "beta", false, Value::Null), st("local", "alpha"), st("local", "beta"),
                         begin("local", "alpha", false, Value::Null)]}),
    ));
    v.push(mk(
        "j-durum-yok",
        json!({"steps": [st("local", "alpha"), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-farkli-host-ayni-ad-ayri-is",
        json!({"steps": [begin("local", "alpha", false, Value::Null), begin("node_b", "alpha", false, Value::Null),
                         st("local", "alpha"), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-exact-human-stop-atlanir",
        json!({"human_stop": {"ok": true, "result": ["motor"]},
               "steps": [begin("local", "alpha", true, Value::Null), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-human-stop-sonucu-dogrudan",
        json!({"human_stop": {"ok": true, "result": ["motor"]},
               "steps": [begin("local", "alpha", false, json!("p1")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-human-stop-hata-sonucu-dogrudan",
        json!({"human_stop": {"ok": false, "error": "motor reddetti", "code": "x"},
               "steps": [begin("local", "alpha", false, json!("p1")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-human-stop-none-devir-yolu",
        json!({"steps": [begin("local", "alpha", false, Value::Null), run()]}),
    ));
    v.push(mk(
        "j-devir-uygulanamaz-duz-stop",
        json!({"find": {"kind": "none", "procs": []}, "stop": [{"ok": false, "error": "not_running"}],
               "steps": [begin("local", "alpha", false, json!("p1")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-devir-uygulanamaz-duz-stop-basari",
        json!({"find": {"kind": "none", "procs": []}, "stop": [{"ok": true, "result": ["killed"]}],
               "steps": [begin("local", "alpha", false, json!("p1")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-exact-duz-stop-exact",
        json!({"find": {"kind": "unique_base", "procs": [{"name": "alpha1", "pid": 5, "cli": "claude", "cwd": "/w", "sid": "s"}]},
               "stop": [{"ok": false, "error": "no_exact_match"}],
               "steps": [begin("local", "alpha", true, Value::Null), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-istisna-human-stop",
        json!({"human_stop": {"raise": "RuntimeError: motor"},
               "steps": [begin("local", "alpha", false, json!("p1")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-istisna-devir-yolunda",
        json!({"find": {"raise": "OSError: tara"},
               "steps": [begin("local", "alpha", false, Value::Null), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-istisna-duz-stop",
        json!({"find": {"kind": "none", "procs": []}, "stop": [{"raise": "RuntimeError: kes"}],
               "steps": [begin("local", "alpha", false, Value::Null), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-sonuc-sozluk-degil",
        json!({"find": {"kind": "none", "procs": []}, "stop": [[1]],
               "steps": [begin("local", "alpha", false, json!("p1")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-sonuc-null",
        json!({"find": {"kind": "none", "procs": []}, "stop": [null],
               "steps": [begin("local", "alpha", false, json!("p1")), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-zaman-asimi-sonucu-en",
        json!({"exchanges": nf,
               "steps": [{"op": "begin", "host": "local", "name": "alpha", "lang": "en", "exact": false, "principal": "p1"},
                         run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-zaman-asimi-sonucu-tr",
        json!({"exchanges": nf, "steps": [begin("local", "alpha", false, Value::Null), run(), st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-kayitsiz-is-yine-olay-yayar",
        json!({"steps": [{"op": "run_direct", "host": "local", "name": "alpha", "lang": "tr", "exact": false, "principal": "p9"},
                         st("local", "alpha")]}),
    ));
    v.push(mk(
        "j-kayitsiz-is-hata-olay-yok",
        json!({"handover": [{"ok": false}], "steps": [{"op": "run_direct", "host": "local", "name": "alpha", "lang": "tr", "exact": false}]}),
    ));
    v.push(mk(
        "j-uzak-basari",
        json!({"steps": [begin("node_b", "alpha", false, json!("p1")), st("node_b", "alpha"), run(), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-uzak-exact-bayragi-devri-engellemez",
        json!({"steps": [begin("node_b", "alpha", true, Value::Null), run(), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-uzak-devir-uygulanamaz-tam-adla-duz-stop",
        json!({"remote": {"running_row": [[true, null]],
               "proxy": {"/api/handover": [{"ok": true}], "/api/stop": [{"ok": true, "result": ["killed"]}]}},
               "steps": [begin("node_b", "alpha", false, json!("p1")), run(), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-uzak-belirsiz",
        json!({"remote": {"running_row": [[false, null]], "rows": [ambig]},
               "steps": [begin("node_b", "alpha", false, json!("p1")), run(), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-uzak-istisna",
        json!({"remote": {"proxy": {"/api/handover": [{"raise": "OSError: ag"}], "/api/stop": [{"ok": true}]}},
               "steps": [begin("node_b", "alpha", false, json!("p1")), run(), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-uzak-stop-sonucu-sozluk-degil",
        json!({"remote": {"proxy": {"/api/handover": [{"ok": true}], "/api/stop": [[1]]}},
               "steps": [begin("node_b", "alpha", false, Value::Null), run(), st("node_b", "alpha")]}),
    ));
    v.push(mk(
        "j-iki-is-sirayla",
        json!({"steps": [begin("local", "alpha", false, json!("p1")), begin("node_b", "beta", false, json!("p2")),
                         run(), run(), st("local", "alpha"), st("node_b", "beta")]}),
    ));
    v
}

#[test]
fn ho_stop_matches_python() {
    let all = vectors();
    assert!(all.len() >= 100, "en az 100 vektör ({})", all.len());
    let mut bad = Vec::new();
    for (tag, spec) in &all {
        let want = oracle(spec);
        let got = rust_side(spec);
        if got.to_compact() != want.to_compact() {
            bad.push(format!(
                "{tag}:\n  rust   {}\n  python {}",
                got.to_compact(),
                want.to_compact()
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı (toplam {}):\n{}",
        bad.len(),
        all.len(),
        bad.join("\n")
    );
}

/// Parite gerçekten bir şey sınıyor mu: birkaç vektörün Python çıktısı beklenen biçimde (yanlış/boş kehanet koruması).
#[test]
fn oracle_sanity() {
    let by = |tag: &str| {
        let (_, s) = vectors().into_iter().find(|(t, _)| t == tag).unwrap();
        oracle(&s)
    };
    let ok = by("l-basari-devirli");
    let r = &ok.get("out").unwrap();
    let Json::Array(a) = r else { panic!() };
    assert_eq!(a[0].get("ok"), Some(&Json::Bool(true)));
    assert_eq!(a[0].get("handover"), Some(&Json::Bool(true)));
    let Some(Json::Array(log)) = ok.get("log") else {
        panic!()
    };
    assert!(log
        .iter()
        .any(|l| l.as_str() == Some("diag|ho_stop_ready|name=alpha")));
    let amb = by("m-bayat-adas-belirsiz");
    let Some(Json::Array(o)) = amb.get("out") else {
        panic!()
    };
    assert_eq!(
        o[0].get("code").and_then(Json::as_str),
        Some("ambiguous_sessions")
    );
    assert_eq!(o[0].get("suggest"), None);
    let to = by("l-iki-bekleme-de-zaman-asimi");
    let Some(Json::Array(o)) = to.get("out") else {
        panic!()
    };
    assert_eq!(o[0].get("suggest").and_then(Json::as_str), Some("force"));
    assert_eq!(to.get("t"), Some(&Json::Float(900.0)));
}
