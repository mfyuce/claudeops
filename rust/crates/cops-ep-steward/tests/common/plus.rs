//! G7 dilim 45 test altyapısı: GERÇEK `web_steward.http_get` (kehanet = `ORACLE_PY` ya da bu ağaçın `py/`si) + sahte `GetPorts`.
//! Senaryo (`scn`) hem Python tarafında yamaları kurar hem Rust sahte kapılarını besler: iki tarafın girdisi TEK belgedir.
#![allow(dead_code)]
use cops_ep_state::pyjson;
use cops_ep_steward::getplus::PlusEndpoint;
use cops_ep_steward::getports::{GetPorts, LiveSession, Runtime};
use cops_state::{Backend, Json, Map};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{mode, snapshot, Env};

pub struct Fake(pub Json);

impl Fake {
    fn get(&self, k: &str) -> Option<&Json> {
        self.0.get(k)
    }
}

fn s_of(v: Option<&Json>) -> String {
    v.and_then(Json::as_str).unwrap_or_default().to_string()
}

impl GetPorts for Fake {
    fn live(&self) -> Option<Vec<LiveSession>> {
        if self.get("live_fails").is_some_and(Json::truthy) {
            return None;
        }
        Some(
            self.get("live")
                .and_then(Json::as_array)
                .unwrap_or(&[])
                .iter()
                .map(|l| LiveSession {
                    name: s_of(l.get("name")),
                    cwd: s_of(l.get("cwd")),
                    sid: l.get("sid").and_then(Json::as_str).map(str::to_string),
                    cli: l
                        .get("cli")
                        .and_then(Json::as_str)
                        .unwrap_or("claude")
                        .into(),
                    model: l.get("model").and_then(Json::as_str).map(str::to_string),
                })
                .collect(),
        )
    }
    fn remote_running(&self, _sid: &str) -> Option<Vec<Json>> {
        Some(
            self.get("remote_running")
                .and_then(Json::as_array)
                .map(<[Json]>::to_vec)
                .unwrap_or_default(),
        )
    }
    fn open_tbd(&self, _sid: &str, project: &str) -> Option<i64> {
        self.get("open_tbd")?.get(project)?.as_i64()
    }
    fn open_work(&self, _sid: &str, project: &str) -> Option<i64> {
        self.get("open_work")?.get(project)?.as_i64()
    }
    fn remote_health(&self, hosts: &[String]) -> Option<Json> {
        let mut m = Map::new();
        m.insert(
            "hosts".into(),
            Json::Array(hosts.iter().map(|h| Json::from(h.as_str())).collect()),
        );
        if let Some(Json::Object(h)) = self.get("health") {
            m.extend(h.clone());
        }
        Some(Json::Object(m))
    }
    fn brain_running(&self, brain: &str) -> Option<bool> {
        Some(self.live()?.iter().any(|l| l.name == brain))
    }
    fn runtime(&self, sid: &str) -> Option<Runtime> {
        let r = self.get("runtime").and_then(|r| r.get(sid));
        let g = |k: &str| r.and_then(|r| r.get(k)).cloned();
        let last_tick = match g("last_tick") {
            Some(Json::Object(m)) => m,
            _ => match Json::parse(
                r#"{"at": 0.0, "trigger": "", "actions": 0, "dry": 0, "error": ""}"#,
            ) {
                Ok(Json::Object(m)) => m,
                _ => unreachable!(),
            },
        };
        let arr = |k: &str| match g(k) {
            Some(Json::Array(a)) => a,
            _ => vec![],
        };
        Some(Runtime {
            last_tick,
            recent: arr("recent"),
            idle_why: g("idle_why").unwrap_or_else(Json::object),
            conflicts: arr("conflicts"),
        })
    }
    fn cards_busy(&self) -> Option<bool> {
        if self.get("busy_unknown").is_some_and(Json::truthy) {
            return None;
        }
        Some(self.get("busy").is_some_and(Json::truthy))
    }
    fn git_short(&self, cwd: &str) -> Option<String> {
        Some(
            self.get("git")
                .and_then(|g| g.get(cwd))
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
        )
    }
    fn last_exchange(&self, cli: &str, cwd: &str, _sid: Option<&str>) -> Option<Json> {
        Some(
            self.get("last_exchange")
                .and_then(|g| g.get(&format!("{cli}|{cwd}")))
                .cloned()
                .unwrap_or(Json::Null),
        )
    }
    fn summary_text(&self, sid: &str, date: &str, lang: &str) -> Option<String> {
        Some(format!("SUMMARY[{sid}|{date}|{lang}]"))
    }
    fn now(&self) -> f64 {
        self.get("now")
            .and_then(Json::as_f64)
            .unwrap_or(1700000000.0)
    }
    fn today(&self) -> String {
        self.get("today")
            .and_then(Json::as_str)
            .unwrap_or("2026-12-15")
            .to_string()
    }
}

