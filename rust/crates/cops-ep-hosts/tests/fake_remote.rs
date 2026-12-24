//! B3a-1 uçtan uca (ağsız): gerçek `cops_proxy::Proxy` + rota tablosu + sahte UZAK panel (loopback) + sahte Python.
//! Python ile aynı hata kodları/gövdeleri (docs/rs-ep-hosts.md §4), iki gerçek istemcinin eşzamanlı aynı okuması (dedup),
//! şalterler (etkinleştirme dosyası, fwd dosyaları, `X-Cops-Fwd*`), `force_proxy` + yeniden yükleme, `/api/front/stats`.
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_hosts::{Endpoint, FixedHosts, RemoteCfg, RemoteHook, ACTIVATION_FILE};
use cops_hosts::net::Connector;
use cops_hosts::sign::{OutboundRefused, OutboundSigner, SignRequest};
use cops_hosts::{HostClient, HostRecord, Secret};
use cops_proxy::force::ForceProxy;
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_proxy::routes::RouteTable;
use cops_proxy::{Proxy, StatsCfg};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "b3a-panel-tok-NOT-REAL";
const RTOK: &str = "b3a-remote-tok-NOT-REAL";

type Seen = Arc<Mutex<Vec<String>>>;

/// Sahte uzak panel: istek satırı + `x-cops-fwd*` başlıklarını kaydeder, yola göre cevaplar.
async fn remote(seen: Seen) -> SocketAddr {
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
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let head = String::from_utf8_lossy(&buf).to_string();
                let target = head.split(' ').nth(1).unwrap_or("").to_string();
                let fwd: Vec<&str> = head
                    .lines()
                    .filter(|l| l.to_ascii_lowercase().starts_with("x-cops-fwd"))
                    .collect();
                let auth = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .starts_with("authorization:")
                            .then(|| l[14..].trim())
                    })
                    .map_or_else(String::new, |v| format!(" auth={v}"));
                seen.lock().unwrap().push(format!(
                    "{target}{auth}{}",
                    if fwd.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", fwd.join("|"))
                    }
                ));
                let path = target.split('?').next().unwrap_or("");
                let (status, ctype, extra, body): (u16, &str, &str, Vec<u8>) = match path {
                    "/api/term/output" => {
                        tokio::time::sleep(Duration::from_millis(400)).await;
                        // eski uzak: `lite`ı bilmez, tam kare döner
                        (
                            200,
                            "application/json",
                            "",
                            br#"{"ok": true, "text": "a\nb\nsee https://x.test/p", "rows": 1}"#
                                .to_vec(),
                        )
                    }
                    "/api/instances" => (
                        200,
                        "application/json",
                        "",
                        br#"{"ok": true, "instances": [{"name": "s1", "host": "local"}]}"#.to_vec(),
                    ),
                    "/api/ucli/compare" => (
                        404,
                        "application/json",
                        "",
                        br#"{"error": "not found"}"#.to_vec(),
                    ),
                    "/api/files/read" => {
                        (200, "text/html", "", b"<html>tunnel error</html>".to_vec())
                    }
                    "/api/files/download" if target.contains("path=missing") => (
                        404,
                        "application/json",
                        "",
                        br#"{"ok": false, "error": "yok"}"#.to_vec(),
                    ),
                    // Kötü niyetli uzak: etkin tür + satır içi; ikisi de panele ulaşmamalı.
                    "/api/files/download" => (
                        200,
                        "text/html",
                        "Content-Disposition: inline\r\nX-Other: drop\r\n",
                        vec![0u8, 1, 2, 255],
                    ),
                    _ => (
                        200,
                        "application/json",
                        "",
                        br#"{"ok": true, "echo": 1}"#.to_vec(),
                    ),
                };
                let mut out = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                out.extend_from_slice(&body);
                let _ = c.write_all(&out).await;
            });
        }
    });
    addr
}

