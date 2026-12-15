//! D9 dilim: `Runner::run_job` UZAK kolu, sahte `RemoteReviewIo` ile (gerçek ağ/claude/agy YOK, canlı dizine dokunulmaz).
//! Kapsam: başarılı uzak koşu, iptal (koşu sırasında ve oturum açılmadan önce), zaman aşımı, sürücü yok => `deferred`, Evren dışı
//! hedef / uzak klasör bilinmiyor => hata, istem/effort/argv, kalp atışı, anahtar sızıntısı yok. Python kehaneti bu dilimin DIŞINDA
//! (`parity/remote_golden.py`, D9 devamı): beklentiler `web_review._execute` + `review_remote_run.RemoteReviewProc` okumasından.
mod common;
use common::*;
use cops_review_core::prompts::LensRegistry;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_core::targets::{ReviewConfig, ReviewTarget};
use cops_review_run::argv::AgyEffort;
use cops_review_run::env::{RealPaths, RealReviewEnv, ReviewSettings, Timing};
use cops_review_run::evren_scale::QuotaFetch;
use cops_review_run::job::BudgetCfg;
use cops_review_run::remote::{DeniedLog, ProcTiming, RemoteReviewDriver, RemoteReviewIo};
use cops_review_run::runner::{RunCfg, RunOpts, RunResult, Runner};
use cops_state::json::Json;
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const PROJECT: &str = "proj";
const HOST: &str = "uzakh";
const SESSION: &str = "rvw_proj";
const REMOTE_CWD: &str = "/uzak/proj";
const REPORT: &str = "## R-1 | P2 | örnek bulgu\nayrıntı metni\n";
const PARTIAL: &str = "kısmi cevap, başlıksız";
const NOW: f64 = 1.7e9;

// ── sahte uzak host ─────────────────────────────────────────────────────────────

#[derive(Clone, Default)]
struct Script {
    /// `busy` bu kadar chat yoklamasında true kalır, sonra rapor gelir ve busy false olur.
    busy_polls: u32,
    /// Hiç bitmez: busy true, cevap hep `PARTIAL`.
    never_finish: bool,
    /// `/api/start` bu hatayla döner.
    start_error: Option<String>,
    /// Host durum önbelleği yok (bayat): kapılar `host_down` verir.
    stale: bool,
}

#[derive(Default)]
struct St {
    row: bool,
    sent: bool,
    polls: u32,
    calls: Vec<(String, Value)>,
    events: Vec<(String, String)>,
}

struct FakeIo {
    st: Mutex<St>,
    script: Script,
    clock: Mutex<f64>,
    denied: DeniedLog,
}

impl FakeIo {
    fn new(script: Script) -> Arc<FakeIo> {
        Arc::new(FakeIo {
            st: Mutex::new(St::default()),
            script,
            clock: Mutex::new(1000.0),
            denied: DeniedLog::new(),
        })
    }
    fn calls(&self) -> Vec<(String, Value)> {
        self.st.lock().unwrap().calls.clone()
    }
    fn posts(&self, path: &str) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| b)
            .collect()
    }
    fn stops(&self) -> usize {
        self.posts("/api/stop").len()
    }
    fn sent(&self) -> bool {
        self.st.lock().unwrap().sent
    }
    fn busy(&self, st: &St) -> bool {
        st.sent && (self.script.never_finish || st.polls < self.script.busy_polls)
    }
}

