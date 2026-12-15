//! D8 bütünleşik: GERÇEK `Http` + GERÇEK `Tick` + GERÇEK `RunnerOps` (`impl HttpRun for RunnerOps`: `Runner::run_job` manual=true, gerçek
//! `/bin/sh -c _DETACH_SH` + `setsid`, `Runner::self_verify`, `evren_quota_view`) SAHTE ikili (`parity/fake_cli.py`) ile. GERÇEK model/ağ
//! ÇALIŞMAZ, `pkill` yok, yalnız kendi süreç grubumuz; test kendi çocuğunu bekler. Ayrıca `pid_tree` (gerçek `/proc`) ve yol kaçışı.
#![allow(clippy::field_reassign_with_default)]
mod common;
use common::{reset, world, Lay, SERIAL};
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::gitrun::{Exec, RealExec};
use cops_review_run::http::{pid_tree, read_io, Http, HttpCfg, HttpHost, ReadOut, Reviewer};
use cops_review_run::runner::Runner;
use cops_review_run::side::{Side, SideHost, VerdictReader};
use cops_review_run::tick::{RunnerOps, Tick, TickCfg, TickHost};
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REP: &str = "## R-1 | P2 | a.py:3 | Başlık\nGövde metni var.\n";

struct Host {
    root: String,
    exec: RealExec,
    events: Mutex<Vec<String>>,
}

impl TickHost for Host {
    fn log_event(&self, _root: &str, event: &str, _fields: Vec<(String, Json)>) {
        self.events.lock().unwrap().push(event.to_string());
    }
    fn now(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
    }
    fn project_cwd(&self, name: &str) -> String {
        format!("{}/proj/{name}", self.root)
    }
    fn remote_host(&self, _p: &str) -> String {
        String::new()
    }
    fn remote_choice(&self, _n: &str) -> Option<(String, String)> {
        None
    }
    fn remote_ready(&self, _p: &str) -> (bool, String) {
        (true, String::new())
    }
    fn local_owned_names(&self) -> Vec<String> {
        vec![]
    }
    fn available_models(&self) -> (Vec<String>, Vec<String>) {
        (vec![], vec!["glm-5.3".into()])
    }
    fn claude_catalog(&self) -> Map {
        Map::new()
    }
    fn quota_blocking(&self) -> bool {
        false
    }
    fn usage_provider(&self, _n: &str, _now: f64) -> Result<Option<Json>, String> {
        Ok(None)
    }
    fn exec(&self) -> &dyn Exec {
        &self.exec
    }
}

struct SideH {
    exec: RealExec,
}

impl SideHost for SideH {
    fn log_event(&self, _root: &str, _event: &str, _fields: Vec<(String, Json)>) {}
    fn notify_phone(&self, _t: &str, _title: Option<&str>) -> Result<bool, String> {
        Ok(false)
    }
    fn verdict_reader(&self) -> Option<&dyn VerdictReader> {
        None
    }
    fn remote_projects(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }
    fn export_local(
        &self,
        _p: &str,
        _f: &str,
        _n: f64,
        _b: &str,
        _s: &[&str],
    ) -> Result<Json, String> {
        Err("export kapalı".into())
    }
    fn mask_chat(&self, _t: &str) -> Option<String> {
        None
    }
    fn exec(&self) -> &dyn Exec {
        &self.exec
    }
}

struct HHost {
    store: Arc<ReviewStore>,
    tick: Arc<Tick>,
    ops: Arc<RunnerOps>,
    cfg: Mutex<HttpCfg>,
}

impl HttpHost for HHost {
    fn steward_ids(&self) -> Vec<String> {
        vec!["default".into(), "rev".into()]
    }
    fn reviewer_ids(&self) -> Vec<String> {
        vec!["rev".into()]
    }
    fn role(&self, sid: &str) -> String {
        if sid == "rev" { "reviewer" } else { "steward" }.into()
    }
    fn reviewer(&self, _sid: &str) -> Option<Reviewer> {
        Some(Reviewer {
            cfg: self.cfg.lock().unwrap().clone(),
            store: self.store.clone(),
            tick: self.tick.clone(),
            run: self.ops.clone(),
            http_run: self.ops.clone(),
        })
    }
    fn remote_where_rows(&self) -> Json {
        Json::Array(vec![])
    }
    fn ext_status(&self) -> Json {
        Json::object()
    }
    fn lenses(&self) -> Vec<String> {
        vec!["dry".into()]
    }
    fn manual_export_needed(&self, _sid: &str) -> Json {
        Json::Array(vec![])
    }
    fn remote_block_reason(&self, _p: &str) -> String {
        String::new()
    }
    fn owned(&self, _p: &str) -> bool {
        false
    }
    fn project_host(&self, _p: &str) -> String {
        String::new()
    }
    fn remote_denied(&self, _p: &str, _h: &str) -> Option<Json> {
        None
    }
}