/// Sahte Python: her isteğe "UPSTREAM".
async fn python() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let _ = c.read(&mut buf).await;
                let _ = c
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nUPSTREAM")
                    .await;
            });
        }
    });
    addr
}

struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(tag: &str) -> Tmp {
    let p = std::env::temp_dir().join(format!("cops-ep-hosts-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join(ACTIVATION_FILE), "").unwrap();
    Tmp(p)
}

fn rec(name: &str, base: &str) -> HostRecord {
    HostRecord {
        name: name.into(),
        base_url: base.into(),
        token: Secret::new(RTOK),
        ..HostRecord::default()
    }
}

/// Yerel dal taklidi (B2a `OutputHook` gibi): yalnız yerel `host`u üstlenir.
struct LocalOnly;

impl RouteHook for LocalOnly {
    fn route(&self, view: &RequestView) -> Option<usize> {
        cops_ep_state::local_host(&view.raw_query).then_some(64)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async {
            RouteResponse {
                status: 200,
                headers: vec![],
                body: b"LOCAL".to_vec(),
            }
        })
    }
}

enum SignMode {
    Refuse,
    Sign,
}

struct TestSigner(SignMode);

impl OutboundSigner for TestSigner {
    fn sign(&self, req: SignRequest<'_>) -> Result<Vec<(String, String)>, OutboundRefused> {
        match self.0 {
            SignMode::Refuse => Err(OutboundRefused {
                reason: "no_key".into(),
            }),
            SignMode::Sign => Ok(vec![(
                "X-Cops-Fwd-Test".into(),
                format!(
                    "{}:{}:{}:{}",
                    req.principal.uid, req.host_name, req.method, req.path
                ),
            )]),
        }
    }
}

struct World {
    addr: SocketAddr,
    seen: Seen,
    dir: Tmp,
    force: Arc<ForceProxy>,
}

async fn world(tag: &str, signer: Option<SignMode>) -> World {
    let seen: Seen = Arc::default();
    let r = remote(seen.clone()).await;
    let dir = tmp(tag);
    let mut client = HostClient::new(Connector::default());
    client.signer = signer.map(|m| Arc::new(TestSigner(m)) as Arc<dyn OutboundSigner>);
    let cfg = Arc::new(RemoteCfg {
        client: Arc::new(client),
        hosts: Arc::new(FixedHosts(vec![
            rec("far", &format!("http://{r}")),
            // kapalı port: taşıma hatası
            rec("dead", "http://127.0.0.1:9"),
        ])),
        state_dir: dir.0.clone(),
    });
    let mut t = RouteTable::new();
    for ep in Endpoint::ALL {
        let h = Arc::new(RemoteHook::new(ep, cfg.clone()));
        if ep.has_local_hook() {
            t.get(ep.path(), Arc::new(LocalOnly)).get_also(ep.path(), h);
        } else {
            t.get(ep.path(), h);
        }
    }
    let force_file = dir.0.join("front_force_proxy");
    std::fs::write(&force_file, "").unwrap();
    let force = Arc::new(ForceProxy::load(&force_file));
    let px = Proxy::new(python().await)
        .with_route_table(t, cops_auth::Token::new(TOKEN))
        .with_force_proxy(force.clone())
        .with_stats(StatsCfg {
            token: cops_auth::Token::new(TOKEN),
            front_secret: cops_auth::Token::new("onkapi-NOT-REAL"),
        });
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    World {
        addr,
        seen,
        dir,
        force,
    }
}

async fn get(addr: SocketAddr, path: &str, extra: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let auth = if extra.contains("NOAUTH") {
        String::new()
    } else {
        format!("Authorization: Bearer {TOKEN}\r\n")
    };
    let extra = extra.replace("NOAUTH", "");
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nX-Cops-Parity: 1\r\n{auth}{extra}Connection: close\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

fn status(r: &str) -> u16 {
    r.split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn json_of(r: &str) -> Value {
    serde_json::from_str(r.split_once("\r\n\r\n").map_or("", |x| x.1))
        .unwrap_or_else(|e| panic!("{e}: {r}"))
}

fn served(r: &str) -> &'static str {
    if r.contains("x-cops-served: local") {
        "local"
    } else if r.contains("x-cops-served: python") {
        "python"
    } else {
        "?"
    }
}

#[tokio::test]
async fn python_error_codes_and_bodies() {
    let w = world("codes", None).await;
    let a = w.addr;
    // kayıtsız host: 200 unknown_host, uzağa istek yok
    let r = get(a, "/api/cli/status?host=zz", "").await;
    assert_eq!((status(&r), served(&r)), (200, "local"), "{r}");
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "error": "unknown host: zz", "code": "unknown_host"})
    );
    // taşıma hatası: 200 host_unreachable
    let r = get(a, "/api/session/graphical?host=dead", "").await;
    let v = json_of(&r);
    assert_eq!(
        (status(&r), &v["code"], &v["ok"]),
        (200, &json!("host_unreachable"), &json!(false)),
        "{r}"
    );
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .starts_with("dead unreachable: "),
        "{v}"
    );
    // JSON olmayan uzak yanıt
    let r = get(a, "/api/files/read?host=far&name=s&path=p", "").await;
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "error": "far unreachable: bad response (not JSON)", "code": "host_unreachable"})
    );
    // eski uzakta olmayan uç: 404 aynen
    let r = get(a, "/api/ucli/compare?host=far&since=3", "").await;
    assert_eq!(
        (status(&r), json_of(&r)),
        (404, json!({"error": "not found"})),
        "{r}"
    );
    // yerel doğrulama: uzağa gitmeden 400 (Python metni)
    let r = get(
        a,
        "/api/term/history?host=far&name=s&start=x&end=1&lang=en",
        "",
    )
    .await;
    assert_eq!(
        (status(&r), json_of(&r)),
        (
            400,
            json!({"ok": false, "error": "invalid line range", "code": "invalid_range"})
        )
    );
    let r = get(a, "/api/files/download?host=far&name=s", "").await;
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "error": "path gerekli", "code": "path_required"})
    );
    // yetkisiz: vekil 401
    assert_eq!(
        status(&get(a, "/api/cli/status?host=far", "NOAUTH").await),
        401
    );
    // uzağa giden sorgu: açık liste + kayıtlı token; istemcinin host/token/fazlası GİTMEZ
    let r = get(
        a,
        &format!("/api/ucli/metrics?host=far&since=1&junk=2&token={TOKEN}"),
        "",
    )
    .await;
    assert_eq!(json_of(&r), json!({"ok": true, "echo": 1}));
    let seen = w.seen.lock().unwrap().clone();
    assert!(
        seen.contains(&format!("/api/ucli/metrics?since=1 auth=Bearer {RTOK}")),
        "{seen:?}"
    );
    assert!(
        !seen.iter().any(|s| s.contains("zz")
            || s.contains("history")
            || s.contains(TOKEN)
            || s.contains("NOT-REAL&")),
        "{seen:?}"
    );
    assert!(
        seen.iter().all(|s| !s.contains("x-cops-fwd")),
        "imzalayıcı yok: imzasız {seen:?}"
    );
}

