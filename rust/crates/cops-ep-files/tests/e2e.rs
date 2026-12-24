//! C6b uçtan uca: vekil + sahte Python. Başarı yolu Rust'ta; bilet yok/süresi dolmuş/sahte/uzak/belirsiz = Python'a (dosya DÖNMEZ).
use cops_auth::authz::RequestView;
use cops_auth::Token;
use cops_ep_files::hooks::*;
use cops_ep_files::ticket::{issue, TTL_SECONDS};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "c6b-tok-NOT-REAL";

/// Sahte Python: aldığı başlıkları `UPSTREAM|<istek başı>` olarak yansıtır.
async fn upstream() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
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
                let body = format!("UPSTREAM|{}", String::from_utf8_lossy(&buf));
                let out = format!("HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = c.write_all(out.as_bytes()).await;
            });
        }
    });
    addr
}

async fn call(addr: SocketAddr, req: &str) -> String {
    let mut c = TcpStream::connect(addr).await.unwrap();
    c.write_all(req.as_bytes()).await.unwrap();
    let mut o = Vec::new();
    let _ = c.read_to_end(&mut o).await;
    String::from_utf8_lossy(&o).into_owned()
}

struct Rig {
    addr: SocketAddr,
    dir: std::path::PathBuf,
    token: Token,
}

