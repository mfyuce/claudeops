//! Rota kancaları (`may_pass_body`): gövde nesne değil / imzalı iletim / çözülemeyen durum = Python.
use crate::resume::{snapshot_resume, ResumeReq};
use crate::save::snapshot_save;
use crate::{SnapshotGate, RESUME_PATH, SAVE_PATH};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, StateDocs};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BODY_LIMIT: usize = 64 * 1024;

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn body_object(b: &[u8]) -> Option<Json> {
    let t = std::str::from_utf8(b).ok()?;
    let j = Json::parse(if t.trim().is_empty() { "{}" } else { t }).ok()?;
    j.as_object().is_some().then_some(j)
}

fn signed(v: &RequestView) -> bool {
    v.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

macro_rules! hook {
    ($name:ident, $path:expr, $run:expr) => {
        pub struct $name {
            docs: Arc<StateDocs>,
            gate: Arc<dyn SnapshotGate>,
            port: u16,
        }
        impl $name {
            /// `port`: panelin kendi portu (yalnız resume'da mirror penceresi için kullanılır).
            pub fn new(docs: Arc<StateDocs>, gate: Arc<dyn SnapshotGate>, port: u16) -> Self {
                Self { docs, gate, port }
            }
        }
        impl RouteHook for $name {
            fn route(&self, v: &RequestView) -> Option<usize> {
                (v.method == "POST" && v.path == $path).then_some(BODY_LIMIT)
            }
            fn handle(&self, _r: RouteRequest) -> BoxFut<'_, RouteResponse> {
                Box::pin(async { RouteResponse::error(500, "internal error") })
            }
            fn may_pass_body(&self) -> bool {
                true
            }
            fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
                let (docs, gate, port) = (self.docs.clone(), self.gate.clone(), self.port);
                Box::pin(async move {
                    if signed(&req.view) {
                        return None;
                    }
                    let data = body_object(&req.body.ok()?)?;
                    let out = tokio::task::spawn_blocking(move || {
                        let f: fn(&StateDocs, &dyn SnapshotGate, &Json, u16) -> Option<Json> = $run;
                        let r = f(&docs, gate.as_ref(), &data, port)?;
                        // `_json_notify`: yanıt gittikten sonra değil, Python'da yanıttan ÖNCE olay, sonra uyandırma.
                        gate.after_ok($path);
                        Some(r)
                    })
                    .await
                    .ok()??;
                    Some(cops_ep_state::json_response(&out))
                })
            }
            fn timeout(&self) -> Duration {
                Duration::from_secs(120)
            }
        }
    };
}

hook!(SaveHook, SAVE_PATH, |d, g, _data, _p| snapshot_save(
    d,
    g,
    now()
));
hook!(ResumeHook, RESUME_PATH, |d, g, data, port| {
    let saved_at = match data.get("saved_at") {
        None | Some(Json::Null) => None,
        Some(Json::Int(i)) => Some(*i as f64),
        Some(Json::Float(f)) => Some(*f),
        _ => return None, // Python `float(...)`: dize/bool için kendi yorumu
    };
    let req = ResumeReq {
        saved_at,
        hidden: data.get("hidden").is_some_and(Json::truthy),
        en: data.get("lang").and_then(Json::as_str) == Some("en"),
        port,
    };
    snapshot_resume(d, g, &req)
});
