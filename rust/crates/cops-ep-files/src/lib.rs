//! C6b saf çekirdek: Python `read_ticket.py` + `files._resolve_within_roots/_resolve_file` + `web._ticket_file_headers`.
pub mod browse;
pub mod download;
pub mod headers;
pub mod hooks;
pub mod mutate;
pub mod resolve;
pub mod ticket;
pub mod upload;
pub mod vscode;

/// Durum dizininde bu dosya varsa (açılışta) C6b uçları Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_files_local";

/// `POST /api/files/upload` (akışlı) ayrı anahtar: durum dizininde bu dosya varsa kaydedilir (varsayılan KAPALI).
pub const UPLOAD_ACTIVATION_FILE: &str = "front_upload_local";

/// `GET /api/files/download` (yerel dal) ayrı anahtar: durum dizininde bu dosya varsa kaydedilir (varsayılan KAPALI).
pub const DOWNLOAD_ACTIVATION_FILE: &str = "front_files_download_local";
