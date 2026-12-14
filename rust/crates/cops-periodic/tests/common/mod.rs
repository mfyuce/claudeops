//! Ortak: fixture (`parity/env.py` `enc`) <-> `Json` dönüşümü. NaN/Inf/-0.0 `{"$f": ..}`, i64 dışı tam sayı `{"$i": ".."}`.
#![allow(dead_code)]
use cops_state::json::{Json, Map};
use serde_json::Value;

pub fn dec(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Json::Int(i),
            None => Json::Float(n.as_f64().unwrap()),
        },
        Value::String(s) => Json::Str(s.clone()),
        Value::Array(a) => Json::Array(a.iter().map(dec).collect()),
        Value::Object(m) => {
            if m.len() == 1 {
                if let Some(Value::String(t)) = m.get("$f") {
                    return Json::Float(match t.as_str() {
                        "nan" => f64::NAN,
                        "inf" => f64::INFINITY,
                        "-inf" => f64::NEG_INFINITY,
                        "-0" => -0.0,
                        o => panic!("$f {o}"),
                    });
                }
                if let Some(Value::String(t)) = m.get("$i") {
                    return Json::BigInt(t.clone());
                }
            }
            Json::Object(m.iter().map(|(k, x)| (k.clone(), dec(x))).collect::<Map>())
        }
    }
}

pub fn enc(j: &Json) -> Value {
    match j {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Int(i) => Value::from(*i),
        Json::BigInt(t) => serde_json::json!({ "$i": t }),
        Json::Float(f) => {
            if f.is_nan() {
                serde_json::json!({"$f": "nan"})
            } else if f.is_infinite() {
                serde_json::json!({"$f": if *f > 0.0 { "inf" } else { "-inf" }})
            } else if *f == 0.0 && f.is_sign_negative() {
                serde_json::json!({"$f": "-0"})
            } else {
                Value::from(*f)
            }
        }
        Json::Str(s) => Value::String(s.clone()),
        Json::Array(a) => Value::Array(a.iter().map(enc).collect()),
        Json::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), enc(v))).collect()),
    }
}
