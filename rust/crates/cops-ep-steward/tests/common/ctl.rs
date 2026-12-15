//! G7 dilim 47 test altyapısı: GERÇEK `web_steward.http_post` (kehanet = `ORACLE_PY` ya da bu ağaçın `py/`si) + sahte `CtlPorts`.
//! `common/set.rs` ile AYNI düzen: senaryo belgesi (`scn`) hem Python yamalarını hem Rust sahte kapılarını besler; çağrı günlükleri
//! iki tarafta AYNI biçimde tutulur ve karşılaştırılır.
#![allow(dead_code)]
use cops_ep_steward::ctlports::{CtlPorts, JobSubmit};
use cops_ep_steward::post::handle_ctl;
use cops_state::{Backend, Json, StateDocs};
use std::io::Write;
use std::process::Stdio;
use std::sync::Mutex;

use super::set::{clock, command_with};
use super::{mode, Env};

pub struct FakeCtl {
    pub scn: Json,
    pub calls: Mutex<Vec<Json>>,
}

impl FakeCtl {
    pub fn new(scn: &Json) -> FakeCtl {
        FakeCtl {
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
    fn resp(&self, key: &str) -> Json {
        self.scn
            .get(key)
            .cloned()
            .unwrap_or_else(|| Json::parse(r#"{"ok": true}"#).unwrap())
    }
}

fn j(s: &str) -> Json {
    Json::from(s)
}

impl CtlPorts for FakeCtl {
    fn tick_manual(&self, sid: &str) -> Option<Json> {
        self.rec(vec![j("tick_once"), j("manual"), j(sid)]);
        (!self.unknown("tick")).then(|| self.resp("tick_resp"))
    }
    fn tour_forced(&self, sid: &str) -> Option<Json> {
        self.rec(vec![j("run_tour"), Json::Bool(true), j(sid)]);
        (!self.unknown("tour")).then(|| self.resp("tour_resp"))
    }
    fn brain_start(&self, sid: &str) -> Option<Json> {
        self.rec(vec![j("brain_start"), j(sid)]);
        (!self.unknown("brain")).then(|| self.resp("brain_resp"))
    }
    fn reopen_models(&self, name: &str) -> Option<bool> {
        self.rec(vec![j("reopen_models"), j(name)]);
        if self.unknown("reopen") {
            return None;
        }
        Some(self.list("reopen").iter().any(|n| n == name))
    }
    fn project_cwd(&self, name: &str) -> Option<String> {
        self.rec(vec![j("project_cwd"), j(name)]);
        Some(
            self.scn
                .get("cwd")
                .and_then(|c| c.get(name))
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
        )
    }
    fn note_dry(&self, sid: &str, entry: &Json) {
        self.rec(vec![j("note_dry"), j(sid), entry.clone()]);
    }
    fn submit_job(&self, req: &JobSubmit) -> Option<Json> {
        self.rec(vec![
            j("submit_job"),
            j(&req.sid),
            j(&req.project),
            j(&req.kind),
            req.params.clone(),
            j(&req.spec_text),
            Json::Array(req.files.iter().map(|f| j(f)).collect()),
            j(&req.service),
            req.priority.map_or(Json::Null, Json::Int),
            j(&req.approval_ref),
            j(&req.host),
        ]);
        (!self.unknown("submit")).then(|| self.resp("submit_resp"))
    }
    fn notify_approvals(&self, sid: &str) {
        self.rec(vec![j("notify_approvals"), j(sid)]);
    }
}

const PY: &str = r#"
import copy, time as _time
from urllib.parse import parse_qs
from claudeops import steward as sw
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
def R(k): return copy.deepcopy(scn.get(k, {"ok": True}))
ws.tick_once = lambda trigger="timer", sid="default", **k: (rec("tick_once", trigger, sid), R("tick_resp"))[1]
ws.run_tour = lambda items=None, force=False, cfg=None, **k: (rec("run_tour", force, cfg.sid), R("tour_resp"))[1]
ws.brain_start = lambda cfg, *a, **k: (rec("brain_start", cfg.sid), R("brain_resp"))[1]
def _unc(base, dry_run=False):
    rec("reopen_models", base)
    return "restored" if base in L("reopen") else "notfound"
close_cmd.uncomment_models = _unc
def _cwd(name):
    rec("project_cwd", name)
    return (scn.get("cwd") or {}).get(name, "")
ws._project_cwd = _cwd
_orig_rd = ws._remember_dry
def _rd(action, ctx=None, host=""):
    _orig_rd(action, ctx, host)
    c = ctx or ws._ctx()
    rec("note_dry", c.sid, copy.deepcopy(c.recent[0]))
ws._remember_dry = _rd
def _sub(sid, project, kind, params, spec, files, **k):
    rec("submit_job", sid, project, kind, params, spec, list(files), k.get("service"), k.get("priority"), k.get("approval_ref"), k.get("host"))
    return R("submit_resp")
ws.sj.submit_job = _sub
ws._notify_approvals = lambda cfg: (rec("notify_approvals", cfg.sid), 0)[1]
try:
    r = ws.http_post(req["path"], req["body"], parse_qs(req["query"]))
except BaseException as e:
    r = {"__exc__": type(e).__name__}
print(json.dumps({"r": r, "calls": CALLS}))
"#;

/// Python yanıtı + çağrı günlüğü (`{"r": .., "calls": [..]}`); istisna `{"__exc__": ad}`.
pub fn python_ctl(e: &Env, b: Backend, path: &str, query: &str, body: &Json, scn: &Json) -> Json {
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
    let mut cmd = command_with(e, mode(b), PY);
    cmd.stdin(Stdio::piped());
    let mut child = cmd.spawn().expect("python3");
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
pub fn rust_ctl(
    e: &Env,
    b: Backend,
    path: &str,
    query: &str,
    body: &Json,
    scn: &Json,
) -> (Option<Json>, Json) {
    let docs = StateDocs::isolated(e.dir(), Some(b), "");
    let ports = FakeCtl::new(scn);
    let r = handle_ctl(&docs, path, query, body, &clock(), &ports);
    let calls = Json::Array(ports.calls.lock().unwrap().clone());
    (r, calls)
}
