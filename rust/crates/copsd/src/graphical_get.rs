//! `GET /api/session/graphical` yerel dalı (web.py: `graphical_session.status()`, salt okuma: `loginctl list/show-session`).
//! Uzak `host` dalı `cops-ep-hosts` vekilinde (ikinci aday); imzalı iletim başlığı Python'da. POST uçlarının
//! (`front_session_graphical`) anahtarından AYRI: okuma açmak kilit/kilit açmayı açmaz.
use crate::routes::RouteCtx;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_session::graphical;
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_proxy::routes::RouteTable;
use cops_state::Json;
use std::path::PathBuf;
use std::sync::Arc;

pub const PATH: &str = "/api/session/graphical";
/// Durum dizininde bu dosya varsa (açılışta) uç Rust'ta. VARSAYILAN KAPALI.
pub const ACTIVATION_FILE: &str = "front_session_graphical_get";

type MakeEnv = Arc<dyn Fn() -> Box<dyn graphical::Env> + Send + Sync>;

#[derive(Clone)]
pub struct GraphicalGetHook {
    settings_json: PathBuf,
    user: String,
    env: MakeEnv,
}

impl GraphicalGetHook {
    pub fn new(settings_json: PathBuf, user: String, env: MakeEnv) -> GraphicalGetHook {
        GraphicalGetHook {
            settings_json,
            user,
            env,
        }
    }

    fn status(&self) -> Json {
        let settings = std::fs::read_to_string(&self.settings_json)
            .ok()
            .and_then(|t| Json::parse(&t).ok())
            .filter(|j| matches!(j, Json::Object(_)))
            .unwrap_or_else(|| Json::Object(cops_state::Map::new()));
        let cfg = graphical::Cfg {
            user: &self.user,
            auto: graphical::auto_activate_enabled(&settings),
            unlock_enabled: graphical::unlock_enabled(&settings),
        };
        graphical::status(&*(self.env)(), &cfg).to_json()
    }
}

impl RouteHook for GraphicalGetHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET"
            && view.path == PATH
            && cops_ep_state::local_host(&view.raw_query)
            && !view
                .headers
                .iter()
                .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd")))
        .then_some(64 * 1024)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        let h = self.clone();
        Box::pin(async move {
            match tokio::task::spawn_blocking(move || h.status()).await {
                Ok(v) => cops_ep_state::json_response(&v),
                Err(e) => {
                    eprintln!("copsd: {PATH}: görev düştü: {e}");
                    RouteResponse::error(500, "internal error")
                }
            }
        })
    }
}

/// `register_hosts`tan ÖNCE çağrılır (uzak dal `get_also` ile ardından gelir). Çok kullanıcıda kaydedilmez.
pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx.state_dir.join(ACTIVATION_FILE).is_file() {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: GET {PATH} Python'da: yerel uç yetki kancası takılı");
        return;
    }
    table.get(
        PATH,
        Arc::new(GraphicalGetHook::new(
            ctx.state_dir.join("settings.json"),
            graphical::current_user(),
            Arc::new(|| Box::new(graphical::RealEnv::default())),
        )),
    );
    eprintln!("copsd: GET {PATH} (yerel) Rust'ta");
}
