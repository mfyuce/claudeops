//! B3a-3: uzak `host` taşıyan POST vekili, uçtan uca ve ağsız: gerçek `cops_proxy::Proxy` + rota tablosu + sahte UZAK paneller
//! (loopback) + sahte Python. `matches_python` aynı istekleri gerçek `web._Handler`a da yollar: yanıt (durum + gövde) ve uzağa
//! ULAŞAN istekler (yol, token, gövde, adet) karşılaştırılır. Hiçbir gerçek host'a ya da oturuma bir şey gitmez.
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_hosts::post_forward::{RemotePostHook, ACTIVATION_FILE, BODY_LIMIT, PATHS};
use cops_ep_hosts::{FixedHosts, RemoteCfg};
use cops_hosts::{HostClient, HostRecord, Secret};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TOKEN: &str = "rpost-panel-tok-NOT-REAL";

type Log = Arc<Mutex<Vec<Value>>>;

fn read_request(c: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 65536];
    loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_string();
            let len: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            while buf.len() < i + 4 + len {
                let n = c.read(&mut tmp).ok().filter(|n| *n > 0)?;
                buf.extend_from_slice(&tmp[..n]);
            }
            return Some((head, buf[i + 4..].to_vec()));
        }
        let n = c.read(&mut tmp).ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&tmp[..n]);
    }
}

