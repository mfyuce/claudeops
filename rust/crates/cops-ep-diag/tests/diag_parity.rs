//! `POST /api/diag/spawn-test|restart-gt`: Python `web._diag_spawn_test/_diag_restart_gt` (gerçek işlevler; `subprocess.run`,
//! `time.sleep`, `secrets.token_hex`, `_find_gnome_terminal_server`, `kill_session`, `diag_log` yamalı: HİÇBİR pencere açılmaz,
//! HİÇBİR süreç öldürülmez) ile Rust kancası, sahte kapıyla AYNI senaryolarda: yanıt bayt bayt, çalıştırılan komut satırları,
//! zaman aşımları, günlük kayıtları (olay + alanlar) ve bekleme sırası eşit.
use cops_auth::authz::RequestView;
use cops_ep_diag::*;
use cops_proxy::gate::{RouteHook, RouteRequest};
use cops_state::Json;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Bir senaryo: gnome-terminal sonucu, xdotool sonucu, sunucu pid'i, kill sonucu.
#[derive(Clone)]
struct Sc {
    gt: Result<(&'static str, &'static str), &'static str>, // (stdout, stderr) | "notfound" | "timeout"
    xd: Result<&'static str, &'static str>,                 // stdout | "notfound" | "timeout"
    server: Option<u32>,
    kill: &'static str, // JSON metni
}

