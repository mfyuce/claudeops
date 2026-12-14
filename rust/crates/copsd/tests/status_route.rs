//! D2a-3: `GET /api/status` yerel dalı ve Python'a düşen her durum. Sahte Python hem iç dilimi hem `/api/status`ı verir;
//! durum dizini ve HOME geçicidir, tmux soketi özeldir. Süreç taraması gerçek `/proc`u SALT OKUR.
use cops_providers::real::Env;
use cops_proxy::front::FrontSecret;
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::{RouteCtx, StatusWiring};
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "d2a3-tok-NOT-REAL";
const SECRET: &str = "d2a3-secret-NOT-REAL";
const SLICE: &str = r#"{"ok": true, "server_started_at": 1.5, "ext_routes": ["/api/enterprise/"], "extras": {"fwd": {"mode": "off"}}, "build": {"running": "abc"}, "orch_active": null, "steward": {"enabled": false}, "stewards": [], "diag": {"skipped": {}, "web_pid": 7, "web_uptime_seconds": 9}, "remote": {"hosts": [{"name": "uzak", "ok": true}], "sessions": [{"name": "uzak-s", "cwd": "/u", "host": "uzak", "mirror_open": false}], "closed": [], "retired": []}}"#;

/// Sahte Python'un iç uç yanıtı (durum kodu, gövde) ve gördüğü iç istekler.
#[derive(Clone)]
struct Py {
    reply: Arc<Mutex<(u16, String)>>,
    seen: Arc<Mutex<Vec<String>>>,
}

async fn python(py: Py) -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            let py = py.clone();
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
                let head = String::from_utf8_lossy(&buf).into_owned();
                let (code, body) = if head.starts_with("GET /api/_internal/status-slice") {
                    py.seen.lock().unwrap().push(head);
                    py.reply.lock().unwrap().clone()
                } else {
                    (200, "PYTHON".to_string())
                };
                let out = format!(
                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = c.write_all(out.as_bytes()).await;
            });
        }
    });
    addr
}

struct World {
    env: cops_state::TestEnv,
    ctx: RouteCtx,
    py: Py,
}

async fn world() -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    ctx.tmux =
        cops_tmux::Tmux::with_socket(format!("cxst-{}", std::process::id())).tmpdir(env.root());
    std::fs::write(root.join(cops_ep_status::ACTIVATION_FILE), "").unwrap();
    let token_file = root.join("web.token");
    std::fs::write(&token_file, TOKEN).unwrap();
    std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let py = Py {
        reply: Arc::new(Mutex::new((200, SLICE.to_string()))),
        seen: Arc::default(),
    };
    ctx.status = Some(StatusWiring {
        upstream: python(py.clone()).await,
        front: Arc::new(FrontSecret::fixed(Some(SECRET))),
        token_file,
        dist: env.root().join("repo/py/webui/dist"),
        env: Env::fixed([
            ("PATH", env.root().to_string_lossy().into_owned()),
            ("HOME", home.to_string_lossy().into_owned()),
        ]),
    });
    World { env, ctx, py }
}

fn registered(ctx: &RouteCtx) -> RouteTable {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, ctx);
    t
}

fn has_status(ctx: &RouteCtx) -> bool {
    registered(ctx).routes().any(|(_, p)| p == "/api/status")
}

async fn serve(w: &World) -> SocketAddr {
    let up = w.ctx.status.as_ref().unwrap().upstream;
    let px = Proxy::new(up).with_route_table(registered(&w.ctx), cops_auth::Token::new(TOKEN));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    addr
}

/// (yerel mi, durum satırı + başlıklar, gövde)
async fn get(addr: SocketAddr, path: &str, token: &str) -> (bool, String, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nX-Cops-Parity: 1\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(30), s.read_to_end(&mut out)).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let head = head.to_lowercase();
    let local = head.contains("x-cops-served: local");
    assert!(local || head.contains("x-cops-served: python"), "{head}");
    (local, head, body.to_string())
}

async fn assert_python(w: &World, path: &str, token: &str, why: &str) {
    let (local, _, body) = get(serve(w).await, path, token).await;
    assert!(!local && body == "PYTHON", "{why}: {body}");
}

