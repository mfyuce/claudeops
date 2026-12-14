//! `POST /api/term/mirror-window`: AYNI istekler Python `web._open_mirror_window` (gerçek işlev; host kaydı, poller önbelleği,
//! `running_mirrors`, `focus_window`, `open_mirror_window`, `detect_display` yamalı = pencere AÇILMAZ, X11 soket yoklaması
//! gerçek dosya sistemi) ve Rust kancasına verilir; yanıt bayt bayt ve dış dünya çağrıları (öne getirme/başlatma argümanları,
//! sırayla) eşit olmalı.
mod common;
use common::*;
use cops_auth::authz::RequestView;
use cops_ep_state::pyjson;
use cops_ep_term::mirror::{MirrorHook, MirrorOps, MirrorRow, PATH};
use cops_ep_term::resolve::{Live, Probe};
use cops_ep_term::Term;
use cops_proxy::gate::{RouteHook, RouteRequest};
use cops_state::Json;
use std::sync::{Arc, Mutex};

struct NoProbe;
impl Probe for NoProbe {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(vec![])
    }
    fn registered(&self, _: &str) -> bool {
        false
    }
    fn tmux_backed(&self, _: u32) -> bool {
        false
    }
    fn has_session(&self, _: &str) -> bool {
        false
    }
}

/// (ad, running, tmux); Python önbelleğinde ayrıca sözlük olmayan bir satır (Rust'a verilmez, Python eler).
const ROWS: [(&str, bool, bool); 6] = [
    ("a", true, true),
    ("b", true, false),
    ("c", false, true),
    ("d", true, true),
    ("d", true, true),
    ("e.x-1", true, true),
];

struct Ops {
    display: String,
    running: Vec<String>,
    launch_ret: bool,
    log: Mutex<Vec<String>>,
}
impl MirrorOps for Ops {
    fn host_registered(&self, host: &str) -> bool {
        host == "h1" || host == "h2"
    }
    fn cached_rows(&self, host: &str) -> Vec<MirrorRow> {
        if host != "h1" {
            return vec![];
        }
        ROWS.iter()
            .map(|(n, r, t)| MirrorRow {
                name: (*n).into(),
                running: *r,
                tmux: *t,
            })
            .collect()
    }
    fn detect_display(&self) -> String {
        self.display.clone()
    }
    fn mirror_running(&self, spec: &str) -> bool {
        self.running.iter().any(|s| s == spec)
    }
    fn focus(&self, spec: &str, display: &str) -> bool {
        self.log
            .lock()
            .unwrap()
            .push(format!("focus {spec} {display}"));
        true
    }
    fn launch(&self, host: &str, name: &str, port: u16, display: &str) -> bool {
        self.log
            .lock()
            .unwrap()
            .push(format!("launch {host} {name} {port} {display}"));
        self.launch_ret
    }
    fn port(&self) -> u16 {
        4321
    }
}

const PY: &str = r#"
from claudeops.commands import web as w
d = json.loads(sys.stdin.read())
rows = [{"name": n, "running": r, "tmux": t} for n, r, t in d["rows"]] + ["bozuk-satir", None]
w.get_host = lambda h: ({"name": h} if h in ("h1", "h2") else None)
w.web_hosts.get_cached = lambda h: ({"sessions": rows} if h == "h1" else None)
w.detect_display = lambda: d["display"]
calls = []
w.mirrors.running_mirrors = lambda *a, **k: {s: [1] for s in d["running"]}
def _focus(spec, display, **k):
    calls.append(f"focus {spec} {display}")
    return True
w.mirrors.focus_window = _focus
def _open(host, name, port, display=None):
    calls.append(f"launch {host} {name} {port} {display}")
    return d["launch_ret"]
w.open_mirror_window = _open
out = []
for body in d["bodies"]:
    b = json.loads(body)
    lang = "en" if b.get("lang") == "en" else "tr"
    name = str(b.get("name", "")).strip()
    if not name:
        out.append(json.dumps(w._err(lang, "name_required")))
    else:
        out.append(json.dumps(w._open_mirror_window(name, str(b.get("host", "")).strip(), 4321, lang=lang, force=bool(b.get("force", False)))))
sys.stdout.write(json.dumps({"out": out, "calls": calls}))
"#;

