//! `ComposedHoStopIo` bağ testleri: her `HoStopIo` yöntemi doğru porta/gerçek işleve gider. Gerçek `plan_stop`/`apply_stop`/`apply_handover`
//! (rsprov), gerçek motor `human_stop_with_ho` ve gerçek `ep-orch` uzak bekleme döngüsü çalışır; dış dünya sahte.
use cops_ep_session::handover_apply::{HandoverIo, SessionFacts};
use cops_ep_session::ho_stop::{HoProc, HoStopIo, Kind, PyExc, R};
use cops_ep_session::{Ctx, Host, KillResult, Opened, Proc, SpawnErr};
use cops_ho_stop_hook::compose::{
    json_to_value, rows_to_json, value_to_json, ComposedHoStopIo, EngineBinder, HoRuntime,
    LocalFacts, RemoteWorld, SessionBinder, SessionWorld,
};
use cops_providers::LiveSnapshot;
use cops_state::{Backend, Json, StateDir, StateDocs, TestEnv};
use cops_steward_core::types::{Config, Project, World};
use cops_steward_engine::apply::DirectiveReq;
use cops_steward_engine::directive_in::{DirCtx, DirPorts};
use cops_steward_engine::gate::GateOwned;
use cops_steward_engine::localsess::LocalSess;
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::tododoc::DocEnv;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Log(Mutex<Vec<String>>);
impl Log {
    fn l(&self, s: impl Into<String>) {
        self.0.lock().unwrap().push(s.into());
    }
    fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

// ---- çalışma zamanı: sanal saat ----
struct Rt {
    log: Arc<Log>,
    t: Mutex<f64>,
}
impl HoRuntime for Rt {
    fn monotonic(&self) -> f64 {
        5000.0 + *self.t.lock().unwrap()
    }
    fn wall(&self) -> f64 {
        1700000000.0 + *self.t.lock().unwrap()
    }
    fn sleep(&self, s: f64) {
        self.log.l(format!("sleep|{s}"));
        *self.t.lock().unwrap() += s;
    }
    fn diag(&self, e: &str, f: Vec<(&'static str, String)>) {
        self.log.l(format!("diag|{e}|{f:?}"));
    }
    fn bind_principal(&self, p: Option<&str>) {
        self.log.l(format!("bind|{p:?}"));
    }
    fn emit_event(&self, path: &str, host: &str, name: &str, p: Option<&str>) {
        self.log.l(format!("emit|{path}|{host}|{name}|{p:?}"));
    }
    fn notify_status_changed(&self) {
        self.log.l("notify");
    }
}

// ---- yerel olgular ----
struct Facts(Arc<Log>);
impl LocalFacts for Facts {
    fn find_running(&self, n: &str) -> R<(Kind, Vec<HoProc>)> {
        self.0.l(format!("find|{n}"));
        Ok((Kind::None, vec![]))
    }
    fn has_conversation(&self, c: &str) -> R<bool> {
        self.0.l(format!("has_conv|{c}"));
        Ok(true)
    }
    fn is_tmux_backed(&self, p: u32) -> R<bool> {
        self.0.l(format!("tmux|{p}"));
        Ok(true)
    }
    fn last_exchange(&self, p: &HoProc, s: Option<&str>) -> R<Option<Json>> {
        self.0.l(format!("last|{}|{s:?}", p.cwd));
        Ok(None)
    }
    fn reply_marker(&self, p: &HoProc, s: Option<&str>) -> R<Option<String>> {
        self.0.l(format!("mark|{}|{s:?}", p.cwd));
        Ok(Some("M".into()))
    }
    fn snapshot_for_live_sid(&self, c: &str, _cli: &str) -> R<Option<LiveSnapshot>> {
        self.0.l(format!("snap|{c}"));
        Ok(Some(LiveSnapshot::Agy(Default::default())))
    }
    fn busy_pattern(&self, c: &str) -> R<Option<String>> {
        self.0.l(format!("pat|{c}"));
        Ok(None)
    }
    fn discover_live_sid(&self, p: &HoProc, _s: &LiveSnapshot) -> R<Option<String>> {
        self.0.l(format!("disc|{}", p.cwd));
        Ok(Some("S".into()))
    }
    fn busy_now(&self, n: &str, p: &str) -> R<bool> {
        self.0.l(format!("busy|{n}|{p}"));
        Ok(false)
    }
}

// ---- oturum dünyası (gerçek plan/apply) ----
struct NoHandover;
impl HandoverIo for NoHandover {
    fn wall(&self) -> f64 {
        0.0
    }
    fn monotonic(&self) -> f64 {
        0.0
    }
    fn sleep(&self, _s: f64) {}
    fn diag(&self, _e: &str, _f: Vec<(&'static str, serde_json::Value)>) {}
    fn session_facts(&self, _p: &Proc) -> SessionFacts {
        unreachable!()
    }
    fn setting(&self, _k: &str) -> Json {
        unreachable!()
    }
    fn preserve_defaults(&self) -> Box<dyn cops_ep_session::handover_apply::Guard + '_> {
        unreachable!()
    }
    fn live_model(
        &self,
        _c: &str,
        _w: &str,
        _s: Option<&str>,
        _f: &str,
        _p: Option<u32>,
    ) -> R<String> {
        unreachable!()
    }
    fn live_effort(
        &self,
        _c: &str,
        _w: &str,
        _s: Option<&str>,
        _f: &str,
        _p: Option<u32>,
    ) -> R<String> {
        unreachable!()
    }
    fn last_request_epoch(
        &self,
        _c: &str,
        _w: &str,
        _s: Option<&str>,
        _p: Option<u32>,
    ) -> R<Option<f64>> {
        unreachable!()
    }
    fn apply_model_switch(&self, _n: &str, _t: &str) -> R<cops_providers::SwitchOutcome> {
        unreachable!()
    }
    fn apply_effort_switch(&self, _n: &str, _t: &str) -> R<cops_providers::SwitchOutcome> {
        unreachable!()
    }
    fn dismiss_stray_dialog(&self, _n: &str) -> R<cops_providers::DismissOutcome> {
        unreachable!()
    }
    fn send_keys(&self, _n: &str, _t: &str, _s: f64) -> bool {
        unreachable!()
    }
    fn submit_pending(&self, _n: &str, _t: &str) -> bool {
        unreachable!()
    }
    fn jsonl_path(&self, _c: &str, _s: Option<&str>) -> Option<String> {
        unreachable!()
    }
    fn send_lock(&self, _: &str) -> Option<Box<dyn cops_ep_session::handover_apply::Guard + '_>> {
        unreachable!()
    }
    fn pane_refusal(&self, _: &str, _: &str) -> &'static str {
        unreachable!()
    }
    fn count_compact_summaries(&self, _p: &str) -> usize {
        unreachable!()
    }
}

struct FakeHost(Arc<Log>, Vec<Proc>);
impl Host for FakeHost {
    fn lock(&self, t: f64) -> Result<(), String> {
        self.0.l(format!("lock|{t}"));
        Ok(())
    }
    fn unlock(&self) {
        self.0.l("unlock");
    }
    fn scan(&self) -> Vec<Proc> {
        self.0.l("scan");
        self.1.clone()
    }
    fn spawn(&self, _a: &[(String, String)]) -> Result<String, SpawnErr> {
        unreachable!()
    }
    fn trust(&self, _n: &str, _r: bool) -> String {
        unreachable!()
    }
    fn wait_open(&self, _n: &str) -> Opened {
        unreachable!()
    }
    fn kill(&self, pid: u32, name: &str) -> KillResult {
        self.0.l(format!("kill|{pid}|{name}"));
        KillResult::Clean
    }
    fn parent_closed(&self, n: &str) {
        self.0.l(format!("parent_closed|{n}"));
    }
    fn send_keys(&self, _n: &str, _t: &str) {
        unreachable!()
    }
    fn release_quota(&self, _n: &str) {}
    fn mark_started(&self, _n: &str, _c: &str, _m: &str, _mo: &str, _e: &str) {
        unreachable!()
    }
    fn forget_instance(&self, _n: &str) {
        unreachable!()
    }
    fn commit_record(&self, _n: &str) {
        unreachable!()
    }
    fn log(&self, _e: &str) {}
    fn forget_roster_rows(&self, _n: &str) {
        unreachable!()
    }
    fn sleep(&self, _s: f64) {}
    fn registered(&self, _n: &str) -> bool {
        false
    }
}

struct Session {
    log: Arc<Log>,
    docs: StateDocs,
    running: Vec<Proc>,
    langs: Mutex<Vec<String>>,
}
impl SessionBinder for Session {
    fn with_session(&self, lang: &str, f: &mut dyn FnMut(&SessionWorld<'_>)) {
        self.langs.lock().unwrap().push(lang.to_string());
        let ctx = Ctx {
            docs: &self.docs,
            lang,
            running: &self.running,
            display: ":0",
            default_model: &|_| String::new(),
            default_effort: &|_| String::new(),
            resolved_model: &|_, s| s.to_string(),
            today: "20261215",
            host_session: &|_, _| None,
            tmux_backed: &|_| true,
            has_conversation: &|_| true,
            open_dialog: &|_| String::new(),
            compact_command: &|_| None,
            has_jsonl: &|_, _| false,
            first_permission_mode: &|_| String::new(),
            prepare_input: &|_, t| t.to_string(),
            handover_message: &|_| String::new(),
        };
        let host = FakeHost(self.log.clone(), self.running.clone());
        f(&SessionWorld {
            ctx: &ctx,
            host: &host,
            handover: &NoHandover,
        });
    }
}

// ---- motor ----
/// Kapı `enabled=true, mode=act` ve `name_host` dolu (uzak oturum): gerçek `human_stop_with_ho` ilk iş `name_host`u sorar ve `None` döner
/// (Python ile aynı: uzak oturumu panel `_stop_with_handover`ın uzak koluna bırakır). Gerçek `DirCtx` + gerçek motor işlevi.
struct RecPorts(Arc<Log>);
#[allow(unused_variables)]
impl DirPorts for RecPorts {
    fn status_payload(&mut self) -> Value {
        unreachable!()
    }
    fn live_sessions(&mut self, name: &str) -> Result<Vec<LocalSess>, String> {
        unreachable!()
    }
    fn subagent_active(&mut self, s: &LocalSess) -> Result<bool, String> {
        unreachable!()
    }
    fn long_bg_shells(&mut self, live: &[LocalSess]) -> Vec<(String, String, f64)> {
        unreachable!()
    }
    fn running_exists(&mut self, name: &str) -> bool {
        unreachable!()
    }
    fn instance_exists(&mut self, name: &str) -> bool {
        unreachable!()
    }
    fn fleet_has(&mut self, name: &str) -> bool {
        unreachable!()
    }
    fn name_host(&mut self, name: &str) -> String {
        self.0.l(format!("engine|name_host|{name}"));
        "node_b".to_string()
    }
    fn quota_blocks(&mut self, name: &str) -> bool {
        unreachable!()
    }
    fn ask(&mut self, data: &Value) -> Result<Value, String> {
        unreachable!()
    }
    fn give_directive(
        &mut self,
        project: &Project,
        req: &DirectiveReq,
        model: &str,
        effort: &str,
    ) -> Result<Value, String> {
        unreachable!()
    }
    fn recent_dry(&mut self, entry: Value) {
        unreachable!()
    }
    fn notify(&mut self, text: &str) -> bool {
        unreachable!()
    }
    fn hex(&mut self, n: usize) -> String {
        unreachable!()
    }
    fn start_queued(&mut self, did: &str, data: &Value) {
        unreachable!()
    }
    fn remote_io(&mut self) -> &mut dyn RemoteIo {
        unreachable!()
    }
    fn dialog_stuck(&mut self, name: &str) -> Option<(String, String)> {
        unreachable!()
    }
    fn dialog_still_open(&mut self, name: &str) -> bool {
        unreachable!()
    }
    fn dialog_reason(&mut self, s: &LocalSess) -> String {
        unreachable!()
    }
    fn remote_question_open(&mut self, host: &str, name: &str, actor: &str) -> Option<String> {
        unreachable!()
    }
    fn remote_waiting(&mut self, host: &str, name: &str, actor: &str) -> Option<(String, String)> {
        unreachable!()
    }
    fn session_waiting(&mut self, s: &LocalSess) -> String {
        unreachable!()
    }
    fn act_stop(&mut self, name: &str) -> Value {
        unreachable!()
    }
    fn act_handover(&mut self, name: &str, extra: &str) -> Value {
        unreachable!()
    }
    fn remote_stop(&mut self, name: &str, host: &str, actor: &str) -> Value {
        unreachable!()
    }
    fn remote_stop_and_wait(&mut self, name: &str, host: &str, actor: &str) -> Option<Value> {
        unreachable!()
    }
    fn remote_handover(&mut self, name: &str, host: &str, actor: &str) -> Value {
        unreachable!()
    }
}

struct Engine {
    log: Arc<Log>,
    dir: std::path::PathBuf,
    ran: Mutex<u32>,
}
impl EngineBinder for Engine {
    fn with_engine(&self, f: &mut dyn FnMut(&DirCtx<'_>, &mut dyn DirPorts)) {
        *self.ran.lock().unwrap() += 1;
        let cfg = Config {
            enabled: true,
            mode: "act".into(),
            ..Config::default()
        };
        let world = World::default();
        let gate = GateOwned {
            sid: "default".into(),
            cfg: cfg.clone(),
            role: cfg.role.clone(),
            world: world.clone(),
            known_hosts: HashSet::new(),
            fresh_auto: HashSet::new(),
            fresh_human: HashSet::new(),
            blueprints: HashMap::new(),
        };
        let known = HashSet::new();
        let owned = serde_json::Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: false,
            known_hosts: &known,
            owned: &owned,
        };
        let ctx = DirCtx {
            dir: &self.dir,
            sid: "default",
            now: 1700000000.0,
            gate: &gate,
            env: &env,
            cwd_of: &|_| String::new(),
        };
        f(&ctx, &mut RecPorts(self.log.clone()));
    }
}

// ---- uzak ----
struct Remote {
    log: Arc<Log>,
    rows: Mutex<Option<Vec<Json>>>,
    chat: Mutex<(Json, u16)>,
}
impl RemoteWorld for Remote {
    fn rows(&self, host: &str) -> Option<Vec<Json>> {
        self.log.l(format!("rows|{host}"));
        self.rows.lock().unwrap().clone()
    }
    fn proxy_get(&self, path: &str, host: &str, params: &[(&str, &str)]) -> (Json, u16) {
        self.log.l(format!("get|{path}|{host}|{params:?}"));
        self.chat.lock().unwrap().clone()
    }
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> (Json, u16) {
        self.log
            .l(format!("act|{path}|{host}|{}", body.to_compact()));
        (Json::parse(r#"{"ok": true, "via": "proxy"}"#).unwrap(), 200)
    }
}

struct Rig {
    io: ComposedHoStopIo,
    log: Arc<Log>,
    session: Arc<Session>,
    engine: Arc<Engine>,
    remote: Arc<Remote>,
    _env: TestEnv,
}

fn proc(name: &str, base: &str, pid: u32) -> Proc {
    Proc {
        name: name.into(),
        base: base.into(),
        pid,
        cwd: format!("/w/{name}"),
        cli: "claude".into(),
        sid: "SID".into(),
        model: String::new(),
    }
}

fn rig(running: Vec<Proc>) -> Rig {
    let env = TestEnv::new().unwrap();
    let docs = StateDocs::isolated(StateDir::at(env.dir().root()), Some(Backend::Files), "")
        .with_logger(|_| {});
    let log = Arc::new(Log::default());
    let session = Arc::new(Session {
        log: log.clone(),
        docs,
        running,
        langs: Mutex::new(vec![]),
    });
    let engine = Arc::new(Engine {
        log: log.clone(),
        dir: env.dir().root().to_path_buf(),
        ran: Mutex::new(0),
    });
    let remote = Arc::new(Remote {
        log: log.clone(),
        rows: Mutex::new(None),
        chat: Mutex::new((Json::Null, 200)),
    });
    let io = ComposedHoStopIo {
        runtime: Arc::new(Rt {
            log: log.clone(),
            t: Mutex::new(0.0),
        }),
        facts: Arc::new(Facts(log.clone())),
        session: session.clone(),
        engine: engine.clone(),
        remote: remote.clone(),
    };
    Rig {
        io,
        log,
        session,
        engine,
        remote,
        _env: env,
    }
}

fn j(s: &str) -> Json {
    Json::parse(s).unwrap()
}

#[test]
fn human_stop_goes_through_engine_binder() {
    let r = rig(vec![]);
    // uzak oturum adı: gerçek motor işlevi `name_host`u sorar ve `None` döner (Python `human_stop_with_ho` aynı)
    assert_eq!(r.io.human_stop_with_ho("proj").unwrap(), None);
    assert_eq!(*r.engine.ran.lock().unwrap(), 1);
    assert_eq!(
        r.log.all(),
        vec!["engine|name_host|proj".to_string()],
        "motor işlevi çağrılmadı"
    );
}

#[test]
fn stop_uses_plan_stop_then_apply_stop_with_exact_and_lang() {
    let r = rig(vec![proc("sx20261201", "sx", 4242)]);
    // exact + ön ek eşleşmesi: hiçbir şey öldürülmez
    let out = r.io.stop("sx", "en", true).unwrap();
    assert_eq!(
        out.to_compact(),
        cj(r#"{"ok":false,"error":"no_exact_match"}"#)
    );
    assert!(r.log.all().iter().all(|l| !l.starts_with("kill|")));
    // exact değil: tek ön ek eşleşmesi öldürülür (kilit içi yeniden çözüm + kill + parent_closed)
    let out = r.io.stop("sx", "tr", false).unwrap();
    assert_eq!(out.get("ok"), Some(&Json::Bool(true)));
    let log = r.log.all();
    let kill = log
        .iter()
        .position(|l| l == "kill|4242|sx20261201")
        .expect("kill yok");
    let pc = log
        .iter()
        .position(|l| l == "parent_closed|sx20261201")
        .expect("parent_closed yok");
    assert!(log.iter().position(|l| l.starts_with("lock|")).unwrap() < kill && kill < pc);
    assert_eq!(*r.session.langs.lock().unwrap(), vec!["en", "tr"]);
    // bulunamayan ad: planlayıcı hata yanıtı, Host'a dokunulmaz
    let n = r.log.all().len();
    let out = r.io.stop("yok", "en", false).unwrap();
    assert_eq!(out.get("ok"), Some(&Json::Bool(false)));
    assert_eq!(r.log.all().len(), n);
}

#[test]
fn handover_uses_apply_handover_gates() {
    let r = rig(vec![proc("sx20261201", "sx", 4242)]);
    // exact + ön ek: `no_exact_match` (apply_handover kapısı; body `exact:true` taşır)
    let out = r.io.handover("sx", "tr", true).unwrap();
    assert_eq!(
        out.to_compact(),
        cj(r#"{"ok":false,"error":"no_exact_match"}"#)
    );
    // çalışmayan ad: not_running (lang ctx'e aktarılır)
    let out = r.io.handover("yok", "en", false).unwrap();
    assert_eq!(out.get("ok"), Some(&Json::Bool(false)));
    assert!(out
        .get("error")
        .and_then(Json::as_str)
        .unwrap()
        .contains("yok"));
    assert_eq!(*r.session.langs.lock().unwrap(), vec!["tr", "en"]);
}

#[test]
fn remote_rows_and_running_row_follow_python_semantics() {
    let r = rig(vec![]);
    // host taze değil
    assert_eq!(r.io.remote_rows("h").unwrap(), None);
    assert_eq!(r.io.remote_running_row("h", "a").unwrap(), (false, None));
    // satır yok = durum biliniyor ama çalışan satır yok
    *r.remote.rows.lock().unwrap() = Some(vec![j(r#"{"name":"b","running":true}"#)]);
    assert_eq!(r.io.remote_running_row("h", "a").unwrap(), (true, None));
    // çalışmayan adaş sayılmaz
    *r.remote.rows.lock().unwrap() = Some(vec![
        j(r#"{"name":"a","running":false}"#),
        j(r#"{"name":"a","running":true,"cli":"claude"}"#),
    ]);
    let (fresh, row) = r.io.remote_running_row("h", "a").unwrap();
    assert!(fresh);
    assert_eq!(
        row.unwrap().get("cli").and_then(Json::as_str),
        Some("claude")
    );
    // iki çalışan adaş = bilinmiyor
    *r.remote.rows.lock().unwrap() = Some(vec![
        j(r#"{"name":"a","running":true}"#),
        j(r#"{"name":"a","running":1}"#),
    ]);
    assert_eq!(r.io.remote_running_row("h", "a").unwrap(), (false, None));
}

#[test]
fn remote_exchange_and_proxy_and_wait() {
    let r = rig(vec![]);
    // `_remote_exchange`: ok + supported yoksa None
    assert_eq!(r.io.fetch_exchange("h", "a", "claude").unwrap(), None);
    *r.remote.chat.lock().unwrap() = (
        j(r#"{"ok": true, "supported": true, "user": "u", "assistant": "READY FOR HANDOVER"}"#),
        200,
    );
    let ex = r.io.fetch_exchange("h", "a", "claude").unwrap().unwrap();
    assert_eq!(
        ex.to_compact(),
        cj(r#"{"user":"u","assistant":"READY FOR HANDOVER"}"#)
    );
    assert!(r
        .log
        .all()
        .iter()
        .any(|l| l.contains("get|/api/term/chat|h|[(\"name\", \"a\"), (\"mode\", \"last\")]")));
    // vekil: yalnız gövde
    let res =
        r.io.proxy_action("/api/stop", "h", j(r#"{"name":"a"}"#))
            .unwrap();
    assert_eq!(res.to_compact(), cj(r#"{"ok":true,"via":"proxy"}"#));
    // uzak bekleme: baseline'dan farklı + marker + 2 kararlı yoklama (busy deseni yok = claude'da var; yine de marker'lı metin döner)
    let base = j(r#"{"user":"u","assistant":"eski"}"#);
    let out =
        r.io.wait_remote("h", "a", "ucli", &base, 600.0, 2.0, 2, "READY FOR HANDOVER")
            .unwrap();
    assert_eq!(out.as_deref(), Some("READY FOR HANDOVER"));
    // sanal saat HoRuntime'dan: iki uyku, 2 sn
    let sleeps: Vec<_> = r
        .log
        .all()
        .into_iter()
        .filter(|l| l.starts_with("sleep|"))
        .collect();
    assert_eq!(sleeps, vec!["sleep|2", "sleep|2"]);
}

#[test]
fn remote_wait_gives_up_on_fatal_status_and_times_out() {
    let r = rig(vec![]);
    let base = j(r#"{"user":"u","assistant":"a"}"#);
    // bozuk yanıt (ok yok): 5 ardışık hatadan sonra vazgeçer
    let out =
        r.io.wait_remote("h", "a", "ucli", &base, 600.0, 2.0, 2, "M")
            .unwrap();
    assert_eq!(out, None);
    assert_eq!(
        r.log
            .all()
            .iter()
            .filter(|l| l.starts_with("sleep|"))
            .count(),
        5
    );
}

#[test]
fn local_facts_and_runtime_delegate() {
    let r = rig(vec![]);
    assert!(r.io.has_conversation("claude").unwrap());
    assert!(r.io.is_tmux_backed(7).unwrap());
    assert!(r
        .io
        .snapshot_for_live_sid("/c", "claude")
        .unwrap()
        .is_some());
    assert_eq!(r.io.busy_pattern("claude").unwrap(), None);
    r.io.bind_principal(Some("u"));
    r.io.emit_event("/api/stop", "local", "a", Some("u"));
    r.io.notify_status_changed();
    r.io.sleep(1.5);
    assert_eq!(r.io.monotonic(), 5001.5);
    assert_eq!(r.io.wall(), 1700000001.5);
    let log = r.log.all();
    for want in [
        "has_conv|claude",
        "tmux|7",
        "snap|/c",
        "pat|claude",
        "bind|Some(\"u\")",
        "notify",
        "sleep|1.5",
    ] {
        assert!(
            log.iter().any(|l| l == want),
            "günlükte yok: {want}\n{log:?}"
        );
    }
}

#[test]
fn json_bridges_keep_order() {
    let v: serde_json::Value =
        serde_json::from_str(r#"{"b":1,"a":{"z":[1,2.5,"x"],"y":null}}"#).unwrap();
    let j = value_to_json(&v);
    assert_eq!(
        j.to_compact(),
        cj(r#"{"b":1,"a":{"z":[1,2.5,"x"],"y":null}}"#)
    );
    assert_eq!(json_to_value(&j).to_string(), v.to_string());
    let rows = rows_to_json(Some(vec![v.as_object().unwrap().clone()])).unwrap();
    assert_eq!(rows[0].to_compact(), j.to_compact());
    assert_eq!(rows_to_json(None), None);
    let _ = PyExc::new("X", "y");
}

fn cj(s: &str) -> String {
    Json::parse(s).unwrap().to_compact()
}
