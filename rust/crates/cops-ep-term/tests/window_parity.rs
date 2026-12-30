//! `POST /api/term/open-window`: AYNI istekler Python `web._open_window` (gerçek işlev; çözümleme sabit, tmux soketi test
//! soketi, `open_window`/`detect_display` yamalı = pencere AÇILMAZ) ve Rust kancasına verilir; yanıt bayt bayt ve pencere
//! açıcının çağrıldığı ad dizisi eşit olmalı. İstemci sayısı GERÇEK tmux'tan (kontrol kipi istemcisi bağlanarak) okunur.
mod common;
use common::*;
use cops_auth::authz::RequestView;
use cops_ep_state::pyjson;
use cops_ep_term::resolve::{Live, Probe};
use cops_ep_term::window::{WindowHook, WindowOpener, PATH};
use cops_ep_term::Term;
use cops_proxy::gate::{RouteHook, RouteRequest};
use cops_state::Json;
use cops_tmux::Tmux;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

struct Fake(Tmux);
impl Probe for Fake {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(vec![Live {
            name: "s".into(),
            pid: 1,
            cli: "claude".into(),
        }])
    }
    fn registered(&self, _: &str) -> bool {
        false
    }
    fn tmux_backed(&self, _: u32) -> bool {
        true
    }
    fn has_session(&self, name: &str) -> bool {
        self.0.has_session(name).unwrap_or(false)
    }
}

struct Opener {
    ret: bool,
    log: Mutex<Vec<String>>,
    wakes: Mutex<u32>,
}
impl WindowOpener for Opener {
    fn open(&self, _name: &str, session: &str) -> Result<bool, String> {
        self.log.lock().unwrap().push(session.into());
        Ok(self.ret)
    }
    fn wake(&self) {
        *self.wakes.lock().unwrap() += 1;
    }
}

const PY: &str = r#"
import types
from claudeops.commands import web as w
def _res(name, lang="tr", exact=False):
    if name != "s":
        return None, w._err(lang, "not_running", name=name)
    if not w.tmux_has_session(name):
        return None, w._err(lang, "term_session_gone", name=name)
    return types.SimpleNamespace(name=name, cli="claude", pid=1, cwd="/x", sid=None), None
w._term_resolve = _res
opens = []
w.detect_display = lambda: ":9"
d = json.loads(sys.stdin.read())
w.open_window = lambda name, cwd, display=None: (opens.append(name), d["ret"])[1]
out = []
for body in d["bodies"]:
    b = json.loads(body)
    lang = "en" if b.get("lang") == "en" else "tr"
    name = str(b.get("name", "")).strip()
    if not name:
        out.append(json.dumps(w._err(lang, "name_required")))
    else:
        out.append(json.dumps(w._open_window(name, lang=lang, force=bool(b.get("force", False)))))
sys.stdout.write(json.dumps({"out": out, "opens": opens}))
"#;

fn bodies() -> Vec<String> {
    [
        r#"{"name": "s"}"#,
        r#"{"name": "s", "lang": "en"}"#,
        r#"{"name": "s", "force": true}"#,
        r#"{"name": "s", "force": 0}"#,
        r#"{"name": "s", "force": 1, "lang": "en"}"#,
        r#"{"name": " s "}"#,
        r#"{"name": "yok"}"#,
        r#"{"name": "yok", "lang": "en"}"#,
        r#"{"name": "  "}"#,
        r#"{}"#,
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

async fn phase(env: &Env, s: &Server, ret: bool, what: &str) {
    let b = bodies();
    let stdin = format!(
        r#"{{"ret": {}, "bodies": {}}}"#,
        if ret { "true" } else { "false" },
        pyjson::dumps(&Json::Array(
            b.iter().map(|x| Json::Str(x.clone())).collect()
        ))
    );
    let py_out = Json::parse(&env.py(Some(s), PY, &stdin)).unwrap();
    let py_resp: Vec<String> = py_out
        .get("out")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    let py_opens: Vec<String> = py_out
        .get("opens")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();

    let op = Arc::new(Opener {
        ret,
        log: Mutex::new(vec![]),
        wakes: Mutex::new(0),
    });
    struct Shared(Arc<Opener>);
    impl WindowOpener for Shared {
        fn open(&self, n: &str, s: &str) -> Result<bool, String> {
            self.0.open(n, s)
        }
        fn wake(&self) {
            self.0.wake()
        }
    }
    let t = Term::new(Box::new(Fake(s.tmux.clone())), s.tmux.clone());
    t.set_window_opener(Arc::new(Shared(op.clone())));
    let hook = WindowHook(t);
    let mut oks = 0;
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
        if y.get("ok").and_then(Json::as_bool) == Some(true) {
            oks += 1;
        }
    }
    assert_eq!(*op.log.lock().unwrap(), py_opens, "{what}: açıcı çağrıları");
    assert_eq!(*op.wakes.lock().unwrap(), oks, "{what}: uyandırma sayısı");
}

#[tokio::test(flavor = "multi_thread")]
async fn open_window_matches_python() {
    let env = Env::new();
    let s = Server::new();
    s.spawn("s", "sleep 600");
    // bağlı istemci yok: pencere açılır (ret=true) ya da term_session_gone (ret=false)
    phase(&env, &s, true, "istemcisiz/açılır").await;
    phase(&env, &s, false, "istemcisiz/açılmaz").await;
    // bir kontrol kipi istemcisi bağla: force olmadan window_already_attached
    // gerçek pty istemcisi (kontrol kipi istemcisinin `client_tty`si boş, sayılmaz): `script` bir pty verir
    let attach = format!("tmux -L {} -f /dev/null attach -t =s", s.tmux.socket());
    let mut c = Command::new("script")
        .args(["-qfc", &attach, "/dev/null"])
        .env("TMUX_TMPDIR", s.path())
        .env_remove("TMUX")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until(
        || s.tmux.client_count("s").unwrap_or(0) == 1,
        "kontrol istemcisi bağlandı",
    );
    phase(&env, &s, true, "istemcili").await;
    // yalnız bu testin başlattığı `script` çocuğu (kendi pty istemcisi)
    #[allow(clippy::disallowed_methods)]
    let _ = c.kill();
    let _ = c.wait();
}

/// Açıcı bağlanmamışsa kanca isteği hiç üstlenmez (Python cevaplar).
#[test]
fn without_opener_the_route_is_not_claimed() {
    let s = Server::new();
    let t = Term::new(Box::new(Fake(s.tmux.clone())), s.tmux.clone());
    assert!(WindowHook(t).route(&view()).is_none());
}
