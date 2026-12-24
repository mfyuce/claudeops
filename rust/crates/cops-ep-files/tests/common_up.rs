#![allow(dead_code)]
use cops_auth::Token;
use cops_ep_files::hooks::FilesCfg;
use cops_ep_files::upload::{UploadHook, UPLOAD_PATH};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const TOKEN: &str = "up-tok-NOT-REAL";

async fn upstream() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut tmp = [0u8; 8192];
                let n = c.read(&mut tmp).await.unwrap_or(0);
                let body = format!("UPSTREAM|{}", String::from_utf8_lossy(&tmp[..n]));
                let _ = c
                    .write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes())
                    .await;
            });
        }
    });
    addr
}

pub struct Rig {
    pub addr: SocketAddr,
    pub proj: PathBuf,
    pub root: PathBuf,
}

pub async fn rig(tag: &str) -> Rig {
    let root = std::env::temp_dir().join(format!("c6up-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let proj = root.join("proj");
    std::fs::create_dir_all(proj.join("sub")).unwrap();
    let cwd = proj.to_string_lossy().into_owned();
    let cfg = Arc::new(FilesCfg {
        token: Token::new(TOKEN),
        projects_dir: root.join("nope"),
        state_dir: std::path::PathBuf::from("/nonexistent-state"),
        lookup: Arc::new(move |n: &str| (n == "s1").then(|| (cwd.clone(), "codex".to_string()))),
    });
    let mut t = RouteTable::new();
    t.stream_post(UPLOAD_PATH, Arc::new(UploadHook(cfg)));
    let px = Proxy::with_secret(upstream().await, "onkapi").with_route_table(t, Token::new(TOKEN));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    Rig { addr, proj, root }
}

pub fn head(query: &str, len: u64, auth: bool) -> String {
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    format!("POST {UPLOAD_PATH}?{query} HTTP/1.1\r\nHost: x\r\n{a}Content-Type: application/octet-stream\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
}

pub async fn read_all(c: &mut TcpStream) -> String {
    let mut o = Vec::new();
    let _ = c.read_to_end(&mut o).await;
    String::from_utf8_lossy(&o).into_owned()
}

/// Küçük gövdeli tek atımlık istek.
pub async fn post(addr: SocketAddr, query: &str, body: &[u8], auth: bool) -> String {
    let mut c = TcpStream::connect(addr).await.unwrap();
    c.write_all(head(query, body.len() as u64, auth).as_bytes())
        .await
        .unwrap();
    let _ = c.write_all(body).await;
    read_all(&mut c).await
}

pub fn leftovers(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".claudeops-upload-"))
        .collect()
}