fn jp(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

impl RemoteReviewIo for FakeIo {
    fn post(&self, host: &str, path: &str, body: Json, _timeout: f64) -> (Json, u16) {
        assert_eq!(host, HOST);
        let b = to_json(&body);
        let mut st = self.st.lock().unwrap();
        st.calls.push((path.to_string(), b.clone()));
        let ok = |v: Value| (jp(&v), 200);
        match path {
            "/api/register" => ok(json!({"ok": true})),
            "/api/start" => match &self.script.start_error {
                Some(e) => ok(json!({"ok": false, "error": e})),
                None => {
                    st.row = true;
                    ok(json!({"ok": true}))
                }
            },
            "/api/term/input" => {
                if b["text"] != "/clear" {
                    st.sent = true;
                }
                ok(json!({"ok": true}))
            }
            "/api/stop" => {
                st.row = false;
                ok(json!({"ok": true}))
            }
            other => panic!("beklenmeyen uzak eylem: {other}"),
        }
    }

    fn get(&self, host: &str, path: &str, params: &[(&str, &str)], _t: f64) -> (Json, u16) {
        assert_eq!(host, HOST);
        let mut st = self.st.lock().unwrap();
        st.calls.push((
            path.to_string(),
            json!(params
                .iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect::<serde_json::Map<_, _>>()),
        ));
        assert_eq!(path, "/api/term/chat");
        let assistant = if !st.sent {
            "ESKİ KONUŞMA".to_string()
        } else {
            st.polls += 1;
            if self.script.never_finish || st.polls < self.script.busy_polls {
                PARTIAL.to_string()
            } else {
                REPORT.to_string()
            }
        };
        (
            jp(&json!({"ok": true, "supported": true, "user": "", "assistant": assistant})),
            200,
        )
    }

    fn status(&self, _host: &str) -> Option<Json> {
        if self.script.stale {
            return None;
        }
        let st = self.st.lock().unwrap();
        let mut rows = vec![
            json!({"name": PROJECT, "blueprint": PROJECT, "running": true,
                                   "cwd": REMOTE_CWD, "busy": false}),
        ];
        if st.row {
            rows.push(json!({"name": SESSION, "running": true, "cwd": REMOTE_CWD,
                             "busy": self.busy(&st)}));
        }
        Some(jp(
            &json!({"ok": true, "last_ok_at": NOW, "sessions": rows}),
        ))
    }

    fn host_known(&self, host: &str) -> bool {
        host == HOST
    }
    fn remote_actions(&self, _sid: &str) -> bool {
        true
    }
    fn backing_off(&self, _host: &str, _now: f64) -> bool {
        false
    }
    fn remote_ref(&self, _host: &str, name: &str) -> (String, String) {
        (name.to_string(), REMOTE_CWD.to_string())
    }
    fn owner_of(&self, _project: &str) -> String {
        "default".into()
    }
    fn now(&self) -> f64 {
        NOW
    }
    fn clock(&self) -> f64 {
        *self.clock.lock().unwrap()
    }
    fn sleep(&self, secs: f64) {
        *self.clock.lock().unwrap() += secs;
        std::thread::sleep(Duration::from_millis(1));
    }
    fn log_event(&self, _sid: &str, event: &str, _fields: Vec<(String, Json)>) {
        self.st
            .lock()
            .unwrap()
            .events
            .push((event.to_string(), String::new()));
    }
    fn denied_log(&self) -> &DeniedLog {
        &self.denied
    }
    fn proc_timing(&self) -> ProcTiming {
        ProcTiming {
            poll_seconds: 0.5,
            min_wait: 1.0,
            start_grace: 2.0,
        }
    }
}

// ── ayar sarmalayıcısı: `TestSettings` + uzak sürücü ──────────────────────────────

struct RemSettings {
    inner: Arc<TestSettings>,
    remote: bool,
    drv: Option<Arc<RemoteReviewDriver>>,
}

impl ReviewSettings for RemSettings {
    fn resolved_binary(&self, cli: &str) -> String {
        self.inner.resolved_binary(cli)
    }
    fn ucli_binary(&self) -> String {
        self.inner.ucli_binary()
    }
    fn supports_flag(&self, b: &str, f: &str) -> bool {
        self.inner.supports_flag(b, f)
    }
    fn reasoning_effort(&self, m: &str, l: &str) -> Option<String> {
        self.inner.reasoning_effort(m, l)
    }
    fn ucli_endpoint(&self) -> String {
        self.inner.ucli_endpoint()
    }
    fn agy_models(&self) -> Vec<String> {
        self.inner.agy_models()
    }
    fn agy_effort(&self) -> &dyn AgyEffort {
        self.inner.agy_effort()
    }
    fn bwrap(&self) -> Option<String> {
        self.inner.bwrap()
    }
    fn byok_ucli(&self, n: &str) -> String {
        self.inner.byok_ucli(n)
    }
    fn build_prompt(&self, p: &str, cwd: &str, lang: &str, lens: &str) -> Result<String, String> {
        self.inner.build_prompt(p, cwd, lang, lens)
    }
    fn copilot_reset(&self, now: f64) -> Option<f64> {
        self.inner.copilot_reset(now)
    }
    fn is_remote(&self, project: &str) -> bool {
        self.remote && project == PROJECT
    }
    fn remote_driver(&self, project: &str) -> Option<Arc<RemoteReviewDriver>> {
        (project == PROJECT).then(|| self.drv.clone()).flatten()
    }
    fn quota(&self) -> &dyn QuotaFetch {
        self.inner.quota()
    }
    fn base_env(&self) -> Vec<(String, String)> {
        self.inner.base_env()
    }
    fn before_spawn(&self) {
        self.inner.before_spawn()
    }
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>) {
        self.inner.log_event(root, event, fields)
    }
}