async fn rig(sessions: &'static [(&'static str, bool)]) -> Rig {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("c6be2e{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("proj/figs")).unwrap();
    std::fs::write(dir.join("proj/doc.html"), "<script>x</script>").unwrap();
    std::fs::write(dir.join("proj/figs/a.png"), b"PNG").unwrap();
    std::fs::write(dir.join("secret.txt"), "gizli").unwrap();
    let cwd = dir.join("proj").to_string_lossy().into_owned();
    let token = Token::new(TOKEN);
    let cfg = Arc::new(FilesCfg {
        token: token.clone(),
        projects_dir: dir.join("nope"),
        state_dir: std::path::PathBuf::from("/nonexistent-state"),
        lookup: Arc::new(move |n: &str| {
            sessions
                .iter()
                .find(|(s, _)| *s == n)
                .map(|_| (cwd.clone(), "codex".to_string()))
        }),
    });
    let mut t = RouteTable::new();
    t.post(TICKET_PATH, Arc::new(TicketHook(cfg.clone())));
    t.own_auth("GET", READFILE_PATTERN, Arc::new(ReadfileHook(cfg)));
    let px = Proxy::with_secret(upstream().await, "onkapi").with_route_table(t, token.clone());
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    Rig { addr, dir, token }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
}

fn post(body: &str, auth: bool) -> String {
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    format!("POST /api/files/ticket HTTP/1.1\r\nHost: x\r\n{a}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn path_of(r: &Rig, rel: &str) -> String {
    r.dir.join(rel).to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ticket_then_readfile_served_by_rust_with_safe_headers() {
    let r = rig(&[("s1", true)]).await;
    let body = format!(
        "{{\"name\":\"s1\",\"path\":{:?}}}",
        path_of(&r, "proj/doc.html")
    );
    let resp = call(r.addr, &post(&body, true)).await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(
        resp.to_lowercase().contains("set-cookie: cops_ext="),
        "{resp}"
    );
    assert!(resp.contains("\"ttl\": 1800"), "{resp}");
    let url = resp
        .split("\"url\": \"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();
    assert!(
        url.starts_with("/readfile/") && url.ends_with("/doc.html"),
        "{url}"
    );
    let f = call(r.addr, &get(&url)).await;
    assert!(f.starts_with("HTTP/1.1 200"), "{f}");
    let lf = f.to_lowercase();
    assert!(
        lf.contains("content-type: text/plain; charset=utf-8"),
        "html düz metin: {f}"
    );
    assert!(
        lf.contains("content-security-policy: sandbox")
            && lf.contains("content-disposition: inline"),
        "{f}"
    );
    assert!(f.ends_with("<script>x</script>"), "{f}");
    // belge dizini altındaki resim: yalnız resim uzantısı, kök içi
    let t = url
        .trim_start_matches("/readfile/")
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let img = call(r.addr, &get(&format!("/readfile/{t}/figs/a.png"))).await;
    assert!(
        img.starts_with("HTTP/1.1 200")
            && img.to_lowercase().contains("content-type: image/png")
            && img.ends_with("PNG"),
        "{img}"
    );
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_expired_forged_tickets_never_return_a_file_and_forward_unmodified() {
    let r = rig(&[("s1", true), ("s2", true)]).await;
    let p = path_of(&r, "proj/doc.html");
    let good = issue(&r.token, "s1", &p, "local", now()).unwrap();
    let expired = issue(&r.token, "s1", &p, "local", now() - TTL_SECONDS - 60).unwrap();
    let other = issue(&Token::new("baska-token"), "s1", &p, "local", now()).unwrap();
    let mut tampered = good.clone();
    tampered.insert(5, 'A');
    let secret = issue(&r.token, "s1", &path_of(&r, "secret.txt"), "local", now()).unwrap(); // kök dışı
    let remote = issue(&r.token, "s1", &p, "node_b", now()).unwrap();
    let unknown = issue(&r.token, "yok", &p, "local", now()).unwrap();
    // Geçersiz bilet: Rust Python'un 404'ünü AYNEN üretir (dosya yok, Python'a gitmez).
    for (what, url) in [
        ("biletsiz", "/readfile/".to_string()),
        ("boş bilet", "/readfile//doc.html".to_string()),
        ("süresi geçmiş", format!("/readfile/{expired}/doc.html")),
        ("başka anahtar", format!("/readfile/{other}/doc.html")),
        ("kurcalanmış", format!("/readfile/{tampered}/doc.html")),
    ] {
        let resp = call(r.addr, &get(&url)).await;
        assert!(resp.starts_with("HTTP/1.1 404"), "{what}: {resp}");
        assert!(
            resp.ends_with("{\"error\": \"not found\"}"),
            "{what}: {resp}"
        );
        assert!(
            !resp.contains("UPSTREAM") && !resp.contains("<script>") && !resp.contains("gizli"),
            "{what}: {resp}"
        );
    }
    for (what, url) in [
        ("kök dışı yol", format!("/readfile/{secret}/secret.txt")),
        ("uzak host", format!("/readfile/{remote}/doc.html")),
        ("bilinmeyen oturum", format!("/readfile/{unknown}/doc.html")),
        ("başka dosya adı", format!("/readfile/{good}/secret.txt")),
        ("üst dizin", format!("/readfile/{good}/../secret.txt")),
        ("resim değil", format!("/readfile/{good}/figs/x.html")),
    ] {
        let resp = call(r.addr, &get(&url)).await;
        assert!(
            !resp.contains("<script>") && !resp.contains("gizli"),
            "{what}: dosya döndü: {resp}"
        );
        assert!(
            resp.contains("UPSTREAM|GET /readfile/"),
            "{what}: Python'a gitmedi: {resp}"
        );
        let l = resp.to_lowercase();
        // Python'a düşen istekte panel kimliği EKLENMEZ (own_auth: Authorization/çerez yok).
        assert!(
            !l.contains("authorization:") && !l.contains("cops_ext"),
            "{what}: kimlik eklendi: {resp}"
        );
    }
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ticket_cookie_is_secure_only_for_https_clients() {
    let r = rig(&[("s1", true)]).await;
    let body = format!(
        "{{\"name\":\"s1\",\"path\":{:?}}}",
        path_of(&r, "proj/doc.html")
    );
    for (proto, secure) in [("https", true), ("http", false)] {
        let req =
            post(&body, true).replacen("\r\n", &format!("\r\nX-Forwarded-Proto: {proto}\r\n"), 1);
        let resp = call(r.addr, &req).await.to_lowercase();
        assert!(resp.contains("set-cookie: cops_ext="), "{resp}");
        assert_eq!(resp.contains("samesite=strict; secure"), secure, "{resp}");
    }
}

#[tokio::test]
async fn ticket_endpoint_needs_token_and_passes_everything_unusual() {
    let r = rig(&[("s1", true)]).await;
    let p = path_of(&r, "proj/doc.html");
    let ok = format!("{{\"name\":\"s1\",\"path\":{p:?}}}");
    assert!(
        call(r.addr, &post(&ok, false))
            .await
            .starts_with("HTTP/1.1 401"),
        "token yok"
    );
    for (what, body) in [
        (
            "kök dışı",
            format!(
                "{{\"name\":\"s1\",\"path\":{:?}}}",
                path_of(&r, "secret.txt")
            ),
        ),
        (
            "uzak host",
            format!("{{\"name\":\"s1\",\"path\":{p:?},\"host\":\"node_b\"}}"),
        ),
        (
            "bilinmeyen oturum",
            format!("{{\"name\":\"yok\",\"path\":{p:?}}}"),
        ),
        (
            "olmayan dosya",
            format!(
                "{{\"name\":\"s1\",\"path\":{:?}}}",
                path_of(&r, "proj/yok.txt")
            ),
        ),
        ("ad metin değil", format!("{{\"name\":5,\"path\":{p:?}}}")),
    ] {
        let resp = call(r.addr, &post(&body, true)).await;
        assert!(
            resp.contains("UPSTREAM|POST /api/files/ticket"),
            "{what}: Python'a gitmedi: {resp}"
        );
        assert!(
            !resp.to_lowercase().contains("set-cookie"),
            "{what}: çerez basıldı"
        );
    }
    // Python `name_required` 400 (boş ad, bozuk JSON, nesne olmayan gövde): Rust aynı gövdeyi üretir.
    for (what, body) in [
        ("ad boş", format!("{{\"name\":\" \",\"path\":{p:?}}}")),
        ("bozuk json", "{".to_string()),
        ("nesne değil", "[1]".to_string()),
    ] {
        let resp = call(r.addr, &post(&body, true)).await;
        assert!(
            resp.starts_with("HTTP/1.1 400")
                && resp.contains("name gerekli")
                && !resp.contains("UPSTREAM"),
            "{what}: {resp}"
        );
    }
    let en = call(r.addr, &post("{\"lang\":\"en\"}", true)).await;
    assert!(en.contains("name is required"), "{en}");
    let _ = std::fs::remove_dir_all(&r.dir);
}

#[test]
fn quote_like_python() {
    assert_eq!(quote("a b/ç.md"), "a%20b%2F%C3%A7.md");
    assert_eq!(quote("A-z_0.~"), "A-z_0.~");
    let _ = RequestView::header; // kullanılmayan içe aktarma uyarısı olmasın
}