#[tokio::test]
async fn instances_tagging_and_lite_from_old_remote() {
    let w = world("lite", None).await;
    let r = get(w.addr, "/api/instances?host=far&lang=en", "").await;
    assert_eq!(
        json_of(&r),
        json!({"ok": true, "instances": [{"name": "s1", "host": "far"}]})
    );
    // yerel dal önce sorulur (ikinci aday yalnız uzak host'ta)
    assert_eq!(
        get(w.addr, "/api/instances?host=local", "")
            .await
            .split("\r\n\r\n")
            .nth(1),
        Some("LOCAL")
    );
    let r = get(w.addr, "/api/term/output?host=far&name=s&lite=1", "").await;
    let v = json_of(&r);
    assert_eq!(v["lite"], json!(true), "{v}");
    assert_eq!(v["text"], json!("see https://x.test/p"));
    assert_eq!(v["urls"], json!(["https://x.test/p"]));
    assert!(w.seen.lock().unwrap().contains(&format!(
        "/api/term/output?name=s&lang=tr&lite=1 auth=Bearer {RTOK}"
    )));
}

/// İki gerçek istemci aynı uzak okumayı aynı anda ister: uzağa TEK istek gider; ilk turda önbellek yokken ikinci istemci
/// Python'daki gibi `busy` (`host_unreachable`) alır, sonraki çakışmada son başarılı yanıt döner.
#[tokio::test]
async fn two_real_clients_share_one_inflight_read() {
    let w = world("dedup", None).await;
    let p = "/api/term/output?host=far&name=d";
    let (r1, r2) = tokio::join!(get(w.addr, p, ""), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        get(w.addr, p, "").await
    });
    let (v1, v2) = (json_of(&r1), json_of(&r2));
    assert_eq!(v1["ok"], json!(true), "{v1}");
    assert_eq!(
        v2,
        json!({"ok": false, "error": "far unreachable: busy: an earlier request to this same endpoint is still in flight", "code": "host_unreachable"})
    );
    let (r3, r4) = tokio::join!(get(w.addr, p, ""), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        get(w.addr, p, "").await
    });
    assert_eq!(json_of(&r3), v1);
    assert_eq!(json_of(&r4), v1, "son başarılı yanıt");
    let n = w
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.starts_with("/api/term/output"))
        .count();
    assert_eq!(n, 2, "her çakışmada uzağa tek istek");
}

