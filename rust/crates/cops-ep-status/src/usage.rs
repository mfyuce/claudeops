//! web.py `_usage_state_slice` (`usage_state.get`): her hata sabit "bayat" özetine düşer.
use crate::{load_json, object};
use cops_state::{pycompat, Json, Map, StateDocs};

/// `usage_state.STALE_SECONDS`.
const STALE_SECONDS: f64 = 600.0;

/// `float(x or 0)`; Python'un istisna verdiği değer `None`.
fn float_or_zero(v: Option<&Json>) -> Option<f64> {
    match v {
        Some(v) if v.truthy() => match v {
            Json::Bool(_) => Some(1.0),
            Json::Int(i) => Some(*i as f64),
            Json::BigInt(t) => t.parse::<f64>().ok().filter(|f| f.is_finite()),
            Json::Float(f) => Some(*f),
            Json::Str(s) => pycompat::parse_float(s),
            _ => None,
        },
        _ => Some(0.0),
    }
}

/// `int(x)` (sıfıra doğru); sonsuz/NaN `None`.
fn int_of(f: f64) -> Option<Json> {
    if !f.is_finite() {
        return None;
    }
    let t = f.trunc();
    Some(if t >= -(2f64.powi(63)) && t < 2f64.powi(63) {
        Json::Int(t as i64)
    } else {
        Json::BigInt(format!("{t:.0}"))
    })
}

/// `(age_secs, stale)`: zaman damgası 0 ise `(null, true)`.
fn age(now: f64, at: f64) -> Option<(Json, Json)> {
    if at == 0.0 {
        return Some((Json::Null, true.into()));
    }
    Some((int_of(now - at)?, (now - at > STALE_SECONDS).into()))
}

fn get(data: &Json, now: f64) -> Option<Json> {
    let at = float_or_zero(data.get("at"))?;
    let mut providers = Map::new();
    match data.get("providers") {
        Some(v) if v.truthy() => {
            for (name, res) in v.as_object()? {
                let Some(res) = res.as_object() else { continue };
                let (age_secs, stale) = age(now, float_or_zero(res.get("ok_at"))?)?;
                let mut row = res.clone();
                row.insert("age_secs".into(), age_secs);
                row.insert("stale".into(), stale);
                providers.insert(name.clone(), Json::Object(row));
            }
        }
        _ => {}
    }
    let (age_secs, stale) = age(now, at)?;
    let source = data
        .get("source")
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or_else(|| "".into());
    Some(object([
        ("at", Json::Float(at)),
        ("age_secs", age_secs),
        ("stale", stale),
        ("source", source),
        ("providers", Json::Object(providers)),
    ]))
}

/// `/api/status` `usage_state` dilimi; `now` = `time.time()`.
pub fn usage_state(docs: &StateDocs, now: f64) -> Json {
    let data = load_json(&docs.dir().join("usage_state.json"))
        .filter(|d| d.as_object().is_some())
        .unwrap_or_else(Json::object);
    get(&data, now).unwrap_or_else(|| {
        object([
            ("at", Json::Int(0)),
            ("stale", true.into()),
            ("providers", Json::object()),
        ])
    })
}