fn setup(
    slots: &str,
    verify_self: bool,
    fake: &Value,
) -> (tempfile::TempDir, Lay, Http, Arc<HHost>) {
    let t = tempfile::tempdir().unwrap();
    let l = Lay {
        d: t.path().to_path_buf(),
    };
    reset(&l, fake);
    std::fs::create_dir_all(l.d.join("proj/alpha")).unwrap();
    let w = world(&l, &[], 0.5, None, None);
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(
        docs.clone(),
        ReviewPaths::for_sid(&l.state(), "rev").unwrap(),
    ));
    let runner = Runner::new(w.env.clone(), store.clone(), "rev");
    let ops = Arc::new(RunnerOps::new(runner));
    let side = Arc::new(Side::new(
        store.clone(),
        docs,
        Arc::new(SideH {
            exec: RealExec::from_process_env(),
        }),
    ));
    let host = Arc::new(Host {
        root: l.d.to_string_lossy().into_owned(),
        exec: RealExec::from_process_env(),
        events: Mutex::new(Vec::new()),
    });
    let tick = Arc::new(Tick::new(store.clone(), host, ops.clone(), side));
    let mut tc = TickCfg::default();
    tc.sid = "rev".into();
    tc.enabled = true;
    tc.run.review_slots = slots.to_string();
    let cfg = HttpCfg {
        tick: tc,
        role: "reviewer".into(),
        auto_verify: false,
        verify_mode: if verify_self { "self" } else { "session" }.into(),
        timeout_minutes: Json::Int(45),
        min_gap_minutes: Json::Int(0),
    };
    let hh = Arc::new(HHost {
        store,
        tick,
        ops,
        cfg: Mutex::new(cfg),
    });
    (t, l, Http::new(hh.clone()), hh)
}

fn q(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut v = vec![("steward".to_string(), "rev".to_string())];
    v.extend(extra.iter().map(|(a, b)| (a.to_string(), b.to_string())));
    v
}