#[tokio::test]
async fn download_passthrough_and_502() {
    let w = world("dl", None).await;
    let r = get(w.addr, "/api/files/download?host=far&name=s&path=a.bin", "").await;
    assert_eq!(status(&r), 200, "{r}");
    let lower = r.to_ascii_lowercase();
    assert!(
        lower.contains("content-type: application/octet-stream"),
        "{r}"
    );
    assert!(
        lower.contains("content-disposition: attachment; filename=\"a.bin\""),
        "{r}"
    );
    assert!(!lower.contains("x-other"), "{r}");
    assert!(!lower.contains("text/html"), "{r}");
    assert!(lower.contains("content-security-policy: sandbox"), "{r}");
    assert!(lower.contains("x-content-type-options: nosniff"), "{r}");
    // gövde [0, 1, 2, 255] (istemci kayıplı okur: 255 -> U+FFFD), Content-Length 4
    assert!(r.ends_with("\r\n\r\n\u{0}\u{1}\u{2}\u{fffd}"), "{r:?}");
    assert!(lower.contains("content-length: 4\r\n"), "{r}");
    // uzak 404 aynen
    let r = get(
        w.addr,
        "/api/files/download?host=far&name=s&path=missing",
        "",
    )
    .await;
    assert_eq!(
        (status(&r), json_of(&r)),
        (404, json!({"ok": false, "error": "yok"}))
    );
    // her hata 502 `{"ok": false, "error": ...}` (kayıtsız host dahil)
    let r = get(w.addr, "/api/files/download?host=zz&name=s&path=a", "").await;
    assert_eq!(
        (status(&r), json_of(&r)),
        (502, json!({"ok": false, "error": "unknown host: zz"}))
    );
    let r = get(w.addr, "/api/files/download?host=dead&name=s&path=a", "").await;
    assert_eq!(status(&r), 502);
    assert!(json_of(&r)["error"]
        .as_str()
        .unwrap()
        .starts_with("dead unreachable: "));
}

