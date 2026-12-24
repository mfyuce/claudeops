//! `window_actions.py` (PanelClient, ActionLock, çözümleme yardımcıları, run_action): Rust <-> Python GERÇEK işlev/sınıf PARİTE.
use cops_cli::watch::clients::{ActionLockT, HttpPost, LockErr, TokenFn};
use cops_cli::watch::size::NetErr;
use cops_cli::watch::transport::{HttpGet, TransportError};
use cops_cli::watch::winact::*;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

fn oracle(spec: &Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_winact_oracle.py")
            .to_str()
            .unwrap(),
    ])
    .env_clear()
    .env("PYTHONPATH", root.join("py"))
    .env("PYTHONHASHSEED", "0")
    .env("HOME", std::env::var("HOME").unwrap_or_default())
    .env("PATH", "/usr/bin:/bin")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Ok(u) = std::env::var("PYTHONUSERBASE") {
        c.env("PYTHONUSERBASE", u);
    }
    let mut ch = c.spawn().unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "oracle: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn lock_paths_and_flock_match_python() {
    let long = "u".repeat(100);
    let cases = vec![
        ("/run/user/1000", "node_b", "hc 54"),
        ("/tmp/x", "local", "cops"),
        ("/tmp/x", "h:x", "ş&=ü/~.-_ b"),
        ("/tmp/x", "a", long.as_str()),
        ("/tmp/x", "", ""),
        ("/tmp/x", "日本", "😀😀"),
    ];
    let py = oracle(&json!({"mode": "paths", "cases": cases}));
    let rs: Vec<String> = cases
        .iter()
        .map(|(b, h, n)| ActionLock::new(b, h, n).path().to_string())
        .collect();
    assert_eq!(json!(rs), py);
    assert_eq!(lock_base(Some("/x"), "/c"), "/x");
    assert_eq!(lock_base(Some(""), "/c"), "/c");
    assert_eq!(lock_base(None, "/c"), "/c");
    // flock: Rust tutarken Python meşgul görür, bırakınca alır; Rust-Rust ikinci edinim meşgul
    let dir = std::env::temp_dir().join(format!("wl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let b = dir.to_str().unwrap();
    let mut a = ActionLock::new(b, "h", "n");
    assert!(a.acquire().is_ok());
    let probe =
        || oracle(&json!({"mode": "lockprobe", "path": ActionLock::new(b, "h", "n").path()}));
    assert_eq!(probe(), json!("busy"));
    let mut a2 = ActionLock::new(b, "h", "n");
    assert!(
        matches!(a2.acquire(), Err(LockErr::Busy(m)) if m == "bu oturumda başka bir pencere eylemi sürüyor")
    );
    a.release();
    assert_eq!(probe(), json!("ok"));
    assert!(a2.acquire().is_ok());
    a2.release();
    // dizin yok: kilitsiz sürer
    let mut a3 = ActionLock::new("/yok/dizin", "h", "n");
    assert!(a3.acquire().is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

struct Fake {
    log: Mutex<Vec<Value>>,
    replies: Mutex<VecDeque<Value>>,
}
impl HttpPost for Fake {
    fn post(&self, url: &str, token: &str, body: &[u8], timeout: f64) -> Result<Vec<u8>, NetErr> {
        self.log.lock().unwrap().push(json!([
            "POST",
            url,
            format!("Bearer {token}"),
            "application/json",
            String::from_utf8_lossy(body),
            timeout
        ]));
        self.reply()
    }
}
impl HttpGet for Fake {
    fn get(&self, url: &str, token: &str, timeout: f64) -> Result<Vec<u8>, NetErr> {
        self.log.lock().unwrap().push(json!([
            "GET",
            url,
            format!("Bearer {token}"),
            Value::Null,
            Value::Null,
            timeout
        ]));
        self.reply()
    }
}
impl Fake {
    fn reply(&self) -> Result<Vec<u8>, NetErr> {
        let r = self.replies.lock().unwrap().pop_front().unwrap();
        if let Some(c) = r.get("http") {
            return Err(NetErr::Http(c.as_u64().unwrap() as u16));
        }
        if let Some(m) = r.get("urlerr").or(r.get("oserr")) {
            return Err(NetErr::Other(m.as_str().unwrap().into()));
        }
        Ok(r["body"].as_str().unwrap().as_bytes().to_vec())
    }
}

#[test]
fn panel_client_matches_python() {
    let body = |v: Value| json!({"body": v.to_string()});
    let cases = vec![
        json!({"replies": [body(json!({"ok": true})), body(json!({"ok": false, "error": "x"})), json!({"body": "çöp"}), json!({"body": "[1]"}),
            json!({"http": 401}), json!({"http": 403}), json!({"http": 500}), json!({"oserr": "kapalı"}), json!({"urlerr": "zaman aşımı"})],
          "ops": [["get", "/api/status"], ["post", "/api/stop", {"name": "ş", "host": "h", "lang": "tr", "f": true, "n": 3, "l": [1, "a"], "z": null}],
            ["get", "/a"], ["post", "/b", {}], ["get", "/c"], ["post", "/d", {"x": "\u{7f}\n\"\\"}], ["get", "/e"], ["get", "/f"], ["get", "/g"]]}),
        json!({"token": null, "replies": [], "ops": [["get", "/x"], ["post", "/y", {}]]}),
        json!({"token": null, "tokdetail": "", "replies": [], "ops": [["get", "/x"]]}),
    ];
    for spec in cases {
        let mut spec = spec;
        spec["mode"] = json!("client");
        let py = oracle(&spec);
        let fake = Arc::new(Fake {
            log: Mutex::new(vec![]),
            replies: Mutex::new(spec["replies"].as_array().unwrap().clone().into()),
        });
        let tokv: Option<String> = match spec.get("token") {
            Some(Value::Null) => None,
            Some(v) => v.as_str().map(String::from),
            None => Some("tok".into()),
        };
        let det = spec
            .get("tokdetail")
            .and_then(Value::as_str)
            .unwrap_or("tokensiz")
            .to_string();
        let token: TokenFn = Arc::new(move || {
            tokv.clone().ok_or(TransportError {
                detail: det.clone(),
                auth: true,
            })
        });
        let c = PanelClient::new(8765, token, fake.clone(), fake.clone());
        let mut out = vec![];
        for op in spec["ops"].as_array().unwrap() {
            let r = if op[0] == "get" {
                c.get(op[1].as_str().unwrap())
            } else {
                c.post(op[1].as_str().unwrap(), &op[2])
            };
            out.push(match r {
                Ok(v) => json!(["ok", v]),
                Err(e) => json!(["err", e.detail, e.auth]),
            });
        }
        assert_eq!(
            json!({"out": out, "log": fake.log.lock().unwrap().clone()}),
            py,
            "{spec}"
        );
    }
}

fn row(v: Value) -> Value {
    v
}

#[test]
fn helpers_match_python() {
    let st = json!({
        "sessions": [
            {"name": "a", "host": "local", "running": true, "cwd": "/x", "cli": "claude", "live_model": "claude-sonnet-5-5", "model": "m"},
            {"name": "b", "host": null, "running": false, "cwd": "/y", "cli": "codex", "model": "?"},
            {"name": "c", "host": "node_b", "running": true, "cwd": "/z", "cli": "claude"},
            {"name": "c", "host": "node_b", "running": true, "cwd": "/z2", "cli": "claude"},
            {"name": "d", "host": "node_b", "running": false, "cwd": "/same"},
            {"name": "d", "host": "node_b", "running": false, "cwd": "/same"},
            {"name": "e", "host": "node_b", "running": false, "cwd": "/1"},
            {"name": "e", "host": "node_b", "running": false, "cwd": "/2"},
            {"name": "f", "running": false, "registered": false, "cli": "claude", "model": "bozuk model"},
            {"name": "g", "host": "local", "running": 1, "cli": "claude", "live_model": "", "model": "opus[1m]"},
        ],
        "settings": {"default_model": {"claude": "claude-opus-5-5", "codex": "gpt x"}},
        "cli_options": {"claude": {"effort_levels": ["low", "medium", "max"]}, "codex": {"effort_levels": []}},
        "hosts": [{"name": "node_b", "cli_options": {"claude": {"effort_levels": ["a", 5]}}}, {"name": "other"}],
    });
    let mut spawn = vec![];
    let mut find = vec![];
    for n in ["a", "b", "c", "d", "e", "f", "g", "zzz"] {
        for h in ["local", "node_b", "other"] {
            find.push(json!([st, h, n]));
            let rows = st["sessions"].as_array().unwrap();
            if let Some(r) = rows.iter().find(|r| r["name"] == n) {
                spawn.push(json!([st, r, h]));
            }
        }
    }
    spawn.push(json!([{}, {"cli": "claude"}, "local"]));
    spawn.push(json!([{"cli_options": {"claude": {"effort_levels": "abc"}}}, {"cli": "claude", "running": true, "model": 7}, "local"]));
    let models = [
        "",
        "?",
        "a b",
        "claude-opus-5-5",
        "opus[1m]",
        "x\n",
        "ş",
        "a:b/c.d-e_f",
        "[]",
    ];
    let targets = [
        ("h", "n"),
        ("", "n"),
        ("h", ""),
        ("h", "a b"),
        ("h", "a\tb"),
        ("h\u{7f}", "n"),
        ("h", "a\u{a0}b"),
        ("é", "ü"),
    ];
    let newnames = ["abc", "", "ab1", "Abc", "a_b", "ş", "a b"];
    let mut pre = vec![];
    for a in ["handover", "stop", "restart", "newchat", "reset"] {
        for r in [
            Value::Null,
            json!({"running": false}),
            json!({"running": true}),
            json!({"running": true, "registered": false}),
            json!({"registered": false}),
        ] {
            for (h, n) in [("local", "a"), ("node_b", "b")] {
                pre.push(json!([a, r, h, n]));
            }
        }
    }
    let spec = json!({"mode": "helpers", "spawn": spawn, "find": find, "models": models, "targets": targets, "newnames": newnames, "pre": pre});
    let py = oracle(&spec);
    let empty = Map::new();
    let as_map = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let rs_spawn: Vec<Value> = spawn
        .iter()
        .map(|c| spawn_fields(&c[0], &as_map(&c[1]), c[2].as_str().unwrap()))
        .collect();
    assert_eq!(json!(rs_spawn), py["spawn"]);
    let rs_find: Vec<Value> = find
        .iter()
        .map(|c| {
            find_row(&c[0], c[1].as_str().unwrap(), c[2].as_str().unwrap())
                .map(|m| Value::Object(m.clone()))
                .unwrap_or(Value::Null)
        })
        .collect();
    assert_eq!(json!(rs_find), py["find"]);
    assert_eq!(
        json!(models
            .iter()
            .map(|m| plausible_model(m))
            .collect::<Vec<_>>()),
        py["model"]
    );
    let rs_t: Vec<String> = targets
        .iter()
        .map(|(h, n)| check_target(h, n).err().unwrap_or_default())
        .collect();
    assert_eq!(json!(rs_t), py["target"]);
    let rs_n: Vec<String> = newnames
        .iter()
        .map(|n| check_new_name(n).err().unwrap_or_default())
        .collect();
    assert_eq!(json!(rs_n), py["newname"]);
    let rs_pre: Vec<String> = pre
        .iter()
        .map(|c| {
            let a = cops_cli::watch::input::by_id(c[0].as_str().unwrap()).unwrap();
            let r = if c[1].is_null() {
                None
            } else {
                Some(as_map(&c[1]))
            };
            preflight(
                a,
                r.as_ref(),
                c[2].as_str().unwrap(),
                c[3].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(json!(rs_pre), py["pre"]);
    let _ = empty;
    let _ = row(Value::Null);
}

struct Scripted {
    status: Value,
    posts: Mutex<VecDeque<Value>>,
    calls: Mutex<Vec<Value>>,
}
impl PanelApi for Scripted {
    fn get(&self, path: &str) -> Result<Value, PanelErr> {
        self.calls.lock().unwrap().push(json!(["get", path]));
        if let Some(e) = self.status.get("panel_err") {
            return Err(PanelErr {
                detail: e.as_str().unwrap().into(),
                auth: false,
            });
        }
        Ok(self.status.clone())
    }
    fn post(&self, path: &str, payload: &Value) -> Result<Value, PanelErr> {
        self.calls
            .lock()
            .unwrap()
            .push(json!(["post", path, payload]));
        let r = self.posts.lock().unwrap().pop_front().unwrap();
        if let Some(e) = r.get("panel_err") {
            return Err(PanelErr {
                detail: e.as_str().unwrap().into(),
                auth: false,
            });
        }
        Ok(r)
    }
}

fn run_case(spec: &Value) -> Value {
    let p = Scripted {
        status: spec["status"].clone(),
        posts: Mutex::new(spec["posts"].as_array().unwrap().clone().into()),
        calls: Mutex::new(vec![]),
    };
    let steps = Mutex::new(vec![]);
    let r = run_action(
        &p,
        spec["action"].as_str().unwrap(),
        spec["h"].as_str().unwrap(),
        spec["n"].as_str().unwrap(),
        &|s: &str| steps.lock().unwrap().push(json!(s)),
        spec.get("new_name").and_then(Value::as_str).unwrap_or(""),
    );
    json!({"ok": r.ok, "message": r.message, "name": r.name, "steps": steps.into_inner().unwrap(), "calls": p.calls.into_inner().unwrap()})
}

#[test]
fn run_action_matches_python() {
    let sess = |extra: Value| {
        let mut s = json!({"name": "hc", "host": "local", "running": true, "cwd": "/w", "cli": "claude", "live_model": "claude-opus-5-5", "registered": true});
        for (k, v) in extra.as_object().unwrap() {
            s[k] = v.clone();
        }
        s
    };
    let status = |rows: Vec<Value>| {
        json!({"sessions": rows, "settings": {"default_model": {"claude": "claude-sonnet-5-5"}},
        "cli_options": {"claude": {"effort_levels": ["low", "high"]}}, "hosts": [{"name": "node_b", "cli_options": {"claude": {"effort_levels": ["x", "y", "z"]}}}]})
    };
    let ok = json!({"ok": true});
    let okn = json!({"ok": true, "name": "hc2"});
    let bad = json!({"ok": false, "error": "olmadı"});
    let bad0 = json!({"ok": false});
    let perr = json!({"panel_err": "http 502"});
    let actions = [
        "handover",
        "restart",
        "stop",
        "newchat",
        "reset",
        "bilinmeyen",
    ];
    let status_variants = [
        status(vec![sess(json!({}))]),
        status(vec![sess(json!({"running": false}))]),
        status(vec![sess(json!({"registered": false}))]),
        status(vec![sess(json!({"host": "node_b"}))]),
        status(vec![sess(json!({})), sess(json!({"cwd": "/w2"}))]),
        status(vec![sess(json!({"name": "other"}))]),
        status(vec![
            sess(json!({"running": false})),
            sess(json!({"running": false, "cwd": "/w2"})),
        ]),
        json!({"panel_err": "http 500"}),
    ];
    let post_variants: Vec<Vec<Value>> = vec![
        vec![ok.clone(), okn.clone(), ok.clone()],
        vec![okn.clone(), ok.clone(), ok.clone()],
        vec![bad.clone(), ok.clone(), ok.clone()],
        vec![ok.clone(), bad.clone(), ok.clone()],
        vec![ok.clone(), ok.clone(), bad0.clone()],
        vec![perr.clone(), ok.clone(), ok.clone()],
        vec![ok.clone(), perr.clone(), ok.clone()],
    ];
    let mut cases: Vec<Value> = vec![];
    for a in actions {
        for st in status_variants.iter() {
            for (pi, posts) in post_variants.iter().enumerate() {
                for (h, nm) in [("local", "hc"), ("node_b", "hc")] {
                    let mut spec =
                        json!({"action": a, "h": h, "n": nm, "status": st, "posts": posts});
                    if a == "reset" && pi % 3 == 0 {
                        spec["new_name"] = json!(if pi == 0 {
                            "yeni"
                        } else if pi == 3 {
                            "hc"
                        } else {
                            "Bad1"
                        });
                    }
                    cases.push(spec);
                }
            }
        }
    }
    // geçersiz hedef/yeni ad
    cases.push(json!({"action": "stop", "h": "", "n": "hc", "status": {}, "posts": []}));
    cases.push(json!({"action": "stop", "h": "local", "n": "a b", "status": {}, "posts": []}));
    cases.push(json!({"action": "stop", "h": "local", "n": "hc", "new_name": "yeni", "status": {}, "posts": []}));
    assert!(cases.len() > 600);
    let py = oracle(&json!({"mode": "run", "cases": cases}));
    let py = py.as_array().unwrap();
    for (c, p) in cases.iter().zip(py) {
        assert_eq!(&run_case(c), p, "{c}");
    }
}