fn jv(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

fn post(http: &Http, path: &str, body: Value) -> Value {
    let r = http
        .post(path, &Json::parse(&body.to_string()).unwrap(), &q(&[]))
        .expect("Rust yanıtlamalıydı");
    jv(&r)
}

fn get(http: &Http, path: &str, extra: &[(&str, &str)]) -> Value {
    jv(&http.get(path, &q(extra)).expect("Rust yanıtlamalıydı"))
}

fn join_all(hh: &HHost) {
    for h in hh.ops.take_handles() {
        h.join().expect("iş parçacığı çöktü");
    }
}

fn wait_for(f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(f(), "beklenen durum gelmedi");
}

const P: &str = "/api/steward/review/";

#[test]
fn manual_run_to_done_then_state_live_chat_runs() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fake = json!({"ucli": {"stdout": json!({"answer": REP}).to_string()}});
    let (_t, _l, http, hh) = setup("", false, &fake);
    let r = post(
        &http,
        &format!("{P}run"),
        json!({"project": "alpha", "mode": "evren", "model": "glm-5.3"}),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["key"], "alpha|evren/glm-5.3");
    let file = r["file"].as_str().unwrap().to_string();
    assert!(file.ends_with(".md"), "{file}");
    join_all(&hh);
    let st = get(&http, &format!("{P}state"), &[]);
    assert_eq!(st["running"], json!([]), "{st}");
    assert_eq!(st["targets"][0]["key"], "evren/glm-5.3");
    let runs = get(&http, &format!("{P}runs"), &[]);
    let rows = runs["runs"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{runs}");
    assert_eq!(rows[0]["status"], "done");
    assert_eq!(rows[0]["running"], false);
    assert_eq!(rows[0]["sid"], "rev");
    let live = get(
        &http,
        &format!("{P}live"),
        &[("project", "alpha"), ("target", "evren/glm-5.3")],
    );
    assert_eq!(live["ok"], true);
    assert_eq!(live["exists"], true, "{live}");
    assert_eq!(live["running"], false);
    assert_eq!(live["status"], "done");
    assert!(!live["events"].as_array().unwrap().is_empty(), "{live}");
    let io = rows[0]["io"].as_str().unwrap();
    let chat = get(&http, &format!("{P}chat"), &[("path", io)]);
    assert_eq!(chat["ok"], true, "{chat}");
    assert_eq!(chat["supported"], true);
    assert_eq!(chat["status"], "done");
    assert!(chat["total"].as_i64().unwrap() >= 1, "{chat}");
}

#[test]
fn cancel_stops_a_running_job_and_busy_is_reported() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let fake = json!({"ucli": {"sleep": 30.0, "stdout": json!({"answer": REP}).to_string()}});
    let (_t, l, http, hh) = setup("evren=1", false, &fake);
    let r = post(
        &http,
        &format!("{P}run"),
        json!({"project": "alpha", "mode": "evren", "model": "glm-5.3"}),
    );
    assert_eq!(r["ok"], true, "{r}");
    wait_for(|| l.bin().join("started").exists());
    let st = get(&http, &format!("{P}state"), &[]);
    assert_eq!(st["running"], json!(["alpha|evren/glm-5.3"]), "{st}");
    assert_eq!(
        st["slots"]["evren"]["running"],
        json!(["alpha|evren/glm-5.3"]),
        "{st}"
    );
    // aynı proje: ikinci başlatma meşgul
    let b = post(
        &http,
        &format!("{P}run"),
        json!({"project": "alpha", "mode": "evren", "model": "glm-5.3"}),
    );
    assert_eq!(
        (b["ok"].clone(), b["busy"].clone()),
        (json!(false), json!(true)),
        "{b}"
    );
    let c = post(&http, &format!("{P}cancel"), json!({"project": "alpha"}));
    assert_eq!(c, json!({"ok": true, "cancelled": ["alpha|evren/glm-5.3"]}));
    join_all(&hh);
    let st = get(&http, &format!("{P}state"), &[]);
    assert_eq!(st["running"], json!([]), "{st}");
    let runs = get(&http, &format!("{P}runs"), &[]);
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1, "{runs}");
    assert_ne!(runs["runs"][0]["status"], "running");
}

#[test]
fn single_job_mode_is_busy_for_other_projects() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let fake = json!({"ucli": {"sleep": 30.0, "stdout": json!({"answer": REP}).to_string()}});
    let (_t, l, http, hh) = setup("", false, &fake);
    std::fs::create_dir_all(l.d.join("proj/beta")).unwrap();
    let r = post(
        &http,
        &format!("{P}run"),
        json!({"project": "alpha", "mode": "evren", "model": "glm-5.3"}),
    );
    assert_eq!(r["ok"], true, "{r}");
    wait_for(|| l.bin().join("started").exists());
    let b = post(
        &http,
        &format!("{P}run"),
        json!({"project": "beta", "mode": "evren", "model": "glm-5.3"}),
    );
    assert_eq!(b["busy"], true, "{b}");
    assert_eq!(b["error"], "another review is running");
    post(&http, &format!("{P}cancel"), json!({}));
    join_all(&hh);
}

#[test]
fn claude_run_is_refused_without_an_open_slot() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (_t, _l, http, hh) = setup("evren=1", false, &json!({}));
    {
        let mut c = hh.cfg.lock().unwrap();
        c.tick.run.review.review_claude_models = "claude-sonnet-5-5".into();
    }
    let r = post(
        &http,
        &format!("{P}run"),
        json!({"project": "alpha", "mode": "claude", "model": "claude-sonnet-5-5"}),
    );
    assert_eq!(
        r,
        json!({"ok": false, "error": "claude is disabled (0 slots)"})
    );
}

