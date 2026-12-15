//! G7 dilim 46 test altyapısı: GERÇEK `web_steward.http_post` (kehanet = `ORACLE_PY` ya da bu ağaçın `py/`si) + sahte `SetPorts`.
//! Senaryo (`scn`) hem Python tarafında yamaları kurar hem Rust sahte kapılarını besler: iki tarafın girdisi TEK belgedir.
//! Çağrı günlükleri (`calls`) iki tarafta AYNI biçimde tutulur ve karşılaştırılır.
#![allow(dead_code)]
use cops_ep_steward::post::{handle_set, Clock};
use cops_ep_steward::setports::SetPorts;
use cops_state::{Backend, Json, StateDocs};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};

use super::{mode, snapshot, Env};

/// Hem Python hem Rust süreci için ortak HOME (`~` genişletmesi aynı sonucu versin; durum dizininin DIŞINDA).
static USERBASE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn shared_home() -> PathBuf {
    static ONCE: Once = Once::new();
    let h = std::env::temp_dir().join(format!("cops-ep-set-home-{}", std::process::id()));
    ONCE.call_once(|| {
        // HOME değişmeden ÖNCE gerçek kullanıcı site-packages'i (websockets, psutil) bulunsun
        USERBASE
            .set(
                std::env::var_os("PYTHONUSERBASE")
                    .map(PathBuf::from)
                    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
                    .unwrap_or_default(),
            )
            .ok();
        std::fs::create_dir_all(h.join(".ssh")).unwrap();
        std::fs::write(h.join(".ssh/config"), "x").unwrap();
        std::fs::write(h.join("duz.txt"), "ev dizininde düz dosya").unwrap();
        std::env::set_var("HOME", &h);
    });
    h
}

pub fn clock() -> Clock {
    Clock {
        now: 1_800_000_000.0,
        stamp: "2027-01-15T08:00:00".into(),
        id_suffix: "20270115_080000_abcd".into(),
    }
}

pub struct FakeSet {
    pub scn: Json,
    pub calls: Mutex<Vec<Json>>,
}

