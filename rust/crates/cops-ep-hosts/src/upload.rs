//! Dalga 2 İz B3a-2 (TBD#483 s.2): uzak `host` için `POST /api/files/upload`, AKIŞLI. Gövde tamponlanmaz: vekilin parçaları
//! sınırlı bir kanaldan `cops-hosts::HostClient::proxy_post_raw`a akar (Python `web_hosts.proxy_post_raw(self.rfile)` eşi).
//!
//! Karar gövdeden ÖNCE: parametre/boyut hataları, bilinmeyen host, etkinleştirme dosyası yok, imzalı iletim (`fwd`) ya da host
//! listesi okunamadı = `Pass` (Python aynı yanıtı verir, gövde okunmamıştır). Yerel dal (`host` yok/`local`) verilen yerel
//! kancaya ([`RemoteUploadHook::local`]) bırakılır: tek yola tek kanca kaydedilebildiği için ikisi burada birleşir.
use crate::{error_body, fwd_present, host_of, respond, to_json, RemoteCfg};
use bytes::Bytes;
use cops_auth::authz::{BoxFut, Principal, RequestView};
use cops_hosts::{record, Caller};
use cops_proxy::gate::{BodySink, RouteResponse, StreamHook, StreamStart};
use http_body_util::channel::{Channel, Sender};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

pub const UPLOAD_PATH: &str = cops_hosts::consts::FILE_UPLOAD_PATH;
/// `files.MAX_UPLOAD_BYTES`.
pub const MAX_UPLOAD_BYTES: u64 = 200 * 1024 * 1024;
/// Etkinleştirme: durum dizininde bu dosya varken copsd uzak yüklemeyi kaydeder (varsayılan KAPALI). Ayrıca
/// `front_hosts_local` istek başına denetlenir; yoksa her istek Python'a bırakılır.
pub const REMOTE_UPLOAD_ACTIVATION_FILE: &str = "front_upload_remote";
/// Kanal tamponu (parça sayısı): bellek tavanı ~ bu x hyper çerçevesi.
const BUFFER: usize = 4;
/// Uzak yanıt için `finish`te en çok bekleme (`proxy_post_raw` kendi `action` süresine bağlı; bu yalnız pay).
const REPLY_WAIT: Duration = Duration::from_secs(420);

type Reply = (serde_json::Value, u16);

pub struct RemoteUploadHook {
    pub cfg: Arc<RemoteCfg>,
    /// Yerel dal (`cops-ep-files::upload::UploadHook`); `None` = yerel yükleme Python'da.
    pub local: Option<Arc<dyn StreamHook>>,
}

impl RemoteUploadHook {
    pub fn new(cfg: Arc<RemoteCfg>, local: Option<Arc<dyn StreamHook>>) -> RemoteUploadHook {
        RemoteUploadHook { cfg, local }
    }

    fn is_remote(view: &RequestView) -> bool {
        view.method == "POST"
            && view.path == UPLOAD_PATH
            && !cops_ep_state::local_host(&view.raw_query)
            && !crate::has_fwd_header(view)
    }
}

/// Python'un okuduğu parametreler (`web._handle_files_upload`); geçersiz = `None` (Python hatayı kendisi verir).
struct Params {
    host: String,
    query: Vec<(String, String)>,
    length: u64,
    content_type: String,
}

fn params(view: &RequestView) -> Option<Params> {
    let raw = &view.raw_query;
    let get = |k: &str| {
        cops_state::pycompat::strip(&cops_auth::query_param(raw, k).unwrap_or_default()).to_string()
    };
    let name = get("name");
    let filename = get("filename");
    if name.is_empty() || filename.is_empty() {
        return None;
    }
    let length: i64 = view
        .header("content-length")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    if length <= 0 || length as u64 > MAX_UPLOAD_BYTES {
        return None;
    }
    let lang = if cops_auth::query_param(raw, "lang").as_deref() == Some("en") {
        "en"
    } else {
        "tr"
    };
    let overwrite = cops_auth::query_param(raw, "overwrite").as_deref() == Some("1");
    let mut query = vec![
        ("name".to_string(), name),
        ("lang".to_string(), lang.to_string()),
        ("filename".to_string(), filename),
        (
            "overwrite".to_string(),
            if overwrite { "1" } else { "0" }.to_string(),
        ),
    ];
    let dir = get("path");
    if !dir.is_empty() {
        query.push(("path".to_string(), dir));
    }
    Some(Params {
        host: host_of(raw),
        query,
        length: length as u64,
        content_type: view
            .header("content-type")
            .filter(|v| !v.is_empty())
            .unwrap_or("application/octet-stream")
            .to_string(),
    })
}

