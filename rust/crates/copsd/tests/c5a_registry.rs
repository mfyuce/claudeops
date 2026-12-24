//! C5a (`docs/rs-ep-registry.md`, `registry_hook`): `POST /api/register|edit|labels`.
//! - Etkinleştirme dosyası YOKKEN rota tablosu aynı; varken 3 POST rotası; çok kullanıcıda / `--dist` yokken hiçbiri.
//! - Kanca doğrudan: yazım (roster/models/labels), Python gövde kuralları (bozuk JSON, nesne değil, aşırı büyük), uzak `host` Python'a,
//!   başarıda `/ws` uyandırması, hatada uyandırma yok.
use cops_auth::authz::RequestView;
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, Wake};
use cops_proxy::routes::RouteTable;
use std::sync::Arc;
use std::time::Duration;

fn ctx(env: &cops_state::TestEnv, multi_user: bool, status: bool) -> copsd::routes::RouteCtx {
    let root = env.dir().root().to_path_buf();
    let mut ctx =
        copsd::routes::RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    ctx.tmux =
        cops_tmux::Tmux::with_socket(format!("cxc5a-{}", std::process::id())).tmpdir(env.root());
    ctx.multi_user = multi_user;
    if status {
        let token_file = root.join("web.token");
        std::fs::write(&token_file, "c5a-tok-NOT-REAL").unwrap();
        ctx.status = Some(copsd::routes::StatusWiring {
            upstream: "127.0.0.1:9".parse().unwrap(),
            front: Arc::new(cops_proxy::front::FrontSecret::fixed(Some("s"))),
            token_file,
            dist: root.join("repo/py/webui/dist"),
            env: cops_providers::real::Env::fixed([("PATH", root.to_string_lossy())]),
        });
    }
    ctx
}

fn posts(env: &cops_state::TestEnv, mu: bool, status: bool) -> Vec<(&'static str, &'static str)> {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &ctx(env, mu, status));
    t.routes()
        .filter(|(m, p)| {
            *m == "POST" && matches!(*p, "/api/register" | "/api/edit" | "/api/labels")
        })
        .collect()
}

fn on(env: &cops_state::TestEnv) {
    std::fs::write(
        env.dir().root().join(copsd::registry_hook::ACTIVATION_FILE),
        "",
    )
    .unwrap();
}

#[test]
fn off_by_default_and_gated() {
    let env = cops_state::TestEnv::new().unwrap();
    assert!(posts(&env, false, true).is_empty());
    on(&env);
    let mut p = posts(&env, false, true);
    p.sort();
    assert_eq!(
        p,
        [
            ("POST", "/api/edit"),
            ("POST", "/api/labels"),
            ("POST", "/api/register")
        ]
    );
    assert!(posts(&env, true, true).is_empty(), "çok kullanıcı");
    assert!(posts(&env, false, false).is_empty(), "--dist yok");
}

fn view(path: &str) -> RequestView {
    RequestView {
        method: "POST".into(),
        path: path.into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: "127.0.0.1".parse().unwrap(),
        peer_loopback: true,
    }
}

fn req(path: &str, body: &str) -> RouteRequest {
    RouteRequest {
        view: view(path),
        body: Ok(body.as_bytes().to_vec().into()),
        https: false,
    }
}

