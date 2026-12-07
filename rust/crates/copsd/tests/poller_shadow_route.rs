//! B3b-1: `front_poller_shadow` anahtarı AÇIKken kayıt panik atmamalı (yol `api/front/*` ayrılmış alanında olamaz), uç
//! kimlikli cevap vermeli ve Python'a düşmemeli.
use cops_proxy::force::ForceProxy;
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "b3b-tok-NOT-REAL";

async fn python() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut tmp = [0u8; 4096];
                let _ = c.read(&mut tmp).await;
                let _ = c
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nPYTHON",
                    )
                    .await;
            });
        }
    });
    addr
}

struct World {
    env: cops_state::TestEnv,
    ctx: RouteCtx,
    py: SocketAddr,
}

async fn world(index: Option<&[u8]>) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    let dist = env.root().join("repo/py/webui/dist");
    std::fs::create_dir_all(dist.join("assets")).unwrap();
    if let Some(b) = index {
        std::fs::write(dist.join("index.html"), b).unwrap();
    }
    let token_file = root.join("web.token");
    std::fs::write(&token_file, TOKEN).unwrap();
    std::fs::set_permissions(
        &token_file,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    let py = python().await;
    ctx.status = Some(copsd::routes::StatusWiring {
        upstream: py,
        front: Arc::new(cops_proxy::front::FrontSecret::fixed(Some("s"))),
        token_file,
        dist,
        env: cops_providers::real::Env::fixed([("PATH", root.to_string_lossy())]),
    });
    World { env, ctx, py }
}

fn table(ctx: &RouteCtx) -> RouteTable {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, ctx);
    t
}

async fn serve(w: &World, force: Option<Arc<ForceProxy>>) -> SocketAddr {
    let mut px = Proxy::new(w.py).with_route_table(table(&w.ctx), cops_auth::Token::new(TOKEN));
    if let Some(f) = force {
        px = px.with_force_proxy(f);
    }
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    addr
}

async fn get(addr: SocketAddr, path: &str, token: Option<&str>) -> String {
    let mut c = TcpStream::connect(addr).await.unwrap();
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    let req = format!("GET {path} HTTP/1.1\r\nHost: x\r\n{auth}Connection: close\r\n\r\n");
    c.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    c.read_to_end(&mut out).await.unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn acik_anahtarla_kayit_panik_atmaz_ve_uc_kimlikli_cevap_verir() {
    let w = world(None).await;
    std::fs::write(
        w.env.dir().root().join(cops_ep_hosts::shadow::SHADOW_FILE),
        "",
    )
    .unwrap();
    let addr = serve(&w, None).await;
    let path = cops_ep_hosts::shadow::SHADOW_PATH;
    let ok = get(addr, path, Some(TOKEN)).await;
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
    assert!(ok.contains("\"hosts\""), "{ok}");
    let anon = get(addr, path, None).await;
    assert!(!anon.contains("\"hosts\""), "{anon}");
}
