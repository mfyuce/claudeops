//! `GET /api/files/download` yerel dalı (Python `web._handle_files_download`, bilet kipi DEĞİL): Rust yalnız BAŞARI yolunu
//! cevaplar (yerel, tekil canlı oturum, kök içi, ≤ [`SERVE_MAX`] dosya, tablodaki uzantı, UTF-8 dosya adı). Uzak `host`, imzalı
//! iletim, eksik `name`/`path`, hata kodları, büyük dosya, bilinmeyen tür = Python'a bırakılır; bu yollarda hiçbir şey yazılmaz.
use crate::headers::guess;
use crate::hooks::{quote, signed_forward, FilesCfg, SERVE_MAX};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use std::sync::Arc;

pub const DOWNLOAD_PATH: &str = "/api/files/download";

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

impl DownloadHook {
    fn serve(cfg: &FilesCfg, view: &RequestView) -> Option<RouteResponse> {
        if signed_forward(view) || !cops_ep_state::local_host(&view.raw_query) {
            return None;
        }
        let (name, path) = (q(&view.raw_query, "name"), q(&view.raw_query, "path"));
        if name.is_empty() || path.is_empty() {
            return None;
        }
        let f = cfg.find(&name)?;
        let real = crate::resolve::resolve_download(&path, &cfg.roots(&f)).ok()?;
        if std::fs::metadata(&real).ok()?.len() > SERVE_MAX {
            return None;
        }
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
        let body = std::fs::read(&real).ok()?;
        Some(RouteResponse {
            status: 200,
            headers: vec![
                ("Content-Type".into(), ctype.into()),
                ("Content-Disposition".into(), content_disposition(&fname)),
            ],
            body,
        })
    }
}

impl RouteHook for DownloadHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == DOWNLOAD_PATH).then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass: çağrılmaz
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let cfg = self.0.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || DownloadHook::serve(&cfg, &view))
                .await
                .ok()
                .flatten()
        })
    }
}
