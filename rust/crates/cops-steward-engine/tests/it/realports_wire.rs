//! B2 bağı kancaları: `realports_wire` karar kuralları (Python `_live_sessions`/`_resume_*`/`_oversized_resume`/`_launch_kwargs`/
//! `_main_model_effort` okumasıyla elle türetilmiş durumlar; motor durumu sahte `WireData`).
use cops_steward_core::types::{Config, Project};
use cops_steward_engine::localsess::LocalSess;
use cops_steward_engine::realports_wire::*;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct D {
    dir: PathBuf,
    cli: String,
    last: Option<Map<String, Value>>,
    cfg: Config,
    now: f64,
    logs: Mutex<Vec<String>>,
    jsonl: Option<PathBuf>,
    own_sid: Option<String>,
    manual: Vec<String>,
    until: Value,
}

fn base() -> D {
    D {
        dir: PathBuf::new(),
        cli: "claude".into(),
        last: None,
        cfg: Config::default(),
        now: 1.0e10,
        logs: Mutex::default(),
        jsonl: None,
        own_sid: None,
        manual: vec![],
        until: Value::Null,
    }
}

impl WireData for D {
    fn project_of(&self, n: &str) -> Option<String> {
        ["alfa", "beta"]
            .iter()
            .find(|p| n.starts_with(**p))
            .map(|p| p.to_string())
    }
    fn blueprint_of(&self, n: &str) -> Option<String> {
        (n == "adhoc20261031_1").then(|| "adhoc".to_string())
    }
    fn cwd_of(&self, n: &str) -> String {
        if n.starts_with("alfa") {
            self.dir.to_string_lossy().into()
        } else {
            String::new()
        }
    }
    fn project_cli(&self, _: &str) -> String {
        self.cli.clone()
    }
    fn last_launch(&self, _: &str) -> Option<Map<String, Value>> {
        self.last.clone()
    }
    fn resume_id(&self, _: &str, _: &str) -> Option<String> {
        Some("rid".into())
    }
    fn jsonl_path(&self, _: &str, _: Option<&str>) -> Option<PathBuf> {
        self.jsonl.clone()
    }
    fn idle_own_sid(&self, _: u32) -> Option<String> {
        self.own_sid.clone()
    }
    fn background_active(&self, _: &LocalSess, cwd: &str, sid: &str) -> bool {
        (cwd, sid) != ("/w", "own")
    }
    fn manual_sessions(&self, _: &str) -> Result<Vec<String>, String> {
        Ok(self.manual.clone())
    }
    fn api_block_until(&self) -> Value {
        self.until.clone()
    }
    fn project(&self, n: &str) -> Option<Project> {
        Some(Project {
            name: n.into(),
            ..Project::default()
        })
    }
    fn config(&self) -> Config {
        self.cfg.clone()
    }
    fn default_model(&self) -> String {
        "claude-sonnet-5-5".into()
    }
    fn log(&self, k: &str, _: Value) {
        self.logs.lock().unwrap().push(k.into());
    }
    fn now(&self) -> f64 {
        self.now
    }
}

fn write(dir: &std::path::Path, rows: &[Value]) -> PathBuf {
    let p = dir.join("c.jsonl");
    let body: String = rows.iter().map(|r| r.to_string() + "\n").collect();
    std::fs::write(&p, body).unwrap();
    p
}

fn user(t: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":t}})
}
fn asst(t: &str, tokens: i64) -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":t}],
      "usage":{"input_tokens":tokens,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1}}})
}

#[test]
fn same_project_registered_and_adhoc() {
    let d = base();
    assert!(same_project(&d, "alfa", "alfa20261215"));
    assert!(!same_project(&d, "alfa", "beta1"));
    // kayıtsız: blueprint ya da taban ad
    assert!(same_project(&d, "adhoc", "adhoc20261031_1"));
    assert!(same_project(&d, "zeta", "zeta20261031_2"));
    assert!(!same_project(&d, "zeta", "other20261031"));
}