#[tokio::test]
async fn local_answer_has_python_key_order() {
    let w = world().await;
    let (local, head, body) = get(serve(&w).await, "/api/status?lang=en", TOKEN).await;
    assert!(local, "{head}\n{body}");
    assert!(head.contains("content-type: application/json; charset=utf-8"));
    let v = cops_state::Json::parse(&body).unwrap();
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys.join(" "),
        "config_ok config_code config_detail dups sessions closed retired label_defs label_assign cli_list cli_options \
         layout_missing_deps diag server_started_at tunnel handover_msg settings remote_desktop ext_routes ucli_cost \
         orphan_watch fwd disk_clean build orch steward stewards model_usage usage_state snapshot hosts"
    );
    let diag: Vec<&str> = v
        .get("diag")
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        diag.join(" "),
        "orphans skipped web_pid web_uptime_seconds gt windowless recent_fallback_count fallback_alert \
         fallback_alert_window_minutes dist"
    );
    let text = |k| cops_ep_state::pyjson::dumps(v.get(k).unwrap());
    assert_eq!(text("hosts"), r#"[{"name": "uzak", "ok": true}]"#);
    assert!(text("sessions")
        .contains(r#"{"name": "uzak-s", "cwd": "/u", "host": "uzak", "mirror_open": false}"#));
    let seen = w.py.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(seen[0]
        .to_lowercase()
        .contains(&format!("x-cops-front: {}", SECRET.to_lowercase())));
}

#[tokio::test]
async fn every_slice_failure_goes_to_python() {
    let wrong_type = SLICE.replace("\"stewards\": []", "\"stewards\": {}");
    let extra_key = SLICE.replace("\"ok\": true,", "\"ok\": true, \"hosts\": [],");
    let bad_row = SLICE.replace("\"closed\": []", "\"closed\": [1]");
    let no_remote_hosts = SLICE.replace("\"hosts\": [{\"name\": \"uzak\", \"ok\": true}], ", "");
    let missing = SLICE.replace("\"build\": {\"running\": \"abc\"}, ", "");
    for (code, body) in [
        (404, "{\"error\": \"not found\"}"),
        (500, SLICE),
        (200, "bozuk"),
        (200, "[]"),
        (200, "{}"),
        (200, wrong_type.as_str()),
        (200, extra_key.as_str()),
        (200, missing.as_str()),
        (200, bad_row.as_str()),
        (200, no_remote_hosts.as_str()),
    ] {
        let w = world().await;
        *w.py.reply.lock().unwrap() = (code, body.to_string());
        assert_python(&w, "/api/status", TOKEN, body).await;
        assert_eq!(w.py.seen.lock().unwrap().len(), 1, "{body}");
    }
}

/// `ok: false` (uzak kısım yok / yetki kancası): aktarılır ve kısa süre Python'a hiç sorulmaz.
#[tokio::test]
async fn refusal_is_remembered() {
    let w = world().await;
    *w.py.reply.lock().unwrap() = (200, r#"{"ok": false, "reason": "hosts"}"#.into());
    let addr = serve(&w).await;
    for _ in 0..3 {
        let (local, _, body) = get(addr, "/api/status", TOKEN).await;
        assert!(!local && body == "PYTHON");
    }
    assert_eq!(w.py.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn query_token_and_secret_gates() {
    let w = world().await;
    for path in ["/api/status?host=uzak", "/api/status?fresh=1"] {
        assert_python(&w, path, TOKEN, path).await;
    }
    let (local, head, _) = get(serve(&w).await, "/api/status", "yanlis").await;
    assert!(
        local && head.starts_with("http/1.1 401"),
        "yanlış token: {head}"
    );
    assert!(w.py.seen.lock().unwrap().is_empty());
    let mut w = world().await;
    w.ctx.status.as_mut().unwrap().front = Arc::new(FrontSecret::fixed(None));
    assert_python(&w, "/api/status", TOKEN, "gizli yok").await;
    assert!(w.py.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn status_error_goes_to_python() {
    let w = world().await;
    std::fs::write(w.env.root().join("home/.claude.json"), "{bozuk").unwrap();
    assert_python(&w, "/api/status", TOKEN, "StatusError").await;
    assert_eq!(w.py.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_requests_share_one_computation() {
    let w = world().await;
    let addr = serve(&w).await;
    let calls = (0..6).map(|_| tokio::spawn(async move { get(addr, "/api/status", TOKEN).await }));
    let mut bodies = Vec::new();
    for c in calls.collect::<Vec<_>>() {
        let (local, _, body) = c.await.unwrap();
        assert!(local);
        bodies.push(body);
    }
    assert!(bodies.iter().all(|b| *b == bodies[0]));
    assert_eq!(w.py.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn registration_needs_explicit_activation_and_safe_context() {
    let w = world().await;
    assert!(has_status(&w.ctx));
    let mut c = w.ctx.clone();
    c.multi_user = true;
    assert!(!has_status(&c), "yetki kancası");
    let mut c = w.ctx.clone();
    c.env.home = None;
    assert!(!has_status(&c), "HOME yok");
    let mut c = w.ctx.clone();
    c.status = None;
    assert!(!has_status(&c), "--dist yok");
    let mut c = w.ctx.clone();
    c.status.as_mut().unwrap().dist = w.env.root().join("dist");
    assert!(!has_status(&c), "depo kökü türetilemiyor");
    let mut c = w.ctx.clone();
    c.instances = w.env.root().join("baska.json");
    assert!(!has_status(&c), "--instances");
    std::fs::remove_file(w.ctx.state_dir.join(cops_ep_status::ACTIVATION_FILE)).unwrap();
    assert!(!has_status(&w.ctx), "etkinleştirme yok");
}

/// `web._prewarm_status`: kayıtta bayrak AÇIKSA istek gelmeden tek hesap yapılır (Python dilimi bir kez); KAPALIYSA hiç.
#[tokio::test]
async fn prewarm_computes_once_only_when_enabled() {
    let w = world().await;
    let _t = registered(&w.ctx);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        w.py.seen.lock().unwrap().len(),
        0,
        "bayrak kapalı: ısıtma yok"
    );
    let mut c = w.ctx.clone();
    c.status_prewarm = true;
    let _t = registered(&c);
    for _ in 0..100 {
        if !w.py.seen.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(w.py.seen.lock().unwrap().len(), 1);
}
