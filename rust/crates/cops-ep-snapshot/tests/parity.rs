//! `snapshot/save` ve `snapshot/resume`: AYNI senaryo Python'un GERÇEK `web._snapshot_save/_snapshot_resume` işlevlerine
//! (dış dünya yamalı: oturum taraması, jsonl modeli, mirror listesi, `_start`, `_register_project`, `_open_mirror_window`,
//! roster, instance kaydı, `time.time/sleep`; çağrılar günlüğe) ve Rust'a (sahte [`SnapshotGate`]) verilir. Yanıt gövdesi,
//! dış dünya çağrı günlüğü ve sonuçta `snapshots.json` BAYT BAYT eşit olmalı. Rust `None` ise Python'un yanıtı hata
//! (`ok:false`) olmalı ya da Python düşmeli.
mod common;
use common::Env;
use cops_ep_snapshot::{
    save_snapshot, snapshot_resume, snapshot_save, LiveSession, MirrorOpen, ResumeReq, SnapshotGate,
};
use cops_state::{Backend, Json, StateDocs};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

const PY: &str = r#"
import json, sys, contextlib, time
sc = json.loads(sys.stdin.read())
from claudeops import snapshot
from claudeops.commands import web as w
from claudeops.session import Session
log = []
T = 1700000000.5
time.time = lambda: T
time.sleep = lambda s: log.append(["sleep", s])
w.time.sleep = lambda s: log.append(["sleep", s])
w.find_sessions = lambda measure_cpu=False: [
    Session(name=s["name"], pid=1, cwd=s["cwd"], sid=s.get("sid"), model=s.get("model"),
            permission_mode=s.get("permission_mode"), effort=s.get("effort"), cli=s["cli"]) for s in sc["live"]]
class P:
    def __init__(self, n): self.name = n
w.jsonl_path_for = lambda cwd, sid: (P(sc["jsonl"][sid]["file"]) if sid in sc["jsonl"] else None)
w.last_assistant_model = lambda p: next((v["model"] for k, v in sc["jsonl"].items() if v["file"] == p.name), None)
w.last_assistant_effort = lambda p: next((v["effort"] for k, v in sc["jsonl"].items() if v["file"] == p.name), None)
def _rm():
    if sc.get("mirror_error"): raise RuntimeError("x")
    return list(sc["mirrors"])
w.mirrors.running_mirrors = _rm
w._fleet_status = lambda: {n: {"state": st} for n, st in sc["fleet"].items()}
w._blueprint_cwds = lambda fleet: {}
w.inst_mod.get_instance = lambda n: ({} if n in sc["instances"] else None)
w.inst_mod.infer_blueprint = lambda n, cwd, b: sc["blueprints"].get(n)
w.PROVIDERS = {"claude": 1, "codex": 1}
w.DEFAULT_CLI = "claude"
def _rec(name, blueprint=None, cwd="", cli="", model="", permission_mode="", effort="", origin=""):
    log.append(["record", name, blueprint, cwd, cli, model, permission_mode, effort, origin])
w.inst_mod.record_instance = _rec
def _reg(name, cwd="", model="", cli="", lang="tr"):
    log.append(["register", name, cwd, model, cli, lang == "en"])
    return {"ok": False, "error": sc["reg_fail"][name]} if name in sc["reg_fail"] else {"ok": True}
w._register_project = _reg
w._roster_lock = lambda p: contextlib.nullcontext()
def _tog(path, name, want_active=True):
    if path == w.MODELS_TSV: log.append(["activate", name])
w._toggle_comment = _tog
def _start(name, model="", permission_mode="", effort="", cli="", hidden=False, lang="tr"):
    log.append(["start", name, model, permission_mode, effort, cli, hidden, lang == "en"])
    if name in sc["start_fail"]: return {"ok": False, "error": sc["start_fail"][name]}
    return {"ok": True}
w._start = _start
def _om(name, host, port, lang="tr", require_running=True, focus=True):
    log.append(["mirror", name, host, port, lang == "en", require_running, focus])
    o = sc["mirror_out"].get(host + ":" + name, "opened")
    if o == "opened": return {"ok": True}
    if o == "already": return {"ok": True, "already_open": True}
    return {"ok": False, "error": o}
