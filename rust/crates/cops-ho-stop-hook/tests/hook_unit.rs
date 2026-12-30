//! B15 kanca birim testleri (Python karşılığı olmayan Rust'a özgü kararlar): ön kapı, kimliksiz istek, iş parçacığı başlatma hatası,
//! gerçek `std::thread` yürütme (ad + kimlik bağı).
use cops_ep_session::ho_stop::{HoProc, HoSpawn, HoStopIo, HoStopJob, HoStopJobs, Kind, R};
use cops_ho_stop_hook::{HoStopGate, HoStopHook, NeverDefer};
use cops_providers::LiveSnapshot;
use cops_state::Json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// En küçük `HoStopIo`: kayıtlı-proje yolu hemen sonuç verir (yerel, exact değil).
#[derive(Default)]
struct Quick {
    threads: Mutex<Vec<String>>,
    principals: Mutex<Vec<Option<String>>>,
}

fn ok_json() -> Json {
    Json::parse(r#"{"ok": true, "handover": true}"#).unwrap()
}

impl HoStopIo for Quick {
    fn monotonic(&self) -> f64 {
        0.0
    }
    fn wall(&self) -> f64 {
        1700000000.0
    }
    fn sleep(&self, _s: f64) {}
    fn diag(&self, _e: &str, _f: Vec<(&'static str, String)>) {}
    fn human_stop_with_ho(&self, _name: &str) -> R<Option<Json>> {
        Ok(Some(ok_json()))
    }
    fn find_running(&self, _n: &str) -> R<(Kind, Vec<HoProc>)> {
        unreachable!()
    }
    fn has_conversation(&self, _c: &str) -> R<bool> {
        unreachable!()
    }
    fn is_tmux_backed(&self, _p: u32) -> R<bool> {
        unreachable!()
    }
    fn last_exchange(&self, _p: &HoProc, _s: Option<&str>) -> R<Option<Json>> {
        unreachable!()
    }
    fn reply_marker(&self, _p: &HoProc, _s: Option<&str>) -> R<Option<String>> {
        unreachable!()
    }
    fn handover(&self, _n: &str, _l: &str, _e: bool) -> R<Json> {
        unreachable!()
    }
    fn snapshot_for_live_sid(&self, _c: &str, _cli: &str) -> R<Option<LiveSnapshot>> {
        unreachable!()
    }
    fn busy_pattern(&self, _c: &str) -> R<Option<String>> {
        unreachable!()
    }
    fn discover_live_sid(&self, _p: &HoProc, _s: &LiveSnapshot) -> R<Option<String>> {
        unreachable!()
    }
    fn busy_now(&self, _n: &str, _p: &str) -> R<bool> {
        unreachable!()
    }
    fn wait_local(
        &self,
        _p: &HoProc,
        _b: &Json,
        _l: Option<&LiveSnapshot>,
        _t: f64,
        _po: f64,
        _s: u32,
        _m: &str,
        _b0: Option<&str>,
    ) -> R<Option<String>> {
        unreachable!()
    }
    fn stop(&self, _n: &str, _l: &str, _e: bool) -> R<Json> {
        unreachable!()
    }
    fn remote_running_row(&self, _h: &str, _n: &str) -> R<(bool, Option<Json>)> {
        unreachable!()
    }
    fn remote_rows(&self, _h: &str) -> R<Option<Vec<Json>>> {
        unreachable!()
    }
    fn fetch_exchange(&self, _h: &str, _n: &str, _c: &str) -> R<Option<Json>> {
        unreachable!()
    }
    fn proxy_action(&self, _p: &str, _h: &str, _b: Json) -> R<Json> {
        unreachable!()
    }
    fn wait_remote(
        &self,
        _h: &str,
        _n: &str,
        _c: &str,
        _b: &Json,
        _t: f64,
        _p: f64,
        _s: u32,
        _m: &str,
    ) -> R<Option<String>> {
        unreachable!()
    }
    fn bind_principal(&self, p: Option<&str>) {
        if p.is_some() {
            self.threads
                .lock()
                .unwrap()
                .push(std::thread::current().name().unwrap_or("").to_string());
        }
        self.principals.lock().unwrap().push(p.map(String::from));
    }
    fn emit_event(&self, _p: &str, _h: &str, _n: &str, _pr: Option<&str>) {}
    fn notify_status_changed(&self) {}
}

fn body(s: &str) -> Json {
    Json::parse(s).unwrap()
}

#[derive(Default)]
struct Recorder {
    jobs: Mutex<Vec<HoStopJob>>,
}

impl HoSpawn for Recorder {
    fn spawn(&self, job: &HoStopJob) {
        self.jobs.lock().unwrap().push(job.clone());
    }
}

struct Defer {
    calls: Mutex<Vec<(String, String, bool)>>,
    answer: bool,
}

impl HoStopGate for Defer {
    fn defer_to_python(&self, host: &str, name: &str, exact: bool) -> bool {
        self.calls
            .lock()
            .unwrap()
            .push((host.into(), name.into(), exact));
        self.answer
    }
}

fn hook_with(gate: Arc<dyn HoStopGate>, failed: Arc<AtomicBool>) -> (HoStopHook, Arc<Recorder>) {
    let rec = Arc::new(Recorder::default());
    let h = HoStopHook::with_spawn(
        Arc::new(HoStopJobs::new()),
        Arc::new(Quick::default()),
        rec.clone(),
        gate,
        failed,
    );
    (h, rec)
}

#[test]
fn gate_defers_before_any_side_effect() {
    let gate = Arc::new(Defer {
        calls: Mutex::new(vec![]),
        answer: true,
    });
    let (h, rec) = hook_with(gate.clone(), Arc::new(AtomicBool::new(false)));
    assert!(h
        .post_stop(
            &body(r#"{"ho": true, "name": " s1 ", "host": "node_b", "exact": true}"#),
            None
        )
        .is_none());
    assert_eq!(
        *gate.calls.lock().unwrap(),
        vec![("node_b".to_string(), "s1".to_string(), true)]
    );
    assert!(rec.jobs.lock().unwrap().is_empty(), "iş başlatılmamalı");
    assert_eq!(
        h.jobs().dump().to_compact(),
        "{}",
        "iş tablosuna yazılmamalı"
    );
    assert_eq!(
        h.get_status("name=s1&host=node_b").body.to_compact(),
        cj(r#"{"ok":true,"state":"none"}"#)
    );
}

#[test]
fn gate_not_asked_for_empty_name_and_force_conflict() {
    let gate = Arc::new(Defer {
        calls: Mutex::new(vec![]),
        answer: true,
    });
    let (h, _rec) = hook_with(gate.clone(), Arc::new(AtomicBool::new(false)));
    let r = h.post_stop(&body(r#"{"ho": true}"#), None).unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(
        r.body.to_compact(),
        cj(r#"{"ok":false,"error":"name required"}"#)
    );
    let r = h
        .post_stop(&body(r#"{"ho": true, "force": true, "name": "x"}"#), None)
        .unwrap();
    assert_eq!(r.status, 400);
    assert!(gate.calls.lock().unwrap().is_empty());
}

/// `copsd` durum ucu `state: "none"`da Python'a düşer: Rust'ın başlattığı iş `none` DEĞİL; Python'a ertelenen ucli alt ajanı ve
/// Rust'a hiç gelmeyen uzak anahtar `none` (aynı ad yerelde işteyken bile).
#[test]
fn status_is_none_only_for_keys_rust_never_started() {
    struct ChildOnly;
    impl HoStopGate for ChildOnly {
        fn defer_to_python(&self, _h: &str, name: &str, _e: bool) -> bool {
            name == "proj_aj1"
        }
    }
    let (h, _rec) = hook_with(Arc::new(ChildOnly), Arc::new(AtomicBool::new(false)));
    h.post_stop(&body(r#"{"ho": true, "name": "proj"}"#), None)
        .unwrap();
    assert!(h
        .post_stop(&body(r#"{"ho": true, "name": "proj_aj1"}"#), None)
        .is_none());
    let state = |q: &str| {
        h.get_status(q)
            .body
            .get("state")
            .and_then(Json::as_str)
            .map(String::from)
    };
    assert_eq!(state("name=proj&host=local").as_deref(), Some("pending"));
    assert_eq!(state("name=proj&host=node_b").as_deref(), Some("none"));
    assert_eq!(state("name=proj_aj1&host=local").as_deref(), Some("none"));
}

#[test]
fn principal_none_is_passed_through() {
    let (h, rec) = hook_with(Arc::new(NeverDefer), Arc::new(AtomicBool::new(false)));
    h.post_stop(&body(r#"{"ho": true, "name": "a"}"#), None)
        .unwrap();
    h.post_stop(&body(r#"{"ho": true, "name": "b"}"#), Some("alice"))
        .unwrap();
    let jobs = rec.jobs.lock().unwrap();
    assert_eq!(jobs[0].principal, None);
    assert_eq!(jobs[1].principal.as_deref(), Some("alice"));
    assert_eq!(
        (jobs[0].host.as_str(), jobs[0].lang.as_str()),
        ("local", "tr")
    );
}

#[test]
fn spawn_failure_gives_500_and_keeps_pending_like_python() {
    let failed = Arc::new(AtomicBool::new(false));
    struct Failing(Arc<AtomicBool>);
    impl HoSpawn for Failing {
        fn spawn(&self, _j: &HoStopJob) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let h = HoStopHook::with_spawn(
        Arc::new(HoStopJobs::new()),
        Arc::new(Quick::default()),
        Arc::new(Failing(failed.clone())),
        Arc::new(NeverDefer),
        failed.clone(),
    );
    let r = h
        .post_stop(&body(r#"{"ho": true, "name": "a"}"#), None)
        .unwrap();
    assert_eq!(r.status, 500);
    assert!(!failed.load(Ordering::SeqCst), "bayrak okununca temizlenir");
    // Python gibi: kayıt `pending` kalır, ikinci istek `already`
    let r2 = h
        .post_stop(&body(r#"{"ho": true, "name": "a"}"#), None)
        .unwrap();
    assert_eq!(r2.status, 200);
    assert_eq!(
        r2.body.to_compact(),
        cj(r#"{"ok":true,"pending":true,"name":"a","host":"local","already":true}"#)
    );
}

#[test]
fn threaded_hook_runs_job_on_named_thread_with_principal() {
    let io = Arc::new(Quick::default());
    let h = HoStopHook::threaded(io.clone(), Arc::new(NeverDefer));
    let r = h
        .post_stop(&body(r#"{"ho": true, "name": "proj1"}"#), Some("alice"))
        .unwrap();
    assert_eq!(r.status, 200);
    let end = Instant::now() + Duration::from_secs(10);
    let state = loop {
        let s = h.get_status("name=proj1").body;
        if s.get("state").and_then(Json::as_str) != Some("pending") {
            break s;
        }
        assert!(Instant::now() < end, "iş bitmedi");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(state.get("state").and_then(Json::as_str), Some("ok"));
    assert_eq!(
        state.get("result").map(Json::to_compact).as_deref(),
        Some(cj(r#"{"ok":true,"handover":true}"#).as_str())
    );
    assert_eq!(
        *io.threads.lock().unwrap(),
        vec!["ho-stop-proj1".to_string()]
    );
    assert_eq!(
        io.principals.lock().unwrap()[0].as_deref(),
        Some("alice"),
        "kimlik iş parçacığına bağlanır"
    );
}

fn cj(s: &str) -> String {
    Json::parse(s).unwrap().to_compact()
}