#[test]
fn resume_policy_branches() {
    let t = tempfile::tempdir().unwrap();
    let mut d = base();
    d.dir = t.path().to_path_buf();
    // devirsiz kapanmış gerçek iş konuşması -> ho_on_open, taze DEĞİL
    d.jsonl = Some(write(t.path(), &[user("is"), asst("yaptim", 10)]));
    let p = resume_policy(&d, "alfa", false);
    assert_eq!((p.fresh, p.ho_on_open, p.big_context), (false, true, 0));
    assert_eq!(d.logs.lock().unwrap().clone(), ["ho_on_open"]);
    // fresh istenmişse hiçbir denetim yok
    let p = resume_policy(&d, "alfa", true);
    assert_eq!((p.fresh, p.ho_on_open, p.big_context), (true, false, 0));
    // ho_on_open ayarı act değilse devir istenmez
    d.cfg.ho_on_open = "off".into();
    let p = resume_policy(&d, "alfa", false);
    assert!(!p.ho_on_open);
    d.cfg.ho_on_open = "act".into();
    // RFH ile bitmiş + 5 dk'dan eski -> taze
    d.jsonl = Some(write(
        t.path(),
        &[user("is"), asst("READY FOR HANDOVER", 10)],
    ));
    let p = resume_policy(&d, "alfa", false);
    assert_eq!((p.fresh, p.ho_on_open, p.big_context), (true, false, 0));
    // RFH ama yazımı yeni (şimdi = dosya zamanı) -> devir bitti sayılmaz, taze değil
    d.now = std::fs::metadata(d.jsonl.as_ref().unwrap())
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        + 10.0;
    let p = resume_policy(&d, "alfa", false);
    assert!(!p.fresh);
    d.now = 1.0e10;
    // bitmiş devir + aşırı bağlam: önce RFH dalı (taze), token yazılmaz
    // aşırı bağlam: konuşma devirli DEĞİL ama has_real_user_turn yok -> yalnız boyut dalı
    d.jsonl = Some(write(
        t.path(),
        &[json!({"type":"summary"}), asst("x", 900_000)],
    ));
    d.cfg.resume_max_context_tokens = 300_000;
    let p = resume_policy(&d, "alfa", false);
    assert_eq!(
        (p.fresh, p.ho_on_open, p.big_context),
        (true, false, 900_000)
    );
    d.cfg.resume_max_context_tokens = 0;
    assert_eq!(resume_policy(&d, "alfa", false), Default::default());
    // claude dışı proje: hiçbir okuma
    d.cli = "agy".into();
    d.cfg.resume_max_context_tokens = 1;
    assert_eq!(resume_policy(&d, "alfa", false), Default::default());
}

#[test]
fn start_body_carries_registered_launch() {
    let mut d = base();
    let b = start_body(&d, "alfa", "m", "e", true);
    assert_eq!(
        b,
        json!({"name":"alfa","model":"m","effort":"e","fresh":true,"lang":"tr"})
    );
    d.last = serde_json::from_value(json!({"cli":"ucli","cli_opts":{"service":"evren"},"permission_mode":"allow-edit","model":"x","effort":"hi"})).unwrap();
    let b = start_body(&d, "alfa", "m", "e", false);
    assert_eq!(b["cli"], "ucli");
    assert_eq!(b["cli_opts"], json!({"service":"evren"}));
    assert_eq!(b["permission_mode"], "allow-edit");
    assert_eq!(b["model"], "x");
    assert_eq!(b["effort"], "hi");
    // agy kaydı roster'ı geçemez
    d.last = serde_json::from_value(json!({"cli":"agy"})).unwrap();
    assert_eq!(start_body(&d, "alfa", "m", "e", false).get("cli"), None);
}

#[test]
fn main_model_effort_fills_claude_defaults() {
    let mut d = base();
    d.cfg.planned_model = String::new();
    d.cfg.planned_effort = String::new();
    assert_eq!(
        main_model_effort(&d, "alfa", "alfa1"),
        ("claude-sonnet-5-5".into(), "medium".into())
    );
    d.cli = "codex".into();
    assert_eq!(
        main_model_effort(&d, "alfa", "alfa1"),
        (String::new(), String::new())
    );
}