#[test]
fn self_verify_runs_through_the_real_runner() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let verdict = "STEWARD-REVIEW-VERDICT: f1 verified gercek kusur\n";
    let fake = json!({"claude": {"stdout": verdict}});
    let (_t, l, http, hh) = setup("", true, &fake);
    let root = ReviewPaths::for_sid(&l.state(), "rev").unwrap().root;
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("findings.json"),
        json!({"f1": {"project": "alpha", "state": "new", "severity": "P2", "review_file": "alpha/x.md", "ref": "R-1", "title": "t", "body": "b"}}).to_string(),
    )
    .unwrap();
    let r = post(&http, &format!("{P}verify"), json!({"project": "alpha"}));
    assert_eq!(
        r,
        json!({"ok": true, "project": "alpha", "session": "self", "findings": ["f1"]})
    );
    join_all(&hh);
    let f: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("findings.json")).unwrap())
            .unwrap();
    assert_eq!(f["f1"]["state"], "verified", "{f}");
    // aynı bulgu artık `new` değil: yeniden doğrulama adayı yok
    let again = post(&http, &format!("{P}verify"), json!({"project": "alpha"}));
    assert_eq!(again["ok"], false);
    // oturum kipinde istek Python'a (C8'e dek)
    hh.cfg.lock().unwrap().verify_mode = "session".into();
    std::fs::write(
        root.join("findings.json"),
        json!({"f2": {"project": "alpha", "state": "new"}}).to_string(),
    )
    .unwrap();
    assert!(http
        .post(
            &format!("{P}verify"),
            &Json::parse(r#"{"project": "alpha"}"#).unwrap(),
            &q(&[])
        )
        .is_none());
}

#[test]
fn pid_tree_lists_own_descendants_and_nothing_for_bad_roots() {
    // kendi çocuğumuz: `sh` bir torun (`sleep`) açar, ikisi de kendiliğinden biter (sinyal/öldürme YOK)
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "sleep 2; true"])
        .spawn()
        .unwrap();
    let pid = i64::from(child.id());
    let end = Instant::now() + Duration::from_secs(5);
    let tree = loop {
        let t = pid_tree(Some(&Json::Int(pid))).unwrap();
        if t.len() >= 2 || Instant::now() > end {
            break t;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(tree[0], pid);
    assert!(tree.len() >= 2, "torun bulunamadı: {tree:?}");
    child.wait().unwrap();
    for bad in [
        Json::Null,
        Json::Int(0),
        Json::Int(-3),
        Json::Str("abc".into()),
        Json::Float(f64::NAN),
    ] {
        assert_eq!(pid_tree(Some(&bad)), Some(vec![]), "{bad:?}");
    }
    assert_eq!(pid_tree(None), Some(vec![]));
    assert_eq!(
        pid_tree(Some(&Json::Str("4194001".into()))),
        Some(vec![4_194_001])
    );
}

#[test]
fn read_io_rejects_symlink_escape_and_windows_big_files() {
    let t = tempfile::tempdir().unwrap();
    let reviews = t.path().join("reviews");
    std::fs::create_dir_all(reviews.join("a")).unwrap();
    let outside = t.path().join("outside.io.jsonl");
    std::fs::write(
        &outside,
        "{\"role\": \"user\", \"kind\": \"x\", \"text\": \"gizli\"}\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(&outside, reviews.join("a/link.io.jsonl")).unwrap();
    match read_io(&reviews, "a/link.io.jsonl", 0).unwrap() {
        ReadOut::Reply(j) => assert!(
            j.to_compact().contains("path outside reviews"),
            "{}",
            j.to_compact()
        ),
        ReadOut::Ok(_) => panic!("sembolik bağ kaçışı kabul edildi"),
    }
    // büyük dosya: pencere en çok 512 KiB, satır ortasında başlamaz
    let line = format!(
        "{}\n",
        json!({"role": "assistant", "kind": "delta", "text": "x".repeat(90)})
    );
    let n = (3 * 512 * 1024) / line.len();
    std::fs::write(reviews.join("a/big.io.jsonl"), line.repeat(n)).unwrap();
    let ReadOut::Ok(r) = read_io(&reviews, "a/big.io.jsonl", 0).unwrap() else {
        panic!("okunamadı")
    };
    assert!(r.reset);
    assert!(
        r.events.len() * line.len() <= 512 * 1024,
        "pencere aşıldı: {}",
        r.events.len()
    );
    assert_eq!(r.size as usize, n * line.len());
    assert_eq!(r.offset, r.size);
    assert!(r.events.iter().all(|e| e
        .get("text")
        .and_then(Json::as_str)
        .is_some_and(|s| s.len() == 90)));
}
