//! `RealQuotaHost`: sahte kaynak/tarama/koşucu ile (gerçek süreç, gerçek host YOK).
use cops_session_svc::Kind;
use cops_state::Json;
use cops_steward_engine::localsess::LocalSess;
use cops_steward_engine::reader::{Doc, Reader};
use cops_steward_engine::realports_qhost::RealQuotaHost;
use cops_steward_engine::realports_quota::QuotaHost;
use cops_steward_engine::realports_sess::SessRunner;
use cops_steward_engine::shadow::Sources;
use cops_steward_engine::views::LocalFacts;
use indexmap::IndexMap;
use std::sync::{Arc, Mutex};

struct Src;
impl Sources for Src {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        Err("kaynak yok".into())
    }
    fn local_facts(&mut self, _: &[Doc]) -> IndexMap<String, LocalFacts> {
        IndexMap::new()
    }
}

struct Run(Mutex<Vec<String>>, Option<(u16, &'static str)>);
impl SessRunner for Run {
    fn run(&self, kind: Kind, body: &Json) -> Option<(u16, Json)> {
        assert!(matches!(kind, Kind::Stop));
        self.0.lock().unwrap().push(body.to_compact());
        self.1.map(|(c, s)| (c, Json::parse(s).unwrap()))
    }
}

fn host(run: Arc<Run>, scan: Vec<LocalSess>) -> RealQuotaHost {
    let dir = tempfile::tempdir().unwrap();
    let r = Reader::new(dir.path());
    std::mem::forget(dir);
    RealQuotaHost::new(
        r,
        Box::new(Src),
        Box::new(move || scan.clone()),
        run,
        Box::new(|| 1.0),
    )
}

fn ls(name: &str, cli: &str) -> LocalSess {
    LocalSess {
        name: name.into(),
        cli: cli.into(),
        cwd: "/x".into(),
        sid: None,
        pid: 1,
    }
}

#[test]
fn counts_only_metered_clis() {
    let mut h = host(
        Arc::new(Run(Mutex::new(vec![]), None)),
        vec![
            ls("a", "claude"),
            ls("b", "copilot"),
            ls("c", "agy"),
            ls("d", "ucli"),
            ls("e", "codex"),
        ],
    );
    assert_eq!(h.running_sessions(), 4);
}

#[test]
fn views_unreadable_is_none() {
    let mut h = host(Arc::new(Run(Mutex::new(vec![]), None)), vec![]);
    assert!(h.views("default").is_none());
}

#[test]
fn stop_goes_only_through_runner() {
    let run = Arc::new(Run(Mutex::new(vec![]), Some((200, r#"{"ok":true}"#))));
    let mut h = host(run.clone(), vec![]);
    assert!(h.stop_session("default", "proj1").is_ok());
    let sent = run.0.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let v: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(v["name"], "proj1");
    assert_eq!(v["force"], true);
}

#[test]
fn stop_failure_and_unsupported_are_errors() {
    let mut h = host(
        Arc::new(Run(
            Mutex::new(vec![]),
            Some((400, r#"{"ok":false,"error":"x"}"#)),
        )),
        vec![],
    );
    assert_eq!(h.stop_session("d", "n").unwrap_err(), "x");
    let mut h = host(Arc::new(Run(Mutex::new(vec![]), None)), vec![]);
    assert!(h
        .stop_session("d", "n")
        .unwrap_err()
        .contains("karşılanmıyor"));
}