w._open_mirror_window = _om
res = None
try:
    if sc["op"] == "save":
        res = w._snapshot_save(lang="tr")
    elif sc["op"] == "closing":
        res = snapshot.save_snapshot(sc["closing_sessions"], kind="closing", mirrors=sc["closing_mirrors"])
    else:
        r = sc["req"]
        res = w._snapshot_resume(saved_at=r.get("saved_at"), hidden=r.get("hidden", False), lang=r.get("lang", "tr"), port=r.get("port", 8765))
except Exception as e:
    res = {"raised": type(e).__name__}
import os
p = os.path.join(os.environ["CLAUDEOPS_DIR"], "snapshots.json")
print(json.dumps({"res": res, "log": log, "file": open(p).read() if os.path.exists(p) else None}))
"#;

struct Fake {
    sc: Value,
    log: Mutex<Vec<Value>>,
}
impl Fake {
    fn l(&self, v: Value) {
        self.log.lock().unwrap().push(v);
    }
    fn s(v: &Value, k: &str) -> Option<String> {
        v.get(k).and_then(Value::as_str).map(str::to_string)
    }
}
impl SnapshotGate for Fake {
    fn sessions(&self) -> Vec<LiveSession> {
        self.sc["live"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| LiveSession {
                name: Fake::s(s, "name").unwrap(),
                cwd: Fake::s(s, "cwd").unwrap(),
                sid: Fake::s(s, "sid"),
                model: Fake::s(s, "model"),
                permission_mode: Fake::s(s, "permission_mode"),
                effort: Fake::s(s, "effort"),
                cli: Fake::s(s, "cli").unwrap(),
            })
            .collect()
    }
    fn live_model_effort(&self, _c: &str, sid: &str) -> Option<(Option<String>, Option<String>)> {
        let j = self.sc["jsonl"].get(sid)?;
        (j["file"] == format!("{sid}.jsonl")).then(|| (Fake::s(j, "model"), Fake::s(j, "effort")))
    }
    fn running_mirrors(&self) -> Option<Vec<String>> {
        if self.sc.get("mirror_error").is_some_and(|v| v == true) {
            return None;
        }
        Some(
            self.sc["mirrors"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect(),
        )
    }
    fn fleet_state(&self, n: &str) -> Option<String> {
        Fake::s(&self.sc["fleet"], n)
    }
    fn instance_exists(&self, n: &str) -> bool {
        self.sc["instances"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == n)
    }
    fn infer_blueprint(&self, n: &str, _c: &str) -> Option<String> {
        Fake::s(&self.sc["blueprints"], n)
    }
    fn known_cli(&self, c: &str) -> String {
        if c == "claude" || c == "codex" {
            c
        } else {
            "claude"
        }
        .to_string()
    }
    fn record_instance(
        &self,
        n: &str,
        b: Option<&str>,
        cwd: &str,
        cli: &str,
        m: &str,
        p: &str,
        e: &str,
    ) {
        self.l(json!(["record", n, b, cwd, cli, m, p, e, "snapshot"]));
    }
    fn register_project(
        &self,
        n: &str,
        cwd: &str,
        m: &str,
        cli: &str,
        en: bool,
    ) -> Result<(), Option<String>> {
        self.l(json!(["register", n, cwd, m, cli, en]));
        match Fake::s(&self.sc["reg_fail"], n) {
            Some(e) => Err(Some(e)),
            None => Ok(()),
        }
    }
    fn activate(&self, n: &str) {
        self.l(json!(["activate", n]));
    }
    fn start(
        &self,
        n: &str,
        m: &str,
        p: &str,
        e: &str,
        c: &str,
        h: bool,
        en: bool,
    ) -> Result<(), Option<String>> {
        self.l(json!(["start", n, m, p, e, c, h, en]));
        match Fake::s(&self.sc["start_fail"], n) {
            Some(e) => Err(Some(e)),
            None => Ok(()),
        }
    }
    fn open_mirror(&self, n: &str, h: &str, port: u16, en: bool) -> MirrorOpen {
        self.l(json!(["mirror", n, h, port, en, false, false]));
        match self.sc["mirror_out"]
            .get(format!("{h}:{n}"))
            .and_then(Value::as_str)
        {
            None | Some("opened") => MirrorOpen::Opened,
            Some("already") => MirrorOpen::AlreadyOpen,
            Some(e) => MirrorOpen::Failed(Some(e.to_string())),
        }
    }
    fn sleep(&self, d: Duration) {
        self.l(json!(["sleep", d.as_secs_f64()]));
    }
    fn after_ok(&self, _p: &str) {}
}

fn base() -> Value {
    json!({"op": "save", "live": [], "jsonl": {}, "mirrors": [], "fleet": {}, "instances": [], "blueprints": {},
           "reg_fail": {}, "start_fail": {}, "mirror_out": {}, "snaps": null, "req": {}})
}

fn merge(extra: Value) -> Value {
    let mut b = base();
    for (k, v) in extra.as_object().unwrap() {
        b[k] = v.clone();
    }
    b
}

/// `None` = Rust Python'a bıraktı.
fn run(name: &str, sc: Value) {
    let e = Env::new();
    let put = |e: &Env| match &sc["snaps"] {
        Value::Null => {}
        Value::String(s) => e.write("snapshots.json", s),
        v => e.write("snapshots.json", serde_json::to_string_pretty(v).unwrap()),
    };
    put(&e);
    let (ok, out, err) = e.py_try("files", PY, &sc.to_string(), &[]);
    assert!(ok, "{name}: python:\n{err}");
    let want: Value = serde_json::from_str(out.trim()).unwrap();
    // Rust: aynı başlangıç durumu
    let _ = std::fs::remove_file(e.state.join("snapshots.json"));
    put(&e);
    let docs = StateDocs::isolated(e.dir(), Some(Backend::Files), "");
    let g = Fake {
        sc: sc.clone(),
        log: Mutex::new(vec![]),
    };
    let now = 1700000000.5;
    let got: Option<Json> = match sc["op"].as_str().unwrap() {
        "save" => snapshot_save(&docs, &g, now),
        "closing" => {
            let sess: Vec<Json> = sc["closing_sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| Json::parse(&v.to_string()).unwrap())
                .collect();
            let mir: Vec<(String, String)> = sc["closing_mirrors"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    (
                        m["host"].as_str().unwrap().into(),
                        m["name"].as_str().unwrap().into(),
                    )
                })
                .collect();
            save_snapshot(&docs, sess, "closing", &mir, now)
        }
        _ => {
            let r = &sc["req"];
            snapshot_resume(
                &docs,
                &g,
                &ResumeReq {
                    saved_at: r.get("saved_at").and_then(Value::as_f64),
                    hidden: r.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                    en: r.get("lang").and_then(Value::as_str) == Some("en"),
                    port: r.get("port").and_then(Value::as_u64).unwrap_or(8765) as u16,
                },
            )
        }
    };
    let Some(got) = got else {
        let r = &want["res"];
        assert!(
            sc.get("lenient").is_some()
                || r.get("raised").is_some()
                || r.get("ok") == Some(&json!(false)),
            "{name}: Rust None, Python cevapladı: {r}"
        );
        return;
    };
    let got_v: Value = serde_json::from_str(&cops_ep_state::pyjson::dumps(&got)).unwrap();
    assert_eq!(got_v, want["res"], "{name}: yanıt");
    // anahtar SIRASI da eşit (Python json.dumps sırası)
    let order = |v: &Value| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>());
    if sc["op"] != "closing" {
        assert_eq!(order(&got_v), order(&want["res"]), "{name}: anahtar sırası");
    }
    if sc["op"] != "closing" {
        assert_eq!(
            Value::Array(g.log.into_inner().unwrap()),
            want["log"],
            "{name}: çağrı günlüğü"
        );
    }
    let file = std::fs::read_to_string(e.state.join("snapshots.json")).ok();
    assert_eq!(
        file.map(Value::String),
        want["file"]
            .as_str()
            .map(|s| Value::String(s.into()))
            .or_else(|| (want["file"].is_null()).then_some(Value::Null))
            .filter(|v| !v.is_null()),
        "{name}: snapshots.json"
    );
}

