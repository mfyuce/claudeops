//! `RealRemoteReviewIo` (cops-hosts vekili) uçtan uca: GERÇEK `HostClient`/`Federation` poller + `RealRemoteReviewIo` +
//! `WireHttpHost`/`WireFront` (gerçek `Http`, `RemoteOps`, `Runner`) YEREL sahte HTTP sunucusuna (127.0.0.1, rastgele port;
//! gerçek host'a gitmez). Sunucu sayaçları "istek gitti/gitmedi"yi söyler. (copsd'ye bağlanamaz: preserve_order, rs-b0 R1.)
mod common;
use common::*;
use cops_hosts::health::Breaker;
use cops_hosts::net::Connector;
use cops_hosts::{Federation, HostClient, HostRecord, HostSource, Secret};
use cops_review_run::env::RealPaths;
use cops_review_run::front::{ExportOutcome, ReviewFront};
use cops_review_run::remote::RemoteReviewIo;
use cops_review_wire::{RealRemoteReviewIo, WireFront, WireHttpHost};
use cops_state::json::Json;
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};

const TOKEN: &str = "SEKRET-tok-7f3a9c";

#[derive(Clone, Debug)]
struct Req {
    method: String,
    path: String,
    query: String,
    auth: String,
    body: Value,
}

/// Sahte uzak panel: `/api/status`, `/api/files/read|write` (bellekte dosya), `/api/term/input`.
struct FakePanel {
    addr: SocketAddr,
    reqs: Arc<Mutex<Vec<Req>>>,
    files: Arc<Mutex<HashMap<String, String>>>,
}

fn parse_q(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), urldecode(v)))
        .collect()
}

fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl FakePanel {
    fn start(seed: &[(&str, &str)]) -> FakePanel {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let reqs: Arc<Mutex<Vec<Req>>> = Arc::default();
        let files: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(
            seed.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        ));
        let (r2, f2) = (reqs.clone(), files.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (r3, f3) = (r2.clone(), f2.clone());
                std::thread::spawn(move || serve(s, r3, f3));
            }
        });
        FakePanel { addr, reqs, files }
    }
    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }
    fn seen(&self, method: &str, path: &str) -> Vec<Req> {
        self.reqs
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == method && r.path == path)
            .cloned()
            .collect()
    }
}

fn serve(
    mut s: std::net::TcpStream,
    reqs: Arc<Mutex<Vec<Req>>>,
    files: Arc<Mutex<HashMap<String, String>>>,
) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = s.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut it = first.split(' ');
    let (method, target) = (
        it.next().unwrap_or("").to_string(),
        it.next().unwrap_or("").to_string(),
    );
    let clen: usize = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse().unwrap_or(0))
        })
        .unwrap_or(0);
    while buf.len() < head_end + clen {
        let n = s.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body: Value = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let auth = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("authorization")
                .then(|| v.trim().to_string())
        })
        .unwrap_or_default();
    reqs.lock().unwrap().push(Req {
        method: method.clone(),
        path: path.into(),
        query: query.into(),
        auth: auth.clone(),
        body: body.clone(),
    });
    let q = parse_q(query);
    let (status, out) = if auth != format!("Bearer {TOKEN}") {
        (401, json!({"ok": false, "error": "unauthorized"}))
    } else {
        match (method.as_str(), path) {
            ("GET", "/api/status") => (
                200,
                json!({"sessions": [{"name": "rem", "running": true, "busy": false, "cwd": "/r/rem"},
                                   {"name": "cpy20261215", "running": true, "busy": false, "cwd": "/r/cpy", "cli": "claude"}],
                       "closed": [{"name": "ghost20261101", "running": false, "cwd": "/r/ghost"}], "retired": []}),
            ),
            ("GET", "/api/files/read") => {
                let p = q.get("path").cloned().unwrap_or_default();
                match files.lock().unwrap().get(&p) {
                    Some(t) => (200, json!({"ok": true, "text": t})),
                    None => (
                        404,
                        json!({"ok": false, "error": "not found", "code": "files_not_found"}),
                    ),
                }
            }
            ("POST", "/api/files/write") => {
                let p = body["path"].as_str().unwrap_or("").to_string();
                let c = body["content"].as_str().unwrap_or("").to_string();
                files.lock().unwrap().insert(p, c);
                (200, json!({"ok": true}))
            }
            ("POST", "/api/term/input") => (200, json!({"ok": true})),
            _ => (404, json!({"ok": false, "error": "no such endpoint"})),
        }
    };
    let text = out.to_string();
    let _ = write!(
        s,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
}

