//! B2b uçtan uca: gerçek vekil (`cops_proxy::Proxy`, rota tablosu, bilet köprüsü, `force_proxy`, `/api/front/stats`) + gerçek
//! tmux (yalıtılmış soket, `common::Server`) + gerçek WS istemcileri (Rust `tokio-tungstenite` ve Python `websockets`, ping
//! açık). Ağ yok: her şey loopback, sahte Python upstream'i aynı süreçte. Canlı panele, `-L cops` soketine dokunulmaz.
//!
//! Ders 2.8: iki gerçek istemci aynı anda; biri kapanınca öteki akmaya devam eder; Python istemcisinin ping'i yanıtlanır.
//! Biletler: yanlış kimlik, süresi dolmuş, ikinci kullanım, token döndürme (kimlik değişimi), Python'un verdiği bilet (iç uç),
//! Python'a aktarılan el sıkışmada köprü. İlk kare Python `_term_fetch_fn` + `_encode_term` ile bayt bayt.
mod common;
use common::*;
use cops_ep_state::pyjson;
use cops_ep_term::ws::{
    TicketHook, WsCfg, WsTermHook, UNAUTHORIZED_HTML, WS_TERM_PATH, WS_TICKET_PATH,
};
use cops_ep_term::{SysProbe, Term};
use cops_proxy::ws_ticket::TicketStore;
use cops_state::{Backend, Json};
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "b2b-e2e-tok-NOT-REAL";
const SECRET: &str = "b2b-front-NOT-REAL";

/// Sahte Python: iç bilet ucu (`py-valid` geçerli kimliksiz, `py-human` kişiye bağlı, gerisi geçersiz; ön kapı gizlisi şart)
/// ve diğer her istek için başını kaydedip `UPSTREAM` döner.
async fn fake_python(seen: Arc<Mutex<Vec<String>>>) -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let head_end = loop {
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let lower = head.to_ascii_lowercase();
                let body = if head.starts_with("POST /api/_internal/ws-ticket/consume") {
                    let len: usize = lower
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .map(|v| v.trim().parse().unwrap())
                        .unwrap_or(0);
                    while buf.len() < head_end + len {
                        let n = c.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let req = String::from_utf8_lossy(&buf[head_end..]).to_string();
                    if !lower.contains(&format!("x-cops-front: {}", SECRET.to_ascii_lowercase())) {
                        let _ = c
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    seen.lock().unwrap().push(format!("consume {req}"));
                    if req.contains("py-valid") {
                        r#"{"ok": true, "valid": true, "principal": null}"#.to_string()
                    } else if req.contains("py-human") {
                        r#"{"ok": true, "valid": true, "principal": {"uid": "ali", "roles": ["user"], "kind": "human", "ticket_id": "j"}}"#.to_string()
                    } else {
                        r#"{"ok": true, "valid": false, "principal": null}"#.to_string()
                    }
                } else {
                    seen.lock().unwrap().push(head.clone());
                    "UPSTREAM".to_string()
                };
                let out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = c.write_all(out.as_bytes()).await;
            });
        }
    });
    addr
}

struct Rig {
    env: Env,
    srv: Server,
    addr: SocketAddr,
    cfg: Arc<WsCfg>,
    seen: Arc<Mutex<Vec<String>>>,
    force: std::path::PathBuf,
    force_list: Arc<cops_proxy::force::ForceProxy>,
    tag: String,
}