fn reply(c: &mut TcpStream, status: u16, body: &str) {
    let _ = write!(
        c,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Sahte uzak panel. Davranışı gövdedeki `mode` seçer; her isteği `{target, auth, body}` olarak kaydeder.
fn fake_remote() -> (SocketAddr, Log) {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap();
    let log: Log = Arc::default();
    let l = log.clone();
    std::thread::spawn(move || {
        for mut c in ln.incoming().flatten() {
            let l = l.clone();
            std::thread::spawn(move || {
                let Some((head, body)) = read_request(&mut c) else {
                    return;
                };
                let auth = head
                    .lines()
                    .find_map(|x| {
                        x.to_ascii_lowercase()
                            .starts_with("authorization:")
                            .then(|| x[14..].trim().to_string())
                    })
                    .unwrap_or_default();
                let body: Value = serde_json::from_slice(&body).unwrap();
                let mode = body["mode"].as_str().unwrap_or("ok").to_string();
                let nth = {
                    let mut g = l.lock().unwrap();
                    g.push(json!({"target": head.split(' ').nth(1), "auth": auth, "body": body}));
                    g.iter().filter(|r| r["body"]["mode"] == mode).count()
                };
                match mode.as_str() {
                    "gone" => reply(
                        &mut c,
                        200,
                        r#"{"ok": false, "error": "yok ç", "code": "term_session_gone"}"#,
                    ),
                    "s400" => reply(&mut c, 400, r#"{"ok": false, "error": "name"}"#),
                    "s401" => reply(&mut c, 401, r#"{"ok": false, "error": "unauthorized"}"#),
                    "html" => reply(&mut c, 502, "<html>tunnel</html>"),
                    "array" => reply(&mut c, 200, "[1]"),
                    "drop" => {}
                    "drop2" if nth < 3 => {}
                    "hang" => std::thread::sleep(Duration::from_secs(5)),
                    _ => reply(&mut c, 200, r#"{"ok": true, "valid": ["/a"], "n": 1.0}"#),
                }
            });
        }
    });
    (addr, log)
}

/// Sahte Python: gövdeyi kaydeder, "UPSTREAM" der.
fn fake_python() -> (SocketAddr, Arc<Mutex<Vec<Vec<u8>>>>) {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = ln.local_addr().unwrap();
    let log: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let l = log.clone();
    std::thread::spawn(move || {
        for mut c in ln.incoming().flatten() {
            if let Some((_, b)) = read_request(&mut c) {
                l.lock().unwrap().push(b);
                reply(&mut c, 200, "UPSTREAM");
            }
        }
    });
    (addr, log)
}

struct Local(AtomicUsize);

impl RouteHook for Local {
    fn route(&self, view: &RequestView) -> Option<usize> {
        cops_ep_state::local_host(&view.raw_query).then_some(BODY_LIMIT)
    }
    fn handle(&self, _: RouteRequest) -> BoxFut<'_, RouteResponse> {
        unreachable!()
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass_body(&self, _: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Some(RouteResponse::error(200, "LOCAL")) })
    }
}

#[derive(Default)]
struct Wakes(AtomicUsize);

impl WakeSink for Wakes {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct World {
    addr: SocketAddr,
    dir: tempfile::TempDir,
    a: Log,
    b: Log,
    a_addr: SocketAddr,
    py: Arc<Mutex<Vec<Vec<u8>>>>,
    local: Arc<Local>,
    wakes: Arc<Wakes>,
}

fn rec(name: &str, addr: SocketAddr, tok: &str) -> HostRecord {
    HostRecord {
        name: name.into(),
        base_url: format!("http://{addr}"),
        token: Secret::new(tok),
        ..HostRecord::default()
    }
}

/// `with_local`: yollara yerel dal da sarılır.
async fn world(with_local: bool) -> World {
    let (a_addr, a) = fake_remote();
    let (b_addr, b) = fake_remote();
    let (up, py) = fake_python();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(ACTIVATION_FILE), "").unwrap();
    let mut client = HostClient::default();
    client.timeouts.action = Duration::from_millis(700);
    client.timeouts.term_attempt = Duration::from_millis(400);
    let cfg = Arc::new(RemoteCfg {
        client: Arc::new(client),
        hosts: Arc::new(FixedHosts(vec![
            rec("a", a_addr, "tok-A-NOT-REAL"),
            rec("b", b_addr, "tok-B-NOT-REAL"),
            rec("down", "127.0.0.1:1".parse().unwrap(), "tok-D-NOT-REAL"),
        ])),
        state_dir: dir.path().into(),
    });
    let local = Arc::new(Local(AtomicUsize::new(0)));
    let wakes = Arc::new(Wakes::default());
    let mut t = RouteTable::new();
    for p in PATHS {
        let l = with_local.then(|| local.clone() as Arc<dyn RouteHook>);
        t.post(
            p,
            Arc::new(RemotePostHook::new(p, cfg.clone(), l, wakes.clone())),
        );
    }
    let px = Proxy::new(up).with_route_table(t, cops_auth::Token::new(TOKEN));
    let ln = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    World {
        addr,
        dir,
        a,
        b,
        a_addr,
        py,
        local,
        wakes,
    }
}

impl World {
    async fn raw(&self, path: &str, extra: &str, body: Vec<u8>) -> (u16, String) {
        let (addr, path, extra) = (self.addr, path.to_string(), extra.to_string());
        tokio::task::spawn_blocking(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                body.len()
            );
            s.write_all(head.as_bytes()).unwrap();
            let _ = s.write_all(&body);
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out);
            let out = String::from_utf8_lossy(&out).to_string();
            let (h, b) = out.split_once("\r\n\r\n").expect("yanıt yok");
            (h.split(' ').nth(1).unwrap().parse().unwrap(), b.to_string())
        })
        .await
        .unwrap()
    }

    async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        let (s, b) = self.raw(path, "", body.to_string().into_bytes()).await;
        (s, serde_json::from_str(&b).unwrap_or(Value::String(b)))
    }

    fn py_hits(&self) -> usize {
        self.py.lock().unwrap().len()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_host_gets_only_its_own_token_and_local_host_field() {
    let w = world(true).await;
    for (i, p) in PATHS.into_iter().enumerate() {
        let body = json!({"host": " a ", "name": "s", "text": "gizli ç\n", "x": [1, 2.5, null]});
        let (st, v) = w.post(&format!("{p}?token=qqq&host=b"), &body).await;
        assert_eq!((st, &v["ok"]), (200, &json!(true)), "{p}: {v}");
        let got = w.a.lock().unwrap()[i].clone();
        assert_eq!(
            got,
            json!({"target": p, "auth": "Bearer tok-A-NOT-REAL",
                   "body": {"host": "local", "name": "s", "text": "gizli ç\n", "x": [1, 2.5, null]}})
        );
    }
    assert!(w.b.lock().unwrap().is_empty());
    w.post(PATHS[0], &json!({"host": "b", "name": "s"})).await;
    assert_eq!(w.b.lock().unwrap()[0]["auth"], "Bearer tok-B-NOT-REAL");
    assert_eq!(w.a.lock().unwrap().len(), PATHS.len());
    assert_eq!((w.py_hits(), w.local.0.load(Ordering::SeqCst)), (0, 0));
    // yalnız `open-window` durum yayınını uyandırır
    assert_eq!(w.wakes.0.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_sending_never_falls_back_to_python() {
    let w = world(true).await;
    for mode in ["drop", "hang", "html", "array"] {
        for p in PATHS {
            w.a.lock().unwrap().clear();
            let (st, v) = w
                .post(
                    p,
                    &json!({"host": "a", "name": "s", "mode": mode, "text": "cok-gizli"}),
                )
                .await;
            assert_eq!(
                (st, &v["code"]),
                (200, &json!("host_unreachable")),
                "{p} {mode}"
            );
            assert!(
                !v.to_string().contains("gizli") && !v.to_string().contains("tok-"),
                "{v}"
            );
            // `input_id` yok: tam BİR gönderim
            assert_eq!(w.a.lock().unwrap().len(), 1, "{p} {mode}");
        }
    }
    assert_eq!(w.py_hits(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn retries_only_with_input_id_and_same_body() {
    let w = world(true).await;
    let body = json!({"host": "a", "name": "s", "data": "x", "mode": "drop2", "input_id": "u-1"});
    let (_, v) = w.post("/api/term/raw", &body).await;
    assert_eq!(v["ok"], true, "{v}");
    let g = w.a.lock().unwrap().clone();
    assert_eq!(g.len(), 3);
    assert!(g.iter().all(|r| *r == g[0]) && g[0]["body"]["input_id"] == "u-1");
    // yeniden denenmeyen yol: `input_id` olsa da tek gönderim
    w.a.lock().unwrap().clear();
    w.post("/api/term/resize", &body).await;
    assert_eq!(w.a.lock().unwrap().len(), 1);
    assert_eq!(w.py_hits(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn local_and_undecidable_requests_are_untouched() {
    let w = world(true).await;
    let p = "/api/term/input";
    for (i, b) in [
        json!({}),
        json!({"host": "local"}),
        json!({"host": " "}),
        json!({"host": null}),
    ]
    .iter()
    .enumerate()
    {
        let (_, v) = w.post(p, b).await;
        assert_eq!(v["error"], "LOCAL");
        assert_eq!(w.local.0.load(Ordering::SeqCst), i + 1);
    }
    // sorguda uzak host: yerel kanca üstlenmez, bugünkü gibi Python (aynı baytlar)
    let (_, b) = w
        .raw(&format!("{p}?host=a"), "", b"{\"name\":  1}".to_vec())
        .await;
    assert_eq!(b, "UPSTREAM");
    assert_eq!(w.py.lock().unwrap().pop().unwrap(), b"{\"name\":  1}");
    // karar verilemeyen: Python, uzağa hiçbir şey gitmez
    for b in [
        r#"{"host": 5}"#,
        r#"{"host": "a", "n": 123456789012345678901234567890}"#,
        r#"{"host": "a", "n": NaN}"#,
        "{\"host\": \"a\", \"text\": \"\\ud800\"}",
    ] {
        assert_eq!(w.raw(p, "", b.into()).await.1, "UPSTREAM", "{b}");
        assert_eq!(w.py.lock().unwrap().pop().unwrap(), b.as_bytes());
    }
    // imzalı iletim başlığı: Python
    let (_, b) = w
        .raw(p, "X-Cops-Fwd-Sig: 1\r\n", br#"{"host": "a"}"#.to_vec())
        .await;
    assert_eq!(b, r#"{"ok": false, "error": "LOCAL"}"#);
    // boyut sınırı Python ile aynı: 400, hiçbir yere gitmez
    let (st, b) = w.raw(p, "", vec![b' '; BODY_LIMIT + 1]).await;
    assert_eq!(st, 400, "{b}");
    assert!(w.a.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn without_local_branch_local_requests_go_to_python() {
    let w = world(false).await;
    assert_eq!(w.post(PATHS[5], &json!({"name": "s"})).await.1, "UPSTREAM");
    assert_eq!(
        w.raw(PATHS[0], "X-Cops-Fwd: 1\r\n", br#"{"host": "a"}"#.to_vec())
            .await
            .1,
        "UPSTREAM"
    );
    assert!(w.a.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_removed_or_fwd_files_defer_before_sending() {
    let w = world(true).await;
    let b = json!({"host": "a", "name": "s"});
    for f in cops_ep_hosts::FWD_FILES {
        std::fs::write(w.dir.path().join(f), "").unwrap();
        assert_eq!(w.post(PATHS[0], &b).await.1, "UPSTREAM", "{f}");
        std::fs::remove_file(w.dir.path().join(f)).unwrap();
    }
    std::fs::remove_file(w.dir.path().join(ACTIVATION_FILE)).unwrap();
    assert_eq!(w.post(PATHS[0], &b).await.1, "UPSTREAM");
    assert_eq!(w.py_hits(), 3);
    assert!(w.a.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn panel_token_is_required() {
    let w = world(true).await;
    let addr = w.addr;
    let out = tokio::task::spawn_blocking(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(b"POST /api/term/input HTTP/1.1\r\nHost: x\r\nContent-Length: 13\r\nConnection: close\r\n\r\n{\"host\": \"a\"}")
            .unwrap();
        let mut o = String::new();
        let _ = s.read_to_string(&mut o);
        o
    })
    .await
    .unwrap();
    assert!(out.starts_with("HTTP/1.1 401"), "{out}");
    assert!(w.a.lock().unwrap().is_empty());
}

// ---- Python paritesi -----------------------------------------------------------------------------------------------

const PY: &str = r#"
import sys, json, threading, http.client
sys.path.insert(0, sys.argv[1])
from unittest import mock
from http.server import ThreadingHTTPServer
from claudeops import hosts as hosts_mod
from claudeops.commands import web, web_hosts
req = json.load(sys.stdin)
web_hosts.ACTION_TIMEOUT_SECONDS = 0.7
web_hosts.TERM_ATTEMPT_TIMEOUT = 0.4
web._Handler.token = "t"
srv = ThreadingHTTPServer(("127.0.0.1", 0), web._Handler)
srv.daemon_threads = True
threading.Thread(target=srv.serve_forever, daemon=True).start()
out = []
with mock.patch.object(hosts_mod, "load_hosts", lambda: req["hosts"]), mock.patch.object(web.web_ws, "notify_status_changed", lambda: None):
    for path, body in req["cases"]:
        conn = http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=20)
        conn.request("POST", path + "?token=t", body=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
        r = conn.getresponse()
        out.append([r.status, json.loads(r.read())])
        conn.close()
print(json.dumps(out))
"#;

fn python(req: &Value) -> Vec<Value> {
    let base = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut ch = Command::new("python3")
        .args(["-B", "-c", PY])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py"))
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDEOPS_DIR", home.path())
        .env("CLAUDEOPS_EXTENSIONS", "0")
        .env("PATH", "/usr/bin:/bin")
        .env(
            "PYTHONUSERBASE",
            String::from_utf8(base.stdout).unwrap().trim(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(req.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(o.status.success(), "python failed");
    serde_json::from_slice(&o.stdout).unwrap()
}

/// Taşıma hatasının ayrıntı metni kütüphaneye bağlı (`http.client` / hyper): yalnız öneki karşılaştırılır.
fn norm(mut r: Value) -> Value {
    if r[1]["code"] == "host_unreachable" {
        let e = r[1]["error"].as_str().unwrap().to_string();
        if !e.contains("bad response") && !e.contains("timed out") {
            r[1]["error"] = json!(e.split(" unreachable: ").next().unwrap());
        }
    }
    r
}

#[tokio::test(flavor = "multi_thread")]
async fn matches_python() {
    let w = world(true).await;
    let mut cases = Vec::new();
    for p in PATHS {
        for mode in ["ok", "gone", "s400", "s401", "html", "array", "drop"] {
            cases.push(json!([p, {"host": "a", "name": "s", "text": "ş\u{1b}[A", "mode": mode, "lang": "en"}]));
        }
        for mode in ["ok", "gone", "html", "drop", "drop2", "hang"] {
            for id in [json!("u-1"), json!("a b"), json!(7)] {
                cases.push(json!([p, {"host": "a", "name": "s", "mode": mode, "input_id": id}]));
            }
        }
        cases.push(json!([p, {"host": "yok ç", "name": "s"}]));
        cases.push(json!([p, {"host": "down", "name": "s", "input_id": "u"}]));
        // uzak host'ta ad/uzunluk denetimi YOK: karar uzağın
        cases.push(json!([p, {"host": " a "}]));
        cases.push(json!([p, {"host": "a", "name": "s", "data": "z".repeat(9000)}]));
    }
    // `drop2` sayacı durum tutar: her vaka kayıt boşaltılarak koşulur, bu yüzden tek tek
    let mut rust = Vec::new();
    for c in &cases {
        w.a.lock().unwrap().retain(|r| r["body"]["mode"] != "drop2");
        let from = w.a.lock().unwrap().len();
        let (st, v) = w.post(c[0].as_str().unwrap(), &c[1]).await;
        let seen = w.a.lock().unwrap()[from..].to_vec();
        rust.push((norm(json!([st, v])), seen));
    }
    assert_eq!((w.py_hits(), w.local.0.load(Ordering::SeqCst)), (0, 0));
    let hosts = json!([
        {"name": "a", "base_url": format!("http://{}", w.a_addr), "token": "tok-A-NOT-REAL"},
        {"name": "down", "base_url": "http://127.0.0.1:1", "token": "tok-D-NOT-REAL"},
    ]);
    let mut bad = Vec::new();
    for chunk in cases.chunks(cases.len() / PATHS.len()).enumerate() {
        // yol başına bir Python süreci; `drop2` vakaları kendi sayaçlarıyla ayrı süreçte
        let base = chunk.0 * (cases.len() / PATHS.len());
        let (d2, rest): (Vec<_>, Vec<_>) =
            (0..chunk.1.len()).partition(|i| chunk.1[*i][1]["mode"] == "drop2");
        for idx in std::iter::once(rest).chain(d2.into_iter().map(|i| vec![i])) {
            w.a.lock().unwrap().clear();
            let sel: Vec<&Value> = idx.iter().map(|i| &chunk.1[*i]).collect();
            let hosts = hosts.clone();
            let req = json!({"hosts": hosts, "cases": sel});
            let py = tokio::task::spawn_blocking(move || python(&req))
                .await
                .unwrap();
            let seen = w.a.lock().unwrap().clone();
            let want: Vec<Value> = idx.iter().flat_map(|i| rust[base + i].1.clone()).collect();
            if seen != want {
                bad.push(format!(
                    "uzağa ulaşan farklı: py={} rust={}",
                    seen.len(),
                    want.len()
                ));
            }
            for (i, p) in idx.iter().zip(py) {
                if norm(p.clone()) != rust[base + i].0 {
                    bad.push(format!(
                        "{} -> py={p} rust={}",
                        chunk.1[*i],
                        rust[base + i].0
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
