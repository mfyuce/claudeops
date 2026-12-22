//! C6c okuma uçları: `GET /api/agents/models|status|result` (`cops-ep-agents` A0, `docs/rs-ep-agents.md` §2.2 adım 1).
//! AYRI etkinleştirme dosyası [`ACTIVATION_FILE`] (durum dizini; açılışta bakılır, varsayılan KAPALI), yalnız tek kullanıcıda ve
//! `web.token` + `--dist`/`HOME` varken. Yalnız OKUR (yan etki yok): kayıt/oturum açma/durdurma/`parent_closed` bağı YOK;
//! `send|stop` ayrı anahtarla [`crate::agents_write`]ta, `start` Python'da. Kimlik Python `_agents_caller` ile aynı sırada: panel token'ı (sorgu ya da
//! `Authorization: Bearer`) -> insan; değilse `Bearer <ajan token'ı>` -> o token'ın üst oturumu; ikisi de değilse 401.
//! Geri dönüş: `front_force_proxy` dosyasına yolları yaz + SIGHUP (ya da etkinleştirme dosyasını sil + yeniden başlat).
use crate::routes::RouteCtx;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_agents::real_env::{NamesFn, RealAgentsEnv};
use cops_ep_agents::{dispatch_get, resolve_caller, AgentsEnv, Credentials, Ctx, Reply};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_session_svc::SessionSvc;
use std::collections::HashSet;
use std::sync::Arc;

/// Durum dizininde bu dosya varsa üç okuma ucu Rust'ta.
pub const ACTIVATION_FILE: &str = "front_agents_local";
pub const PATHS: [&str; 3] = [
    "/api/agents/models",
    "/api/agents/status",
    "/api/agents/result",
];

pub struct AgentsGetHook {
    env: RealAgentsEnv,
    token: cops_auth::Token,
}

impl AgentsGetHook {
    pub fn new(svc: Arc<SessionSvc>, token: cops_auth::Token) -> AgentsGetHook {
        let scan_paths = svc.rt.paths().clone();
        let sessions = move || scan_names(&scan_paths).unwrap_or_default(); // keşif hatası: boş küme (Python `_running`)
        AgentsGetHook::with_env(real_env(svc, Box::new(sessions)), token)
    }

    pub fn with_env(env: RealAgentsEnv, token: cops_auth::Token) -> AgentsGetHook {
        AgentsGetHook { env, token }
    }

    /// Python `do_GET` `/api/agents/*` dalı: kimlik -> ayar -> uç. Saf, bloklayıcı G/Ç (dosya + /proc).
    pub fn serve(&self, view: &RequestView) -> Reply {
        let auth = view.header("authorization");
        let creds = Credentials {
            cookie_principal: false, // çok kullanıcı kancası bu yolu zaten kaydetmez
            panel_token_ok: self.token.authorized(&view.raw_query, auth),
            authorization: auth,
        };
        let caller = resolve_caller(&creds, self.env.registry());
        dispatch_get(&Ctx { env: &self.env }, &view.path, &view.raw_query, caller)
    }
}

/// Canlı oturum adları; `Err` = keşif başarısız (reaper bunu "kimse çalışmıyor" SAYMAZ).
pub(crate) fn scan_names(paths: &cops_providers::Paths) -> Result<HashSet<String>, String> {
    let cfg = cops_providers::real::scan::scan_config(paths);
    let scan = cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip);
    if let Some(e) = &scan.diag.proc_root_error {
        return Err(e.to_string());
    }
    Ok(scan.sessions.iter().map(|s| s.name.clone()).collect())
}

/// Okuma uçları, `send|stop` ve reaper gölgesi için ortak gerçek ortam.
pub(crate) fn real_env(svc: Arc<SessionSvc>, sessions: NamesFn) -> RealAgentsEnv {
    let paths = svc.rt.paths().clone();
    let probe: Arc<dyn cops_providers::LiveProbe + Send + Sync> = Arc::new(svc.rt.probe());
    let (m, b) = (svc.clone(), svc);
    RealAgentsEnv::new(paths, probe, sessions)
        .with_live_models(move |s| m.rt.models.ucli_live(s).choices())
        .with_start_block(move |s, service, model| {
            b.rt.catalog_start_block(s, service, model)
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        cops_state::Json::parse(&v.to_string()).unwrap_or(cops_state::Json::Null),
                    )
                })
                .collect()
        })
}

pub(crate) fn respond(r: Reply) -> RouteResponse {
    RouteResponse {
        status: r.status,
        headers: vec![
            (
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            ),
            ("Cache-Control".into(), "no-store".into()),
        ],
        body: r.body_bytes(),
    }
}

impl RouteHook for AgentsGetHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && PATHS.contains(&view.path.as_str())).then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass: çağrılmaz
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            // `host=` (uzak) bu ailede yok: Python `HOST_ROUTED_PATHS`'a eklenmez, sorgu yok sayılır.
            // Dosya + /proc okuması bloklayıcı: yürütücü iş parçacığını tutma.
            let me: &AgentsGetHook = self;
            let r = tokio::task::block_in_place(|| me.serve(&view));
            Some(respond(r))
        })
    }
}

