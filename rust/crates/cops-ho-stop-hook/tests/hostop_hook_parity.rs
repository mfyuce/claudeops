//! B15 paritesi: `fixtures/hostop_hook_golden.json` (`parity/hostop_hook_golden.py`: Python `web.py` GERÇEK `do_POST` `/api/stop` `ho:true` +
//! `do_GET` `/api/stop/status`, oracle = main) ile Rust [`HoStopHook`] AYNI adım dizisinde bayt bayt eşit: durum kodu + gövde, iş parçacığı çağrı
//! günlüğü, port çağrı günlüğü (sırayla), `_HO_STOP_JOBS` tablosu (anahtar sırası dahil), kuyrukta kalan iş sayısı ve son sanal saat.
//! `{"defer": true}` adımlarda Python kolu çalıştırılmaz: Rust `None` döner ve HİÇBİR yan etki (günlük, iş) olmaz.
//! Dış dünya sahte (`HoStopIo` + `HoSpawn`, sanal saat); gerçek `cops_turns::wait_for_reply` / `ho_stop::*` çalışır. Gerçek süreç/tmux/ağ YOK.
use cops_ep_session::ho_stop::{
    wait_local_via_turns, HoProc, HoSpawn, HoStopIo, HoStopJob, HoStopJobs, Kind, PyExc, R,
};
use cops_ho_stop_hook::{HoStopHook, NeverDefer};
use cops_providers::LiveSnapshot;
use cops_state::{pycompat, Json};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

const FIXTURE: &str = include_str!("../fixtures/hostop_hook_golden.json");
const LEGACY: &str = "<legacy>";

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

/// `json.dumps(x, sort_keys=True, ensure_ascii=False)` anahtar sırası.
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

#[derive(Default)]
struct State {
    log: Vec<String>,
    t: f64,
    waiting: bool,
    cnt: HashMap<String, usize>,
    queue: VecDeque<HoStopJob>,
}

/// Sahte dış dünya (`Send + Sync`: kanca `Arc<dyn HoStopIo + Send + Sync>` ister).
struct Fake {
    spec: Value,
    st: Mutex<State>,
}

impl Fake {
    fn new(spec: Value) -> Fake {
        Fake {
            spec,
            st: Mutex::new(State::default()),
        }
    }
    fn l(&self, s: impl Into<String>) {
        self.st.lock().unwrap().log.push(s.into());
    }
    fn t(&self) -> f64 {
        self.st.lock().unwrap().t
    }
    fn add_t(&self, d: f64) {
        self.st.lock().unwrap().t += d;
    }
    fn waiting(&self) -> bool {
        self.st.lock().unwrap().waiting
    }
    fn set_waiting(&self, w: bool) {
        self.st.lock().unwrap().waiting = w;
    }
    fn nxt(&self, key: &str, lst: &Value) -> Value {
        let lst = lst.as_array().unwrap();
        let mut s = self.st.lock().unwrap();
        let i = s.cnt.entry(key.to_string()).or_insert(0);
        let v = lst[(*i).min(lst.len() - 1)].clone();
        *i += 1;
        v
    }
    fn remote(&self) -> &Value {
        &self.spec["remote"]
    }
}

struct Spawn(Arc<Fake>);

impl HoSpawn for Spawn {
    fn spawn(&self, job: &HoStopJob) {
        self.0.l(format!(
            "thread|ho-stop-{}|{}|{}|{}|{}|exact={}|principal={}|daemon=True",
            job.name,
            job.key,
            job.host,
            job.name,
            job.lang,
            pyb(job.exact),
            pyopt(&job.principal.as_deref())
        ));
        self.0.st.lock().unwrap().queue.push_back(job.clone());
    }
}