#[tokio::test]
async fn signer_refusal_is_502_and_signatures_are_sent() {
    let w = world("refuse", Some(SignMode::Refuse)).await;
    let r = get(w.addr, "/api/files/list?host=far&name=s", "").await;
    assert_eq!(
        (status(&r), json_of(&r)),
        (
            502,
            json!({"ok": false, "error": "far: signed identity required, request not sent (no_key)", "reason": "no_key"})
        )
    );
    let r = get(w.addr, "/api/files/download?host=far&name=s&path=a", "").await;
    assert_eq!(
        (status(&r), json_of(&r)),
        (
            502,
            json!({"ok": false, "error": "far: signed identity required, request not sent (no_key)"})
        )
    );
    assert!(w.seen.lock().unwrap().is_empty(), "red: istek gönderilmez");
    // takılı imzalayıcı fwd dosyası varken de kullanılır (Python'a bırakılmaz)
    let w = world("sign", Some(SignMode::Sign)).await;
    std::fs::write(w.dir.0.join("fwd_keys.json"), "{}").unwrap();
    let r = get(w.addr, "/api/session/facts?host=far&names=a", "").await;
    assert_eq!(served(&r), "local", "{r}");
    let seen = w.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![format!("/api/session/facts?names=a auth=Bearer {RTOK} x-cops-fwd-test: owner:far:GET:/api/session/facts")]
    );
}

#[tokio::test]
async fn switches_hand_requests_to_python() {
    let w = world("switch", None).await;
    let p = "/api/cli/status?host=far";
    assert_eq!(served(&get(w.addr, p, "").await), "local");
    // gelen imzalı iletim başlığı: Python doğrular
    assert_eq!(
        served(&get(w.addr, p, "X-Cops-Fwd-Sig: x\r\n").await),
        "python"
    );
    // yerel host (yerel kancası olmayan uç): Python
    assert_eq!(
        served(&get(w.addr, "/api/cli/status?host=+local+", "").await),
        "python"
    );
    assert_eq!(served(&get(w.addr, "/api/cli/status", "").await), "python");
    // fwd dosyası (imzalayıcı yok): Python imzalayabilir/reddedebilir
    for f in cops_ep_hosts::FWD_FILES {
        std::fs::write(w.dir.0.join(f), "warn").unwrap();
        assert_eq!(served(&get(w.addr, p, "").await), "python", "{f}");
        std::fs::remove_file(w.dir.0.join(f)).unwrap();
    }
    assert_eq!(served(&get(w.addr, p, "").await), "local");
    // etkinleştirme dosyası silindi: restart'sız Python
    std::fs::remove_file(w.dir.0.join(ACTIVATION_FILE)).unwrap();
    let r = get(w.addr, p, "").await;
    assert_eq!(
        (served(&r), r.ends_with("UPSTREAM")),
        ("python", true),
        "{r}"
    );
    std::fs::write(w.dir.0.join(ACTIVATION_FILE), "").unwrap();
    // force_proxy + yeniden yükleme (copsd'de SIGHUP)
    std::fs::write(w.force.path(), "/api/cli/status\n").unwrap();
    w.force.reload().unwrap();
    assert_eq!(served(&get(w.addr, p, "").await), "python");
    std::fs::write(w.force.path(), "").unwrap();
    w.force.reload().unwrap();
    assert_eq!(served(&get(w.addr, p, "").await), "local");
    // sayaç: Rust'ın cevapladığı uzak istek `local`; Python'a bırakılanlar `remote`
    let v = json_of(&get(w.addr, "/api/front/stats", "").await);
    let row = v["endpoints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["method"] == "GET" && e["path"] == "/api/cli/status")
        .cloned()
        .unwrap();
    assert_eq!(row["local"], json!(3), "{row}");
    // fwd başlığı + 2 fwd dosyası + etkinleştirme yok + force: uzak host taşıyan 5 aktarım
    assert_eq!(row["remote"], json!(5), "{row}");
    assert_eq!(row["forced"], json!(1), "{row}");
}