#[test]
fn jsonl_of_only_an_idle_claude_process_with_a_known_conversation() {
    let t = tempfile::tempdir().unwrap();
    let mut d = base();
    d.jsonl = Some(t.path().join("x.jsonl"));
    let s = |cli: &str| LocalSess {
        name: "alfa".into(),
        cli: cli.into(),
        cwd: "/w".into(),
        sid: None,
        pid: 1,
    };
    // `resume_id` "rid" dese de sürecin kendi konuşması bilinmiyorsa (kayıt yok ya da boşta değil) yol yok, iş var sayılır
    assert!(jsonl_of(&d, &s("claude")).is_none());
    assert!(background_active(&d, &s("claude")));
    d.own_sid = Some("own".into());
    assert!(jsonl_of(&d, &s("claude")).is_some());
    assert!(!background_active(&d, &s("claude")));
    assert!(jsonl_of(&d, &s("codex")).is_none());
}

/// py `_start_refusal`: elle açılmış oturum > model/API kapısı > geri çekilme.
#[test]
fn start_refusal_gates_in_order() {
    let fails = Mutex::new(cops_steward_core::launch::StartFails::new());
    let mut d = base();
    assert_eq!(start_refusal(&d, "alfa", false, &fails), None);
    fails.lock().unwrap().note("alfa", false, d.now - 100.0);
    let r = start_refusal(&d, "alfa", false, &fails).unwrap();
    assert_eq!(
        r,
        json!({"ok": false, "error": "start backoff: retry in 500s", "code": "start_backoff", "retry_in": 500})
    );
    let rec = |service: &str| {
        let v = json!({"cli": "ucli", "model": "claude-x", "cli_opts": {"service": service}});
        v.as_object().cloned()
    };
    d.last = rec("evren");
    assert_eq!(
        start_refusal(&d, "alfa", false, &fails).unwrap()["code"],
        "model_endpoint_mismatch"
    );
    d.last = rec("claude");
    d.until = json!("9999-01-01");
    assert_eq!(
        start_refusal(&d, "alfa", false, &fails).unwrap()["code"],
        "anthropic_api_blocked"
    );
    d.manual = vec!["alfa_x".into()];
    let r = start_refusal(&d, "alfa", false, &fails).unwrap();
    assert_eq!(
        (&r["code"], &r["sessions"]),
        (&json!("manual_session_running"), &json!(["alfa_x"]))
    );
    assert_eq!(
        r["error"],
        "'alfa': the owner's own session is running (alfa_x); steward does not touch it"
    );
    // TAM ad (respawn): elle açılmış oturum denetimi yok
    assert_eq!(
        start_refusal(&d, "alfa", true, &fails).unwrap()["code"],
        "anthropic_api_blocked"
    );
    assert_eq!(
        *d.logs.lock().unwrap(),
        ["api_blocked", "api_blocked", "manual_hold", "api_blocked"]
    );
}

