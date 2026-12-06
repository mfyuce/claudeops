//! C6b saf çekirdek: Python `read_ticket.py` + `files._resolve_within_roots/_resolve_file` + `web._ticket_file_headers`.
pub mod headers;
pub mod hooks;
pub mod resolve;
pub mod ticket;

/// Durum dizininde bu dosya varsa (açılışta) C6b uçları Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_files_local";