struct Fake {
    sc: Sc,
    log: Mutex<Vec<String>>,
    wakes: Mutex<u32>,
}
impl DiagGate for Fake {
    fn run(&self, argv: &[String], timeout: Duration) -> Result<Out, RunErr> {
        self.log
            .lock()
            .unwrap()
            .push(format!("run {:?} {}", argv, timeout.as_secs()));
        let pick = |e: &str| {
            if e == "notfound" {
                RunErr::NotFound
            } else {
                RunErr::Timeout
            }
        };
        if argv[0] == "gnome-terminal" {
            self.sc
                .gt
                .map(|(o, e)| Out {
                    stdout: o.into(),
                    stderr: e.into(),
                })
                .map_err(pick)
        } else {
            self.sc
                .xd
                .map(|o| Out {
                    stdout: o.into(),
                    stderr: String::new(),
                })
                .map_err(pick)
        }
    }
    fn sleep(&self, d: Duration) {
        self.log
            .lock()
            .unwrap()
            .push(format!("sleep {:?}", d.as_secs_f64()));
    }
    fn token_hex4(&self) -> String {
        "deadbeef".into()
    }
    fn find_gnome_terminal_server(&self) -> Option<u32> {
        self.sc.server
    }
    fn kill_session(&self, pid: u32, grace: f64) -> Json {
        self.log
            .lock()
            .unwrap()
            .push(format!("kill {pid} {grace:?}"));
        Json::parse(self.sc.kill).unwrap()
    }
    fn diag_log(&self, event: &str, fields: Vec<(&'static str, Json)>) {
        let mut m = cops_state::Map::new();
        for (k, v) in fields {
            m.insert(k.into(), v);
        }
        self.log
            .lock()
            .unwrap()
            .push(format!("log {event} {}", Json::Object(m).to_compact()));
    }
    fn wake(&self) {
        *self.wakes.lock().unwrap() += 1;
    }
}
struct Shared(Arc<Fake>);
impl DiagGate for Shared {
    fn run(&self, a: &[String], t: Duration) -> Result<Out, RunErr> {
        self.0.run(a, t)
    }
    fn sleep(&self, d: Duration) {
        self.0.sleep(d)
    }
    fn token_hex4(&self) -> String {
        self.0.token_hex4()
    }
    fn find_gnome_terminal_server(&self) -> Option<u32> {
        self.0.find_gnome_terminal_server()
    }
    fn kill_session(&self, p: u32, g: f64) -> Json {
        self.0.kill_session(p, g)
    }
    fn diag_log(&self, e: &str, f: Vec<(&'static str, Json)>) {
        self.0.diag_log(e, f)
    }
    fn wake(&self) {
        self.0.wake()
    }
}

const PY: &str = r#"
import sys, json, subprocess, types
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web as w
sc = json.loads(sys.stdin.read())
log = []
def run(argv, **kw):
    log.append("run %s %d" % (json.dumps(argv, ensure_ascii=False), kw.get("timeout")))
    pick = sc["gt"] if argv[0] == "gnome-terminal" else sc["xd"]
    if isinstance(pick, str):
        raise (FileNotFoundError() if pick == "notfound" else subprocess.TimeoutExpired(argv, kw.get("timeout")))
    return types.SimpleNamespace(stdout=pick[0], stderr=pick[1])
w.subprocess.run = run
w.time.sleep = lambda s: log.append("sleep %s" % float(s))
w.secrets.token_hex = lambda n: "deadbeef"
w._find_gnome_terminal_server = lambda: (types.SimpleNamespace(pid=sc["server"]) if sc["server"] is not None else None)
def ks(pid, grace=None):
    log.append("kill %d %s" % (pid, float(grace)))
    return json.loads(sc["kill"])
w.kill_session = ks
w.diag_log = lambda ev, **f: log.append("log %s %s" % (ev, json.dumps(f, separators=(",", ":"), ensure_ascii=False)))
out = {}
for lang in ("tr", "en"):
    log.clear()
    out[lang + "_spawn"] = [json.dumps(w._diag_spawn_test(lang=lang)), list(log)]
    log.clear()
    out[lang + "_restart"] = [json.dumps(w._diag_restart_gt(lang=lang)), list(log)]
sys.stdout.write(json.dumps(out))
"#;

fn view(path: &str) -> RequestView {
    RequestView {
        method: "POST".into(),
        path: path.into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
        peer_loopback: true,
    }
}

fn scenarios() -> Vec<Sc> {
    let k = r#"{"ok": true, "killed": [1234], "grace": "term"}"#;
    vec![
        Sc {
            gt: Ok(("", "")),
            xd: Ok("12345\n"),
            server: Some(777),
            kill: k,
        },
        Sc {
            gt: Ok(("", "  uyari metni \n")),
            xd: Ok("12345\n"),
            server: None,
            kill: k,
        },
        Sc {
            gt: Ok(("", "")),
            xd: Ok("  \n"),
            server: Some(5),
            kill: r#"{"ok": false, "reason": "x"}"#,
        },
        Sc {
            gt: Ok(("", "e".repeat(0).leak())),
            xd: Err("notfound"),
            server: Some(5),
            kill: k,
        },
        Sc {
            gt: Ok(("", "çğü hata\nikinci satır")),
            xd: Err("timeout"),
            server: Some(1),
            kill: k,
        },
        Sc {
            gt: Err("notfound"),
            xd: Ok("1"),
            server: Some(5),
            kill: k,
        },
        Sc {
            gt: Err("timeout"),
            xd: Ok("1"),
            server: Some(5),
            kill: k,
        },
    ]
}

fn py(sc: &Sc) -> serde_json::Value {
    let pydir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let home = std::env::temp_dir().join(format!("diag-home-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let conv = |r: &Result<(&str, &str), &str>| match r {
        Ok((o, e)) => serde_json::json!([o, e]),
        Err(m) => serde_json::json!(m),
    };
    let body = serde_json::json!({
        "gt": conv(&sc.gt),
        "xd": match sc.xd { Ok(o) => serde_json::json!([o, ""]), Err(m) => serde_json::json!(m) },
        "server": sc.server,
        "kill": sc.kill,
    });
    let mut c = Command::new("python3")
        .args(["-B", "-c", PY])
        .arg(&pydir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("HOME", &home)
        .env("CLAUDEOPS_DIR", home.join("state"))
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_STORE_BACKEND", "files")
        .env("PYTHONUSERBASE", userbase)
        .current_dir(&home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    c.stdin
        .take()
        .unwrap()
        .write_all(body.to_string().as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let _ = std::fs::remove_dir_all(&home);
    serde_json::from_slice(&o.stdout).unwrap()
}

/// Günlük satırlarındaki JSON gövdesi anahtar sırası/boşluktan bağımsız karşılaştırılır.
fn norm(lines: &[String]) -> Vec<(String, Option<serde_json::Value>)> {
    lines
        .iter()
        .map(|l| match l.strip_prefix("log ") {
            Some(rest) => {
                let (ev, js) = rest.split_once(' ').unwrap();
                (format!("log {ev}"), Some(serde_json::from_str(js).unwrap()))
            }
            None => (l.clone(), None),
        })
        .collect()
}

async fn call(hook: &DiagHook, path: &str, body: &str) -> Option<String> {
    let r = hook
        .handle_or_pass_body(RouteRequest {
            view: view(path),
            body: Ok(bytes::Bytes::from(body.to_string())),
            https: false,
        })
        .await?;
    assert_eq!(r.status, 200);
    Some(String::from_utf8(r.body).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn diag_endpoints_match_python() {
    for (n, sc) in scenarios().into_iter().enumerate() {
        let want = py(&sc);
        for lang in ["tr", "en"] {
            let body = format!(r#"{{"lang": "{lang}"}}"#);
            for (kind, path, hook_fn) in [
                (
                    "spawn",
                    SPAWN_TEST_PATH,
                    DiagHook::spawn_test as fn(Arc<dyn DiagGate>) -> DiagHook,
                ),
                ("restart", RESTART_GT_PATH, DiagHook::restart_gt),
            ] {
                let fake = Arc::new(Fake {
                    sc: sc.clone(),
                    log: Mutex::new(vec![]),
                    wakes: Mutex::new(0),
                });
                let hook = hook_fn(Arc::new(Shared(fake.clone())));
                assert!(hook.route(&view(path)).is_some());
                let got = call(&hook, path, &body).await.unwrap();
                let exp = &want[format!("{lang}_{kind}")];
                assert_eq!(got, exp[0].as_str().unwrap(), "senaryo {n} {lang} {kind}");
                let exp_log: Vec<String> = exp[1]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_str().unwrap().to_string())
                    .collect();
                let got_log = fake.log.lock().unwrap().clone();
                assert_eq!(
                    norm(&got_log),
                    norm(&exp_log),
                    "senaryo {n} {lang} {kind}: çağrı sırası"
                );
                let ok = Json::parse(&got).unwrap().get("ok").and_then(Json::as_bool) == Some(true);
                let wakes = *fake.wakes.lock().unwrap();
                assert_eq!(
                    wakes,
                    u32::from(kind == "restart" && ok),
                    "uyandırma, senaryo {n} {kind}"
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_requests_are_left_to_python() {
    let sc = scenarios().remove(0);
    let fake = Arc::new(Fake {
        sc,
        log: Mutex::new(vec![]),
        wakes: Mutex::new(0),
    });
    let hook = DiagHook::spawn_test(Arc::new(Shared(fake.clone())));
    for body in ["[1]", "{bozuk", "5", "null"] {
        assert!(call(&hook, SPAWN_TEST_PATH, body).await.is_none(), "{body}");
    }
    let mut v = view(SPAWN_TEST_PATH);
    v.headers.push(("X-Cops-Fwd-Sig".into(), "x".into()));
    let r = hook
        .handle_or_pass_body(RouteRequest {
            view: v,
            body: Ok(bytes::Bytes::from("{}")),
            https: false,
        })
        .await;
    assert!(r.is_none());
    assert!(
        fake.log.lock().unwrap().is_empty(),
        "Python'a bırakılan istek kapıya dokunmamalı"
    );
    // boş gövde = `{}`; `host` gövdede yok sayılır (yerel-only)
    assert!(call(&hook, SPAWN_TEST_PATH, "").await.is_some());
    assert!(call(&hook, SPAWN_TEST_PATH, r#"{"host": "uzak"}"#)
        .await
        .is_some());
}
