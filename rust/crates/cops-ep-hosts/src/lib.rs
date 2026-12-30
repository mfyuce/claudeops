//! Dalga 2 İz B3a-1 (`docs/rs-ep-hosts.md`): uzak `host` GET okuma uçları ve dosya indirme vekili, `cops-hosts::HostClient`
//! üstünde. copsd YALNIZ durum dizininde [`ACTIVATION_FILE`] varken kaydeder (açılışta); dosya sonra silinirse her istek
//! Python'a bırakılır (restart yok).
//!
//! - Üstlenme ([`RemoteHook::route`], G/Ç yok): `GET`, yol eşleşir, sorguda yerel OLMAYAN `host` (web.py `_host_from_qs`),
//!   istekte `X-Cops-Fwd*` başlığı YOK (gelen imzalı istek: doğrulaması Python/enterprise'ta).
//! - Kimlik: vekil (`RouteTable::get`/`get_also`); kayıt yalnız tek kullanıcı kipinde, giden istek `LEGACY` adına (Python
//!   tek kullanıcıda `LEGACY`yi bağlar). `may_pass`: kanca G/Ç'den sonra "Python cevaplasın" diyebilir:
//!   etkinleştirme dosyası yok, imzalayıcı takılı değilken `fwd_keys.json`/`ent_fwd_policy` var (Python imzalayabilir/strict
//!   reddedebilir), host listesi okunamadı, süre aşımı. Hepsi GET: Python aynı isteği baştan işler, yan etki yok.
//! - Yazım YOK (R2): hosts belgesi salt okuma, Rust kendi durumuna dokunmaz. Python'un bellek durumundan (R3) hiçbir şey
//!   taşınmaz: bağlantı havuzu ve dedup önbelleği ayrı, poller/kademe/devre kesici Python'da.
pub mod cli_install;
pub mod cli_status;
pub mod hosts_remove;
pub mod hosts_save;
pub mod hosts_test;
pub mod plan;
pub mod post_forward;
pub mod probe_view;
pub mod shadow;
pub mod upload;

pub use plan::{Endpoint, Plan, Post};

use cops_auth::authz::{BoxFut, Principal, RequestView};
use cops_hosts::{Caller, GetOpts, HostClient, HostRecord};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, StateDocs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// `web._remote_download_headers`: uzak gövde panelin kökeninde sunulur, türünü ve dispozisyonunu uzak taraf SEÇEMEZ.
fn download_headers(filename: &str) -> Vec<(String, String)> {
    let filename = if filename.is_empty() {
        "download"
    } else {
        filename
    };
    let ascii: String = filename
        .chars()
        .map(|c| match c {
            '"' | '\\' => '_',
            ' '..='~' => c,
            _ => '_',
        })
        .collect();
    let encoded: String = filename
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' | b'/' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    [
        ("Content-Type", "application/octet-stream".to_string()),
        (
            "Content-Disposition",
            format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"),
        ),
        ("Content-Security-Policy", "sandbox".to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
    ]
    .map(|(k, v)| (k.to_string(), v))
    .into()
}

/// Durum dizininde bu dosya varsa copsd B3a uçlarını kaydeder (D2a `front_status_local` kalıbı).
pub const ACTIVATION_FILE: &str = "front_hosts_local";
/// Enterprise imzalı iletim dosyaları (`claudeops_enterprise/fwd`): biri varsa Python imzalayabilir ya da strict reddedebilir.
pub const FWD_FILES: [&str; 2] = ["fwd_keys.json", "ent_fwd_policy"];

/// GET gövdesi okunmaz (Python `do_GET` de okumaz).
const BODY_LIMIT: usize = 64 * 1024;
/// JSON uçları: `cops-hosts` `term_read` 12 sn x en çok 2 deneme + pay.
pub const JSON_TIMEOUT: Duration = Duration::from_secs(60);
/// İndirme: `action` 200 sn x en çok 2 deneme + pay.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(420);

/// Kayıtlı host listesi (Python `hosts.load_hosts`).
pub trait HostsSource: Send + Sync {
    /// `Err` = okunamadı: istek Python'a bırakılır.
    fn hosts(&self) -> Result<Vec<HostRecord>, String>;
}

/// `statedocs.read_json("hosts", HOSTS_JSON, None)` (db kipinde DB doğruluk kaynağı), salt okuma. Liste değil / bozuk = boş
/// liste (Python `load_hosts` gibi: kayıtsız host).
pub struct StateHosts {
    pub docs: Arc<StateDocs>,
    pub path: PathBuf,
}

impl HostsSource for StateHosts {
    fn hosts(&self) -> Result<Vec<HostRecord>, String> {
        let Some(j) = self.docs.read("hosts", &self.path).into_option() else {
            return Ok(Vec::new());
        };
        let v = serde_json::to_value(&j).map_err(|e| e.to_string())?;
        Ok(cops_hosts::record::parse_value(&v).hosts)
    }
}

/// Sabit liste (testler).
pub struct FixedHosts(pub Vec<HostRecord>);

impl HostsSource for FixedHosts {
    fn hosts(&self) -> Result<Vec<HostRecord>, String> {
        Ok(self.0.clone())
    }
}

/// Uçların paylaştığı bağlam: TEK `HostClient` (havuz + dedup), host kaynağı, durum dizini (şalter dosyaları).
pub struct RemoteCfg {
    pub client: Arc<HostClient>,
    pub hosts: Arc<dyn HostsSource>,
    pub state_dir: PathBuf,
}