#[test]
fn act_handover_hook_invalidates_after_each_call_even_on_error() {
    let n = Arc::new(Mutex::new(0));
    let n2 = n.clone();
    let mut h = act_handover_hook(
        Box::new(|name, _| json!({"ok": name == "a", "error": "x"})),
        Box::new(move || *n2.lock().unwrap() += 1),
    );
    assert_eq!(h("a", "")["ok"], true);
    assert_eq!(h("b", "")["ok"], false);
    assert_eq!(*n.lock().unwrap(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn act_handover_hook_runs_inside_a_multi_thread_runtime() {
    let n = Arc::new(Mutex::new(0));
    let n2 = n.clone();
    let mut h = act_handover_hook(
        Box::new(|_, _| json!({"ok": true})),
        Box::new(move || *n2.lock().unwrap() += 1),
    );
    assert_eq!(h("a", "")["ok"], true);
    assert_eq!(*n.lock().unwrap(), 1);
}

#[test]
fn sess_ports_share_one_runner_and_build_separate_hooks() {
    use cops_session_svc::Kind;
    use cops_state::Json;
    use cops_steward_engine::realfx::SessOps;
    use cops_steward_engine::realports_sess::SessRunner;
    struct R(Mutex<Vec<String>>);
    impl SessRunner for R {
        fn run(&self, k: Kind, b: &Json) -> Option<(u16, Json)> {
            self.0
                .lock()
                .unwrap()
                .push(format!("{:?}:{}", k == Kind::Stop, b.to_compact()));
            Some((200, Json::parse(r#"{"ok":true}"#).unwrap()))
        }
    }
    let r = Arc::new(R(Mutex::default()));
    let dir = tempfile::tempdir().unwrap();
    let cfg = cops_procscan::Config::for_dirs(dir.path(), dir.path());
    let built = Arc::new(Mutex::new(0));
    let b2 = built.clone();
    let d: Arc<dyn WireData> = Arc::new(base());
    let (_dp, mut ops) = sess_ports(
        r.clone(),
        cfg,
        cops_tmux::Tmux::with_socket("cops-test-none"),
        || {
            *b2.lock().unwrap() += 1;
            sess_hooks(
                d.clone(),
                Extra {
                    act_handover: Box::new(|_, _| json!({"ok": true})),
                    mark_card_stale: Box::new(|_| {}),
                    has_periodic_label: Box::new(|_| false),
                    brain_start_fresh: Box::new(|| json!({"ok": true})),
                    note_ho_pending: Box::new(|_| {}),
                    sleeper: Box::new(|_| {}),
                },
            )
        },
    );
    assert_eq!(*built.lock().unwrap(), 2);
    assert_eq!(ops.act_stop("alfa", true)["ok"], true);
    assert_eq!(r.0.lock().unwrap().len(), 1);
    assert!(r.0.lock().unwrap()[0].starts_with("true:"));
}

#[test]
fn real_extra_reads_and_writes_state_files() {
    use cops_steward_engine::realports_wire::{
        has_label, mark_card_stale, note_ho_pending, real_extra, RealExtraParts,
    };
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    std::fs::create_dir_all(dir.join("steward/cards")).unwrap();
    std::fs::write(
        dir.join("steward/state.json"),
        r#"{"ho_pending":{"old":1.0}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("steward/cards/alfa.json"),
        r#"{"summary":"s","stale":false}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("labels.json"),
        r#"{"version":1,"defs":{},"assign":{"alfa":["periodic","x"],"beta":["x"]}}"#,
    )
    .unwrap();
    assert!(has_label(dir, "alfa", "periodic"));
    assert!(!has_label(dir, "beta", "periodic"));
    assert!(!has_label(dir, "yok", "periodic"));
    // kart: bayat işaretlenir, ikinci çağrı ve kartsız ad no-op (Python `mark_card_stale` dönüşü)
    assert!(mark_card_stale(dir, "alfa"));
    assert!(!mark_card_stale(dir, "alfa"));
    assert!(!mark_card_stale(dir, "yok"));
    let card: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("steward/cards/alfa.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(card["stale"], true);
    assert_eq!(card["summary"], "s");
    // ho_pending: var olan anahtarlar korunur
    assert!(note_ho_pending(dir, "default", "alfa20261215", 42.0));
    let st: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("steward/state.json")).unwrap())
            .unwrap();
    assert_eq!(st["ho_pending"], json!({"old": 1.0, "alfa20261215": 42.0}));
    // real_extra aynı parçaları kancalara bağlar
    let mut x = real_extra(RealExtraParts {
        dir: dir.to_path_buf(),
        sid: "default".into(),
        clock: Arc::new(|| 99.0),
        act_handover: Box::new(|_, _| json!({"ok": true})),
        brain_start_fresh: Box::new(|| json!({"ok": true})),
        sleeper: Box::new(|_| {}),
    });
    assert!((x.has_periodic_label)("alfa"));
    (x.note_ho_pending)("zeta1");
    let st: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("steward/state.json")).unwrap())
            .unwrap();
    assert_eq!(st["ho_pending"]["zeta1"], 99.0);
}