impl StreamHook for RemoteUploadHook {
    fn route(&self, view: &RequestView) -> bool {
        view.method == "POST"
            && view.path == UPLOAD_PATH
            && (self.local.is_some() || Self::is_remote(view))
    }

    fn start(&self, view: RequestView) -> BoxFut<'_, StreamStart> {
        Box::pin(async move {
            if !Self::is_remote(&view) {
                return match &self.local {
                    Some(l) => l.start(view).await,
                    None => StreamStart::Pass,
                };
            }
            let Some(p) = params(&view) else {
                return StreamStart::Pass;
            };
            let cfg = self.cfg.clone();
            let Ok((defer, hosts)) =
                tokio::task::spawn_blocking(move || (cfg.defer(), cfg.hosts.hosts())).await
            else {
                return StreamStart::Pass;
            };
            let Ok(hosts) = hosts else {
                return StreamStart::Pass;
            };
            if defer.is_some()
                || record::find(&hosts, &p.host).is_none()
                || (self.cfg.client.signer.is_none() && fwd_present(&self.cfg.state_dir))
            {
                return StreamStart::Pass;
            }
            let (tx, body) = Channel::<Bytes>::new(BUFFER);
            let client = self.cfg.client.clone();
            let handle: JoinHandle<Reply> = tokio::spawn(async move {
                let legacy = Principal::legacy();
                let q: Vec<(&str, &str)> = p
                    .query
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                client
                    .proxy_post_raw(
                        &hosts,
                        &p.host,
                        UPLOAD_PATH,
                        &q,
                        body,
                        p.length,
                        &p.content_type,
                        Caller::User(&legacy),
                    )
                    .await
            });
            StreamStart::Sink(Box::new(RemoteSink {
                tx: Some(tx),
                handle: Some(handle),
            }))
        })
    }
}

struct RemoteSink {
    tx: Option<Sender<Bytes>>,
    handle: Option<JoinHandle<Reply>>,
}

fn reply_response(r: Reply) -> RouteResponse {
    respond(r.1, &to_json(&r.0))
}

async fn join(h: JoinHandle<Reply>) -> RouteResponse {
    match tokio::time::timeout(REPLY_WAIT, h).await {
        Ok(Ok(r)) => reply_response(r),
        _ => respond(502, &error_body("remote upload failed")),
    }
}

impl BodySink for RemoteSink {
    fn write(&mut self, chunk: Bytes) -> BoxFut<'_, Result<(), RouteResponse>> {
        Box::pin(async move {
            let sent = match &mut self.tx {
                Some(tx) => tx.send_data(chunk).await.is_ok(),
                None => false,
            };
            if sent {
                return Ok(());
            }
            // Uzak yanıtı gövdenin sonunu beklemeden verdi (ör. 413) ya da bağlantı koptu: yanıt bu.
            self.tx = None;
            let resp = match self.handle.take() {
                Some(h) => join(h).await,
                None => respond(502, &error_body("remote upload failed")),
            };
            Err(resp)
        })
    }

    fn finish(mut self: Box<Self>, complete: bool) -> BoxFut<'static, RouteResponse> {
        Box::pin(async move {
            self.tx = None; // gövde sonu
            let Some(h) = self.handle.take() else {
                return respond(502, &error_body("remote upload failed"));
            };
            if !complete {
                // İstemci yarıda kesti: uzağa eksik gövde gitmesin, bağlantı düşer, uzak yarım dosyayı kendisi atar.
                h.abort();
                return respond(400, &error_body("upload incomplete (connection dropped)"));
            }
            join(h).await
        })
    }
}

impl Drop for RemoteSink {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            h.abort();
        }
    }
}