fn parse(r: &cops_proxy::gate::RouteResponse) -> (u16, serde_json::Value) {
    (r.status, serde_json::from_slice(&r.body).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn hook_writes_and_follows_python_body_rules() {
    let env = cops_state::TestEnv::new().unwrap();
    let c = ctx(&env, false, true);
    let wake = c.wake.clone();
    let dir = env.root().join("proj");
    std::fs::create_dir_all(&dir).unwrap();
    let h = copsd::registry_hook::RegistryHook::new(&c).expect("hook");
    let wakes = || async {
        tokio::time::timeout(Duration::from_millis(200), wake.notified())
            .await
            .is_ok()
    };
    assert_eq!(h.route(&view("/api/edit")), Some(2 * 1024 * 1024));
    assert_eq!(h.route(&view("/api/start")), None);
    assert!(h.may_pass_body());

    // kayıt: yazılır, uyandırır
    let body = format!(
        r#"{{"name":"yenip","cwd":"{}","cli":"shell","model":"m1"}}"#,
        dir.display()
    );
    let r = h
        .handle_or_pass_body(req("/api/register", &body))
        .await
        .expect("yerel");
    let (st, j) = parse(&r);
    assert_eq!((st, j["ok"].as_bool()), (200, Some(true)), "{j}");
    assert!(wakes().await, "ok sonrası uyandırma");
    let roster = std::fs::read_to_string(env.dir().root().join("roster.tsv")).unwrap();
    assert!(roster.contains("yenip\t"), "{roster}");
    assert!(std::fs::read_to_string(env.dir().root().join("models.tsv"))
        .unwrap()
        .contains("yenip\t"));

    // aynı ad: Python gibi 200 + ok:false + code, uyandırma YOK
    let r = h
        .handle_or_pass_body(req("/api/register", &body))
        .await
        .unwrap();
    let (st, j) = parse(&r);
    assert_eq!(
        (st, j["ok"].as_bool(), j["code"].as_str()),
        (200, Some(false), Some("already_registered"))
    );
    assert!(!wakes().await, "hata uyandırmaz");

    // edit: ad değişir
    let r = h
        .handle_or_pass_body(req(
            "/api/edit",
            &format!(
                r#"{{"name":"yenip","new_name":"yenip2","new_cwd":"{}"}}"#,
                dir.display()
            ),
        ))
        .await
        .unwrap();
    let ej = parse(&r).1;
    assert_eq!(ej["ok"], true, "{ej}");
    assert!(std::fs::read_to_string(env.dir().root().join("roster.tsv"))
        .unwrap()
        .contains("yenip2\t"));

    // labels: yerel depo, `host` yok sayılır, hata 400
    let r = h
        .handle_or_pass_body(req(
            "/api/labels",
            r#"{"action":"define","host":"node_b","label":"x"}"#,
        ))
        .await
        .expect("labels host'a bakmaz");
    assert!(r.status == 200 || r.status == 400);

    // uzak host: Python'a (gövde aynen), hiçbir şey yazılmaz
    assert!(h
        .handle_or_pass_body(req("/api/register", r#"{"name":"uzak","host":"node_b"}"#))
        .await
        .is_none());
    assert!(
        !std::fs::read_to_string(env.dir().root().join("roster.tsv"))
            .unwrap()
            .contains("uzak")
    );
    // `host: local` ve boş host yereldir
    let r = h
        .handle_or_pass_body(req("/api/register", r#"{"name":"!","host":"local"}"#))
        .await
        .expect("yerel");
    assert_eq!(parse(&r).1["code"], "invalid_name");

    // gövde kuralları
    let r = h
        .handle_or_pass_body(req("/api/edit", "{bozuk"))
        .await
        .unwrap();
    assert_eq!(
        parse(&r),
        (
            400,
            serde_json::json!({"ok": false, "error": "geçersiz JSON / invalid JSON"})
        )
    );
    let r = h
        .handle_or_pass_body(req("/api/edit", "[1]"))
        .await
        .unwrap();
    assert_eq!(parse(&r).0, 400);
    let r = h
        .handle_or_pass_body(req("/api/labels", "{bozuk"))
        .await
        .unwrap();
    assert_eq!(
        parse(&r),
        (
            400,
            serde_json::json!({"ok": false, "error": "invalid JSON"})
        )
    );
    let mut big = req("/api/labels", "");
    big.body = Err(BodyError::TooLarge);
    let r = h.handle_or_pass_body(big).await.unwrap();
    assert_eq!(
        parse(&r),
        (
            413,
            serde_json::json!({"ok": false, "error": "payload too large"})
        )
    );
    // boş gövde = {}
    let r = h
        .handle_or_pass_body(req("/api/register", ""))
        .await
        .unwrap();
    assert_eq!(parse(&r).1["ok"], false);
    let _: Arc<Wake> = wake;
}