struct Src(Vec<HostRecord>);
impl HostSource for Src {
    fn load(&self) -> Vec<HostRecord> {
        self.0.clone()
    }
    fn promote(&self, _n: &str, _u: &str) {}
}

struct Rig {
    w: W,
    rt: tokio::runtime::Runtime,
    fed: Arc<Federation>,
    io: Arc<RealRemoteReviewIo>,
    host: Arc<WireHttpHost>,
    front: WireFront,
    panel: FakePanel,
}

fn rig(extra: Value, seed: &[(&str, &str)]) -> Rig {
    let panel = FakePanel::start(seed);
    let w = world_with(extra, fixture_projects(), |_, _| {});
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let rec = HostRecord {
        name: "acme".into(),
        base_url: panel.url(),
        token: Secret::new(TOKEN),
        ..Default::default()
    };
    let client = Arc::new(HostClient::new(Connector::default()));
    let fed = Federation::new(client, Arc::new(Src(vec![rec])));
    let breaker = Arc::new(Breaker::default());
    let io = Arc::new(RealRemoteReviewIo::new(
        fed.clone(),
        breaker,
        rt.handle().clone(),
        &w.state(),
    ));
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(w.state()),
        Some(Backend::Files),
        "",
    ));
    let home = w.root().join("home").to_string_lossy().into_owned();
    let host = Arc::new(WireHttpHost::new(
        w.core.clone(),
        docs,
        io.clone(),
        RealPaths::under(&home, &format!("{home}/ucli_api_key")),
    ));
    let front = WireFront::new(host.clone());
    Rig {
        w,
        rt,
        fed,
        io,
        host,
        front,
        panel,
    }
}

fn poll(r: &Rig) {
    r.rt.block_on(r.fed.clone().poll_once());
}

fn jv(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

#[test]
fn status_cache_known_host_and_proxy_get_post() {
    let r = rig(json!({}), &[("/r/rem/TODO.md", "# TODO\n")]);
    assert!(r.io.host_known("acme"));
    assert!(!r.io.host_known("yok"));
    // poller çalışmadan önce önbellek yok
    assert!(r.io.status("acme").is_none());
    assert_eq!(
        r.io.remote_ref("acme", "rem"),
        (String::new(), String::new())
    );
    poll(&r);
    let st = jv(&r.io.status("acme").expect("poller önbelleği"));
    assert_eq!(st["ok"], true, "{st}");
    assert_eq!(st["sessions"][0]["name"], "rem");
    assert!(st["last_ok_at"].as_f64().unwrap() > 0.0);
    assert_eq!(
        r.io.remote_ref("acme", "rem"),
        ("rem".to_string(), "/r/rem".to_string())
    );
    assert_eq!(
        r.io.remote_ref("acme", "baska"),
        (String::new(), String::new())
    );
    // GET: sorgu uzağa gider, kayıtlı token başlıkta; çağıranın `token` parametresi gitmez
    let (g, code) = r.io.get(
        "acme",
        "/api/files/read",
        &[("path", "/r/rem/TODO.md"), ("token", "calinti")],
        5.0,
    );
    assert_eq!((jv(&g)["ok"].clone(), code), (json!(true), 200), "{g:?}");
    assert_eq!(jv(&g)["text"], "# TODO\n");
    let reqs = r.panel.seen("GET", "/api/files/read");
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].auth, format!("Bearer {TOKEN}"));
    assert!(!reqs[0].query.contains("token="));
    assert!(!reqs[0].query.contains("calinti"));
    // POST: gövdede host=local (tek hop), yazım sunucuda görünür
    let (p, code) = r.io.post(
        "acme",
        "/api/files/write",
        Json::parse(r#"{"name":"rem","path":"/r/rem/X.md","content":"abc"}"#).unwrap(),
        5.0,
    );
    assert_eq!((jv(&p)["ok"].clone(), code), (json!(true), 200));
    assert_eq!(r.panel.files.lock().unwrap()["/r/rem/X.md"], "abc");
    assert_eq!(
        r.panel.seen("POST", "/api/files/write")[0].body["host"],
        "local"
    );
    // bilinmeyen host: istek gitmez
    let n = r.panel.reqs.lock().unwrap().len();
    let (u, _) = r.io.get("zz", "/api/files/read", &[], 1.0);
    assert_eq!(jv(&u)["code"], "unknown_host");
    assert_eq!(r.panel.reqs.lock().unwrap().len(), n);
}

