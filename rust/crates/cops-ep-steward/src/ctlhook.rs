//! G7 dilim 47 bağlama: DENETİM POST uçları ([`crate::post::handle_ctl`]: `shutdown`, `tick`, `tour`, `up`, `job/submit`,
//! `review/exclude`) için `RouteTable::post` kancası. [`crate::sethook`] ile AYNI ilkeler (varsayılan KAPALI: copsd YALNIZ durum
//! dizininde [`ACTIVATION_FILE`] varsa kaydeder; geri dönüş dosyayı sil + yeniden başlat ya da `front_force_proxy`ye uç öneki +
//! SIGHUP; emin olunamayan her durum `None` = gövde Python'a bayt bayt iletilir; çok kullanıcı kipi, imzalı kimlik iletimi
//! Python'a). Dış dünya [`CtlPorts`] ile gelir, kancayı `copsd` ya da `cops-steward-engine` tarafı gerçek uygulamayla kurar
//! (docs/rs-stew.md B13). Yazan her yanıttan (`ok: true`) SONRA `/ws` yayını uyandırılır.
use crate::ctlports::CtlPorts;
use crate::post::{handle_ctl, CTL_PATHS};
use crate::posthook::{clock_now, BODY_LIMIT, LONG_TIMEOUT};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::{Json, StateDocs};
use std::sync::Arc;
use std::time::Duration;

/// Durum dizinindeki etkinleştirme dosyası (içeriği önemsiz; varlığına bakılır).
pub const ACTIVATION_FILE: &str = "front_steward_ctl_local";

pub struct StewardCtlHook {
    docs: Arc<StateDocs>,
    wake: Arc<dyn WakeSink>,
    ports: Arc<dyn CtlPorts>,
    multi_user: bool,
}

impl StewardCtlHook {
    /// `docs` YAZMA kipinde olmalıdır (salt okumaysa panik: yanlış bağlama açılışta görünür).
    pub fn new(
        docs: Arc<StateDocs>,
        wake: Arc<dyn WakeSink>,
        ports: Arc<dyn CtlPorts>,
        multi_user: bool,
    ) -> StewardCtlHook {
        assert!(
            !docs.is_read_only(),
            "cops-ep-steward: denetim kancası için StateDocs yazma kipinde olmalı"
        );
        StewardCtlHook {
            docs,
            wake,
            ports,
            multi_user,
        }
    }

    /// Kancanın üstlendiği yollar (kayıt için).
    pub fn paths(&self) -> Vec<&'static str> {
        CTL_PATHS.to_vec()
    }
}

impl RouteHook for StewardCtlHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (!self.multi_user
            && view.method == "POST"
            && CTL_PATHS.contains(&view.path.as_str())
            && !view
                .headers
                .iter()
                .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd")))
        .then_some(BODY_LIMIT)
    }

    /// Vekil `may_pass_body` kayıtta [`RouteHook::handle_or_pass_body`]yi çağırır; buraya yalnız yanlış kayıtla gelinir.
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn timeout(&self) -> Duration {
        LONG_TIMEOUT
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let (docs, wake, ports) = (self.docs.clone(), self.wake.clone(), self.ports.clone());
        Box::pin(async move {
            let raw = req.body.ok()?;
            let body = if raw.is_empty() {
                Json::Object(Default::default())
            } else {
                let text = std::str::from_utf8(&raw).ok()?;
                match Json::parse(text) {
                    Ok(v @ Json::Object(_)) => v,
                    _ => return None, // geçersiz JSON / nesne değil: Python karar verir
                }
            };
            let (path, query) = (req.view.path.clone(), req.view.raw_query.clone());
            let out = tokio::task::spawn_blocking(move || {
                let clock = clock_now()?;
                let out = handle_ctl(&docs, &path, &query, &body, &clock, ports.as_ref())?;
                // burada: istek süre sınırına takılsa da iş sürer, bitince `/ws` yine uyanır
                if out.as_object().and_then(|m| m.get("ok")) == Some(&Json::Bool(true)) {
                    wake.wake();
                }
                Some(out)
            })
            .await
            .unwrap_or_else(|e| {
                eprintln!("copsd: steward denetim POST: görev düştü: {e}");
                None
            })?;
            Some(cops_ep_state::json_response(&out))
        })
    }
}
