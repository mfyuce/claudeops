//! C1 (dalga 3): kök yolu `/` tam eşleşme kaydı, `RouteHook::pass_unauthorized` ve `front_force_proxy` tam eşleşme (`=/`).
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::force::ForceProxy;
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "tok-NOT-REAL";

async fn upstream() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut c, _) = ln.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = c.read(&mut buf).await;
                let b = "UPSTREAM";
                let _ = c
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                            b.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    addr
}

/// `/` kancası: yetkisizde Python'a bırakır (`pass_unauthorized`), `pass_none` ise yetkiliyi de bırakır.
struct Root {
    pass_none: bool,
    pass_unauth: bool,
}

impl RouteHook for Root {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.path == "/").then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async {
            RouteResponse {
                status: 200,
                headers: vec![],
                body: b"ROOT".to_vec(),
            }
        })
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, _view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let none = self.pass_none;
        Box::pin(async move {
            (!none).then(|| RouteResponse {
                status: 200,
                headers: vec![],
                body: b"ROOT".to_vec(),
            })
        })
    }
    fn pass_unauthorized(&self) -> bool {
        self.pass_unauth
    }
}

struct Other;
impl RouteHook for Other {
    fn route(&self, _v: &RequestView) -> Option<usize> {
        Some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async {
            RouteResponse {
                status: 200,
                headers: vec![],
                body: b"OTHER".to_vec(),
            }
        })
    }
}

async fn serve(root: Root, force: Option<Arc<ForceProxy>>) -> SocketAddr {
    let mut t = RouteTable::new();
    t.get("/", Arc::new(root))
        .get("/api/other", Arc::new(Other));
    let mut px = Proxy::with_secret(upstream().await, "onkapi")
        .with_route_table(t, cops_auth::Token::new(TOKEN));
    if let Some(f) = force {
        px = px.with_force_proxy(f);
    }
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(l, px));
    addr
}

async fn call(addr: SocketAddr, path: &str, extra: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: x\r\n{extra}Connection: close\r\n\r\n").as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

fn body(r: &str) -> &str {
    r.split_once("\r\n\r\n").map_or("", |x| x.1)
}

fn bearer() -> String {
    format!("Authorization: Bearer {TOKEN}\r\n")
}

#[tokio::test]
async fn root_is_exact_only_and_authorized_is_local() {
    let a = serve(
        Root {
            pass_none: false,
            pass_unauth: true,
        },
        None,
    )
    .await;
    assert_eq!(body(&call(a, "/", &bearer()).await), "ROOT");
    assert_eq!(
        body(&call(a, &format!("/?token={TOKEN}"), "").await),
        "ROOT"
    );
    // kök başka yolu YUTMAZ
    assert_eq!(body(&call(a, "/api/other", &bearer()).await), "OTHER");
    assert_eq!(body(&call(a, "/assets", &bearer()).await), "UPSTREAM");
    assert_eq!(body(&call(a, "/x", &bearer()).await), "UPSTREAM");
}

#[tokio::test]
async fn unauthorized_root_goes_to_python_only_when_hook_asks() {
    for (pass_unauth, token, want) in [
        (true, "", "UPSTREAM"),
        (true, "Authorization: Bearer yanlis\r\n", "UPSTREAM"),
        (false, "", "unauthorized"),
    ] {
        let a = serve(
            Root {
                pass_none: false,
                pass_unauth,
            },
            None,
        )
        .await;
        let r = call(a, "/", token).await;
        assert!(body(&r).contains(want), "{pass_unauth}: {r}");
    }
}

#[tokio::test]
async fn hook_declining_after_claim_goes_to_python() {
    let a = serve(
        Root {
            pass_none: true,
            pass_unauth: true,
        },
        None,
    )
    .await;
    assert_eq!(body(&call(a, "/", &bearer()).await), "UPSTREAM");
}

#[tokio::test]
async fn force_proxy_exact_entry_rolls_back_only_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("front_force_proxy");
    std::fs::write(&file, "# kök geri dönüşü\n=/\n").unwrap();
    let f = Arc::new(ForceProxy::load(&file));
    assert_eq!(f.list(), ["=/"]);
    assert!(
        f.matches("/") && !f.matches("/api/other") && !f.matches("/assets/a.js") && !f.matches("")
    );
    let a = serve(
        Root {
            pass_none: false,
            pass_unauth: true,
        },
        Some(f.clone()),
    )
    .await;
    assert_eq!(body(&call(a, "/", &bearer()).await), "UPSTREAM");
    assert_eq!(body(&call(a, "/api/other", &bearer()).await), "OTHER");
    std::fs::remove_file(&file).unwrap();
    f.reload().unwrap();
    assert_eq!(body(&call(a, "/", &bearer()).await), "ROOT");
}