fn tag() -> String {
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut n = std::process::id() * 8 + SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut t = String::new();
    while n > 0 {
        t.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    t
}

impl Rig {
    fn n(&self, s: &str) -> String {
        format!("ws{}{s}", self.tag)
    }

    fn write_token(&self, v: &str) {
        let p = self.env.state.join("web.token");
        std::fs::write(&p, v).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn url(&self, q: &str) -> String {
        format!("ws://{}{WS_TERM_PATH}?{q}", self.addr)
    }

    /// `force_proxy` listesini yaz ve yeniden oku (copsd'de SIGHUP'ın yaptığı).
    fn force(&self, lines: &str) {
        std::fs::write(&self.force, lines).unwrap();
        self.force_list.reload().unwrap();
    }
}

/// `idle`: okuma tarafı sessizlik süresi (canlıda 30 sn).
async fn rig(idle: Duration) -> Rig {
    let env = Env::new();
    let srv = Server::new();
    let tag = tag();
    let n = |s: &str| format!("ws{tag}{s}");
    let script = fake_script(srv.path());
    srv.spawn(
        &n("a"),
        &cli_command(&script, "claude", &n("a"), 40, "plan mode on", "-"),
    );
    srv.spawn(
        &n("b"),
        &cli_command(&script, "claude", &n("b"), 3, "-", "-"),
    );
    for s in ["a", "b"] {
        wait_until(|| srv.screen(&n(s)).contains("DONE"), s);
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let up = fake_python(seen.clone()).await;
    let term = Term::new(
        Box::new(SysProbe {
            scan: cops_procscan::Config::for_dirs(&env.home, &env.state),
            docs: Arc::new(env.ro(Backend::Files)),
            tmux: srv.tmux.clone(),
        }),
        srv.tmux.clone(),
    );
    let tickets = Arc::new(TicketStore::new());
    let token = cops_auth::Token::from_file(&env.state.join("web.token"));
    let mut cfg = WsCfg::new(term.clone(), tickets.clone(), token.clone());
    cfg.python = Some((
        up,
        Arc::new(cops_proxy::front::FrontSecret::fixed(Some(SECRET))),
    ));
    cfg.idle = idle;
    let cfg = Arc::new(cfg);
    let mut table = cops_proxy::routes::RouteTable::new();
    table
        .ws(WS_TERM_PATH, Arc::new(WsTermHook(cfg.clone())))
        .own_auth("POST", WS_TICKET_PATH, Arc::new(TicketHook(cfg.clone())))
        .get(
            cops_ep_term::OUTPUT_PATH,
            Arc::new(cops_ep_term::OutputHook(term)),
        );
    let force = env.root.join("front_force_proxy");
    let force_list = Arc::new(cops_proxy::force::ForceProxy::load(&force));
    let px = cops_proxy::Proxy::new(up)
        .with_front_secret(Arc::new(cops_proxy::front::FrontSecret::fixed(Some(
            SECRET,
        ))))
        .with_ws_tickets(tickets, token.clone())
        .with_route_table(table, token)
        .with_force_proxy(force_list.clone())
        .with_stats(cops_proxy::StatsCfg {
            token: cops_auth::Token::from_file(&env.state.join("web.token")),
            front_secret: cops_auth::Token::new(""),
        });
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    let r = Rig {
        env,
        srv,
        addr,
        cfg,
        seen,
        force,
        force_list,
        tag,
    };
    r.write_token(TOKEN);
    r
}

/// Düz HTTP isteği (`Connection: close`); yanıtın tamamı.
async fn http(addr: SocketAddr, method: &str, path: &str, headers: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\n{headers}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

fn body(r: &str) -> &str {
    r.split_once("\r\n\r\n").map_or("", |(_, b)| b)
}

async fn ticket(addr: SocketAddr) -> String {
    let r = http(
        addr,
        "POST",
        WS_TICKET_PATH,
        &format!("Authorization: Bearer {TOKEN}\r\nX-Cops-Parity: 1\r\n"),
    )
    .await;
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(
        r.to_ascii_lowercase().contains("x-cops-served: local"),
        "{r}"
    );
    let v = Json::parse(body(&r)).unwrap();
    assert_eq!(v.get("ok"), Some(&Json::Bool(true)));
    assert_eq!(v.get("ttl"), Some(&Json::Int(30)));
    let t = v.get("ticket").unwrap().as_str().unwrap().to_string();
    assert_eq!(t.len(), 32);
    assert!(
        body(&r).starts_with(&format!(r#"{{"ok": true, "ticket": "{t}", "ttl": 30}}"#)),
        "{r}"
    );
    t
}

type Ws = tokio_tungstenite::WebSocketStream<TcpStream>;

/// WS bağlantısı; red ise HTTP durum kodu.
async fn connect(url: &str) -> Result<Ws, u16> {
    let host = url.trim_start_matches("ws://").split('/').next().unwrap();
    let tcp = TcpStream::connect(host).await.unwrap();
    match tokio_tungstenite::client_async(url, tcp).await {
        Ok((ws, resp)) => {
            assert_eq!(resp.status().as_u16(), 101);
            Ok(ws)
        }
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) => Err(r.status().as_u16()),
        Err(e) => panic!("ws: {e}"),
    }
}

/// Sıradaki metin karesi (`deadline` içinde).
async fn next_text(ws: &mut Ws, within: Duration) -> Option<String> {
    let end = tokio::time::Instant::now() + within;
    loop {
        match tokio::time::timeout_at(end, ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => return Some(t.to_string()),
            Ok(Some(Ok(_))) => continue,
            _ => return None,
        }
    }
}

/// `pred` sağlayan metin karesi.
async fn wait_frame(ws: &mut Ws, within: Duration, pred: impl Fn(&str) -> bool) -> Option<String> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        let left = end.saturating_duration_since(Instant::now());
        match next_text(ws, left).await {
            Some(t) if pred(&t) => return Some(t),
            Some(_) => continue,
            None => return None,
        }
    }
    None
}

const PY_FRAMES: &str = r#"
from claudeops.commands import web as w
from claudeops.commands import web_ws
out = []
for r in json.loads(sys.stdin.read()):
    fn = w._term_fetch_fn("local", r["name"], r["lang"], r["lite"], viewport=r["vp"])
    out.append(web_ws._encode_term(fn()).decode("utf-8"))
sys.stdout.write(json.dumps(out))
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_frames_match_python_byte_for_byte() {
    let r = rig(Duration::from_secs(30)).await;
    let mut cases = vec![];
    for name in [r.n("a"), r.n("b"), r.n("yok"), r.n("")] {
        for (lang, lite, vp) in [
            ("tr", false, false),
            ("en", true, false),
            ("tr", true, true),
            ("en", false, true),
        ] {
            cases.push((name.clone(), lang, lite, vp));
        }
    }
    let input = format!(
        "[{}]",
        cases
            .iter()
            .map(|(n, l, li, vp)| format!(
                r#"{{"name": {}, "lang": "{l}", "lite": {li}, "vp": {vp}}}"#,
                pyjson::dumps(&Json::Str(n.clone()))
            ))
            .collect::<Vec<_>>()
            .join(",")
    );
    let py = r.env.py(Some(&r.srv), PY_FRAMES, &input);
    let py: Vec<String> = Json::parse(&py)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect();
    let mut kinds = std::collections::BTreeSet::new();
    for (i, (name, lang, lite, vp)) in cases.iter().enumerate() {
        let q = format!(
            "name={}&lang={lang}{}{}&token={TOKEN}",
            name,
            if *lite { "&lite=1" } else { "" },
            if *vp { "&viewport=1" } else { "" }
        );
        let mut ws = connect(&r.url(&q)).await.expect("101");
        let got = next_text(&mut ws, Duration::from_secs(10))
            .await
            .expect("ilk kare");
        assert_eq!(got, py[i], "durum {i}: {q}");
        let v = Json::parse(&got).unwrap();
        let d = v.get("data").unwrap();
        kinds.insert(format!(
            "{:?}/{:?}/{:?}",
            d.get("ok"),
            d.get("lite"),
            d.get("code")
        ));
        let _ = ws.close(None).await;
    }
    // ok tam, ok lite, not_running: üçü de görüldü
    assert!(kinds.len() >= 3, "{kinds:?}");
    println!(
        "ilk kare paritesi: {} durum, sınıflar {kinds:?}",
        cases.len()
    );
}

/// Ders 2.8: iki gerçek istemci (Rust + Python `websockets`, ping 0,3 sn) aynı pane'i izler; Rust istemcisi kapanınca Python
/// istemcisi yeni kareyi alır, ping'leri yanıtlanır (keepalive zaman aşımı yok).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_real_clients_one_closes_the_other_keeps_streaming() {
    let r = rig(Duration::from_secs(30)).await;
    let name = r.n("b");
    let t1 = ticket(r.addr).await;
    let mut a = connect(&r.url(&format!("name={name}&lite=1&ticket={t1}")))
        .await
        .expect("101 (bilet)");
    assert!(next_text(&mut a, Duration::from_secs(10)).await.is_some());

    // Python istemcisi: kendi biletiyle bağlanır, MARK2 görene dek okur (ping açık), kaç kare aldığını yazar.
    let t2 = ticket(r.addr).await;
    let url = r.url(&format!("name={name}&lite=1&ticket={t2}"));
    let cwd = r.srv.path().to_path_buf();
    let py = std::thread::spawn(move || {
        let code = r#"
import sys, time
from websockets.sync.client import connect
url = sys.argv[1]
n = 0
with connect(url, ping_interval=0.3, ping_timeout=0.6, open_timeout=10) as ws:
    end = time.time() + 20
    while time.time() < end:
        m = ws.recv(timeout=end - time.time())
        n += 1
        if "MARK2" in m:
            print("OK", n)
            sys.exit(0)
print("YOK", n)
sys.exit(1)
"#;
        // `-I` kullanıcı site-packages'ını (websockets) kapatır: yerine yalıtılmış geçici çalışma dizini.
        let o = std::process::Command::new("python3")
            .args(["-B", "-c", code, &url])
            .current_dir(&cwd)
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    });
    tokio::time::sleep(Duration::from_millis(1500)).await;

    // İkisi açıkken değişiklik: Rust istemcisi görür.
    r.srv
        .raw(&["send-keys", "-t", &format!("={name}:"), "MARK1", ""]);
    assert!(
        wait_frame(&mut a, Duration::from_secs(10), |t| t.contains("MARK1"))
            .await
            .is_some(),
        "A MARK1 görmedi"
    );
    // A kapanır; B (Python) ping'leri sürerken (>= 3 ping aralığı) yeni kareyi almalı.
    a.close(None).await.unwrap();
    drop(a);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    r.srv
        .raw(&["send-keys", "-t", &format!("={name}:"), "MARK2", ""]);
    let (ok, out, err) = tokio::task::spawn_blocking(move || py.join().unwrap())
        .await
        .unwrap();
    assert!(ok, "Python istemcisi: {out} {err}");
    println!("python istemcisi: {}", out.trim());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tickets_are_single_use_bound_and_expire() {
    let r = rig(Duration::from_secs(30)).await;
    let q = |t: &str| r.url(&format!("name={}&ticket={t}", r.n("b")));
    // kimliksiz: 401 HTML (Python `_unauthorized` baytları)
    let raw = http(
        r.addr,
        "GET",
        &format!("{WS_TERM_PATH}?name=x"),
        "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
    )
    .await;
    assert!(raw.starts_with("HTTP/1.1 401"), "{raw}");
    assert_eq!(body(&raw), UNAUTHORIZED_HTML);
    assert!(raw.contains("text/html; charset=utf-8"), "{raw}");
    // bilet ucu da token ister
    let r401 = http(r.addr, "POST", WS_TICKET_PATH, "").await;
    assert!(r401.starts_with("HTTP/1.1 401"), "{r401}");

    // tek kullanım
    let t = ticket(r.addr).await;
    assert!(connect(&q(&t)).await.is_ok());
    assert_eq!(connect(&q(&t)).await.err(), Some(401), "ikinci kullanım");
    // ad yok: kimlik sonra 400 JSON (bilet tüketilir)
    let t = ticket(r.addr).await;
    assert_eq!(
        connect(&r.url(&format!("ticket={t}"))).await.err(),
        Some(400)
    );
    assert_eq!(connect(&q(&t)).await.err(), Some(401));
    // süresi dolmuş (30 sn önce verilmiş gibi)
    let id = cops_auth::Token::new(TOKEN).cookie_value().unwrap();
    let old = r
        .cfg
        .tickets
        .issue(&id, Instant::now() - Duration::from_secs(31))
        .unwrap();
    assert_eq!(connect(&q(&old)).await.err(), Some(401), "süresi dolmuş");
    // başka kimliğe bağlı
    let other = r.cfg.tickets.issue("baska-kimlik", Instant::now()).unwrap();
    assert_eq!(connect(&q(&other)).await.err(), Some(401), "yanlış kimlik");
    // kimlik değişimi: bilet eski token'la alındı, token döndürüldü
    let t = ticket(r.addr).await;
    r.write_token("b2b-yeni-tok-NOT-REAL");
    assert_eq!(connect(&q(&t)).await.err(), Some(401), "token döndü");
    assert!(
        connect(&r.url(&format!("name={}&token=b2b-yeni-tok-NOT-REAL", r.n("b"))))
            .await
            .is_ok()
    );
    r.write_token(TOKEN);
    // Python'un verdiği bilet (iç uç): kimliksiz geçerli olan kabul, kişiye bağlı ve geçersiz red
    // `token_urlsafe(24)` biçimi: 32 karakter.
    let py = |tag: &str| format!("{tag:x<32}");
    assert!(connect(&q(&py("py-valid"))).await.is_ok());
    assert_eq!(connect(&q(&py("py-human"))).await.err(), Some(401));
    assert_eq!(connect(&q(&py("py-bad"))).await.err(), Some(401));
    // biçimsiz bilet kimliksiz istemcinin Python'a iç çağrı yaptırmasına yaramaz
    for bad in [
        "bicimsiz".to_string(),
        py("bicimsiz") + "x",
        py("bicimsiz."),
    ] {
        assert_eq!(connect(&q(&bad)).await.err(), Some(401), "{bad}");
    }
    let consumed: Vec<String> = r
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.starts_with("consume"))
        .cloned()
        .collect();
    // Rust deposunda bulunan bilet (süresi dolmuş, başka kimlikli) Python'a SORULMAZ; yalnız depoda olmayan (Python'un ya da
    // zaten tüketilmiş) bilet sorulur.
    assert!(
        !consumed
            .iter()
            .any(|c| c.contains(&old) || c.contains(&other)),
        "{consumed:?}"
    );
    assert!(
        !consumed.iter().any(|c| c.contains("bicimsiz")),
        "{consumed:?}"
    );
    assert!(
        consumed.iter().any(|c| c.contains("py-valid")),
        "{consumed:?}"
    );
    assert_eq!(r.cfg.tickets.pending(), 0, "biletler tüketildi");
}

/// `force_proxy` `/ws/term` + `/api/ws-ticket`: istek Python'a; Rust bileti köprülenir (Bearer eklenir), geçersiz bilet
/// dokunulmadan gider. Liste boşalınca yerel. `/api/front/stats` WS'i iki yönde de sayar.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn force_proxy_bridge_and_stats() {
    let r = rig(Duration::from_secs(30)).await;
    let t = ticket(r.addr).await;
    let t_status = ticket(r.addr).await;
    r.force("/ws/term\n/api/ws-ticket\n");
    let up = |q: &str| {
        let q = q.to_string();
        let addr = r.addr;
        async move {
            http(
                addr,
                "GET",
                &format!("{WS_TERM_PATH}?{q}"),
                "X-Cops-Parity: 1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
            )
            .await
        }
    };
    let resp = up(&format!("name=x&ticket={t}")).await;
    assert!(
        resp.contains("UPSTREAM") && resp.to_ascii_lowercase().contains("x-cops-served: python"),
        "{resp}"
    );
    let resp2 = up(&format!("name=x&ticket={t}")).await;
    assert!(resp2.contains("UPSTREAM"), "{resp2}");
    let r_post = http(
        r.addr,
        "POST",
        WS_TICKET_PATH,
        &format!("Authorization: Bearer {TOKEN}\r\nX-Cops-Parity: 1\r\n"),
    )
    .await;
    assert!(
        r_post.contains("UPSTREAM")
            && r_post
                .to_ascii_lowercase()
                .contains("x-cops-served: python"),
        "{r_post}"
    );
    let heads: Vec<String> = r
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|h| h.starts_with("GET /ws/term"))
        .cloned()
        .collect();
    assert_eq!(heads.len(), 2, "{heads:?}");
    assert!(
        heads[0].contains(&format!("authorization: Bearer {TOKEN}")),
        "geçerli Rust bileti köprülenmedi: {}",
        heads[0]
    );
    assert!(
        !heads[1].to_ascii_lowercase().contains("authorization"),
        "tüketilmiş bilet köprülendi: {}",
        heads[1]
    );
    // `/ws` (durum yayını, hep Python): Rust bileti köprülenir ve sayaç anahtarı açılır (bilet panel kimliği sayılır).
    let st = http(
        r.addr,
        "GET",
        &format!("/ws?ticket={t_status}"),
        "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
    )
    .await;
    assert!(st.contains("UPSTREAM"), "{st}");
    assert!(
        r.seen
            .lock()
            .unwrap()
            .iter()
            .any(|h| h.starts_with("GET /ws?")
                && h.contains(&format!("authorization: Bearer {TOKEN}"))),
        "/ws köprülenmedi"
    );
    // geri al: yerel
    r.force("");
    let mut ws = connect(&r.url(&format!("name={}&token={TOKEN}", r.n("b"))))
        .await
        .expect("101");
    assert!(next_text(&mut ws, Duration::from_secs(10)).await.is_some());
    let s = http(
        r.addr,
        "GET",
        "/api/front/stats",
        &format!("Authorization: Bearer {TOKEN}\r\n"),
    )
    .await;
    let v = Json::parse(body(&s)).unwrap();
    let row = |m: &str, p: &str| {
        v.get("endpoints")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e.get("method") == Some(&Json::Str(m.into()))
                    && e.get("path") == Some(&Json::Str(p.into()))
            })
            .cloned()
            .unwrap_or_else(|| panic!("{m} {p} satırı yok: {s}"))
    };
    let ws_row = row("GET", WS_TERM_PATH);
    assert!(ws_row.get("local").unwrap().as_i64().unwrap() >= 1, "{s}");
    assert_eq!(ws_row.get("forced"), Some(&Json::Int(2)), "{s}");
    let st_row = row("GET", "/ws");
    assert_eq!(st_row.get("fallback"), Some(&Json::Int(1)), "{s}");
    let t_row = row("POST", WS_TICKET_PATH);
    assert_eq!(t_row.get("local"), Some(&Json::Int(2)), "{s}");
    assert_eq!(t_row.get("forced"), Some(&Json::Int(1)), "{s}");
}