const PY: &str = r#"
import copy, types, time as _time
from urllib.parse import parse_qs
from claudeops import steward as sw
from claudeops.commands import web_steward as ws, web
from claudeops.session import Session
req = json.loads(sys.stdin.read())
ws._ACTIONS['fleet_status'] = web._fleet_status
NOW = [0.0]; TODAY = [""]
class Clock:
    def __getattr__(self, n): return getattr(_time, n)
    def time(self): return NOW[0]
    def strftime(self, fmt, t=None):
        if t is None and fmt == "%Y-%m-%d": return TODAY[0]
        return _time.strftime(fmt) if t is None else _time.strftime(fmt, t)
ws.time = Clock()
DEF_TICK = {"at": 0.0, "trigger": "", "actions": 0, "dry": 0, "error": ""}
out = []
for path, qs, scn in req:
    NOW[0] = scn.get("now", 1700000000.0); TODAY[0] = scn.get("today", "2026-12-15")
    live = [Session(name=l["name"], pid=1, cwd=l.get("cwd", ""), sid=l.get("sid"), model=l.get("model"), cli=l.get("cli", "claude"))
            for l in scn.get("live", [])]
    def fs(measure_cpu=True, live=live, **kw):
        if scn.get("live_fails"): raise OSError("tarama yok")
        return list(live)
    ws.find_sessions = fs
    ws._remote_running_listing = lambda world, scn=scn: copy.deepcopy(scn.get("remote_running", []))
    ws._open_tbd_of = lambda projects, scn=scn: (lambda n: (scn.get("open_tbd") or {}).get(n))
    ws._open_work_of = lambda projects, skip_cila=False, scn=scn: (lambda n: (scn.get("open_work") or {}).get(n))
    ws.remote_health = lambda hosts, now=None, scn=scn: dict({"hosts": sorted({x for x in hosts if x})}, **scn.get("health", {}))
    ws._CARD_LOCK = types.SimpleNamespace(locked=lambda scn=scn: bool(scn.get("busy")))
    ws._git_short = lambda cwd, scn=scn: (scn.get("git", {}).get(cwd, "") if cwd and os.path.isdir(os.path.join(cwd, ".git")) else "")
    ws.get_provider = lambda cli, scn=scn: types.SimpleNamespace(
        last_exchange=lambda cwd, sid, cli=cli: scn.get("last_exchange", {}).get(cli + "|" + cwd))
    sw.summary_text = lambda date=None, lang="tr", paths=None: f"SUMMARY[{paths}|{date}|{lang}]"
    for sid_, c in list(ws._CTX.items()):
        c.recent[:] = []; c.last_tick.clear(); c.last_tick.update(DEF_TICK); c.idle_why = {}; c.conflicts = []
        c.summary_cache.update(until=0.0, value=None)
    for sid_, r in scn.get("runtime", {}).items():
        c = ws._ctx(sid_)
        c.recent[:] = copy.deepcopy(r.get("recent", []))
        c.last_tick.clear(); c.last_tick.update(r.get("last_tick", DEF_TICK))
        c.idle_why = copy.deepcopy(r.get("idle_why", {})); c.conflicts = list(r.get("conflicts", []))
        c.summary_cache.update(until=0.0, value=None)
    try:
        out.append({"r": json.loads(json.dumps(ws.http_get(path, parse_qs(qs))))})   # yanıt süreç belleğini (recent) paylaşır: hemen kopyala
    except BaseException as e:
        out.append({"err": type(e).__name__})
