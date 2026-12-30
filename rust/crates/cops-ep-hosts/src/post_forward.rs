//! B3a-3 (ilk dilim): uzak `host` taşıyan terminal yazma POST'ları ve `/api/files/validate` vekili (web.py `do_POST`
//! "Host-routing" bloğu: `web_hosts.proxy_term_action`). `host` GÖVDEDE olduğu için yol başına TEK kanca gövdeyi okur ve ayırır:
//! uzak `host` buradan iletilir, geri kalan her istek sarılan yerel kancaya ([`RemotePostHook::local`]) DEĞİŞMEDEN gider (kendi
//! süre sınırı ve Python'a bırakma kurallarıyla); yerel kanca yoksa Python'a.
//!
//! - Anahtar [`ACTIVATION_FILE`]: copsd açılışta dosya varsa ve tek kullanıcı kipindeyse kaydeder; dosya sonra silinirse uzak
//!   istekler Python'a bırakılır (restart yok).
//! - Python'a bırakma YALNIZ hiçbir bayt gönderilmeden önce: bozuk/nesne olmayan gövde, metin olmayan `host`, i64'e sığmayan
//!   tam sayı, anahtar yok, imzalı iletim dosyaları (`fwd_keys.json`/`ent_fwd_policy`) ya da gelen `X-Cops-Fwd*` başlığı, host
//!   listesi okunamadı. İletim BAŞLADIKTAN sonra hata, süre aşımı ve panik dahil yanıt hep Rust'tan (yoksa tuş iki kez yazılırdı).
//! - Yalnız `hosts.json`daki host'a, yalnız onun token'ıyla; giden gövdede `host` hep `local` (tek hop). Gövde, token ve yazılan
//!   metin hiçbir günlüğe yazılmaz.
use crate::{error_body, fwd_present, has_fwd_header, respond, to_json, RemoteCfg};
use cops_auth::authz::{BoxFut, Principal, RequestView};
use cops_hosts::Caller;
use cops_proxy::gate::{
    pass_body_call, route_call, wake_path, BodyError, RouteEvent, RouteHook, RouteRequest,
    RouteResponse, WakeSink,
};
use cops_state::Json;
use std::sync::Arc;
use std::time::Duration;

/// Durum dizininde bu dosya varsa copsd uzak POST vekilini kaydeder (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_post_remote";
/// Vekillenen yollar. `HOST_ROUTED_PATHS`in geri kalanı (oturum yaşam döngüsü, `files/*` yazma, byok, ...) Python'da kalır;
/// `/api/term/mirror-window` Python'da da host'a yönlenmez.
pub const PATHS: [&str; 7] = [
    "/api/term/input",
    "/api/term/key",
    "/api/term/raw",
    "/api/term/resize",
    "/api/term/set-mode",
    "/api/term/open-window",
    "/api/files/validate",
];
/// web.py `MAX_JSON_BODY_BYTES`.
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// `HostClient`in en uzun yolu (3 deneme x `total_cap` 600 sn) + pay: vekilin kendi yanıtı hep bundan önce gelir.
pub const TIMEOUT: Duration = Duration::from_secs(3 * 600 + 60);

/// `web._host_from_body` sonucu.
#[derive(Debug, PartialEq, Eq)]
enum Target {
    Local,
    Remote(String),
    /// Python karar versin (`str(5)` gibi metin olmayan dolu değer).
    Python,
}

fn target(host: Option<&Json>) -> Target {
    match host {
        Some(Json::Str(s)) => match cops_state::pycompat::strip(s) {
            "" | cops_hosts::consts::LOCAL_HOST_NAME => Target::Local,
            h => Target::Remote(h.to_string()),
        },
        Some(v) if v.truthy() => Target::Python,
        _ => Target::Local,
    }
}

/// `serde_json` i64/u64'e sığmayan tam sayıyı kayan noktaya çevirir; Python aynen iletir.
fn has_big_int(v: &Json) -> bool {
    match v {
        Json::BigInt(_) => true,
        Json::Array(a) => a.iter().any(has_big_int),
        Json::Object(m) => m.iter().any(|(_, v)| has_big_int(v)),
        _ => false,
    }
}

/// Bir yolun uzak + yerel dalı.
pub struct RemotePostHook {
    path: &'static str,
    cfg: Arc<RemoteCfg>,
    /// Yerel dal; `None` = yerel istek Python'da.
    local: Option<Arc<dyn RouteHook>>,
    wake: Arc<dyn WakeSink>,
}

impl RemotePostHook {
    pub fn new(
        path: &'static str,
        cfg: Arc<RemoteCfg>,
        local: Option<Arc<dyn RouteHook>>,
        wake: Arc<dyn WakeSink>,
    ) -> RemotePostHook {
        debug_assert!(PATHS.contains(&path));
        RemotePostHook {
            path,
            cfg,
            local,
            wake,
        }
    }