impl FakeSet {
    pub fn new(scn: &Json) -> FakeSet {
        FakeSet {
            scn: scn.clone(),
            calls: Mutex::new(Vec::new()),
        }
    }
    fn rec(&self, items: Vec<Json>) {
        self.calls.lock().unwrap().push(Json::Array(items));
    }
    fn list(&self, k: &str) -> Vec<String> {
        self.scn
            .get(k)
            .and_then(Json::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }
    fn unknown(&self, f: &str) -> bool {
        self.list("unknown").iter().any(|u| u == f)
    }
}

fn j(s: &str) -> Json {
    Json::from(s)
}

impl SetPorts for FakeSet {
    fn brain_running(&self, brain_name: &str) -> Option<bool> {
        self.rec(vec![j("brain_running"), j(brain_name)]);
        if self.unknown("brain_running") {
            return None;
        }
        Some(self.list("running_brains").iter().any(|b| b == brain_name))
    }
    fn running_reviews(&self, sid: &str) -> Option<Vec<String>> {
        self.rec(vec![j("running_reviews"), j(sid)]);
        Some(
            self.scn
                .get("reviews")
                .and_then(|r| r.get(sid))
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        )
    }
    fn brain_control(&self, sid: &str, start: bool) -> Option<Json> {
        self.rec(vec![j("brain_control"), j(sid), Json::Bool(start)]);
        Some(
            self.scn
                .get("brain_resp")
                .cloned()
                .unwrap_or_else(|| Json::parse(r#"{"ok": true}"#).unwrap()),
        )
    }
    fn host_known(&self, host: &str) -> Option<bool> {
        self.rec(vec![j("host_known"), j(host)]);
        Some(self.list("hosts").iter().any(|h| h == host))
    }
    fn remote_files_gate(&self, host: &str, sid: &str) -> Option<bool> {
        self.rec(vec![j("remote_files_gate"), j(host), j(sid)]);
        Some(self.list("gate_hosts").iter().any(|h| h == host))
    }
    fn in_remote_roster(&self, name: &str, host: &str) -> Option<bool> {
        self.rec(vec![j("in_remote_roster"), j(name), j(host)]);
        Some(
            self.list("remote_roster")
                .iter()
                .any(|r| *r == format!("{name}@{host}")),
        )
    }
    fn fleet_has(&self, name: &str) -> Option<bool> {
        self.rec(vec![j("fleet_status")]);
        Some(self.list("fleet").iter().any(|n| n == name))
    }
    fn register_project(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        cli: &str,
        lang: &str,
    ) -> Option<Json> {
        self.rec(vec![
            j("register_project"),
            j(name),
            j(cwd),
            j(model),
            j(cli),
            j(lang),
        ]);
        Some(
            self.scn
                .get("register_resp")
                .cloned()
                .unwrap_or_else(|| Json::parse(r#"{"ok": true}"#).unwrap()),
        )
    }
    fn git_init(&self, cwd: &str) {
        self.rec(vec![j("git_init"), j(cwd)]);
        std::fs::create_dir_all(Path::new(cwd).join(".git")).unwrap();
    }
    fn reopen_models(&self, name: &str) -> Option<bool> {
        self.rec(vec![j("reopen_models"), j(name)]);
        Some(self.list("reopen").iter().any(|n| n == name))
    }
    fn remove_labels(&self, project: &str) -> Option<Vec<String>> {
        self.rec(vec![j("remove_labels"), j(project)]);
        Some(
            self.scn
                .get("labels")
                .and_then(|l| l.get(project))
                .and_then(Json::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        )
    }
}

const PY: &str = r#"
import copy, types, time as _time, subprocess as _sp
from urllib.parse import parse_qs
from claudeops import steward as sw, hosts as hosts_mod, labels as labels_mod
from claudeops.commands import web_steward as ws, close as close_cmd
req = json.loads(sys.stdin.read())
scn = req["scn"]
CALLS = []
def rec(*a): CALLS.append(list(a))
_time.time = lambda: 1800000000.0
_real = _time.strftime
_time.strftime = lambda fmt, t=None: _real(fmt, _time.gmtime(1800000000))
sw._new_id = lambda p: p + '20270115_080000_abcd'
def L(k): return list(scn.get(k, []))
def _running(name):
    rec("brain_running", name)
    return {"name": name} if name in L("running_brains") else None
ws._running = _running
def _rk(sid):
    rec("running_reviews", sid)
    return list((scn.get("reviews") or {}).get(sid, []))
ws.web_review.running_keys = _rk
ws.brain_start = lambda cfg, *a, **k: (rec("brain_control", cfg.sid, True), copy.deepcopy(scn.get("brain_resp", {"ok": True})))[1]
ws.brain_stop = lambda cfg, *a, **k: (rec("brain_control", cfg.sid, False), copy.deepcopy(scn.get("brain_resp", {"ok": True})))[1]
def _gh(h):
    rec("host_known", h)
    return {"name": h} if h in L("hosts") else None
hosts_mod.get_host = _gh
def _gate(host, sid="default"):
    rec("remote_files_gate", host, sid)
    return host in L("gate_hosts")
ws._remote_files_gate = _gate
def _inr(name, host):
    rec("in_remote_roster", name, host)
    return (name + "@" + host) in L("remote_roster")
ws._in_remote_roster = _inr
def _act(name, *a, **k):
    if name == "fleet_status":
        rec("fleet_status")
        return {n: {} for n in L("fleet")}
    if name == "register_project":
        rec("register_project", a[0], a[1], k.get("model", ""), k.get("cli", ""), k.get("lang", ""))
        return copy.deepcopy(scn.get("register_resp", {"ok": True}))
    raise AssertionError(name)
ws._act = _act
def _unc(base, dry_run=False):
    rec("reopen_models", base)
    return "restored" if base in L("reopen") else "notfound"
close_cmd.uncomment_models = _unc
def _lab(project):
    rec("remove_labels", project)
    return list((scn.get("labels") or {}).get(project, []))
labels_mod.auto_remove = _lab
class _SP:
    def __getattr__(self, n): return getattr(_sp, n)
    def run(self, argv, **kw):
        if list(argv[:2]) == ["git", "init"]:
            rec("git_init", kw.get("cwd"))
            os.makedirs(os.path.join(kw["cwd"], ".git"), exist_ok=True)
            return types.SimpleNamespace(returncode=0)
        raise AssertionError(argv)
ws.subprocess = _SP()
try:
    r = ws.http_post(req["path"], req["body"], parse_qs(req["query"]))
except BaseException as e:
    r = {"__exc__": type(e).__name__}
print(json.dumps({"r": r, "calls": CALLS}))
"#;

fn command(e: &Env, backend: &str) -> Command {
    command_with(e, backend, PY)
}

/// Python kehanet süreci (`script` = senaryo betiği; dilim 47 `ctl.rs` kendi betiğini verir).
pub fn command_with(e: &Env, backend: &str, script: &str) -> Command {
    let py = match std::env::var_os("ORACLE_PY") {
        Some(p) => PathBuf::from(p).canonicalize().unwrap(),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../py")
            .canonicalize()
            .unwrap(),
    };
    let userbase = USERBASE.get().cloned().unwrap_or_default();
    let mut c = Command::new("python3");
    c.args([
        "-B",
        "-c",
        &format!("import sys, json, os\nsys.path.insert(0, sys.argv[1])\n{script}"),
    ])
    .arg(py)
    .env_clear()
    .env("PATH", std::env::var_os("PATH").unwrap_or_default())
    .env("LANG", "C.UTF-8")
    .env("PYTHONHASHSEED", "0")
    .env("HOME", shared_home())
    .env("CLAUDEOPS_DIR", &e.state)
    .env("CLAUDEOPS_EXTENSIONS", "")
    .env("PYTHONUSERBASE", userbase)
    .env("CLAUDEOPS_STORE_BACKEND", backend)
    .current_dir(&e.root)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    c
}

/// Python yanıtı + çağrı günlüğü (`{"r": .., "calls": [..]}`); istisna `{"__exc__": ad}`.
pub fn python_set(e: &Env, b: Backend, path: &str, query: &str, body: &Json, scn: &Json) -> Json {
    let req = Json::Object(
        [
            ("path", Json::from(path)),
            ("query", Json::from(query)),
            ("body", body.clone()),
            ("scn", scn.clone()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect(),
    );
    let mut child = command(e, mode(b)).spawn().expect("python3");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(req.to_compact().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python hata:\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    Json::parse(String::from_utf8(o.stdout).unwrap().trim_end()).unwrap()
}

/// Rust yanıtı (`None` = Python'a) + çağrı günlüğü.
pub fn rust_set(
    e: &Env,
    b: Backend,
    path: &str,
    query: &str,
    body: &Json,
    scn: &Json,
) -> (Option<Json>, Json) {
    let docs = StateDocs::isolated(e.dir(), Some(b), "");
    let ports = FakeSet::new(scn);
    let r = handle_set(&docs, path, query, body, &clock(), &ports);
    let calls = Json::Array(ports.calls.lock().unwrap().clone());
    (r, calls)
}

/// Durum anlık görüntüsü: dosyalar (`.lock`/`diag.log` içeriksiz, DB dosyası yok) + dual/db için `docs` satırları; içerik
/// ve anahtarlar `e.root` yolundan arındırılır.
pub fn state_of(e: &Env, b: Backend) -> Vec<(String, String)> {
    let root = e.root.to_string_lossy().to_string();
    let norm = |s: &str| s.replace(&root, "@ROOT@");
    let mut v: Vec<(String, String)> = snapshot(&e.root)
        .into_iter()
        .filter(|(k, _)| !k.contains("claudeops.db"))
        .map(|(k, d)| {
            if k.ends_with(".lock") || k.ends_with("diag.log") {
                (norm(&k), String::new())
            } else {
                (norm(&k), norm(&String::from_utf8_lossy(&d)))
            }
        })
        .collect();
    if b != Backend::Files {
        let c = rusqlite::Connection::open(e.state.join("claudeops.db")).unwrap();
        let mut st = c
            .prepare("SELECT name, body FROM docs ORDER BY name")
            .unwrap();
        let rows = st
            .query_map([], |r| {
                Ok((
                    format!("db:{}", r.get::<_, String>(0)?),
                    norm(&r.get::<_, String>(1)?),
                ))
            })
            .unwrap();
        v.extend(rows.map(Result::unwrap));
    }
    v
}

/// Çağrı günlüğü/yanıt için kök yolunu arındır (`Json` -> normalize edilmiş sıkı metin).
pub fn norm_json(e: &Env, v: &Json) -> String {
    v.to_compact()
        .replace(&e.root.to_string_lossy().to_string(), "@ROOT@")
}