fn live(
    name: &str,
    cwd: &str,
    cli: &str,
    sid: Option<&str>,
    m: Option<&str>,
    e: Option<&str>,
) -> Value {
    json!({"name": name, "cwd": cwd, "cli": cli, "sid": sid, "model": m, "permission_mode": "auto", "effort": e})
}

fn old_snaps(n: usize) -> Value {
    Value::Array(
        (0..n)
            .map(|i| json!({"saved_at": 1.0e9 + i as f64, "kind": if i % 2 == 0 {"manual"} else {"closing"},
                            "sessions": [{"name": format!("s{i}"), "cwd": "/w", "model": "m", "permission_mode": "p", "effort": "e", "cli": "claude"}],
                            "mirrors": []}))
            .collect(),
    )
}

#[test]
fn save_matches_python() {
    run(
        "save karma",
        merge(json!({
            "live": [
                live("a", "/w/a", "claude", Some("sid1"), Some("sonnet"), Some("medium")),
                live("b", "/w/b", "claude", Some("sid2"), Some("opus"), Some("high")),
                live("c", "/w/c", "codex", Some("sid3"), None, None),
                live("d", "/w/d", "claude", None, Some("haiku"), None),
                live("e", "/w/e", "claude", Some("sid5"), Some("x"), Some("low")),
            ],
            "jsonl": {"sid1": {"file": "sid1.jsonl", "model": "claude-fable-5-2", "effort": "max"},
                      "sid2": {"file": "other.jsonl", "model": "zzz", "effort": "zzz"},
                      "sid3": {"file": "sid3.jsonl", "model": "nope", "effort": "nope"},
                      "sid5": {"file": "sid5.jsonl", "model": null, "effort": null}},
            "mirrors": ["node_b:ad1", "local:ad2", "node_b:ad1", "acme:ad0", "bozuk", ":x", "h:", "h:a:b"],
            "snaps": old_snaps(3),
        })),
    );
    run("save bos filo, dosya yok", merge(json!({})));
    run(
        "save 55 eski",
        merge(
            json!({"live": [live("a", "/w", "claude", None, None, None)], "snaps": old_snaps(55)}),
        ),
    );
    run(
        "save mirror hatasi",
        merge(
            json!({"mirror_error": true, "live": [live("a", "/w", "claude", None, Some("m"), None)]}),
        ),
    );
    run(
        "save bozuk dosya",
        merge(json!({"snaps": "{bozuk", "lenient": true})),
    );
    run(
        "save liste degil",
        merge(json!({"snaps": {"a": 1}, "lenient": true})),
    );
}