impl RemoteCfg {
    /// Bu istek Python'a mı bırakılmalı (G/Ç: `stat`). `Some(neden)`.
    pub fn defer(&self) -> Option<&'static str> {
        if !self.state_dir.join(ACTIVATION_FILE).exists() {
            return Some("disabled");
        }
        if self.client.signer.is_none() && fwd_present(&self.state_dir) {
            return Some("fwd");
        }
        None
    }
}

/// Enterprise imzalı iletim dosyalarından biri var mı.
pub fn fwd_present(dir: &Path) -> bool {
    FWD_FILES.iter().any(|f| dir.join(f).exists())
}

/// web.py `_host_from_qs`.
pub fn host_of(raw_query: &str) -> String {
    let h = cops_auth::query_param(raw_query, "host").unwrap_or_default();
    match cops_state::pycompat::strip(&h) {
        "" => cops_hosts::consts::LOCAL_HOST_NAME.to_string(),
        s => s.to_string(),
    }
}

/// Gelen imzalı kimlik iletimi başlığı (`X-Cops-Fwd*`).
pub fn has_fwd_header(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

/// web.py `_json(obj, status)`.
pub fn respond(status: u16, v: &Json) -> RouteResponse {
    let mut r = cops_ep_state::json_response(v);
    r.status = status;
    r
}

fn to_json(v: &serde_json::Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or_else(|_| Json::Null)
}

/// Bir uç: `/api/...` uzak dalı.
pub struct RemoteHook {
    pub ep: Endpoint,
    pub cfg: Arc<RemoteCfg>,
}

impl RemoteHook {
    pub fn new(ep: Endpoint, cfg: Arc<RemoteCfg>) -> RemoteHook {
        RemoteHook { ep, cfg }
    }

    /// `None` = Python cevaplasın.
    pub async fn run(&self, view: RequestView) -> Option<RouteResponse> {
        let cfg = self.cfg.clone();
        let (defer, hosts) = tokio::task::spawn_blocking(move || (cfg.defer(), cfg.hosts.hosts()))
            .await
            .ok()?;
        if defer.is_some() {
            return None;
        }
        let raw = view.raw_query;
        let plan = match self.ep.plan(&raw) {
            Ok(p) => p,
            Err(body) => return Some(respond(400, &body)),
        };
        let hosts = match hosts {
            Ok(h) => h,
            Err(e) => {
                eprintln!("copsd: {}: hosts okunamadı, Python'a: {e}", self.ep.path());
                return None;
            }
        };
        let host = host_of(&raw);
        let legacy = Principal::legacy();
        let caller = Caller::User(&legacy);
        let q: Vec<(&str, &str)> = plan
            .query
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let path = self.ep.path();
        if self.ep.raw() {
            let file = plan
                .query
                .iter()
                .find(|(k, _)| k == "path")
                .map_or("", |(_, v)| v.rsplit('/').next().unwrap_or_default());
            return Some(
                match self
                    .cfg
                    .client
                    .proxy_get_raw(&hosts, &host, path, &q, caller)
                    .await
                {
                    Ok(r) => RouteResponse {
                        status: r.status,
                        headers: download_headers(file),
                        body: Vec::from(r.body), // tek sahipliyse kopyasız
                    },
                    // `_handle_files_download`: her hata 502 `{"ok": false, "error": <mesaj>}`
                    Err((_, msg)) => respond(502, &error_body(&msg)),
                },
            );
        }
        let (v, status) = self
            .cfg
            .client
            .proxy_get(
                &hosts,
                &host,
                path,
                &q,
                GetOpts {
                    dedup: plan.dedup,
                    timeout: None,
                },
                caller,
            )
            .await;
        let mut j = to_json(&v);
        match plan.post {
            Post::None => {}
            Post::Lite => j = cops_ep_term::lite::to_lite(j),
            Post::TagInstances => plan::tag_instances(&mut j, &host),
        }
        Some(respond(status, &j))
    }
}

/// `{"ok": false, "error": <mesaj>}`.
pub fn error_body(msg: &str) -> Json {
    let mut m = cops_state::Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str(msg.into()));
    Json::Object(m)
}

impl RouteHook for RemoteHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET"
            && view.path == self.ep.path()
            && !cops_ep_state::local_host(&view.raw_query)
            && !has_fwd_header(view))
        .then_some(BODY_LIMIT)
    }

    /// Yalnız `may_pass` bilmeyen bir kayıt yolundan gelinirse (kullanılmıyor): Python'a bırakamaz, 503.
    fn handle(&self, req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async move {
            self.run(req.view)
                .await
                .unwrap_or_else(|| RouteResponse::error(503, "remote proxy unavailable"))
        })
    }

    fn timeout(&self) -> Duration {
        if self.ep.raw() {
            DOWNLOAD_TIMEOUT
        } else {
            JSON_TIMEOUT
        }
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(self.run(view))
    }
}

#[cfg(test)]
mod tests {
    /// Beklenen değerler Python `web._content_disposition` çıktısıdır.
    #[test]
    fn disposition_matches_python() {
        let value = |name| super::download_headers(name)[1].1.clone();
        assert_eq!(
            value("rapor ç \"1\"\\2~%.html"),
            "attachment; filename=\"rapor _ _1__2~%.html\"; filename*=UTF-8''rapor%20%C3%A7%20%221%22%5C2~%25.html"
        );
        assert_eq!(
            value(""),
            "attachment; filename=\"download\"; filename*=UTF-8''download"
        );
    }
}
