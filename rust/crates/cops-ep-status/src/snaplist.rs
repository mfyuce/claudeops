//! W93 `POST /api/snapshot/list` (inventory T3; anahtar `front_snapshot_list`, varsayılan KAPALI): Python `web._snapshot_list` =
//! `{"ok": true, "snapshots": snapshot.list_snapshots()}`. SALT OKUMA (`snapshots` belgesi, db-hazır). Gövde bozuk/nesne değil ya da
//! kayıttaki `sessions` alanı Python'da istisna (500) verecek türdeyse istek Python'a bırakılır.
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, StateDocs};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PATH: &str = "/api/snapshot/list";
pub const ACTIVATION_FILE: &str = "front_snapshot_list";

pub fn enabled(state_dir: &std::path::Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

/// Yanıt gövdesi; `None` = Python'a bırak.
pub fn body(docs: &StateDocs, now: f64) -> Option<Json> {
    let rows = crate::docs::snapshot_list(docs, now).ok()??;
    let mut o = Json::object();
    if let Some(m) = o.as_object_mut() {
        m.insert("ok".into(), Json::Bool(true));
        m.insert("snapshots".into(), rows);
    }
    Some(o)
}

/// Python `json.loads(raw or b"{}")` + `isinstance(data, dict)`: yalnız nesne gövdeleri bizde.
fn body_is_object(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let text = if text.trim().is_empty() { "{}" } else { text };
    matches!(Json::parse(text), Ok(Json::Object(_)))
}

pub struct SnapshotListHook {
    docs: Arc<StateDocs>,
}

impl SnapshotListHook {
    pub fn new(docs: Arc<StateDocs>) -> SnapshotListHook {
        SnapshotListHook { docs }
    }
}

impl RouteHook for SnapshotListHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == PATH).then_some(64 * 1024)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let bytes = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) | Err(_) => return None,
            };
            if !body_is_object(&bytes) {
                return None;
            }
            let docs = self.docs.clone();
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let out = tokio::task::spawn_blocking(move || body(&docs, now))
                .await
                .ok()??;
            Some(cops_ep_state::json_response(&out))
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(10)
    }
}
