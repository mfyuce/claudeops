//! C2 Y6 (yalıtılmış kuru koşu): AYNI istek dizisi önce Python işleyicilerine (`web._term_input|key|raw|resize|set_mode`,
//! çözümleme sabitlenmiş, tmux soketi test soketi), sonra Rust'a verilir; her istek için JSON yanıtı bayt bayt ve pane'in
//! aldığı baytlar (sink dosyası) eşit olmalı. Her iki koşu aynı ada sahip taze oturumda yapılır.
mod common;
use common::*;
use cops_ep_state::pyjson;
use cops_ep_term::resolve::{Live, Probe};
use cops_ep_term::write::{self, WriteHook};
use cops_ep_term::Term;
use cops_proxy::gate::{RouteHook, RouteRequest};
use cops_state::Json;
use cops_tmux::Tmux;
use std::path::Path;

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

/// (yol, gövde) dizisi: yol son bileşeni işleyiciyi seçer.
fn requests() -> Vec<(&'static str, String)> {
    let mut v: Vec<(&'static str, String)> = Vec::new();
    let js = |s: &str| pyjson::dumps(&Json::Str(s.into()));
    for t in [
        "a;",
        "çğü 😀;",
        "  ",
        "x\u{7}y",
        "tab\there",
        "iki\nsatir",
        "",
        r"bitis\;",
        "{name} {0}",
    ] {
        v.push((
            write::INPUT_PATH,
            format!(r#"{{"name": "s", "text": {}}}"#, js(t)),
        ));
    }
    for k in ["Enter", "C-z", "Tab", "Up", "", "BTab"] {
        v.push((
            write::KEY_PATH,
            format!(r#"{{"name": "s", "key": {}}}"#, js(k)),
        ));
    }
    for d in ["ab", "c\u{1}d", "", "ü;", "x\r"] {
        v.push((
            write::RAW_PATH,
            format!(r#"{{"name": "s", "data": {}}}"#, js(d)),
        ));
    }
    v.push((
        write::RAW_PATH,
        format!(r#"{{"name": "s", "data": "{}"}}"#, "z".repeat(8193)),
    ));
    v.push((
        write::RAW_PATH,
        format!(r#"{{"name": "s", "data": "{}"}}"#, "q".repeat(8192)),
    ));
    for b in [
        r#"{"name": "s", "cols": 120, "rows": 40}"#,
        r#"{"name": "s", "cols": 19, "rows": 40}"#,
        r#"{"name": "s", "cols": 501, "rows": 40}"#,
        r#"{"name": "s", "cols": 80, "rows": 4}"#,
        r#"{"name": "s", "cols": 80.0, "rows": 24}"#,
        r#"{"name": "s", "cols": true, "rows": 24}"#,
        r#"{"name": "s", "cols": null, "rows": 24}"#,
        r#"{"name": "s"}"#,
        r#"{"name": "s", "release": 1}"#,
        r#"{"name": "s", "release": true, "cols": 1}"#,
    ] {
        v.push((write::RESIZE_PATH, b.to_string()));
    }
    for m in ["plan", "default", "auto", "bypassPermissions", "", "nope"] {
        // gerçek mod döngüsü gerekmeyen (hedef döngüde yok) dallar: hata/başlangıç yolları
        if m == "plan" || m == "default" || m == "auto" || m == "bypassPermissions" {
            continue;
        }
        v.push((
            write::SET_MODE_PATH,
            format!(r#"{{"name": "s", "mode": {}}}"#, js(m)),
        ));
    }
    // Ctrl-C `cat`i öldürür, oturum kapanır: sonraki istekler `term_session_gone`
    v.push((
        write::RAW_PATH,
        r#"{"name": "s", "data": "\u0003"}"#.to_string(),
    ));
    v.push((
        write::INPUT_PATH,
        r#"{"name": "s", "text": "sonra"}"#.to_string(),
    ));
    for en in [false, true] {
        let lang = if en { r#", "lang": "en""# } else { "" };
        v.push((
            write::KEY_PATH,
            format!(r#"{{"name": "s", "key": "C-z"{lang}}}"#),
        ));
        v.push((
            write::RESIZE_PATH,
            format!(r#"{{"name": "s", "cols": 1, "rows": 1{lang}}}"#),
        ));
        v.push((
            write::SET_MODE_PATH,
            format!(r#"{{"name": "s", "mode": "x"{lang}}}"#),
        ));
        v.push((
            write::INPUT_PATH,
            format!(r#"{{"name": "  ", "text": "a"{lang}}}"#),
        ));
    }
    v
}

const PY: &str = r#"
import types, time
from claudeops.commands import web as w
def _res(name, lang="tr", exact=False):
    if not w.tmux_has_session(name):
        return None, w._err(lang, "term_session_gone", name=name)
    return types.SimpleNamespace(name=name, cli="claude", pid=1, cwd="", sid=None), None
w._term_resolve = _res
w.web_ws.notify_term_activity = lambda name: None
time.sleep = lambda s: None
out = []
for path, body in json.loads(sys.stdin.read()):
    d = json.loads(body)
    lang = "en" if d.get("lang") == "en" else "tr"
    name = str(d.get("name", "")).strip()
    if not name:
        res = w._err(lang, "name_required")
    elif path.endswith("/input"):
        res = w._term_input(name, text=str(d.get("text", "")), lang=lang)
    elif path.endswith("/key"):
        res = w._term_key(name, key=str(d.get("key", "")), lang=lang)
    elif path.endswith("/raw"):
        res = w._term_raw(name, data=str(d.get("data", "")), lang=lang)
    elif path.endswith("/resize"):
        res = w._term_resize(name, d.get("cols"), d.get("rows"), release=bool(d.get("release")), lang=lang)
    else:
        res = w._term_set_mode(name, target_mode=str(d.get("mode", "")), lang=lang)
    out.append(json.dumps(res))
sys.stdout.write(json.dumps(out))
"#;

fn fresh(s: &Server, sink: &Path) {
    let _ = s.tmux.kill_session("s");
    let _ = std::fs::remove_file(sink);
    s.spawn("s", &format!("cat > {}", sq(&sink.to_string_lossy())));
}

#[tokio::test(flavor = "multi_thread")]
async fn rust_matches_python_responses_and_pane_bytes() {
    let env = Env::new();
    let s = Server::new();
    let reqs = requests();
    let (sink_py, sink_rs) = (s.path().join("py.txt"), s.path().join("rs.txt"));

    fresh(&s, &sink_py);
    let stdin = {
        let a: Vec<Json> = reqs
            .iter()
            .map(|(p, b)| Json::Array(vec![Json::Str((*p).into()), Json::Str(b.clone())]))
            .collect();
        pyjson::dumps(&Json::Array(a))
    };
    let py_out = env.py(Some(&s), PY, &stdin);
    let py: Vec<String> = match Json::parse(&py_out).unwrap() {
        Json::Array(a) => a.iter().map(|x| x.as_str().unwrap().to_string()).collect(),
        _ => panic!("python çıktısı dizi değil"),
    };
    std::thread::sleep(std::time::Duration::from_millis(700));
    let py_file = std::fs::read(&sink_py).unwrap_or_default();

    fresh(&s, &sink_rs);
    let t = Term::new(Box::new(Fake(s.tmux.clone())), s.tmux.clone());
    let mut rs = Vec::new();
    for (path, body) in &reqs {
        let hook = WriteHook::new(t.clone(), path);
        let r = hook
            .handle_or_pass_body(RouteRequest {
                view: cops_auth::authz::RequestView {
                    method: "POST".into(),
                    path: (*path).into(),
                    raw_query: String::new(),
                    headers: vec![],
                    client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
                    peer_loopback: true,
                },
                body: Ok(bytes::Bytes::from(body.clone())),
                https: false,
            })
            .await
            .unwrap_or_else(|| panic!("Rust Python'a bıraktı: {path} {body}"));
        rs.push(String::from_utf8(r.body).unwrap());
    }
    std::thread::sleep(std::time::Duration::from_millis(700));
    let rs_file = std::fs::read(&sink_rs).unwrap_or_default();

    for (i, ((p, b), (x, y))) in reqs.iter().zip(py.iter().zip(rs.iter())).enumerate() {
        let (x, y) = (Json::parse(x).unwrap(), Json::parse(y).unwrap());
        // Python `{"ok": true}` yanıtında ek alan yok; `released` Python'da tmux sonucuna bağlı (aynı sunucuda aynı)
        assert!(
            x.py_eq(&y),
            "#{i} {p} {b}\n python: {}\n rust:   {}",
            pyjson::dumps(&x),
            pyjson::dumps(&y)
        );
    }
    assert_eq!(
        String::from_utf8_lossy(&py_file),
        String::from_utf8_lossy(&rs_file),
        "pane'in aldığı baytlar farklı"
    );
    assert!(!rs_file.is_empty(), "hiçbir bayt gitmedi (test boş)");
}
