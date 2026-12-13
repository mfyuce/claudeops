//! `cops_state::Json` (Python `json` eşi) -> `serde_json::Value` (çekirdeğin tipi). Sıra korunur (`preserve_order`).
use serde_json::{Map, Value};

/// Sıkı JSON'a çevrilemeyen değer (NaN/sonsuz) hata olur: gölge tick o kimlik için hata satırı yazar.
pub fn to_value(j: &cops_state::Json) -> Result<Value, String> {
    serde_json::from_str(&j.to_compact()).map_err(|e| format!("json convert: {e}"))
}

/// Nesne bekleyen yer: nesne değilse `None`.
pub fn to_doc(j: &cops_state::Json) -> Result<Option<Map<String, Value>>, String> {
    Ok(match to_value(j)? {
        Value::Object(m) => Some(m),
        _ => None,
    })
}
