//! Dilim 77: sahibin işletme uçları (`realports_ops`) geçici dizinde, sahte oturum kapılarıyla (tmux/ağ/süreç YOK): neyin yazıldığı,
//! neyin hiç yazılmadan Python'a kaldığı, durdurmanın tam adla ve devirle yapıldığı.
use cops_ep_steward::post::EngineOut;
use cops_state::Json;
use cops_steward_engine::gate::GateOwned;
use cops_steward_engine::httpface::{question_endpoint, read_endpoint, write_endpoint, Ctx};
use cops_steward_engine::localsess::{Local, LocalSess};
use cops_steward_engine::manualtour::manual_tour;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::realfx::{DirectivePorts, RealEffects, SessOps};
use cops_steward_engine::realports_get::RuntimeBook;
use cops_steward_engine::realports_ops::{tick_reply, Ops, OpsParts, Page, Probe, TickAsk};
use cops_steward_engine::realports_post::{PostFace, RealPosts};
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::shadow::Sources;
use cops_steward_engine::shadowdb::ShadowRow;
use cops_steward_engine::tickloop::TickReport;
use cops_steward_engine::tourrun::TourPorts;
use cops_steward_engine::views::LocalFacts;
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct World {
    live: Vec<LocalSess>,
    calls: Vec<String>,
    stop_refused: bool,
    no_proc: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn w(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
    fn call(&self, what: String) {
        self.w().calls.push(what);
    }
    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.w().calls)
    }
    fn find(&self, name: &str) -> Option<LocalSess> {
        self.w().live.iter().find(|s| s.name == name).cloned()
    }
}

/// `ucli`: gönderim kutu denetimi istemez, sahte ekran gerekmez.
fn sess(name: &str) -> LocalSess {
    LocalSess {
        name: name.into(),
        cli: "ucli".into(),
        cwd: String::new(),
        sid: None,
        pid: 7,
    }
}

impl Local for Fake {
    fn session(&mut self, name: &str) -> Option<LocalSess> {
        self.find(name)
    }
    fn tmux_backed(&mut self, _: u32) -> bool {
        true
    }
    fn pane_ansi(&mut self, _: &str) -> Option<String> {
        None
    }
    fn open_dialog_reason(&mut self, _: &LocalSess) -> String {
        String::new()
    }
    fn send_text(&mut self, name: &str, _: &str, _: f64) -> bool {
        self.call(format!("send {name}"));
        true
    }
}

impl DirectivePorts for Fake {
    fn live_sessions(&mut self, target: &str) -> Vec<LocalSess> {
        let base = |n: &str| n.starts_with(target);
        self.w()
            .live
            .iter()
            .filter(|s| base(&s.name))
            .cloned()
            .collect()
    }
    fn running(&mut self, name: &str) -> Option<LocalSess> {
        self.find(name)
    }
    fn session_waiting(&mut self, _: &LocalSess) -> bool {
        false
    }
    fn live_ho_done(&mut self, _: &LocalSess) -> bool {
        false
    }
    fn start_refusal(&mut self, _: &str) -> Option<Value> {
        None
    }
    fn stop_exact_and_wait(&mut self, name: &str, _: &str) -> Option<Value> {
        self.call(format!("stop_wait {name}"));
        if self.w().stop_refused {
            return Some(json!({"ok": false, "code": "stop_not_gone"}));
        }
        self.w().live.retain(|s| s.name != name);
        None
    }
    fn main_model_effort(&mut self, _: &str, _: &str) -> (String, String) {
        ("faz".into(), "medium".into())
    }
    fn ensure_running(&mut self, target: &str, model: &str, effort: &str, _: bool) -> Value {
        self.call(format!("start {target} {model}/{effort}"));
        self.w().live.push(sess(target));
        json!({"ok": true, "started": true})
    }
    fn proc_born(&mut self, _: u32) -> f64 {
        0.0
    }
}