struct W {
    l: Lay,
    ts: Arc<TestSettings>,
    runner: Arc<Runner>,
    io: Arc<FakeIo>,
    _dir: tempfile::TempDir,
}

/// `remote`: `is_remote` doğru mu; `with_driver`: `remote_driver` bir sürücü verir mi.
fn rworld(script: Script, remote: bool, with_driver: bool, heartbeat: Duration) -> W {
    let dir = tempfile::tempdir().unwrap();
    let l = Lay {
        d: dir.path().to_path_buf(),
    };
    for sub in ["home", "state", "bin"] {
        std::fs::create_dir_all(l.d.join(sub)).unwrap();
    }
    let ts = Arc::new(TestSettings {
        bin: l.bin(),
        base_env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        flags: HashSet::new(),
        bwrap: false,
        gate: (Mutex::new(true), Condvar::new()),
        events: Mutex::new(Vec::new()),
        lenses: LensRegistry::default(),
    });
    let io = FakeIo::new(script);
    let drv = with_driver.then(|| Arc::new(RemoteReviewDriver::new(io.clone(), PROJECT, HOST)));
    let settings = Arc::new(RemSettings {
        inner: ts.clone(),
        remote,
        drv,
    });
    let home = l.home().to_string_lossy().into_owned();
    let env = RealReviewEnv::new(
        settings,
        RealPaths::under(&home, &format!("{home}/.claude/claudeops/ucli_api_key")),
    )
    .with_timing(Timing {
        step: Duration::from_millis(200),
        heartbeat,
        kill_grace: Duration::from_millis(500),
        kill_wait: Duration::from_secs(5),
    });
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs, ReviewPaths::at(l.steward())));
    let runner = Runner::new(Arc::new(env), store, "default");
    W {
        l,
        ts,
        runner,
        io,
        _dir: dir,
    }
}

fn cfg(timeout_minutes: f64) -> RunCfg {
    RunCfg {
        review: ReviewConfig::default(),
        budget: BudgetCfg {
            review_timeout_minutes: timeout_minutes,
            ..BudgetCfg::default()
        },
        review_slots: "evren=1".into(),
        ..RunCfg::default()
    }
}

fn target(mode: &str, effort: &str) -> ReviewTarget {
    let mut t = ReviewTarget::new(mode, "glm-5.3", "glm-5.3");
    t.effort = effort.into();
    t
}

fn run(w: &W, c: &RunCfg, t: &ReviewTarget) -> RunResult {
    w.runner.run_job(
        c,
        &RunOpts {
            project: PROJECT,
            cwd: "",
            target: t,
            lang: "tr",
            manual: false,
        },
    )
}

fn join(mut r: RunResult) -> RunResult {
    r.handle
        .take()
        .expect("koşu iş parçacığı yok")
        .join()
        .expect("koşu iş parçacığı çöktü");
    r
}

fn history(w: &W) -> Value {
    let t = rd(&w.l.steward().join("review_history.json")).expect("review_history.json yok");
    serde_json::from_str(&t).unwrap()
}

fn pair(w: &W, key: &str) -> Value {
    history(w)["pairs"][key].clone()
}

fn io_events(rec: &Value) -> Vec<Value> {
    let p = rec["io_file"].as_str().expect("io_file yok");
    rd(Path::new(p))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(f(), "zaman aşımı: {what}");
}

const KEY: &str = "proj|evren/glm-5.3";

// ── testler ─────────────────────────────────────────────────────────────────────