#[test]
fn transport_failure_is_reported_not_panicked() {
    let r = rig(json!({}), &[]);
    // sunucuyu öldürmenin yerine ölü porta kayıt: yeni rig, ama adres kapalı
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let rec = HostRecord {
        name: "dead".into(),
        base_url: format!("http://{dead}"),
        token: Secret::new(TOKEN),
        ..Default::default()
    };
    let fed = Federation::new(
        Arc::new(HostClient::new(Connector::default())),
        Arc::new(Src(vec![rec])),
    );
    let io = RealRemoteReviewIo::new(
        fed,
        Arc::new(Breaker::default()),
        r.rt.handle().clone(),
        &r.w.state(),
    );
    let (j, _) = io.post("dead", "/api/files/write", Json::parse("{}").unwrap(), 2.0);
    let v = jv(&j);
    assert_eq!(v["ok"], false);
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .starts_with("dead unreachable:"),
        "{v}"
    );
    assert!(!v.to_string().contains(TOKEN));
    // `remote_actions`: ayar kapalıyken false
    assert!(!r.io.remote_actions("default"));
}

#[test]
fn export_to_remote_goes_through_real_proxy() {
    let r = rig(
        // uzak eylem kapısı SAHİBİN (default) kimliğine bakar
        json!({"steward": {"enabled": true, "lang": "en", "remote_actions": true}}),
        &[("/r/rem/TODO.md", "# TODO\n")],
    );
    poll(&r);
    assert!(r.io.remote_actions("default"));
    // onaylı bir bulgu
    write_json(
        &r.w.state().join("steward/stewards/rev/findings.json"),
        &json!({"F1": {"project": "rem", "state": "approved", "title": "Baslik", "where": "a.py:3",
                       "body": "Govde metni.", "severity": "P2", "ref": "R-1", "review_file": "x.md"}}),
    );
    let out = r.front.export(
        &Json::parse(r#"{"project":"rem","steward":"rev","kind":"todo"}"#).unwrap(),
        &[],
    );
    let ExportOutcome::Done(j) = out else {
        panic!("Rust sürmeliydi: {out:?}");
    };
    let v = jv(&j);
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["file"], "acme:/r/rem/TODO.md");
    assert_eq!(v["written"], json!(["F1"]));
    let txt = r.panel.files.lock().unwrap()["/r/rem/TODO.md"].clone();
    assert!(
        txt.starts_with("# TODO\n") && txt.contains("Baslik"),
        "{txt}"
    );
    // bulgu `exported` oldu
    let f = read_json(&r.w.state().join("steward/stewards/rev/findings.json"));
    assert_eq!(f["F1"]["state"], "exported", "{f}");
    // uzak yazım vekilden geçti (host=local, token yalnız sorguda)
    let wr = r.panel.seen("POST", "/api/files/write");
    assert_eq!(wr.len(), 1);
    assert_eq!(wr[0].body["host"], "local");
    assert!(!wr[0].body.to_string().contains(TOKEN));
    let _ = &r.host;
}

/// `_remote_ref` dünya kolu: proje adı (`cpy`) -> tarihli oturum (`cpy20261215`); başka host'un projesi, bilinmeyen ad, ikinci
/// çalışan oturum belirsiz (kapalı yön).
#[test]
fn remote_ref_world_arm_resolves_project_to_dated_session() {
    let r = rig(json!({}), &[]);
    poll(&r);
    assert_eq!(
        r.io.remote_ref("acme", "cpy"),
        ("cpy20261215".to_string(), "/r/cpy".to_string())
    );
    // `far` node_b'de: acme host'unda çözülmez
    assert_eq!(
        r.io.remote_ref("acme", "far"),
        (String::new(), String::new())
    );
    // kayıtsız ad
    assert_eq!(
        r.io.remote_ref("acme", "nobody"),
        (String::new(), String::new())
    );
    // başka proje önekine karışmaz: `rem` tam adlı satır kazanır, `cpy` satırı `rem`e sızmaz
    assert_eq!(
        r.io.remote_ref("acme", "rem"),
        ("rem".to_string(), "/r/rem".to_string())
    );
}