    /// Yerel dal, sarmalayıcı yokmuş gibi: üstlenmezse Python; süre sınırı ve panik kuralı kancanın kendisininki.
    async fn run_local(&self, req: RouteRequest) -> Option<RouteResponse> {
        let l = self.local.as_ref()?;
        l.route(&req.view)?;
        if l.may_pass_body() {
            pass_body_call(l.clone(), req).await
        } else {
            Some(route_call(l.clone(), req).await)
        }
    }

    /// Uzak dal; `None` = hiçbir şey gönderilmedi, Python cevaplasın.
    async fn forward(&self, host: &str, body: &[u8]) -> Option<RouteResponse> {
        // Yinelenen anahtarda iki ayrıştırıcı da sonuncuyu alır (Python gibi).
        let fields: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(body).ok()?;
        let cfg = self.cfg.clone();
        let (defer, hosts) = tokio::task::spawn_blocking(move || {
            let off = !cfg.state_dir.join(ACTIVATION_FILE).is_file();
            let fwd = cfg.client.signer.is_none() && fwd_present(&cfg.state_dir);
            (off || fwd, cfg.hosts.hosts())
        })
        .await
        .ok()?;
        if defer {
            return None;
        }
        let hosts = match hosts {
            Ok(h) => h,
            Err(e) => {
                eprintln!("copsd: {}: hosts okunamadı, Python'a: {e}", self.path);
                return None;
            }
        };
        let legacy = Principal::legacy();
        // Bu noktadan sonra `None` YASAK: istek karşıya ulaşmış olabilir.
        let (v, status) = self
            .cfg
            .client
            .proxy_term_action(&hosts, host, self.path, fields, Caller::User(&legacy))
            .await;
        let j = to_json(&v);
        // `_json_notify`; tuş/dosya yolları copsd kuralıyla (`wake_path`) uyandırmaz.
        if wake_path(self.path) && j.get("ok").is_some_and(Json::truthy) {
            self.wake.wake();
        }
        Some(respond(status, &j))
    }

    async fn run(&self, req: RouteRequest) -> Option<RouteResponse> {
        if has_fwd_header(&req.view) {
            return self.run_local(req).await;
        }
        let body =
            match &req.body {
                Ok(b) => b.clone(),
                // Python: host'a bakmadan 400
                Err(BodyError::TooLarge) => return Some(respond(
                    400,
                    &error_body(
                        "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body",
                    ),
                )),
                Err(BodyError::Read) => return self.run_local(req).await,
            };
        let data = std::str::from_utf8(&body)
            .ok()
            .and_then(|t| Json::parse(if t.is_empty() { "{}" } else { t }).ok());
        // Ayrıştırılamayan gövdenin `host`u bilinmez (ör. tek başına vekil karakter kaçışı Python'da geçerlidir): Python.
        let data = data?;
        match target(data.as_object()?.get("host")) {
            Target::Local => self.run_local(req).await,
            Target::Python => None,
            Target::Remote(_) if has_big_int(&data) => None,
            Target::Remote(h) => self.forward(&h, &body).await,
        }
    }
}

impl RouteHook for RemotePostHook {
    /// Sorgudaki `host`a bakılmaz (Python POST'ta gövdedekini okur).
    fn route(&self, view: &RequestView) -> Option<usize> {
        if view.method != "POST" || view.path != self.path {
            return None;
        }
        if has_fwd_header(view) {
            return self.local.as_ref()?.route(view);
        }
        Some(BODY_LIMIT)
    }

    /// Bu yol yalnız `handle_or_pass_body` ile işlenir (`may_pass_body`); `handle` çağrılmaz.
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn timeout(&self) -> Duration {
        TIMEOUT
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(self.run(req))
    }

    fn event_for(&self, view: &RequestView, resp: &RouteResponse) -> Option<RouteEvent> {
        self.local.as_ref()?.event_for(view, resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_from_body_like_python() {
        let t = |s: &str| target(Json::parse(s).unwrap().as_object().unwrap().get("host"));
        for local in [
            "{}",
            r#"{"host": null}"#,
            r#"{"host": ""}"#,
            r#"{"host": "  "}"#,
            r#"{"host": 0}"#,
            r#"{"host": []}"#,
            r#"{"host": " local "}"#,
        ] {
            assert_eq!(t(local), Target::Local, "{local}");
        }
        assert_eq!(t(r#"{"host": " far "}"#), Target::Remote("far".into()));
        assert_eq!(t(r#"{"host": "Local"}"#), Target::Remote("Local".into()));
        assert_eq!(t(r#"{"host": 5}"#), Target::Python);
        assert_eq!(t(r#"{"host": ["far"]}"#), Target::Python);
    }

    #[test]
    fn paths_are_host_routed_in_python_too() {
        for p in PATHS {
            assert!(cops_hosts::consts::is_host_routed_post(p), "{p}");
        }
    }
}