impl HoStopIo for Fake {
    fn monotonic(&self) -> f64 {
        5000.0 + self.t()
    }
    fn wall(&self) -> f64 {
        1700000000.0 + self.t()
    }
    fn sleep(&self, secs: f64) {
        if !self.waiting() {
            self.l(format!("sleep|{}", g(secs)));
        }
        self.add_t(secs);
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
        if !self.waiting() {
            self.l(format!("last_exchange|{}|{}", p.cwd, pyopt(&sid)));
            let v = val(base)?;
            return Ok(if v.is_null() { None } else { Some(jv(&v)) });
        }
        let mut cur = base.clone();
        for e in self.spec["exchanges"].as_array().unwrap() {
            if e[0].as_f64().unwrap() <= self.t() {
                cur = e[1].clone();
            }
        }
        let v = val(&cur)?;
        Ok(if v.is_null() { None } else { Some(jv(&v)) })
    }
    fn reply_marker(&self, p: &HoProc, sid: Option<&str>) -> R<Option<String>> {
        if !self.waiting() {
            self.l(format!("reply_marker|{}|{}", p.cwd, pyopt(&sid)));
        }
        let mut cur = &self.spec["marker"];
        if self.waiting() {
            for e in self.spec["markers"].as_array().into_iter().flatten() {
                if e[0].as_f64().unwrap() <= self.t() {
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
        Ok(self.t() < self.spec["busy_until"].as_f64().unwrap())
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
        self.set_waiting(true);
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
        self.set_waiting(false);
        let r = r?;
        self.l(format!(
            "wait_done|{}|{}|t={:.3}",
            p.name,
            r.as_ref()
                .map_or("None".to_string(), |s| pycompat::repr_str(s)),
            self.t()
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
        self.add_t(adv);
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

/// Python'un çıktısı ile aynı biçim: `{"status", "body"}` / `{"defer": true}`.
fn reply_json(status: u16, body: &Json) -> Json {
    let mut m = cops_state::Map::new();
    m.insert("status".into(), Json::Int(i64::from(status)));
    m.insert("body".into(), body.clone());
    Json::Object(m)
}

fn canon(j: &Json) -> String {
    j.to_compact()
}

fn run_scenario(sc: &Value) -> Vec<String> {
    let label = sc["label"].as_str().unwrap();
    let fake = Arc::new(Fake::new(sc["spec"].clone()));
    let jobs = Arc::new(HoStopJobs::new());
    let hook = HoStopHook::with_spawn(
        jobs.clone(),
        fake.clone(),
        Arc::new(Spawn(fake.clone())),
        Arc::new(NeverDefer),
        Arc::new(AtomicBool::new(false)),
    );
    let mut out: Vec<Json> = Vec::new();
    for s in sc["steps"].as_array().unwrap() {
        match s["op"].as_str().unwrap() {
            "post" => {
                let body = jv(&s["body"]);
                let before = fake.st.lock().unwrap().log.len();
                let r = hook.post_stop(&body, Some(LEGACY));
                if s.get("defer").and_then(Value::as_bool) == Some(true) {
                    assert!(r.is_none(), "{label}: defer beklenirken cevaplandı: {s}");
                    assert_eq!(
                        fake.st.lock().unwrap().log.len(),
                        before,
                        "{label}: defer adımı yan etki yaptı"
                    );
                    out.push(jv(&json!({"defer": true})));
                } else {
                    let r = r.unwrap_or_else(|| panic!("{label}: kanca cevaplamadı: {s}"));
                    out.push(reply_json(r.status, &r.body));
                }
            }
            "get" => {
                let q = s["query"].as_str().unwrap_or("");
                let r = hook.get_status(q);
                out.push(reply_json(r.status, &r.body));
            }
            "run" => {
                let job = fake
                    .st
                    .lock()
                    .unwrap()
                    .queue
                    .pop_front()
                    .expect("kuyruk boş");
                jobs.run(&*fake, &job);
                out.push(Json::Null);
            }
            "advance" => {
                fake.add_t(s["secs"].as_f64().unwrap());
                out.push(Json::Null);
            }
            other => panic!("bilinmeyen op {other}"),
        }
    }
    let exp = &sc["expect"];
    let mut diffs = Vec::new();
    // adım çıktıları
    for (i, (got, want)) in out
        .iter()
        .zip(exp["out"].as_array().unwrap().iter())
        .enumerate()
    {
        let (gs, ws) = (canon(got), canon(&jv(want)));
        if gs != ws {
            diffs.push(format!("{label}: adım {i}: rust={gs} python={ws}"));
        }
    }
    // port günlüğü
    let got_log = fake.st.lock().unwrap().log.clone();
    let want_log: Vec<String> = exp["log"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    if got_log != want_log {
        diffs.push(format!(
            "{label}: günlük farklı\n rust  ={got_log:#?}\n python={want_log:#?}"
        ));
    }
    // iş tablosu
    let (gj, wj) = (canon(&jobs.dump()), canon(&jv(&exp["jobs"])));
    if gj != wj {
        diffs.push(format!("{label}: jobs rust={gj} python={wj}"));
    }
    let q = fake.st.lock().unwrap().queue.len();
    if q as u64 != exp["queued"].as_u64().unwrap() {
        diffs.push(format!("{label}: kuyruk rust={q} python={}", exp["queued"]));
    }
    if (fake.t() - exp["t"].as_f64().unwrap()).abs() > 1e-9 {
        diffs.push(format!(
            "{label}: son sanal saat rust={} python={}",
            fake.t(),
            exp["t"]
        ));
    }
    diffs
}

#[test]
fn http_parity_with_python_handler() {
    let fx: Value = serde_json::from_str(FIXTURE).unwrap();
    let scenarios = fx["scenarios"].as_array().unwrap();
    assert!(scenarios.len() >= 20, "senaryo sayısı beklenenden az");
    let mut all = Vec::new();
    let mut steps = 0;
    for sc in scenarios {
        steps += sc["steps"].as_array().unwrap().len();
        all.extend(run_scenario(sc));
    }
    assert!(all.is_empty(), "{} fark:\n{}", all.len(), all.join("\n"));
    eprintln!(
        "hostop_hook parite: {} senaryo, {steps} adım",
        scenarios.len()
    );
}