#[test]
fn closing_matches_python() {
    let s = json!([{"name": "s0", "cwd": "/w", "model": "m", "permission_mode": "p", "effort": "e", "cli": "claude"}]);
    let mut snaps = old_snaps(2);
    snaps[1]["sessions"] = s.clone();
    snaps[1]["mirrors"] = json!([{"host": "h", "name": "n"}]);
    let c = |sess: Value, mir: Value| {
        merge(
            json!({"op": "closing", "snaps": snaps.clone(), "closing_sessions": sess, "closing_mirrors": mir}),
        )
    };
    run(
        "closing ayni",
        c(s.clone(), json!([{"host": "h", "name": "n"}])),
    );
    run("closing mirror farkli", c(s.clone(), json!([])));
    let mut d = s.clone();
    d[0]["model"] = json!("baska");
    run(
        "closing oturum farkli",
        c(d, json!([{"host": "h", "name": "n"}])),
    );
    run(
        "closing kopya cift",
        c(json!([s[0], s[0]]), json!([{"host": "h", "name": "n"}])),
    );
}

fn entry(name: &str, cwd: &str, cli: &str, m: &str) -> Value {
    json!({"name": name, "cwd": cwd, "model": m, "permission_mode": "auto", "effort": "high", "cli": cli})
}