/// Kayıt: etkinleştirme dosyası + tek kullanıcı + `web.token` + oturum çekirdeği.
pub fn register(table: &mut cops_proxy::routes::RouteTable, ctx: &RouteCtx) {
    if !ctx.state_dir.join(ACTIVATION_FILE).is_file() {
        return;
    }
    let refuse = |why: &str| eprintln!("copsd: GET /api/agents/* Python'da: {why}");
    if ctx.multi_user {
        return refuse("yerel uç yetki kancası takılı");
    }
    let token = cops_auth::Token::from_file(&ctx.ws.token_file);
    if token.is_empty() {
        return refuse("web.token yok");
    }
    let svc = match ctx.shared_session_svc() {
        Ok(s) => s,
        Err(why) => return refuse(why),
    };
    let hook = Arc::new(AgentsGetHook::new(svc, token));
    for p in PATHS {
        table.own_auth("GET", p, hook.clone());
    }
    eprintln!("copsd: GET /api/agents/models|status|result Rust'ta (okuma)");
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cops_providers::real::docs::StateDocStore;
    use cops_providers::real::help::HelpCache;
    use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
    use cops_providers::Paths;
    use cops_state::{Backend, StateDir, StateDocs};
    use std::net::{IpAddr, Ipv4Addr};

    struct OpenGate;
    impl CostGate for OpenGate {
        fn check_and_reserve(&self, _: &str) -> Result<(), cops_providers::cost::CostRefusal> {
            Ok(())
        }
        fn release(&self, _: &str) {}
    }
    struct NoSearch;
    impl SearchUrl for NoSearch {
        fn search_url(&self, _: &str, _: bool) -> Option<String> {
            None
        }
    }

    /// Geçici dizinde yalıtılmış ortam (`<dir>/state`, `<dir>/home`); tarama boş, ağ/süreç yok.
    pub(crate) fn test_env(dir: &std::path::Path) -> RealAgentsEnv {
        let paths = Paths {
            claudeops_dir: dir.join("state").to_string_lossy().into_owned(),
            home: dir.join("home").to_string_lossy().into_owned(),
            repo_dir: dir.to_string_lossy().into_owned(),
        };
        std::fs::create_dir_all(&paths.claudeops_dir).unwrap();
        let docs =
            StateDocs::isolated(StateDir::at(&paths.claudeops_dir), Some(Backend::Files), "");
        let deps = RealDeps {
            docs: Arc::new(StateDocStore::new(Arc::new(docs))),
            projects: Arc::new(HomeProjects::new(&paths.home)),
            cost: Arc::new(OpenGate),
            search: Arc::new(NoSearch),
            help: Arc::new(HelpCache::default()),
            panel_port: None,
        };
        let probe = RealProbe::new(
            paths.clone(),
            cops_providers::real::Env::fixed::<String, String>([]),
            deps,
        );
        RealAgentsEnv::new(paths, Arc::new(probe), Box::new(HashSet::new))
    }

    fn hook(dir: &std::path::Path) -> AgentsGetHook {
        AgentsGetHook::with_env(test_env(dir), cops_auth::Token::new("panel-secret"))
    }

    fn view(path: &str, query: &str, auth: Option<&str>) -> RequestView {
        RequestView {
            method: "GET".into(),
            path: path.into(),
            raw_query: query.into(),
            headers: auth
                .map(|a| vec![("authorization".to_string(), a.to_string())])
                .unwrap_or_default(),
            client_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            peer_loopback: true,
        }
    }

    #[test]
    fn identity_then_setting_then_route() {
        let d = tempfile::tempdir().unwrap();
        let h = hook(d.path());
        // kimlik yok -> 401; yanlış Bearer -> 401
        assert_eq!(h.serve(&view("/api/agents/models", "", None)).status, 401);
        assert_eq!(
            h.serve(&view("/api/agents/models", "", Some("Bearer nope")))
                .status,
            401
        );
        // panel token'ı (sorgu) -> insan: models 200
        let ok = h.serve(&view("/api/agents/models", "token=panel-secret", None));
        assert_eq!(ok.status, 200);
        // panel token'ı (Bearer) -> insan; kayıtsız çocuk -> 404
        let nf = h.serve(&view(
            "/api/agents/status",
            "name=nobody_aj1",
            Some("Bearer panel-secret"),
        ));
        assert_eq!(nf.status, 404);
        // ayar kapalı -> 403
        std::fs::write(
            d.path().join("state").join("settings.json"),
            r#"{"ucli_agents": "off"}"#,
        )
        .unwrap();
        let off = h.serve(&view("/api/agents/models", "token=panel-secret", None));
        assert_eq!(off.status, 403);
        // hook yalnız üç GET yolunu üstlenir
        assert!(h.route(&view("/api/agents/models", "", None)).is_some());
        assert!(h.route(&view("/api/agents/start", "", None)).is_none());
        let mut post = view("/api/agents/models", "", None);
        post.method = "POST".into();
        assert!(h.route(&post).is_none());
    }
}