/// Python `_reader_loop`: sessiz istemciye `idle` sonra Ping, bir `idle` daha hiçbir bayt gelmezse bağlantı kapanır. Pong
/// veren istemci açık kalır.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silent_client_is_pinged_then_dropped() {
    let r = rig(Duration::from_millis(400)).await;
    let mut s = TcpStream::connect(r.addr).await.unwrap();
    let req = format!(
        "GET {WS_TERM_PATH}?name={}&token={TOKEN} HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        r.n("b")
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let started = Instant::now();
    let mut all = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        match tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(n)) => all.extend_from_slice(&buf[..n]),
            Err(_) => panic!("sessiz istemci 5 sn'de düşürülmedi"),
        }
    }
    let took = started.elapsed();
    let head_end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert!(all.starts_with(b"HTTP/1.1 101"));
    // çerçeveler: ilk metin karesi (0x81) ve boş Ping (0x89 0x00)
    let frames = &all[head_end..];
    assert_eq!(frames[0], 0x81);
    assert!(frames.windows(2).any(|w| w == [0x89, 0x00]), "Ping yok");
    assert!(
        took >= Duration::from_millis(700),
        "çok erken düştü: {took:?}"
    );

    // Pong veren (tungstenite okurken otomatik yanıtlar) istemci 4 idle süresi sonra hâlâ açık.
    let mut ws = connect(&r.url(&format!("name={}&token={TOKEN}", r.n("b"))))
        .await
        .unwrap();
    let end = Instant::now() + Duration::from_millis(1600);
    while Instant::now() < end {
        match tokio::time::timeout(Duration::from_millis(100), ws.next()).await {
            Ok(Some(Ok(_))) | Err(_) => {}
            other => panic!("pong veren istemci düştü: {other:?}"),
        }
    }
    ws.send(Message::Ping(Vec::new().into())).await.unwrap();
}