fn bodies() -> Vec<String> {
    [
        r#"{"name": "a", "host": "h1"}"#,
        r#"{"name": "a", "host": "h1", "lang": "en"}"#,
        r#"{"name": "a", "host": "h1", "force": true}"#,
        r#"{"name": "a", "host": " h1 "}"#,
        r#"{"name": "b", "host": "h1"}"#,
        r#"{"name": "c", "host": "h1", "lang": "en"}"#,
        r#"{"name": "d", "host": "h1"}"#,
        r#"{"name": "d", "host": "h1", "force": 1, "lang": "en"}"#,
        r#"{"name": "z", "host": "h1"}"#,
        r#"{"name": "e.x-1", "host": "h1"}"#,
        r#"{"name": "a", "host": "h2"}"#,
        r#"{"name": "a", "host": "yok"}"#,
        r#"{"name": "a", "host": "yok", "lang": "en"}"#,
        r#"{"name": "a"}"#,
        r#"{"name": "a", "host": "local"}"#,
        r#"{"name": "a", "host": "local", "lang": "en"}"#,
        r#"{"name": "a b", "host": "h1"}"#,
        r#"{"name": "a", "host": "h 1", "lang": "en"}"#,
        r#"{"name": "-a", "host": "h1"}"#,
        r#"{"name": ".a", "host": "h1"}"#,
        r#"{"name": "a;ls", "host": "h1"}"#,
        r#"{"name": "  ", "host": "h1"}"#,
        r#"{"host": "h1"}"#,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn view() -> RequestView {
    RequestView {
        method: "POST".into(),
        path: PATH.into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
        peer_loopback: true,
    }
}

async fn phase(env: &Env, display: &str, running: &[&str], launch_ret: bool) {
    let what = format!("display={display} running={running:?} launch={launch_ret}");
    let b = bodies();
    let rows = Json::Array(
        ROWS.iter()
            .map(|(n, r, t)| {
                Json::Array(vec![Json::Str((*n).into()), Json::Bool(*r), Json::Bool(*t)])
            })
            .collect(),
    );
    let stdin = pyjson::dumps(&Json::Object({
        let mut m = cops_state::Map::new();
        m.insert("rows".into(), rows);
        m.insert("display".into(), Json::Str(display.into()));
        m.insert(
            "running".into(),
            Json::Array(running.iter().map(|s| Json::Str((*s).into())).collect()),
        );
        m.insert("launch_ret".into(), Json::Bool(launch_ret));
        m.insert(
            "bodies".into(),
            Json::Array(b.iter().map(|x| Json::Str(x.clone())).collect()),
        );
        m
    }));
    let py_out = Json::parse(&env.py(None, PY, &stdin)).unwrap();
    let strs = |k: &str| -> Vec<String> {
        py_out
            .get(k)
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect()
    };
    let (py_resp, py_calls) = (strs("out"), strs("calls"));

    struct Shared(Arc<Ops>);
    impl MirrorOps for Shared {
        fn host_registered(&self, h: &str) -> bool {
            self.0.host_registered(h)
        }
        fn cached_rows(&self, h: &str) -> Vec<MirrorRow> {
            self.0.cached_rows(h)
        }
        fn detect_display(&self) -> String {
            self.0.detect_display()
        }
        fn mirror_running(&self, s: &str) -> bool {
            self.0.mirror_running(s)
        }
        fn focus(&self, s: &str, d: &str) -> bool {
            self.0.focus(s, d)
        }
        fn launch(&self, h: &str, n: &str, p: u16, d: &str) -> bool {
            self.0.launch(h, n, p, d)
        }
        fn port(&self) -> u16 {
            self.0.port()
        }
    }
    let ops = Arc::new(Ops {
        display: display.into(),
        running: running.iter().map(|s| s.to_string()).collect(),
        launch_ret,
        log: Mutex::new(vec![]),
    });
    let t = Term::new(
        Box::new(NoProbe),
        cops_tmux::Tmux::with_socket("cxet-mirror-unused"),
    );
    t.set_mirror_ops(Arc::new(Shared(ops.clone())));
    let hook = MirrorHook(t);
    for (i, body) in b.iter().enumerate() {
        let r = hook
            .handle_or_pass_body(RouteRequest {
                view: view(),
                body: Ok(bytes::Bytes::from(body.clone())),
                https: false,
            })
            .await
            .unwrap_or_else(|| panic!("Rust Python'a bıraktı: {body}"));
        let (x, y) = (
            Json::parse(&py_resp[i]).unwrap(),
            Json::parse(std::str::from_utf8(&r.body).unwrap()).unwrap(),
        );
        assert!(
            x.py_eq(&y),
            "{what} #{i} {body}\n python: {}\n rust:   {}",
            py_resp[i],
            pyjson::dumps(&y)
        );
    }
    assert_eq!(
        *ops.log.lock().unwrap(),
        py_calls,
        "{what}: dış dünya çağrıları"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mirror_window_matches_python() {
    let env = Env::new();
    // X11 soketi olmayan numara (yoklama gerçek dosya sisteminde; ikisi de aynı yola bakar)
    assert!(!std::path::Path::new("/tmp/.X11-unix/X9987").exists());
    for display in [":9987", ":9987.0", "uzak:0", "", ":abc"] {
        phase(&env, display, &[], true).await;
    }
    phase(&env, "uzak:0", &["h1:a", "h1:d"], true).await;
    phase(&env, "uzak:0", &[], false).await;
    phase(&env, "uzak:0", &["h1:a"], false).await;
}

/// Dünya bağlanmamışsa kanca isteği hiç üstlenmez (Python cevaplar).
#[test]
fn without_ops_the_route_is_not_claimed() {
    let t = Term::new(
        Box::new(NoProbe),
        cops_tmux::Tmux::with_socket("cxet-mirror-unused"),
    );
    assert!(MirrorHook(t).route(&view()).is_none());
}
