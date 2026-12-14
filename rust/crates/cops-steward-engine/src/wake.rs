//! C8d dilim 29: uyandırma kapısı (`_wake_kind`, `_wake_sha`, `_wake_gate`, `_wake_record`; TBD#121/125/138). Yalnız otomatik şablon (`due`) ve
//! beyin direktifi kapıya girer; cevap/iş/bulgu/devir/elle ASLA. Durum `state.wake_sent/auto_wake/brain_wake`.
use crate::storewrite::StoreWriter;
use cops_state::Json;
use serde_json::{json, Map, Value};

/// py `WAKE_GATED_REASONS`.
pub const WAKE_GATED_REASONS: &[&str] = &["due"];

/// Kapı ayarları (`Config` alanları).
pub struct WakeCfg<'a> {
    pub gate: &'a str,
    pub repeat_minutes: i64,
    pub max_per_day: i64,
    pub brain_max_per_day: i64,
}

/// py `_wake_kind`: "auto" | "brain" | "".
pub fn kind(reason: &str, has_answer: bool, actor: &str) -> &'static str {
    if has_answer {
        return "";
    }
    if WAKE_GATED_REASONS.contains(&reason) {
        return "auto";
    }
    if reason == "brain" && actor == "brain" {
        "brain"
    } else {
        ""
    }
}

/// py `_wake_sha`: `sha1(message)[:12]`.
pub fn sha(message: &str) -> String {
    cops_steward_core::pyc::sha1_hex(message.as_bytes())[..12].to_string()
}

fn count_recent(st: &Map<String, Value>, key: &str, sname: &str, now: f64) -> usize {
    st.get(key)
        .and_then(|m| m.get(sname))
        .and_then(Value::as_array)
        .map_or(0, |a| {
            a.iter()
                .filter(|t| now - t.as_f64().unwrap_or(0.0) < 86400.0)
                .count()
        })
}

#[allow(clippy::too_many_arguments)]
/// py `_wake_gate`: `true` = gönderme (yalnız `act`). `dry`: `would:*` olayı, `false`.
pub fn gate(
    store: &StoreWriter,
    cfg: &WakeCfg<'_>,
    sname: &str,
    reason: &str,
    has_answer: bool,
    message: &str,
    actor: &str,
    now: f64,
) -> bool {
    let k = kind(reason, has_answer, actor);
    if !matches!(cfg.gate, "dry" | "act") || k.is_empty() {
        return false;
    }
    let Ok(st) = store.reader().state(&store.sid_str()) else {
        return false;
    };
    let rec = st
        .get("wake_sent")
        .and_then(|m| m.get(sname))
        .and_then(Value::as_object);
    let age = now
        - rec
            .and_then(|r| r.get("at"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
    let why = if cfg.repeat_minutes > 0
        && rec.and_then(|r| r.get("sha")).and_then(Value::as_str) == Some(sha(message).as_str())
        && age < cfg.repeat_minutes as f64 * 60.0
    {
        "wake_repeat"
    } else if k == "auto"
        && cfg.max_per_day > 0
        && count_recent(&st, "auto_wake", sname, now) as i64 >= cfg.max_per_day
    {
        "wake_cap"
    } else if k == "brain"
        && cfg.brain_max_per_day > 0
        && count_recent(&st, "brain_wake", sname, now) as i64 >= cfg.brain_max_per_day
    {
        "brain_wake_cap"
    } else {
        return false;
    };
    let ev = if cfg.gate == "dry" {
        format!("would:{why}")
    } else {
        format!("{why}_skipped")
    };
    let minutes = (age / 60.0 * 10.0).round() / 10.0;
    store.log(
        &ev,
        vec![
            ("name", Json::from(sname)),
            ("reason", Json::from(reason)),
            ("minutes", Json::from(minutes)),
            ("chars", Json::from(message.chars().count() as i64)),
        ],
        now,
    );
    cfg.gate == "act"
}

#[allow(clippy::too_many_arguments)]
/// py `_wake_record`: gönderimden sonra sayaçları yaz (cevap gittiyse günlük sayaçlar sıfırlanır).
pub fn record(
    store: &StoreWriter,
    cfg: &WakeCfg<'_>,
    sname: &str,
    reason: &str,
    has_answer: bool,
    message: &str,
    actor: &str,
    now: f64,
) {
    let k = kind(reason, has_answer, actor);
    let gated = !k.is_empty();
    if !matches!(cfg.gate, "dry" | "act") || !(gated || reason == "answer" || has_answer) {
        return;
    }
    let _ = store.edit_state(|st| {
        if gated {
            let mut ws: Map<String, Value> = st
                .get("wake_sent")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            ws.insert(sname.into(), json!({"sha": sha(message), "at": now}));
            st.insert("wake_sent".into(), Value::Object(ws));
            let key = if k == "brain" {
                "brain_wake"
            } else {
                "auto_wake"
            };
            let mut aw: Map<String, Value> = st
                .get(key)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut list: Vec<Value> = aw
                .get(sname)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter(|t| now - t.as_f64().unwrap_or(0.0) < 86400.0)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            list.push(json!(now));
            aw.insert(sname.into(), Value::Array(list));
            st.insert(key.into(), Value::Object(aw));
        } else {
            for key in ["auto_wake", "brain_wake"] {
                if let Some(Value::Object(m)) = st.get_mut(key) {
                    m.shift_remove(sname);
                }
            }
        }
    });
}
