//! Koşucuda panik: koşu `working`de asılı kalmaz (`failed` yazılır, rezervasyon ve bekleyen tur kaydı bırakılır, günlüğe girer).

use cops_ep_orch::runner::{run_thread, Index, OrchHost, RunSpec, Target, WaitCall};
use cops_ep_orch::start::Participant;
use cops_ep_orch::OrchState;
use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

/// `where_`: paniğin yeri (`index` = koşucu iş parçacığı, `send` = işçi iş parçacığı).
struct Panics {
    where_: &'static str,
    events: Mutex<Vec<String>>,
}

impl OrchHost for Panics {
    type Snap = ();
    fn wall(&self) -> f64 {
        5.0
    }
    fn monotonic(&self) -> f64 {
        0.0
    }
    fn eligible_index(&self) -> Result<Index, String> {
        assert_ne!(self.where_, "index", "deneme");
        let target = Target {
            cli: "claude".into(),
            cwd: "/w".into(),
            sid: Some("s".into()),
        };
        Ok(Index::from([(("local".into(), "a".into()), target)]))
    }
    fn fetch_exchange(&self, _: &str, _: &str, _: &Target) -> Result<Option<Json>, String> {
        Ok(Some(Json::Null))
    }
    fn live_snapshot(&self, _: &Target) -> Option<()> {
        None
    }
    fn reply_marker(&self, _: &Target) -> Option<String> {
        None
    }
    fn send_prompt(&self, _: &str, _: &str, _: &str, _: &str) -> Result<bool, String> {
        panic!("deneme")
    }
    fn wait_reply(
        &self,
        _: &str,
        _: &str,
        _: &Target,
        _: &Json,
        _: Option<&()>,
        _: &WaitCall,
        _: &AtomicBool,
        _: &dyn Fn() -> Option<String>,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn notify(&self) {}
    fn diag(&self, event: &str, _: Vec<(&str, Json)>) {
        self.events.lock().unwrap().push(event.to_string());
    }
}

#[test]
fn a_panic_marks_the_run_failed_and_frees_the_slot() {
    for where_ in ["index", "send"] {
        let t = tempfile::tempdir().unwrap();
        let dir = StateDir::at(t.path());
        let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
        let store = OrchStore {
            docs: &docs,
            dir: &dir,
        };
        let run = r#"{"id": "r1", "status": "working", "results": []}"#;
        store.save_run(&Json::parse(run).unwrap()).unwrap();
        let state = OrchState::default();
        state.set_active(Some("r1".into()));
        let cancel = state.register_cancel("r1");
        let host = Panics {
            where_,
            events: Mutex::default(),
        };
        let workers = [Participant {
            role: "worker".into(),
            host: "local".into(),
            name: "a".into(),
            cli: "claude".into(),
        }];
        let spec = RunSpec {
            run_id: "r1",
            workers: &workers,
            controller: None,
            decider: None,
            task: "g",
            verdict_hint: "",
            worker_timeout: 1.0,
            cancel: &cancel,
        };
        run_thread(&host, &state, &store, &spec);
        let saved = store.load_run("r1").unwrap();
        assert_eq!(saved.get("status"), Some(&Json::from("failed")), "{where_}");
        assert!(saved.to_compact().contains("internal error: panic"));
        assert_eq!(state.active_run(), None);
        assert!(state.cancel_run("r1").is_err());
        // panikleyen turun bekleme kaydı kalmaz: ölü koşuya sonuç itilemez
        assert!(!state.push_result("r1", "a", "v", "", Some("local")));
        let events = host.events.lock().unwrap();
        assert!(events.iter().any(|e| e == "orch_run_crashed"), "{events:?}");
    }
}
