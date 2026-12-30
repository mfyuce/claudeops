//! `POST /api/desktop/start|stop` kaydı (`front_desktop_daemon`, varsayılan KAPALI). Yalnız rota tablosuna bakılır:
//! hiçbir istek gönderilmez, daemon/cargo çalışmaz.
use cops_ep_desktop::daemon::{ACTIVATION_FILE, START_PATH, STOP_PATH};
use cops_proxy::routes::RouteTable;
use std::sync::Arc;

fn desktop_posts(env: &cops_state::TestEnv, multi_user: bool, dist: Option<&str>) -> usize {
    let root = env.dir().root().to_path_buf();
    let mut ctx =
        copsd::routes::RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    ctx.tmux =
        cops_tmux::Tmux::with_socket(format!("cxrdesk-{}", std::process::id())).tmpdir(env.root());
    ctx.multi_user = multi_user;
    ctx.status = dist.map(|d| copsd::routes::StatusWiring {
        upstream: "127.0.0.1:9".parse().unwrap(),
        front: Arc::new(cops_proxy::front::FrontSecret::fixed(Some("s"))),
        token_file: root.join("web.token"),
        dist: env.root().join(d),
        env: cops_providers::real::Env::fixed([("PATH", root.to_string_lossy())]),
    });
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &ctx);
    t.routes()
        .filter(|(m, p)| *m == "POST" && (*p == START_PATH || *p == STOP_PATH))
        .count()
}

#[test]
fn own_switch_registers_both_paths_only_for_single_user_with_repo() {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let dist = Some("repo/py/webui/dist");
    // Görüntüleyici anahtarı yazan uçları AÇMAZ.
    std::fs::write(root.join(cops_ep_desktop::ACTIVATION_FILE), "").unwrap();
    assert_eq!(desktop_posts(&env, false, dist), 0);
    std::fs::write(root.join(ACTIVATION_FILE), "").unwrap();
    assert_eq!(desktop_posts(&env, false, dist), 2);
    assert_eq!(desktop_posts(&env, true, dist), 0, "çok kullanıcı");
    assert_eq!(desktop_posts(&env, false, None), 0, "--dist yok");
    assert_eq!(desktop_posts(&env, false, Some("baska")), 0);
}
