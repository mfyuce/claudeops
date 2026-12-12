//! `cops steward [-s SID] cards [NAME] --refresh [--port N]` (Python `commands/steward.py::cmd_cards` yenileme kolu): panele
//! `POST /api/steward/cards/refresh` ({"name": NAME[, "steward": SID]}, 15 sn) bırakır, yanıtı `indent=2` basar. Token YALNIZ dosyadan.
//!
//! Python'a devir (`Err`): panelin Python'dan farklı sonuçlanabileceği durumlar (bkz. [`crate::panel_api`]), nesne olmayan JSON yanıt.

use crate::panel_api::{self, Api};
use cops_state::{Json, Map};
use std::path::Path;
use std::time::Duration;

/// `token_display`: Python `mcp_queue.TOKEN_FILE` dizgesi.
pub fn run(
    port: u16,
    name: Option<&str>,
    sid: &str,
    token_file: &Path,
    token_display: &str,
) -> Result<(String, i32), &'static str> {
    let mut body = Map::new();
    body.insert("name".into(), Json::Str(name.unwrap_or("").to_string()));
    if sid != "default" {
        body.insert("steward".into(), Json::Str(sid.to_string()));
    }
    let body = Json::Object(body).to_compact();
    let res = match panel_api::call(
        port,
        token_file,
        token_display,
        "POST",
        "/api/steward/cards/refresh",
        Some(&body),
        Duration::from_secs(15),
    )? {
        Api::Reply(Json::Object(m)) => Json::Object(m),
        Api::Reply(_) => return Err("nesne olmayan panel yanıtı"),
        Api::Err(e) => panel_api::err_doc(e),
    };
    let mut out = format!("{}\n", res.to_indented());
    let ok = res.get("ok").is_some_and(Json::truthy);
    if ok {
        out.push_str("arka planda yenileniyor; sonuç: py/cops steward cards   (ya da: py/cops steward log)\n");
    }
    Ok((out, i32::from(!ok)))
}
