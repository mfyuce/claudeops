//! `GET /api/steward/quota` (web_steward.py `http_quota`): `settings.steward_quota` + `steward/quota` belgesi. Makine geneli:
//! `?steward=` OKUNMAZ (Python da kimlik seçmez).
use crate::store;
use cops_state::{Json, StateDocs};

/// `steward_quota.MODES` / `DAYS`.
pub const MODES: [&str; 3] = ["off", "manual", "auto"];
pub const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

fn strings(v: &[&str]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(*s)).collect())
}

pub fn answer(docs: &StateDocs) -> Option<Json> {
    let config = match store::settings(docs)?.get("steward_quota") {
        Some(v) if v.as_object().is_some() => v.clone(),
        _ => Json::object(),
    };
    let state = store::load(docs, &docs.dir().join("steward/quota.json"))?
        .filter(|v| v.as_object().is_some())
        .unwrap_or(Json::Null);
    if store::has_big_int(&config) || store::has_big_int(&state) {
        return None;
    }
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("config", config),
        ("modes", strings(&MODES)),
        ("days", strings(&DAYS)),
        ("state", state),
    ]))
}