impl SessOps for Fake {
    fn running(&mut self, name: &str) -> Option<LocalSess> {
        self.find(name)
    }
    fn session_waiting(&mut self, _: &LocalSess) -> String {
        String::new()
    }
    fn resolved_local_name(&mut self, name: &str) -> String {
        name.into()
    }
    fn act_handover(&mut self, name: &str, _: &str) -> Value {
        self.call(format!("handover {name}"));
        json!({"ok": true, "name": name})
    }
    fn act_stop(&mut self, name: &str, exact: bool) -> Value {
        self.call(format!("stop {name} exact={exact}"));
        json!({"ok": true})
    }
    fn brain_start_fresh(&mut self) -> Value {
        json!({"ok": false})
    }
    fn main_model_effort(&mut self, _: &str, _: &str) -> (String, String) {
        Default::default()
    }
    fn ensure_running_fresh_exact(&mut self, _: &str, _: &str, _: &str) -> Value {
        json!({"ok": false})
    }
    fn mark_card_stale(&mut self, _: &str) {}
    fn has_periodic_label(&mut self, _: &str) -> bool {
        false
    }
}

impl Probe for Fake {
    fn sessions(&mut self) -> Option<Vec<LocalSess>> {
        let w = self.w();
        (!w.no_proc).then(|| w.live.clone())
    }
    fn busy(&mut self, _: &LocalSess) -> bool {
        false
    }
    fn background(&mut self, _: &LocalSess) -> bool {
        false
    }
    fn long_shells(&mut self, _: &[LocalSess]) -> Vec<(String, String, f64)> {
        Vec::new()
    }
    fn dialog_reason(&mut self, _: &LocalSess) -> String {
        String::new()
    }
    fn pane(&mut self, _: &str) -> String {
        String::new()
    }
}

struct NoRemote;

