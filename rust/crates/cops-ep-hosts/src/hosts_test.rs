//! `POST /api/hosts/test` (W91, inventory T5; anahtar `front_hosts_test`, varsayılan KAPALI): Python `web.py` + `web_hosts.test_now`.
//! "Şimdi test et": poller turunu beklemeden taze `/api/status` + kademe yoklaması; sonuç poller ile AYNI önbelleğe yazılır
//! (`Federation::test_now`), yanıt HER ZAMAN bu çağrının taze sonucudur. YALNIZ poller yazıcı kipinde (önbelleğin tek sahibi copsd)
//! kurulur; aksi halde Python kendi `_cache`ine yazar ve iki taraf ayrışırdı. Gövde bozuk / nesne değil / `name` metin değil:
//! istek Python'a bırakılır (hata metinleri ve `str()` biçimi orada). `hosts.json`a YAZMAZ.
use crate::shadow::Shadow;
use cops_auth::authz::{BoxFut, RequestView};
use cops_hosts::status::HostStatus;
use cops_hosts::tier::Tier;
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse, WakeSink};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub const PATH: &str = "/api/hosts/test";
pub const ACTIVATION_FILE: &str = "front_hosts_test";
/// Python `web.ERR["unknown_host"]`.
fn unknown_host(en: bool, name: &str) -> Value {
    let tpl = if en {
        "{}: not a registered remote host"
    } else {
        "{}: kayıtlı bir uzak host değil"
    };
    json!({"ok": false, "error": tpl.replace("{}", name), "code": "unknown_host"})
}

/// (HTTP durumu, gövde). `None` sonuç = kayıtlı olmayan host.
pub fn reply(en: bool, name: &str, result: Option<(HostStatus, Tier)>) -> (u16, Value) {
    match result {
        None => (400, unknown_host(en, name)),
        Some((st, tier)) => (
            200,
            json!({"ok": true, "host_ok": st.ok, "error": st.error, "tier": tier.as_str()}),
        ),
    }
}

pub fn enabled(state_dir: &std::path::Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

pub struct HostsTestHook {
    shadow: Arc<Shadow>,
    wake: Arc<dyn WakeSink>,
}

impl HostsTestHook {
    pub fn new(shadow: Arc<Shadow>, wake: Arc<dyn WakeSink>) -> HostsTestHook {
        HostsTestHook { shadow, wake }
    }

    /// Gövdeyi (Python `json.loads` ile uyumlu dar kümede) ayrıştırır: `(en, name)`; `None` = Python'a bırak.
    pub fn parse(bytes: &[u8]) -> Option<(bool, String)> {
        let text = std::str::from_utf8(bytes).ok()?;
        let text = if text.trim().is_empty() { "{}" } else { text };
        let v: Value = serde_json::from_str(text).ok()?;
        let o = v.as_object()?;
        let name = match o.get("name") {
            None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => return None,
        };
        let en = o.get("lang").and_then(Value::as_str) == Some("en");
        Some((en, name))
    }
}

impl RouteHook for HostsTestHook {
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
            let (en, name) = Self::parse(&bytes)?;
            let result = self.shadow.federation().test_now(&name).await;
            let ok = result.is_some();
            let (status, body) = reply(en, &name, result);
            if ok {
                self.wake.wake();
            }
            Some(RouteResponse {
                status,
                headers: vec![(
                    "Content-Type".into(),
                    "application/json; charset=utf-8".into(),
                )],
                body: body.to_string().into_bytes(),
            })
        })
    }

    fn timeout(&self) -> Duration {
        // `fetch_status` + kademe yoklamaları (REST/WS/gRPC) en kötü birkaç on sn.
        Duration::from_secs(60)
    }
}