#[test]
fn resume_matches_python() {
    let snaps = json!([
        {"saved_at": 1.5, "kind": "manual", "sessions": [entry("old1", "/w", "claude", "m")], "mirrors": []},
        {"saved_at": 2.5, "kind": "closing", "sessions": [
            entry("run", "/w/run", "claude", "m"),
            entry("hc20261101", "/w/hc", "claude", "opus"),
            entry("hc20261102x", "/w/hc", "codex", "gpt"),
            entry("diag20261103", "/w/d", "weirdcli", ""),
            entry("plain", "/w/plain", "claude", "sonnet"),
            entry("plainfail", "/w/pf", "claude", "sonnet"),
            entry("inactive", "/w/in", "claude", "sonnet"),
            entry("activeone", "/w/ac", "claude", "sonnet"),
            entry("inst", "/w/inst", "claude", "sonnet"),
            entry("startfail", "/w/sf", "claude", "sonnet"),
            entry("  spaced  ", "/w/sp", "claude", "sonnet"),
            entry("", "/w/blank", "claude", "sonnet"),
            {"name": "nulls", "cwd": null, "model": null, "cli": null, "effort": null, "permission_mode": null},
            entry("tr20261104", "", "claude", "m"),
        ], "mirrors": [{"host": "node_b", "name": "a"}, {"host": "node_b", "name": "b"}, {"host": "acme", "name": "c"},
                       {"host": "node_b", "name": "a"}, 7, {"host": "", "name": "z"}, {"host": " acme ", "name": " d "}]},
    ]);
    let scen = |req: Value| {
        merge(json!({
            "op": "resume", "snaps": snaps.clone(), "req": req,
            "live": [live("run", "/w/run", "claude", None, None, None), live("hc20261105", "/w/hc", "claude", None, None, None),
                     live("tr20261100", "/zz", "claude", None, None, None)],
            "fleet": {"inactive": "paused", "activeone": "active", "startfail": "active", "plainfail": null},
            "instances": ["inst"],
            "blueprints": {"hc20261102x": "hc", "tr20261104": "tr"},
            "reg_fail": {"plainfail": "kayit yok"},
            "start_fail": {"startfail": "baslamadi", "plain": "x"},
            "mirror_out": {"node_b:b": "already", "acme:c": "host yok", "acme:d": "opened"},
        }))
    };
    let mut sc = scen(json!({}));
    sc["fleet"].as_object_mut().unwrap().remove("plainfail");
    run("resume son kayit", sc.clone());
    run("resume saved_at eski", scen(json!({"saved_at": 1.5})));
    run("resume hidden en port", {
        let mut x = sc.clone();
        x["req"] = json!({"hidden": true, "lang": "en", "port": 9999});
        x
    });
    run("resume lang en", {
        let mut x = sc.clone();
        x["req"] = json!({"lang": "en"});
        x
    });
    // Python'a bırakılanlar
    run("resume bulunamadi", scen(json!({"saved_at": 77.0})));
    let mut empty = scen(json!({}));
    empty["snaps"] = json!([{"saved_at": 1.0, "kind": "manual", "sessions": [], "mirrors": []}]);
    run("resume bos kayit", empty);
    let mut nofile = scen(json!({}));
    nofile["snaps"] = Value::Null;
    run("resume dosya yok", nofile);
    let mut bad = scen(json!({}));
    bad["snaps"] = json!("{bozuk");
    run("resume bozuk", bad);
    let mut mix = scen(json!({}));
    mix["snaps"] = json!([{"saved_at": 1.0, "kind": "manual", "sessions": "abc", "mirrors": []}]);
    run("resume sessions dize", mix);
    let mut num = scen(json!({}));
    num["snaps"] = json!([{"saved_at": 1.0, "kind": "manual", "sessions": [{"name": 5, "cwd": "/w"}], "mirrors": []}]);
    num["lenient"] = json!(true); // Python `str(5)` yorumu: Rust bilerek bırakır
    run("resume ad sayi", num);
    let mut only_m = scen(json!({}));
    only_m["snaps"] = json!([{"saved_at": 1.0, "kind": "manual", "sessions": [], "mirrors": [{"host": "h", "name": "n"}]}]);
    run("resume yalniz mirror", only_m);
}