impl RemoteIo for NoRemote {
    fn rows(&mut self, _: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn post_raw(&mut self, _: &str, _: &str, _: &Value, _: f64) -> (Value, u16) {
        panic!("ağ yok")
    }
}

fn parts(dir: &Path, sid: &str, fake: &Fake) -> Option<OpsParts> {
    let r = Reader::new(dir);
    let s = r.settings().ok()?;
    let mut cfg = r.config(&s, sid).ok()?;
    cfg.brain_name = "degnekci".into();
    let gate = || {
        let index = r.ownership_index(&s).ok()?;
        Some(GateOwned {
            sid: sid.into(),
            role: cfg.role.clone(),
            world: r.world(sid, &cfg, &index, &r.state(sid).ok()?, None),
            cfg: cfg.clone(),
            known_hosts: Default::default(),
            fresh_auto: Default::default(),
            fresh_human: Default::default(),
            blueprints: Default::default(),
        })
    };
    let fx = RealEffects::new(
        dir,
        sid,
        "",
        r.projects(sid).ok()?,
        Box::new(|| 1000.0),
        Box::new(|n| "0".repeat(2 * n)),
    )
    .with_gate(gate()?)
    .with_local(Box::new(fake.clone()))
    .with_directive(Box::new(fake.clone()))
    .with_sleeper(Box::new(|_| {}))
    .with_detail_runner(Arc::new(|_: &str| Ok(String::new())), true)
    .with_notifier(Box::new(|_| true));
    Some(OpsParts {
        gate: gate()?,
        fx,
        dir: Box::new(fake.clone()),
        sess: Box::new(fake.clone()),
        probe: Box::new(fake.clone()),
        io: Box::new(NoRemote),
        asked_model: Arc::new(|_, m, e| (format!("istenen-{m}"), e.to_string())),
        cli_of: Box::new(|_| "claude".into()),
    })
}

struct Bench {
    tmp: tempfile::TempDir,
    book: Arc<RuntimeBook>,
    state: PathBuf,
    todo: PathBuf,
    fake: Fake,
    ctx: Ctx,
}

const QUESTION: &str = r#"[{"id": "q1", "project": "p1", "text": "hangisi?", "status": "open", "key": "anahtar1", "created_at": 1.0}]"#;

fn bench() -> Bench {
    bench_with(None)
}

fn bench_with(ticks: Option<Sender<TickAsk>>) -> Bench {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let cwd = tmp.path().join("p1");
    std::fs::create_dir_all(state.join("steward")).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    let todo = cwd.join("TODO.md");
    std::fs::write(&todo, "# TODO\n").unwrap();
    let w = |rel: &str, text: &str| std::fs::write(state.join(rel), text).unwrap();
    w(
        "settings.json",
        r#"{"steward": {"enabled": true, "mode": "act", "engine": "rust"}}"#,
    );
    w(
        "steward/projects.json",
        r#"{"p1": {"phase": "planned", "priority": 1}, "uzak": {"phase": "planned", "priority": 2, "host": "node_b"}}"#,
    );
    w("steward/questions.json", QUESTION);
    let row = |n: &str, c: &Path| format!("{n}\t{}\tm\n", c.display());
    w(
        "roster.tsv",
        &format!("name\tcwd\tmodel\n{}", row("p1", &cwd)),
    );
    w("models.tsv", "name\tmodel\np1\tm\n");
    let (fake, book) = (Fake::default(), Arc::new(RuntimeBook::default()));
    book.set_held(["default".to_string()].into());
    let (d, f) = (state.clone(), fake.clone());
    let ops = Ops::new(
        state.clone(),
        book.clone(),
        Arc::new(move |sid: &str| parts(&d, sid, &f)),
        ticks,
    );
    let mut scan = cops_procscan::Config::for_dirs(&tmp.path().join("home"), &state);
    scan.proc_root = tmp.path().join("proc");
    std::fs::create_dir_all(&scan.proc_root).unwrap();
    let ctx = Ctx {
        state_dir: state.clone(),
        db_path: state.join("steward_engine.db"),
        secret: "k".into(),
        plus: None,
        post: Some(Arc::new(RealPosts {
            state_dir: state.clone(),
            scan,
            book: book.clone(),
            remote: None,
            brain: None,
            default_model: Some(Arc::new(|c: &str| format!("varsayilan-{c}"))),
            ops: Some(ops),
        })),
    };
    Bench {
        tmp,
        book,
        state,
        todo,
        fake,
        ctx,
    }
}

impl Bench {
    fn post(&self, what: &str, body: Value) -> Option<Value> {
        let target = format!("/api/steward/{what}");
        let raw = body.to_string();
        let (code, _, out) =
            write_endpoint(&self.ctx, "POST", &target, Some("k"), Some(raw.as_bytes()))?;
        assert_eq!(code, 200, "{}", String::from_utf8_lossy(&out));
        Some(serde_json::from_slice(&out).unwrap())
    }
    fn read(&self, rel: &str) -> Value {
        let text = std::fs::read_to_string(self.state.join(rel)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }
    fn page(&self, target: &str, form: &str, secret: Option<&str>) -> Option<(u16, String)> {
        let (code, _, html) =
            question_endpoint(&self.ctx, "POST", target, secret, Some(form.as_bytes()))?;
        Some((code, String::from_utf8(html).unwrap()))
    }
    fn status(&self, id: &str) -> Option<Value> {
        let t = format!("/api/steward/directive/status?id={id}");
        let (_, _, out) = read_endpoint(&self.ctx, "GET", &t, Some("k"))?;
        Some(serde_json::from_slice(&out).unwrap())
    }
}

#[test]
fn owner_answer_and_question_are_stored() {
    let b = bench();
    let r = b
        .post("answer", json!({"id": "q1", "answer": "ikincisi"}))
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert!(
        r["question"].get("key").is_none(),
        "anahtar yanıta girmez: {r}"
    );
    let q = &b.read("steward/questions.json")[0];
    assert_eq!(
        (&q["answer"], &q["answered_by"]),
        (&json!("ikincisi"), &json!("owner_panel"))
    );
    assert_eq!(
        b.post("answer", json!({"id": "yok", "answer": "x"}))
            .unwrap()["ok"],
        false
    );
    let r = b
        .post("ask", json!({"project": "p1", "text": "yeni soru?"}))
        .unwrap();
    assert_eq!((&r["ok"], &r["notified"]), (&json!(true), &json!(true)));
    assert_eq!(
        b.read("steward/questions.json").as_array().unwrap().len(),
        2
    );
    assert!(b.fake.calls().is_empty(), "oturuma dokunulmaz");
}

#[test]
fn phone_answer_needs_the_question_key() {
    let b = bench();
    assert!(b.page("/q/q1?k=anahtar1", "answer=a", None).is_none());
    assert_eq!(
        b.page("/q/q1?k=yanlis", "answer=a", Some("k")).unwrap().0,
        401
    );
    assert_eq!(
        b.page("/q/q1?k=anahtar1", "answer=", Some("k")).unwrap().0,
        400
    );
    assert!(b.page("/q/yok?k=anahtar1", "answer=a", Some("k")).is_none());
    assert_eq!(b.read("steward/questions.json")[0]["status"], "open");
    let (code, _) = b
        .page("/q/q1?k=anahtar1", "answer=evet+ikincisi", Some("k"))
        .unwrap();
    assert_eq!(code, 200);
    let q = &b.read("steward/questions.json")[0];
    assert_eq!(
        (&q["answer"], &q["answered_by"]),
        (&json!("evet ikincisi"), &json!("owner_phone"))
    );
}

/// Uzak host'lu hedef ve okunamayan süreç listesi: hiçbir şey yazılmadan Python'a.
#[test]
fn unsupported_targets_pass_before_any_write() {
    let b = bench();
    let before = b.read("steward/projects.json");
    for what in ["directive", "restart", "stop", "handover"] {
        assert!(b.post(what, json!({"name": "uzak", "text": "x"})).is_none());
    }
    b.fake.w().no_proc = true;
    assert!(b
        .post("directive", json!({"name": "p1", "text": "x"}))
        .is_none());
    assert!(b.fake.calls().is_empty());
    assert_eq!(b.read("steward/projects.json"), before);
    assert_eq!(std::fs::read_to_string(&b.todo).unwrap(), "# TODO\n");
    assert!(b.post("tick", json!({})).is_none(), "tick kanalı yok");
}

#[test]
fn directive_starts_sends_and_is_not_repeated() {
    let b = bench();
    let body = json!({"name": "p1", "text": "tabloyu düzelt", "_did": "0123456789ab"});
    let r = b.post("directive", body.clone()).unwrap();
    assert_eq!(
        (&r["ok"], &r["todo"]),
        (&json!(true), &json!("added")),
        "{r}"
    );
    assert_eq!(b.fake.calls(), ["start p1 faz/medium", "send p1"]);
    let again = b.post("directive", body).unwrap();
    assert_eq!(again["duplicate"], true);
    assert!(b.fake.calls().is_empty());
    let todo = std::fs::read_to_string(&b.todo).unwrap();
    assert_eq!(todo.matches("direktif 0123456789ab").count(), 1, "{todo}");
    // bilinmeyen ad açılmaz
    let r = b
        .post("directive", json!({"name": "hicyok", "text": "x"}))
        .unwrap();
    assert_eq!(r["error"], "unknown session/project");
}

/// Kapalı oturuma kuyruklu yönerge: hemen `queued`, sonra arka planda teslim; kayıt motorun kendi dosyasında.
#[test]
fn queued_directive_is_delivered_in_the_background() {
    let b = bench();
    let r = b
        .post(
            "directive",
            json!({"name": "p1", "text": "başla", "queue": true, "model": "opus"}),
        )
        .unwrap();
    assert_eq!(r["status"], "queued", "{r}");
    let id = r["id"].as_str().unwrap().to_string();
    let mut st = Value::Null;
    for _ in 0..400 {
        st = b.status(&id).unwrap();
        if st["status"] != "queued" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(st["status"], "delivered", "{st}");
    assert_eq!(b.fake.calls(), ["start p1 istenen-opus/", "send p1"]);
    assert!(b.state.join("steward/deliveries-engine.json").is_file());
    assert!(!b.state.join("steward/deliveries.json").exists());
    assert!(
        b.status("ffffffffffff").is_none(),
        "bilinmeyen kayıt Python'a"
    );
}

#[test]
fn stop_hands_over_projects_and_uses_exact_names() {
    let b = bench();
    // kayıtlı proje: öldürme yok, devir + kapatma izi
    b.fake.w().live = vec![sess("p1"), sess("baska")];
    let r = b.post("stop", json!({"name": "p1"})).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(b.fake.calls(), ["handover p1"]);
    let st = b.read("steward/state.json");
    assert_eq!(st["ho_close"]["p1"], "p1");
    assert!(st["ho_pending"]["p1"].is_number());
    // insanın `force`u ve kayıtsız oturum: yalnız tam adla
    b.post("stop", json!({"name": "p1", "force": true}))
        .unwrap();
    b.post("stop", json!({"name": "baska"})).unwrap();
    assert_eq!(
        b.fake.calls(),
        ["stop p1 exact=true", "stop baska exact=true"]
    );
    b.post("handover", json!({"name": "p1"})).unwrap();
    assert_eq!(b.fake.calls(), ["handover p1"]);
}

/// Eski süreç çıkmadıysa yönerge gitmez, ikinci oturum açılmaz.
#[test]
fn restart_waits_for_the_old_process() {
    let b = bench();
    b.fake.w().live = vec![sess("p1")];
    b.fake.w().stop_refused = true;
    let r = b.post("restart", json!({"name": "p1"})).unwrap();
    assert_eq!(r["code"], "stop_not_gone", "{r}");
    assert_eq!(b.fake.calls(), ["stop_wait p1"]);
    b.fake.w().stop_refused = false;
    let r = b.post("restart", json!({"name": "p1"})).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(
        b.fake.calls(),
        ["stop_wait p1", "start p1 faz/medium", "send p1"]
    );
}

/// Bayrak Python'dayken ya da kilit yokken hiçbir uç işlemez.
#[test]
fn python_identity_is_never_touched() {
    let b = bench();
    std::fs::write(
        b.state.join("settings.json"),
        r#"{"steward": {"enabled": true}}"#,
    )
    .unwrap();
    assert!(b
        .post("answer", json!({"id": "q1", "answer": "x"}))
        .is_none());
    assert!(b.post("stop", json!({"name": "p1"})).is_none());
    assert!(b.page("/q/q1?k=anahtar1", "answer=a", Some("k")).is_none());
    assert_eq!(b.read("steward/questions.json")[0]["status"], "open");
    assert!(b.fake.calls().is_empty());
}

/// Soru sayfasında düşen işleyici: "Python'a" işareti yok, yinelenmez.
#[test]
fn crashed_page_is_an_error() {
    struct Crash;
    impl PostFace for Crash {
        fn post(&self, _: &str, _: &str, _: &Json) -> EngineOut {
            EngineOut::Pass
        }
        fn question(&self, _: &str, _: &str, _: &str, _: &str) -> Page {
            panic!("deneme")
        }
    }
    let b = bench();
    let ctx = Ctx {
        post: Some(Arc::new(Crash)),
        ..b.ctx.clone()
    };
    let r = question_endpoint(&ctx, "POST", "/q/q1", Some("k"), Some(b"answer=a"));
    assert_eq!(r.unwrap().0, 500);
}

#[test]
fn tick_reply_has_the_python_shape() {
    let row = ShadowRow {
        sid: "default".into(),
        at: 5.0,
        mode: "act".into(),
        actions: r#"[{"kind": "start", "name": "p1", "reason": "cadence"}]"#.into(),
        dry: r#"[{"kind": "nudge", "name": "p2", "reason": "r"}]"#.into(),
        ..ShadowRow::default()
    };
    let mut rep = TickReport {
        sid: "default".into(),
        state: "applied".into(),
        forced_observe: false,
        results: vec![
            json!({"kind": "start", "name": "p1", "result": {"ok": false, "error": "e"}}),
        ],
        error: String::new(),
        kick: false,
    };
    let v = tick_reply(&row, &rep);
    assert_eq!(
        v["actions"],
        json!([{"kind": "start", "name": "p1", "reason": "cadence", "ok": false, "detail": "e"}])
    );
    assert_eq!((&v["ok"], &v["started"]), (&json!(true), &json!(1)));
    assert_eq!(v["dry"][0]["dry"], true);
    rep.state = "precheck:x".into();
    rep.results.clear();
    let v = tick_reply(&row, &rep);
    assert_eq!((&v["ok"], &v["error"]), (&json!(false), &json!("x")));
    assert_eq!(v["dry"], json!([]));
}

/// `reviewer-where` cevabı oturuma değil projeye yazılır; tanınmayan cevap projeyi değiştirmez. Telefondan da aynı.
#[test]
fn reviewer_where_answer_is_written_to_the_project() {
    let b = bench();
    let copy = b.tmp.path().join("kopya");
    let ask = |project: &str| {
        let q = json!([{"id": "w1", "project": project, "text": "uzak: node_b uzak host'unda. Reviewer üzerinde nerede çalışsın?", "status": "open", "key": "anahtar2",
                        "created_at": 1.0, "source": "reviewer-where"}]);
        std::fs::write(b.state.join("steward/questions.json"), q.to_string()).unwrap();
    };
    let project = || b.read("steward/projects.json")["uzak"].clone();
    let events = || std::fs::read_to_string(b.state.join("steward/log.jsonl")).unwrap();

    ask("uzak");
    let answer = format!("yerel {}/", copy.display());
    let r = b.post("answer", json!({"id": "w1", "answer": answer}));
    let r = r.unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert!(
        r.get("persisted").is_none(),
        "proje dosyasına yazılmaz: {r}"
    );
    assert_eq!(project()["review_where"], "local");
    assert_eq!(project()["local_path"], json!(copy));
    assert_eq!(project()["host"], "node_b");
    let q = &b.read("steward/questions.json")[0];
    assert!(q["delivered_at"].as_f64().unwrap() > 0.0, "{q}");
    assert!(
        events().contains(r#""event": "review_where""#),
        "{}",
        events()
    );

    ask("uzak");
    let page = b.page("/q/w1?k=anahtar2", "answer=uzak", Some("k"));
    assert_eq!(page.unwrap().0, 200);
    assert_eq!(project()["review_where"], "remote");

    ask("uzak");
    b.post("answer", json!({"id": "w1", "answer": "bilmem"}))
        .unwrap();
    assert_eq!(project()["review_where"], "remote");
    // silinmiş proje geri gelmez, cevap yine kayıtta
    ask("silinmis");
    b.post("answer", json!({"id": "w1", "answer": "uzak"}))
        .unwrap();
    assert!(b.read("steward/projects.json").get("silinmis").is_none());
    assert_eq!(b.read("steward/questions.json")[0]["answer"], "uzak");
    assert!(events().contains("review_where_failed"));
    assert!(b.fake.calls().is_empty(), "oturuma iletilmez");
}

/// Roster'da olmayan proje: klasör + git + GOAL.md + roster/models satırı + değnekçi kaydı; oturum açılmaz.
#[test]
fn new_project_is_registered_in_the_roster() {
    let b = bench();
    let cwd = b.tmp.path().join("yeni");
    let r = b
        .post(
            "register",
            json!({"name": "yeni", "cwd": cwd, "goal": "bir amaç"}),
        )
        .unwrap();
    assert_eq!(
        (&r["ok"], &r["roster"]),
        (&json!(true), &json!({"ok": true})),
        "{r}"
    );
    assert!(cwd.join(".git").is_dir() && cwd.join("GOAL.md").is_file());
    let tsv = |f: &str| std::fs::read_to_string(b.state.join(f)).unwrap();
    let row = format!("yeni\t{}\tvarsayilan-claude\tclaude\n", cwd.display());
    assert!(tsv("roster.tsv").ends_with(&row), "{}", tsv("roster.tsv"));
    assert!(tsv("models.tsv").ends_with("yeni\tvarsayilan-claude\n"));
    assert!(b.read("steward/projects.json")["yeni"].is_object());
    // Python `_register_project`in reddi aynen döner, değnekçi kaydı açılmaz
    let bad = b
        .post(
            "register",
            json!({"name": "Kotu-ad", "cwd": b.tmp.path().join("kotu")}),
        )
        .unwrap();
    assert_eq!(bad["ok"], false, "{bad}");
    assert!(b.read("steward/projects.json").get("Kotu-ad").is_none());
    assert!(!tsv("roster.tsv").contains("Kotu-ad"));
    assert!(b.fake.calls().is_empty());
}

/// Hedefin motoru Rust: yalnız kilidi bu süreçteyse silinir.
#[test]
fn rust_identity_is_removed_only_by_its_lock_holder() {
    let b = bench();
    let settings = r#"{"steward": {"enabled": true, "engine": "rust"}, "stewards": {"iso": {"enabled": "off", "engine": "rust"}}}"#;
    std::fs::write(b.state.join("settings.json"), settings).unwrap();
    let root = b.state.join("steward/stewards/iso");
    std::fs::create_dir_all(&root).unwrap();
    let body = json!({"target": "iso"});
    assert!(b.post("identity/remove", body.clone()).is_none());
    assert!(root.is_dir());
    let held = ["default", "iso"].map(str::to_string);
    b.book.set_held(held.into());
    let r = b.post("identity/remove", body).unwrap();
    assert_eq!((&r["ok"], &r["removed"]), (&json!(true), &json!("iso")));
    assert!(!root.exists());
    assert!(b.read("settings.json")["stewards"].get("iso").is_none());
}

#[test]
fn manual_tour_goes_to_the_main_loop() {
    let (tx, rx) = std::sync::mpsc::channel::<TickAsk>();
    let b = bench_with(Some(tx));
    let main = std::thread::spawn(move || {
        for _ in 0..2 {
            let ask = rx.recv().unwrap();
            assert!(ask.claim());
            ask.answer(json!({"ok": true, "sid": ask.sid, "tour": ask.tour}));
        }
    });
    let want = |tour: bool| json!({"ok": true, "sid": "default", "tour": tour});
    assert_eq!(b.post("tour", json!({})).unwrap(), want(true));
    assert_eq!(b.post("tick", json!({})).unwrap(), want(false));
    main.join().unwrap();
}

impl TourPorts for Fake {
    fn brain_start(&mut self) -> Value {
        self.call("brain_start".into());
        self.w().live.push(sess("degnekci"));
        json!({"ok": true, "started": true})
    }
    fn notools_recover(&mut self) -> Option<Value> {
        None
    }
    fn enrich(&mut self, item: &Map<String, Value>) -> Map<String, Value> {
        self.call(format!("item {}", item["kind"]));
        item.clone()
    }
    fn stop_brain(&mut self) -> Value {
        json!({"ok": false})
    }
}

struct NoRows;

impl Sources for NoRows {
    fn status_rows(&mut self) -> Result<Vec<Map<String, Value>>, String> {
        Ok(vec![])
    }
    fn local_facts(&mut self, _: &[Map<String, Value>]) -> IndexMap<String, LocalFacts> {
        IndexMap::new()
    }
}

/// Elle tur maddesiz de gider; `ask_gate` açıkken gösterilen sahip sorusu sayılır (en çok iki tur).
#[test]
fn manual_tour_collects_items_and_counts_shown_questions() {
    let b = bench();
    let reader = Reader::new(&b.state);
    let tour = |now: f64| {
        let mut fx = parts(&b.state, "default", &b.fake).unwrap().fx;
        fx = fx.with_tour(Box::new(b.fake.clone()));
        let r = manual_tour(&reader, &mut NoRows, &mut fx, "default", &|| now);
        assert_eq!(r["ok"], true, "{r}");
        (r["items"].clone(), b.fake.calls())
    };
    let (n, calls) = tour(5000.0);
    assert_eq!(n, 0);
    assert_eq!(calls, ["brain_start", "send degnekci"]);
    assert!(b.read("steward/state.json").get("ask_seen").is_none());
    std::fs::write(
        b.state.join("settings.json"),
        r#"{"steward": {"enabled": true, "mode": "act", "engine": "rust", "ask_gate": "shadow"}}"#,
    )
    .unwrap();
    let (n, calls) = tour(6000.0);
    assert_eq!(n, 1);
    assert_eq!(calls, ["brain_start", "item \"ask\"", "send degnekci"]);
    let seen = &b.read("steward/state.json")["ask_seen"]["q1"];
    assert_eq!((&seen["n"], &seen["at"]), (&json!(1), &json!(6000.0)));
    assert_eq!(tour(6060.0).0, 0, "yarım saat içinde yinelenmez");
    // okunamayan durum: beyin açılmaz
    std::fs::write(b.state.join("steward/state.json"), "{bozuk").unwrap();
    let mut fx = parts(&b.state, "default", &b.fake);
    if let Some(p) = fx.as_mut() {
        let r = manual_tour(&reader, &mut NoRows, &mut p.fx, "default", &|| 9000.0);
        assert_eq!(r["ok"], false, "{r}");
    }
    assert!(b.fake.calls().is_empty());
}