print(json.dumps(out))
"#;

fn command(e: &Env, backend: &str) -> Command {
    let py = match std::env::var_os("ORACLE_PY") {
        Some(p) => PathBuf::from(p).canonicalize().unwrap(),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../py")
            .canonicalize()
            .unwrap(),
    };
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let mut c = Command::new("python3");
    c.args([
        "-B",
        "-c",
        &format!("import sys, json, os\nsys.path.insert(0, sys.argv[1])\n{PY}"),
    ])
    .arg(py)
    .env_clear()
    .env("PATH", std::env::var_os("PATH").unwrap_or_default())
    .env("LANG", "C.UTF-8")
    .env("HOME", &e.home)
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

/// `[(yol, sorgu, senaryo)]` -> Python `http_get` sonuçları (`None` = Python istisna verdi).
pub fn python_plus(
    e: &Env,
    b: Backend,
    cases: &[(PlusEndpoint, &str, &Json)],
) -> Vec<Option<String>> {
    let req = Json::Array(
        cases
            .iter()
            .map(|(ep, q, scn)| {
                Json::Array(vec![Json::from(ep.path()), Json::from(*q), (*scn).clone()])
            })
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
    let res = Json::parse(&String::from_utf8(o.stdout).unwrap()).unwrap();
    res.as_array()
        .unwrap()
        .iter()
        .map(|r| r.get("r").map(pyjson::dumps))
        .collect()
}

pub fn rust_plus(e: &Env, b: Backend, ep: PlusEndpoint, q: &str, scn: &Json) -> Option<String> {
    let before = snapshot(&e.root);
    let r = ep
        .answer(&e.ro(b), &Fake(scn.clone()), q)
        .map(|v| pyjson::dumps(&v));
    assert_eq!(snapshot(&e.root), before, "Rust okuması dizine yazdı");
    r
}

/// Her `(uç, sorgu, senaryo)` için Rust cevap vermeli ve Python ile bayt bayt aynı olmalı.
pub fn assert_plus(e: &Env, b: Backend, cases: &[(PlusEndpoint, &str, &Json)]) -> Vec<String> {
    let py = python_plus(e, b, cases);
    let mut out = Vec::new();
    for ((ep, q, scn), p) in cases.iter().zip(&py) {
        let r = rust_plus(e, b, *ep, q, scn);
        let p = p.as_deref().unwrap_or_else(|| {
            panic!(
                "{b:?} {} ?{q}: Python istisna verdi (Rust {r:?})",
                ep.path()
            )
        });
        if r.as_deref() != Some(p) {
            let r = r.unwrap_or_default();
            let at = r
                .bytes()
                .zip(p.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(r.len().min(p.len()));
            let lo = at.saturating_sub(120);
            panic!(
                "{b:?} {} ?{q}: ilk fark bayt {at}\n  rust: {}\n  py  : {}",
                ep.path(),
                String::from_utf8_lossy(&r.as_bytes()[lo..(at + 200).min(r.len())]),
                String::from_utf8_lossy(&p.as_bytes()[lo..(at + 200).min(p.len())])
            );
        }
        out.push(p.to_string());
    }
    out
}

/// Rust bilerek Python'a bırakmalı (`None`).
pub fn assert_defers(e: &Env, b: Backend, ep: PlusEndpoint, q: &str, scn: &Json) {
    assert_eq!(
        rust_plus(e, b, ep, q, scn),
        None,
        "{b:?} {} ?{q}: Python'a bırakılmalıydı",
        ep.path()
    );
}
