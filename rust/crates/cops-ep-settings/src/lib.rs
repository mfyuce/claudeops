//! Dalga 3 C6a (`docs/rs-ep-settings.md`): ayar yazımı, `POST /api/settings` ve `POST /api/settings/byok`.
//!
//! Kimlik + gövde + `authz` kapısı vekilde (C0: `RouteTable::post`, kimlik -> gövde -> `decide_body` -> kanca). Kanca yalnız
//! Rust'ın KESİN bildiği yamaları işler ([`merge`]); yan etkisi Python'da olan ya da Rust'ın yorumlamadığı her yama gövdesiyle
//! Python'a bırakılır (`may_pass_body`) ve o yolda HİÇBİR ŞEY yazılmaz. Sır (`byok`) günlüğe girmez: bu crate loglamaz.
//!
//! Bilinen fark: Python `_json_notify` yazımdan sonra `/ws` yayıncısını uyandırır; Rust'ın Python'a kanalı yok, panel
//! değişikliği yayıncının bir sonraki turunda (en geç `_HEARTBEAT_SECONDS`, ya da sonraki `GET /api/status`) görür.
pub mod merge;

use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::{StateDir, StateDocs};
use merge::{apply, Outcome, BYOK_PATH, SETTINGS_PATH};
use std::sync::Arc;

/// Durum dizinindeki etkinleştirme dosyası: yoksa copsd rotaları KAYDETMEZ (canlı davranış değişmez).
pub const ACTIVATION_FILE: &str = "front_settings_local";
/// Python `MAX_JSON_BODY_BYTES`.
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;

pub struct SettingsHook {
    docs: Arc<StateDocs>,
    dir: StateDir,
}

impl SettingsHook {
    /// `docs` YAZABİLİR olmalı (salt okuma `StateDocs` hiçbir yama işlemez: hepsi Python'a gider).
    pub fn new(docs: Arc<StateDocs>, dir: StateDir) -> SettingsHook {
        SettingsHook { docs, dir }
    }
}

impl RouteHook for SettingsHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && (view.path == SETTINGS_PATH || view.path == BYOK_PATH))
            .then_some(BODY_LIMIT)
    }

    /// `may_pass_body` ile hep `handle_or_pass_body` çağrılır; buraya düşülürse (olmamalı) açık hata.
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "settings: handle yolu kullanılmaz") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let body = req.body.ok()?;
            let (docs, dir) = (self.docs.clone(), self.dir.clone());
            let path = req.view.path.clone();
            let out = tokio::task::spawn_blocking(move || apply(&docs, &dir, &path, &body))
                .await
                .ok()?;
            match out {
                Outcome::Pass => None,
                Outcome::Reply(json) => Some(RouteResponse {
                    status: 200,
                    headers: vec![(
                        "Content-Type".into(),
                        "application/json; charset=utf-8".into(),
                    )],
                    body: json.into_bytes(),
                }),
            }
        })
    }
}
