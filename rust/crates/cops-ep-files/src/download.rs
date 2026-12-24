//! `GET /api/files/download` yerel dalı (Python `web._handle_files_download`, bilet kipi DEĞİL): Rust yalnız BAŞARI yolunu
//! cevaplar (yerel, tekil canlı oturum, kök içi, ≤ [`SERVE_MAX`] dosya, tablodaki uzantı, UTF-8 dosya adı). Uzak `host`, imzalı
//! iletim, eksik `name`/`path`, hata kodları, büyük dosya, bilinmeyen tür = Python'a bırakılır; bu yollarda hiçbir şey yazılmaz.
//!
//! Gövde [`CHUNK`]'lık parçalarla akar (dosya belleğe alınmaz). `Content-Length` = açılıştaki boyut: fazlası yazılmaz; dosya
//! kısalırsa ya da okuma hata verirse gövde eksik biter ve bağlantı kapanır (akış yanıtı zaten `Connection: close`).
//! [`StreamGetHook`] `LocalAuth` sormaz: çok kullanıcıda kayıt YOK (`copsd` `files_cfg`).
use crate::headers::guess;
use crate::hooks::{quote, signed_forward, FilesCfg, SERVE_MAX};
use crate::resolve::open_resolved;
use bytes::Bytes;
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{StreamGetHook, StreamGetStart, StreamResponse};
use http_body_util::channel::{Channel, Sender};
use std::fs::File;
use std::io::Read;
use std::sync::Arc;

pub const DOWNLOAD_PATH: &str = "/api/files/download";
/// Parça boyu (Python `_DOWNLOAD_CHUNK`).
pub const CHUNK: usize = 1024 * 1024;

/// `web._content_disposition`.
pub fn content_disposition(filename: &str) -> String {
    let mut a: String = filename
        .chars()
        .map(|c| {
            if (32..127).contains(&(c as u32)) && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if a.is_empty() {
        a = "download".into();
    }
    format!(
        "attachment; filename=\"{a}\"; filename*=UTF-8''{}",
        quote(filename)
    )
}

fn q(raw: &str, k: &str) -> String {
    cops_auth::query_param(raw, k)
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub struct DownloadHook(pub Arc<FilesCfg>);

/// Açılmış dosya + yanıt başlıkları.
struct Ready {
    file: File,
    size: u64,
    headers: Vec<(String, String)>,
}

/// Tam `left` bayta kadar gönderir. Erken dönüşte `tx` düşer: gövde `Content-Length`ten kısa kalır, bağlantı kapanır.
async fn pump(mut file: File, mut left: u64, mut tx: Sender<Bytes>) {
    while left > 0 {
        let want = left.min(CHUNK as u64) as usize;
        let read = tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; want];
            let n = file.read(&mut buf);
            (file, buf, n)
        })
        .await;
        let Ok((f, mut buf, Ok(n))) = read else { break };
        file = f;
        if n == 0 {
            break; // dosya akarken kısaldı
        }
        buf.truncate(n);
        if tx.send_data(Bytes::from(buf)).await.is_err() {
            break; // istemci koptu
        }
        left -= n as u64;
    }
}

impl DownloadHook {
    fn prepare(cfg: &FilesCfg, view: &RequestView) -> Option<Ready> {
        if signed_forward(view) || !cops_ep_state::local_host(&view.raw_query) {
            return None;
        }
        let (name, path) = (q(&view.raw_query, "name"), q(&view.raw_query, "path"));
        if name.is_empty() || path.is_empty() {
            return None;
        }
        let f = cfg.find(&name)?;
        let real = crate::resolve::resolve_download(&path, &cfg.roots(&f), &cfg.state_dir).ok()?;
        let fname = real.file_name()?.to_str()?.to_string();
        let ext = fname
            .rsplit_once('.')
            .filter(|(h, _)| !h.is_empty())
            .map(|(_, e)| e.to_lowercase())
            .unwrap_or_default();
        let ctype = if ext.is_empty() {
            "application/octet-stream"
        } else {
            guess(&ext)? // tabloda yok: Python `mimetypes` karar versin
        };
        let file = open_resolved(&real).ok()?;
        let size = file.metadata().ok()?.len();
        if size > SERVE_MAX {
            return None;
        }
        Some(Ready {
            file,
            size,
            headers: vec![
                ("Content-Type".into(), ctype.into()),
                ("Content-Disposition".into(), content_disposition(&fname)),
                ("Content-Length".into(), size.to_string()),
            ],
        })
    }
}

impl StreamGetHook for DownloadHook {
    /// `host` uzaksa ya da imzalı iletimse aday DEĞİL: sıradaki kayda (uzak vekil) ya da Python'a.
    fn route(&self, view: &RequestView) -> bool {
        view.method == "GET"
            && view.path == DOWNLOAD_PATH
            && !signed_forward(view)
            && cops_ep_state::local_host(&view.raw_query)
    }
    fn open(&self, view: RequestView) -> BoxFut<'_, StreamGetStart> {
        let cfg = self.0.clone();
        Box::pin(async move {
            let ready = tokio::task::spawn_blocking(move || DownloadHook::prepare(&cfg, &view))
                .await
                .ok()
                .flatten();
            let Some(r) = ready else {
                return StreamGetStart::Pass;
            };
            let (tx, body) = Channel::<Bytes>::new(1);
            tokio::spawn(pump(r.file, r.size, tx));
            StreamGetStart::Stream(StreamResponse {
                status: 200,
                headers: r.headers,
                body,
            })
        })
    }
}
