//! Bkz. `Cargo.toml` açıklaması. [`Client`] = ham HTTP/1.1 (`Connection: close`), [`PanelTransport`] = `chat_remote.PanelTransport` karşılığı.
mod client;
mod panel;
pub use client::{urlencode, Client, Error, Response, MAX_BODY};
pub use panel::{chat_hooks, PanelTransport, PANEL_ADDR};
