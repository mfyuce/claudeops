//! Orkestratör: `usage_refresh` ↔ Python `web.usage_refresh(source="periodic")` + `periodic.run_usage_refresh`.
//! YALITIM: okuyucuların TAMAMI sahte (Python'da da `_usage_fresh`, `_usage_fresh_tui_run`, `api_balance.collect`, `ucli_cost.state`,
//! `shutil.which` yamalı): gerçek CLI, tmux ve ağ YOK; dizinler geçici.
use cops_periodic::exec::{run_job_hooks, tick_with, ExecError, Hooks};
use cops_periodic::handover::handover;
use cops_periodic::state::State;
use cops_periodic::usage_refresh::{exec, Provider, Source, UsageHooks, API_WAIT};
use cops_state::json::{Json, Map};
use cops_state::StateDir;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn argv(p: &str) -> Option<Vec<String>> {
    Some(vec![p.to_string()])
}

/// Python `PROVIDERS` biçiminde sahte liste (+ yolu olmayan `weird`).
fn providers() -> Vec<Provider> {
    let p = |name: &str, has_usage, fresh_argv, tui_argv| Provider {
        name: name.into(),
        has_usage,
        fresh_argv,
        tui_argv,
    };
    vec![
        p("claude", true, argv("claude-bin"), None),
        p("agy", true, argv("agy-bin"), None),
        p("codex", false, None, None),
        p("copilot", true, None, argv("copilot-bin")),
        p("shell", false, None, None),
        p("ucli", false, None, None),
        p("weird", true, None, None),
    ]
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

/// Adım tablosundan okuyan sahte kaynak.
#[derive(Default)]
struct Fake {
    step: Mutex<Value>,
    calls: Mutex<Vec<String>>,
}

impl Fake {
    fn call(&self, c: String) {
        self.calls.lock().unwrap().push(c);
    }
    fn row(&self, kind: &str, name: &str) -> Option<Json> {
        self.step.lock().unwrap()[kind].get(name).map(jv)
    }
}

impl Source for Fake {
    fn providers(&self) -> Vec<Provider> {
        providers()
    }
    fn fresh(&self, p: &Provider) -> Option<Json> {
        self.call(format!("fresh:{}", p.name));
        self.row("fresh", &p.name)
    }
    fn tui(&self, p: &Provider) -> Option<Json> {
        p.tui_argv.as_ref()?;
        self.call(format!("tui:{}", p.name));
        self.row("tui", &p.name)
    }
    fn installed(&self, program: &str) -> bool {
        !self.step.lock().unwrap()["missing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == program)
    }
    fn api(&self) -> Result<Map, String> {
        self.call("api".into());
        match &self.step.lock().unwrap()["api"] {
            Value::Null => Err("boom".into()),
            v => match jv(v) {
                Json::Object(m) => Ok(m),
                _ => unreachable!(),
            },
        }
    }
}

const PY: &str = r#"
import sys, json, os, time
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web
from claudeops import periodic, api_balance, ucli_cost, usage_state
spec = json.load(sys.stdin)
now = [0.0]
time.time = lambda: now[0]
step, calls = {}, []
class P:
    def __init__(s, p): s.name, s.p = p["name"], p
    def usage_command(s): return "/usage" if s.p["usage"] else None
    def usage_fresh_argv(s): return s.p["fresh"]
    def usage_fresh_tui_argv(s): return s.p["tui"]
web.PROVIDERS = {p["name"]: P(p) for p in spec["providers"]}
def fresh(pr):
    if not pr.usage_fresh_argv(): return None
    calls.append("fresh:" + pr.name)
    return step["fresh"].get(pr.name)
def tui(pr):
    if not pr.usage_fresh_tui_argv(): return None
    calls.append("tui:" + pr.name)
    return step["tui"].get(pr.name)
def collect(byok, cost):
    calls.append("api")
    if step["api"] is None: raise AttributeError("boom")
    return step["api"]
web._usage_fresh, web._usage_fresh_tui_run = fresh, tui
web.shutil.which = lambda x: None if x in step["missing"] else "/x/" + x
api_balance.collect = collect
ucli_cost.state = lambda *a, **k: {}
out = []
for s in spec["steps"]:
    step.clear(); step.update(s); now[0] = s["now"]; del calls[:]
    res = periodic.run_usage_refresh({}, True, {})
    with open(usage_state.STATE_PATH, encoding="utf-8") as f:
        out.append({"res": res, "file": f.read(), "calls": sorted(calls)})
out.append({"plan": periodic.run_usage_refresh({}, False, {})})
json.dump(out, sys.stdout)
"#;

fn ok_row(via: &str, pct: &str) -> Value {
    json!({"available": true, "checked_via": via, "entries": [{"label": "Haftalık", "percent": pct, "detail": "d ç"}]})
}

fn steps() -> Vec<Value> {
    const T: f64 = 1_000_000.0;
    let auth = json!({"available": false, "reason": "auth_required"});
    let api = json!({
        "api:Evren": {"supported": true, "available": true, "checked_via": "api", "entries": [{"label": "G", "percent": "50", "detail": "x", "label_en": "D", "detail_en": "x"}]},
        "api:Groq": {"supported": true, "available": false, "reason": "no_endpoint"},
    });
    let s = |now: f64, fresh: Value, tui: Value, missing: Value, api: Value| json!({"now": now, "fresh": fresh, "tui": tui, "missing": missing, "api": api});
    vec![
        // ilk okuma: claude taze, agy girişsiz, copilot TUI
        s(
            T,
            json!({"claude": ok_row("fresh", "12"), "agy": auth}),
            json!({"copilot": ok_row("fresh_tui", "7")}),
            json!([]),
            api.clone(),
        ),
        // claude okunamadı (eski değer kalır), agy beklemede, copilot önbellekten, api patladı
        s(T + 300.0, json!({}), json!({}), json!([]), Value::Null),
        // TUI TTL doldu, okuma düştü: stale_read; claude kurulu değil
        s(
            T + 1800.0,
            json!({}),
            json!({}),
            json!(["claude-bin"]),
            api.clone(),
        ),
        // 2 x TTL ve giriş beklemesi doldu: agy yeniden denenir, copilot read_failed/not_installed
        s(
            T + 3600.0,
            json!({"agy": ok_row("fresh", "3")}),
            json!({}),
            json!(["copilot-bin"]),
            json!({}),
        ),
        // her şey döndü; agy yine girişsiz
        s(
            T + 3900.5,
            json!({"claude": ok_row("fresh", "99"), "agy": auth}),
            json!({"copilot": ok_row("fresh_tui", "8")}),
            json!([]),
            api.clone(),
        ),
        s(
            T + 3900.5 + 3599.0,
            json!({}),
            json!({}),
            json!([]),
            api.clone(),
        ),
        s(
            T + 3900.5 + 3599.0 + 2.0,
            json!({"agy": auth}),
            json!({}),
            json!([]),
            api,
        ),
    ]
}

struct Sb {
    d: tempfile::TempDir,
    dir: StateDir,
}

fn sb() -> Sb {
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    Sb { d, dir }
}

fn hooks(fake: &Arc<Fake>, live: &Path, now: &Arc<AtomicU64>) -> UsageHooks {
    let mut h = UsageHooks::new(fake.clone(), live.to_path_buf());
    let now = now.clone();
    h.clock = Box::new(move || f64::from_bits(now.load(Ordering::SeqCst)));
    h
}

fn usage_file(sb: &Sb) -> String {
    std::fs::read_to_string(sb.d.path().join("usage_state.json")).unwrap_or_default()
}

fn has_api_row(file: &str) -> bool {
    let v: Value = serde_json::from_str(file).unwrap();
    v["providers"]
        .as_object()
        .unwrap()
        .keys()
        .any(|k| k.starts_with("api:"))
}

#[test]
fn refresh_sequence_matches_python() {
    let home = tempfile::tempdir().unwrap();
    let spec = json!({
        "providers": providers().iter().map(|p| json!({"name": p.name, "usage": p.has_usage, "fresh": p.fresh_argv, "tui": p.tui_argv})).collect::<Vec<_>>(),
        "steps": steps(),
    });
    let mut ch = Command::new("/usr/bin/python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDEOPS_DIR", home.path().join("state"))
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let py: Value = serde_json::from_slice(&o.stdout).unwrap();

    let s = sb();
    let fake = Arc::new(Fake::default());
    let now = Arc::new(AtomicU64::new(0));
    let h = hooks(&fake, s.d.path(), &now);
    let all = steps();
    for (i, step) in all.iter().enumerate() {
        *fake.step.lock().unwrap() = step.clone();
        fake.calls.lock().unwrap().clear();
        now.store(step["now"].as_f64().unwrap().to_bits(), Ordering::SeqCst);
        let r = exec(&s.dir, &h, true);
        assert_eq!(
            json!({"ok": r.ok, "msg": r.msg, "applied": r.applied}),
            py[i]["res"],
            "adım {i} sonuç"
        );
        assert_eq!(usage_file(&s), py[i]["file"], "adım {i} usage_state.json");
        let mut calls = fake.calls.lock().unwrap().clone();
        calls.sort();
        assert_eq!(json!(calls), py[i]["calls"], "adım {i} okuyucu çağrıları");
    }
    fake.calls.lock().unwrap().clear();
    let r = exec(&s.dir, &h, false);
    assert_eq!(
        json!({"ok": r.ok, "msg": r.msg, "applied": r.applied}),
        py[all.len()]["plan"]
    );
    assert!(fake.calls.lock().unwrap().is_empty(), "plan okuma yapmaz");
    let mode = std::fs::metadata(s.d.path().join("usage_state.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// Hiçbir yöntemi çağrılmaması gereken kaynak.
struct Forbidden;
impl Source for Forbidden {
    fn providers(&self) -> Vec<Provider> {
        panic!("yalıtık durumda sağlayıcı çözülmez")
    }
    fn fresh(&self, _: &Provider) -> Option<Json> {
        panic!("gerçek CLI")
    }
    fn tui(&self, _: &Provider) -> Option<Json> {
        panic!("gerçek CLI")
    }
    fn installed(&self, _: &str) -> bool {
        panic!("gerçek CLI")
    }
    fn api(&self) -> Result<Map, String> {
        panic!("ağ")
    }
}

#[test]
fn isolated_state_never_reads_and_never_writes() {
    let s = sb();
    let live = tempfile::tempdir().unwrap();
    let h = Hooks {
        usage: Some(UsageHooks::new(Arc::new(Forbidden), live.path().into())),
        ..Hooks::default()
    };
    let st = State::open(&s.d.path().join("periodic.db")).unwrap();
    handover(&s.dir, &st, "usage_refresh").unwrap();
    let r = run_job_hooks(&s.dir, &st, "usage_refresh", true, None, &h).unwrap();
    assert!(r.ok && !r.applied, "{r:?}");
    assert!(r.msg.contains("yalıtık"), "{r:?}");
    assert!(!s.d.path().join("usage_state.json").exists());
    assert!(!live.path().join("usage_state.json").exists());
}

#[test]
fn symlinked_live_dir_is_not_isolated() {
    let s = sb();
    let link = tempfile::tempdir().unwrap();
    let link = link.path().join("live");
    std::os::unix::fs::symlink(s.d.path(), &link).unwrap();
    let fake = Arc::new(Fake::default());
    *fake.step.lock().unwrap() = steps()[0].clone();
    let r = exec(&s.dir, &UsageHooks::new(fake, link), true);
    assert!(r.applied, "{r:?}");
    assert!(s.d.path().join("usage_state.json").exists());
}

/// claude okuyucusu ve API okuyucusu istisna atar.
struct Exploding;
impl Source for Exploding {
    fn providers(&self) -> Vec<Provider> {
        providers()
    }
    fn fresh(&self, p: &Provider) -> Option<Json> {
        assert_ne!(p.name, "claude", "okuyucu patladı");
        Some(jv(&ok_row("fresh", "1")))
    }
    fn tui(&self, p: &Provider) -> Option<Json> {
        p.tui_argv.as_ref()?;
        panic!("tui patladı")
    }
    fn installed(&self, _: &str) -> bool {
        true
    }
    fn api(&self) -> Result<Map, String> {
        panic!("api patladı")
    }
}

#[test]
fn one_failing_reader_does_not_take_down_the_others() {
    let s = sb();
    let h = UsageHooks::new(Arc::new(Exploding), s.d.path().into());
    for _ in 0..2 {
        let r = exec(&s.dir, &h, true);
        assert!(r.ok && r.applied, "{r:?}");
        assert_eq!(r.msg, "1 okundu, okunamayan: claude, copilot, weird");
    }
    let v: Value = serde_json::from_str(&usage_file(&s)).unwrap();
    assert_eq!(v["source"], "periodic");
    assert_eq!(v["providers"]["claude"]["reason"], "read_failed");
    assert_eq!(v["providers"]["agy"]["available"], true);
    assert!(!has_api_row(&usage_file(&s)));
}

/// API okuması `fresh` ile AYNI ANDA yürür; `api_wait` aşılırsa satırları yazılmaz.
struct Concurrent {
    started: Mutex<Sender<()>>,
    seen: Mutex<Receiver<()>>,
    api_delay: Duration,
}
impl Source for Concurrent {
    fn providers(&self) -> Vec<Provider> {
        providers().into_iter().take(1).collect()
    }
    fn fresh(&self, _: &Provider) -> Option<Json> {
        self.seen
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .expect("api okuması paralel başlamadı");
        Some(jv(&ok_row("fresh", "1")))
    }
    fn tui(&self, _: &Provider) -> Option<Json> {
        None
    }
    fn installed(&self, _: &str) -> bool {
        true
    }
    fn api(&self) -> Result<Map, String> {
        self.started.lock().unwrap().send(()).unwrap();
        std::thread::sleep(self.api_delay);
        let mut m = Map::new();
        m.insert(
            "api:Groq".into(),
            jv(&json!({"supported": true, "available": false, "reason": "no_endpoint"})),
        );
        Ok(m)
    }
}

fn concurrent(api_delay: Duration) -> Arc<Concurrent> {
    let (tx, rx) = channel();
    Arc::new(Concurrent {
        started: Mutex::new(tx),
        seen: Mutex::new(rx),
        api_delay,
    })
}

#[test]
fn api_read_runs_alongside_and_has_a_deadline() {
    assert_eq!(API_WAIT, Duration::from_secs(60));
    let s = sb();
    let mut h = UsageHooks::new(concurrent(Duration::ZERO), s.d.path().into());
    exec(&s.dir, &h, true);
    assert!(has_api_row(&usage_file(&s)));
    let s = sb();
    h = UsageHooks::new(concurrent(Duration::from_secs(5)), s.d.path().into());
    h.api_wait = Duration::from_millis(100);
    let t = Instant::now();
    exec(&s.dir, &h, true);
    assert!(t.elapsed() < Duration::from_secs(4));
    assert!(!has_api_row(&usage_file(&s)));
}

#[test]
fn run_job_and_tick_contract() {
    let s = sb();
    let st = State::open(&s.d.path().join("periodic.db")).unwrap();
    let fake = Arc::new(Fake::default());
    *fake.step.lock().unwrap() = steps()[0].clone();
    let h = Hooks {
        usage: Some(UsageHooks::new(fake.clone(), s.d.path().into())),
        ..Hooks::default()
    };
    assert_eq!(
        run_job_hooks(&s.dir, &st, "usage_refresh", true, None, &h).unwrap_err(),
        ExecError::NotOwned
    );
    assert!(tick_with(&s.dir, &st, cops_state::now(), &h).is_empty());
    assert!(
        fake.calls.lock().unwrap().is_empty(),
        "devirsiz iş okuma yapmaz"
    );
    handover(&s.dir, &st, "usage_refresh").unwrap();
    assert!(matches!(
        run_job_hooks(&s.dir, &st, "usage_refresh", true, None, &Hooks::default()).unwrap_err(),
        ExecError::NotReady(_)
    ));
    let r = run_job_hooks(&s.dir, &st, "usage_refresh", false, None, &h).unwrap();
    assert!(!r.applied && r.msg.starts_with("plan:"), "{r:?}");
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(st.get("usage_refresh").unwrap().is_none());
    assert_eq!(
        tick_with(&s.dir, &st, cops_state::now(), &h),
        vec!["usage_refresh"]
    );
    assert!(s.d.path().join("usage_state.json").exists());
    let e = st.get("usage_refresh").unwrap().unwrap();
    assert_eq!(e.get("last_ok").and_then(Json::as_bool), Some(true));
    let mirror = std::fs::read_to_string(s.d.path().join("periodic_state.json")).unwrap();
    assert!(mirror.contains("\"usage_refresh\"") && mirror.contains("okundu"));
}

#[test]
fn unwritable_usage_state_does_not_fail_the_job() {
    let s = sb();
    std::fs::create_dir(s.d.path().join("usage_state.json")).unwrap();
    let fake = Arc::new(Fake::default());
    *fake.step.lock().unwrap() = steps()[0].clone();
    let r = exec(&s.dir, &UsageHooks::new(fake, s.d.path().into()), true);
    assert!(r.ok && r.applied, "{r:?}");
    let log = std::fs::read_to_string(s.d.path().join("diag.log")).unwrap();
    assert!(log.contains("usage_state yazılamadı"), "{log}");
}