/// C2b: `interval`li (mirror) bağlantı Rust'ta: ekran değişimi seyrek aralıkta görünür, girdi uyandırması beklemeyi böler.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interval_connection_polls_slowly_and_wakes_on_input() {
    let r = rig(Duration::from_secs(30)).await;
    let name = r.n("b");
    let t = ticket(r.addr).await;
    let mut ws = connect(&r.url(&format!("name={name}&lite=1&interval=3&ticket={t}")))
        .await
        .expect("101 (interval Rust'ta)");
    assert!(next_text(&mut ws, Duration::from_secs(10)).await.is_some());
    // Ekran değişir; uyandırma yok: en çok ~3 sn + pay içinde görünür (hızlı yoklama olsaydı 0,2 sn).
    r.srv
        .raw(&["send-keys", "-t", &format!("={name}:"), "SLOW1", ""]);
    let t0 = Instant::now();
    assert!(
        wait_frame(&mut ws, Duration::from_secs(8), |m| m.contains("SLOW1"))
            .await
            .is_some(),
        "SLOW1 görünmedi"
    );
    assert!(
        t0.elapsed() >= Duration::from_millis(600),
        "interval=3 iken hızlı yoklamış: {:?}",
        t0.elapsed()
    );
    // Girdi uyandırması: bekleme bölünür, hemen yoklanır.
    tokio::time::sleep(Duration::from_millis(300)).await;
    r.srv
        .raw(&["send-keys", "-t", &format!("={name}:"), "WAKE1", ""]);
    r.cfg.term.notify_activity();
    let t1 = Instant::now();
    assert!(
        wait_frame(&mut ws, Duration::from_secs(8), |m| m.contains("WAKE1"))
            .await
            .is_some(),
        "WAKE1 görünmedi"
    );
    assert!(
        t1.elapsed() < Duration::from_millis(1500),
        "uyandırma bekleyişi bölmedi: {:?}",
        t1.elapsed()
    );
}