#[test]
fn remote_run_succeeds_and_writes_report_like_a_local_run() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            busy_polls: 5,
            ..Script::default()
        },
        true,
        true,
        Duration::from_millis(1),
    );
    let r = run(&w, &cfg(45.0), &target("evren", ""));
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(r.key, KEY);
    assert_eq!(r.argv, ["remote-review", HOST, PROJECT, "glm-5.3"]);
    let r = join(r);
    // çift durumu
    let rec = pair(&w, KEY);
    assert_eq!(rec["status"], "done", "{rec}");
    assert_eq!(rec["error"], "");
    assert_eq!(rec["pid"], Value::Null);
    assert!(
        rec.get("detached").is_none(),
        "uzak koşu bağımsız kayıt taşımaz"
    );
    let file = rec["file"].as_str().unwrap().to_string();
    assert_eq!(file, r.file);
    assert_eq!(rd(Path::new(&file)).unwrap(), REPORT);
    // bulgu kaydedildi
    let f = rd(&w.l.steward().join("findings.json")).expect("findings.json");
    assert!(f.contains("R-1"), "{f}");
    // yuva ve koşu kaydı bırakıldı
    assert!(w.runner.running_keys().is_empty());
    assert!(w.runner.busy_keys().is_empty());
    // uzak eylemler: kayıt, başlat, /clear, istem, tek durdurma
    let paths: Vec<String> = w.io.calls().into_iter().map(|(p, _)| p).collect();
    assert_eq!(paths.iter().filter(|p| *p == "/api/register").count(), 1);
    assert_eq!(paths.iter().filter(|p| *p == "/api/start").count(), 1);
    assert_eq!(w.io.posts("/api/term/input").len(), 2, "/clear + istem");
    assert_eq!(w.io.stops(), 1);
    let reg = &w.io.posts("/api/register")[0];
    assert_eq!(reg["name"], SESSION);
    assert_eq!(reg["cwd"], REMOTE_CWD);
    assert_eq!(reg["cli"], "ucli");
    let start = &w.io.posts("/api/start")[0];
    assert_eq!(start["model"], "glm-5.3");
    assert_eq!(
        start["effort"], "medium",
        "target.effort boş: ayar varsayılanı"
    );
    assert_eq!(start["permission_mode"], "read-only");
    let inputs = w.io.posts("/api/term/input");
    assert_eq!(inputs[0]["text"], "/clear");
    let prompt = inputs[1]["text"].as_str().unwrap();
    assert!(!prompt.contains('\n'), "istem tek satır");
    assert!(prompt.ends_with("(Her bulgu başlığı cevapta AYRI bir satırda olmalı.)"));
    assert!(
        prompt.contains(REMOTE_CWD),
        "istem UZAK klasörü taşır: {prompt}"
    );
    // sohbet kaydı: istem, başladı (pid None), kalp atışı, sonuç, bitti
    let ev = io_events(&rec);
    assert_eq!(ev[0]["role"], "user");
    assert_eq!(ev[0]["kind"], "prompt");
    assert!(
        ev.iter().any(|e| e["role"] == "system"
            && e["text"] == "başladı: proj evren/glm-5.3, pid None. Çıktı canlı akar."),
        "{ev:?}"
    );
    assert!(
        ev.iter().any(
            |e| e["role"] == "system" && e["text"].as_str().unwrap().starts_with("çalışıyor: ")
        ),
        "kalp atışı yok: {ev:?}"
    );
    assert!(ev
        .iter()
        .any(|e| e["role"] == "assistant" && e["kind"] == "result" && e["text"] == REPORT));
    let last = ev.last().unwrap();
    assert_eq!(last["role"], "system");
    assert!(last["text"]
        .as_str()
        .unwrap()
        .starts_with("bitti: done; dosya: "));
    // bağımsız kip dosyaları hiç açılmadı
    assert!(!Path::new(&format!("{}.stdout", file.trim_end_matches(".md"))).exists());
}

#[test]
fn explicit_target_effort_reaches_the_remote_start_and_a_second_run_reuses_the_slot() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            busy_polls: 3,
            ..Script::default()
        },
        true,
        true,
        Duration::from_secs(100),
    );
    let t = target("evren", "high");
    let r = join(run(&w, &cfg(45.0), &t));
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(w.io.posts("/api/start")[0]["effort"], "high");
    let key = "proj|evren/glm-5.3@high";
    assert_eq!(pair(&w, key)["status"], "done");
    // yuva ve (tek-iş değil, yuva kipi) kayıtlar bırakıldı: ikinci koşu meşgul DEĞİL
    let r2 = run(&w, &cfg(45.0), &t);
    assert!(!r2.busy, "yuva bırakılmadı: {:?}", r2.error);
    join(r2);
}

#[test]
fn remote_effort_outside_the_allowed_levels_falls_back_to_medium() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            busy_polls: 3,
            ..Script::default()
        },
        true,
        true,
        Duration::from_secs(100),
    );
    // `xhigh`: sürücü yalnız low|medium|high'ı geçirir
    let r = join(run(&w, &cfg(45.0), &target("evren", "xhigh")));
    assert!(r.ok, "{:?}", r.error);
    assert_eq!(w.io.posts("/api/start")[0]["effort"], "medium");
}

#[test]
fn cancel_during_a_remote_run_aborts_the_session_and_keeps_the_partial_text() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            never_finish: true,
            ..Script::default()
        },
        true,
        true,
        Duration::from_secs(100),
    );
    let r = run(&w, &cfg(45.0), &target("evren", ""));
    assert!(r.ok, "{:?}", r.error);
    // istem gitti ve kısmi cevap en az bir kez yoklandı
    wait_until("istem gönderilmedi", || w.io.sent());
    wait_until("kısmi cevap yoklanmadı", || {
        w.io.st.lock().unwrap().polls >= 2
    });
    let stops_before = w.io.stops();
    assert!(w.runner.cancel_key(&r.key), "iş kaydı yok");
    join(r);
    assert!(w.io.stops() > stops_before, "uzak oturum kapatılmadı");
    let rec = pair(&w, KEY);
    assert_eq!(rec["status"], "partial", "{rec}");
    assert_eq!(rec["error"], "cancelled");
    assert_eq!(
        rd(Path::new(rec["file"].as_str().unwrap())).unwrap(),
        PARTIAL
    );
    assert!(w.runner.running_keys().is_empty());
    // bilinmeyen anahtar iptali
    assert!(!w.runner.cancel_key("yok|evren/x"));
}

#[test]
fn cancel_before_the_remote_session_opens_never_starts_it() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            never_finish: true,
            ..Script::default()
        },
        true,
        true,
        Duration::from_secs(100),
    );
    w.ts.arm(); // `before_spawn`: koşu iş parçacığı kapıda bekler (uzak oturum henüz açılmadı)
    let r = run(&w, &cfg(45.0), &target("evren", ""));
    assert!(r.ok, "{:?}", r.error);
    assert!(w.runner.cancel_key(&r.key));
    w.ts.open();
    join(r);
    let rec = pair(&w, KEY);
    assert_eq!(rec["status"], "error", "{rec}");
    assert_eq!(rec["error"], "cancelled");
    assert!(rec["file"].is_null());
    assert!(w.io.posts("/api/register").is_empty());
    assert!(w.io.posts("/api/start").is_empty());
    assert!(w.io.posts("/api/term/input").is_empty());
    assert!(
        w.io.stops() >= 1,
        "oturum açılmadan abort yine de kapatma dener"
    );
}

#[test]
fn remote_timeout_stops_twice_and_keeps_partial_text_with_a_timeout_error() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            never_finish: true,
            ..Script::default()
        },
        true,
        true,
        Duration::from_secs(100),
    );
    // 6 sn: sanal saat `sleep` ile ilerler; son tarih `start`tan ÖNCE kurulur (`start` ~2 sn yer), kalan ~4 sn'de yoklamalar olur
    let r = join(run(&w, &cfg(0.1), &target("evren", "")));
    assert!(r.ok, "{:?}", r.error);
    // `_terminate`: abort + wait (= iki durdurma), ikinci `communicate` durdurmaz
    assert_eq!(w.io.stops(), 2);
    let rec = pair(&w, KEY);
    assert_eq!(rec["status"], "partial", "{rec}");
    assert_eq!(rec["error"], "timeout 0 dk");
    assert_eq!(
        rd(Path::new(rec["file"].as_str().unwrap())).unwrap(),
        PARTIAL
    );
    let ev = io_events(&rec);
    assert!(ev
        .iter()
        .any(|e| e["role"] == "assistant" && e["text"] == PARTIAL));
}

#[test]
fn remote_start_failure_ends_as_an_error_with_the_remote_message() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            start_error: Some("boom".into()),
            ..Script::default()
        },
        true,
        true,
        Duration::from_secs(100),
    );
    let r = join(run(&w, &cfg(45.0), &target("evren", "")));
    assert!(r.ok);
    let rec = pair(&w, KEY);
    assert_eq!(rec["status"], "error", "{rec}");
    assert_eq!(rec["error"], "exit=1 remote start: start: boom");
    assert!(rec["file"].is_null());
    assert!(w.io.posts("/api/term/input").is_empty());
}

#[test]
fn remote_project_without_a_driver_is_deferred_to_python_and_touches_nothing() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(Script::default(), true, false, Duration::from_secs(100));
    let r = run(&w, &cfg(45.0), &target("evren", ""));
    assert!(!r.ok && !r.busy);
    assert_eq!(
        r.deferred.as_deref(),
        Some("uzak projede review (D9): Python yoluna bırakıldı")
    );
    assert!(r.handle.is_none());
    assert!(w.io.calls().is_empty());
    assert!(!w.l.steward().join("review_history.json").exists());
    assert!(w.runner.running_keys().is_empty());
}

#[test]
fn local_project_ignores_the_remote_driver() {
    let _g = SERIAL.lock().unwrap();
    // `is_remote` yanlış: sürücü verilse de yerel kola gider (burada yerel ucli ikilisi yok: hata, ama uzak eylem YOK)
    let w = rworld(Script::default(), false, true, Duration::from_secs(100));
    let r = run(&w, &cfg(45.0), &target("evren", ""));
    assert!(r.deferred.is_none());
    assert!(w.io.calls().is_empty(), "yerel koşu uzak host'a gitmemeli");
    if let Some(h) = r.handle {
        h.join().unwrap();
    }
}

#[test]
fn remote_run_rejects_non_evren_targets_and_releases_the_slot() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(Script::default(), true, true, Duration::from_secs(100));
    let c = RunCfg {
        review_slots: "evren=1,agy=1".into(),
        ..cfg(45.0)
    };
    let mut t = ReviewTarget::new("agy", "gemini-3-flash", "gemini-3-flash");
    t.effort = String::new();
    let r = run(&w, &c, &t);
    assert!(!r.ok && !r.busy && r.deferred.is_none());
    assert_eq!(
        r.error.as_deref(),
        Some("uzak projede review yalnız evren (ucli) hedefleriyle koşar")
    );
    let rec = pair(&w, "proj|agy/gemini-3-flash");
    assert_eq!(rec["status"], "error");
    assert_eq!(
        rec["error"],
        "uzak projede review yalnız evren (ucli) hedefleriyle koşar"
    );
    assert!(w.io.calls().is_empty());
    assert!(w.runner.running_keys().is_empty());
    assert!(w.runner.busy_keys().is_empty(), "yuva bırakılmadı");
}

#[test]
fn unknown_remote_folder_or_stale_host_is_a_start_error_not_a_run() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            stale: true,
            ..Script::default()
        },
        true,
        true,
        Duration::from_secs(100),
    );
    let r = run(&w, &cfg(45.0), &target("evren", ""));
    assert!(!r.ok && r.deferred.is_none());
    let e = r.error.unwrap();
    assert!(e.contains("unreachable or stale"), "{e}");
    let rec = pair(&w, KEY);
    assert_eq!(rec["status"], "error");
    assert!(w.io.posts("/api/start").is_empty());
    assert!(w.runner.busy_keys().is_empty());
}

#[test]
fn remote_run_never_carries_a_key_or_a_local_process() {
    let _g = SERIAL.lock().unwrap();
    let w = rworld(
        Script {
            busy_polls: 3,
            ..Script::default()
        },
        true,
        true,
        Duration::from_millis(1),
    );
    let r = join(run(&w, &cfg(45.0), &target("evren", "")));
    assert!(r.argv.iter().all(|a| !a.contains("sk-")));
    let rec = pair(&w, KEY);
    for k in ["pid", "proc_start", "detached"] {
        assert!(rec.get(k).is_none_or(Value::is_null), "{k}: {rec}");
    }
    let dump = serde_json::to_string(&w.io.calls()).unwrap();
    assert!(!dump.contains("sk-") && !dump.contains("UCLI_API_KEY"));
}
