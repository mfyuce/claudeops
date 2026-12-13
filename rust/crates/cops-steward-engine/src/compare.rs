//! C8b kabul ölçütü: gölge eylemleri Python'un aynı turdaki eylemleriyle karşılaştırma (SAF).
//!
//! Python kaynağı kimliğin `log.jsonl`i: uygulanan eylem `event=action` (`_remember`), gözlem kipindeki eylem
//! `event=would:<kind>` (`_remember_dry`); `ts` yerel saat `%Y-%m-%dT%H:%M:%S`. İmza `(kind, name, reason)`.
//! `log_event` aynı içeriği 15 dk (`DEDUP_SECONDS`) içinde YENİDEN YAZMAZ: gölge eylemi, imzası
//! `[at - DEDUP - pay, at + pay]` aralığında günlükte varsa eşleşmiş sayılır. Ters yön: günlük eylemi, imzası
//! `[ts - pay, ts + DEDUP + pay]` aralığındaki bir gölge satırında yoksa `python_only`. Fark, satırın `gaps`
//! listesi boş değilse o adlarla sınıflanır; boşsa `unexplained` (kabulde 0 olmalı).
use crate::shadowdb::ShadowRow;
use cops_steward_core::pyc::mktime_iso_seconds;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// `log_event` tekilleştirme penceresi (`_log_dedup`, 15 dk).
pub const DEDUP_SECONDS: f64 = 900.0;

/// `(kind, name, reason)`
pub type Sig = (String, String, String);

/// Günlükteki bir eylem olayı.
#[derive(Debug, Clone, PartialEq)]
pub struct PyEvent {
    pub ts: f64,
    pub dry: bool,
    pub sig: Sig,
}

fn s(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

/// `log.jsonl` metninden eylem olayları; bozuk satır ve okunamayan `ts` atlanır (Python `tail_log` gibi).
pub fn parse_log(text: &str) -> Vec<PyEvent> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            let ev = v.get("event")?.as_str()?.to_string();
            let (dry, kind) = if ev == "action" {
                (false, s(v.get("kind")))
            } else {
                (true, ev.strip_prefix("would:")?.to_string())
            };
            let ts = mktime_iso_seconds(v.get("ts")?.as_str()?)?;
            Some(PyEvent {
                ts,
                dry,
                sig: (kind, s(v.get("name")), s(v.get("reason"))),
            })
        })
        .collect()
}

/// Gölge satırının imzaları: (uygulanacak, kuru).
fn row_sigs(r: &ShadowRow) -> (Vec<Sig>, Vec<Sig>) {
    let of = |t: &str| -> Vec<Sig> {
        serde_json::from_str::<Vec<Value>>(t)
            .unwrap_or_default()
            .iter()
            .map(|a| (s(a.get("kind")), s(a.get("name")), s(a.get("reason"))))
            .collect()
    };
    (of(&r.actions), of(&r.dry))
}

fn gaps_of(r: &ShadowRow) -> Vec<String> {
    serde_json::from_str(&r.gaps).unwrap_or_default()
}

fn class_of(gaps: &[String]) -> String {
    if gaps.is_empty() {
        "unexplained".into()
    } else {
        format!("gap:{}", gaps.join(","))
    }
}

/// Bir kimliğin raporu. `rows` gölge satırları (sıra önemsiz), `events` aynı kimliğin günlük olayları, `pay` iki
/// motorun tur kayması payı (sn; en az bir tur aralığı).
pub fn compare(sid: &str, rows: &[ShadowRow], events: &[PyEvent], pay: f64) -> Value {
    let live: Vec<&ShadowRow> = rows
        .iter()
        .filter(|r| r.error.is_empty() && r.skipped.is_empty())
        .collect();
    let errors = rows.iter().filter(|r| !r.error.is_empty()).count();
    let skipped = rows.iter().filter(|r| !r.skipped.is_empty()).count();
    let (lo, hi) = match (
        live.iter().map(|r| r.at).reduce(f64::min),
        live.iter().map(|r| r.at).reduce(f64::max),
    ) {
        (Some(a), Some(b)) => (a, b),
        _ => {
            return json!({"sid": sid, "rows": rows.len(), "errors": errors, "skipped": skipped, "shadow_compared": 0,
                          "shadow_matched": 0, "python_compared": 0, "python_matched": 0, "shadow_only": [], "python_only": [], "classes": {}});
        }
    };
    let mut classes: BTreeMap<String, u64> = BTreeMap::new();
    let (mut sm, mut sc, mut pm, mut pc) = (0u64, 0u64, 0u64, 0u64);
    let mut shadow_only = Vec::new();
    for r in &live {
        let (act, dry) = row_sigs(r);
        let gaps = gaps_of(r);
        for (sig, is_dry) in act
            .iter()
            .map(|x| (x, false))
            .chain(dry.iter().map(|x| (x, true)))
        {
            sc += 1;
            let hit = events.iter().any(|e| {
                e.dry == is_dry
                    && &e.sig == sig
                    && e.ts >= r.at - DEDUP_SECONDS - pay
                    && e.ts <= r.at + pay
            });
            if hit {
                sm += 1;
            } else {
                let c = class_of(&gaps);
                *classes.entry(c.clone()).or_default() += 1;
                shadow_only.push(
                    json!({"at": r.at, "dry": is_dry, "kind": sig.0, "name": sig.1, "reason": sig.2,
                                        "class": c}),
                );
            }
        }
    }
    let mut python_only = Vec::new();
    for e in events
        .iter()
        .filter(|e| e.ts >= lo - pay && e.ts <= hi + pay)
    {
        let near: Vec<&&ShadowRow> = live
            .iter()
            .filter(|r| r.at >= e.ts - pay && r.at <= e.ts + DEDUP_SECONDS + pay)
            .collect();
        if near.is_empty() {
            continue; // gölge o aralıkta koşmadı: karşılaştırılamaz
        }
        pc += 1;
        let seen = near.iter().any(|r| {
            let (act, dry) = row_sigs(r);
            (if e.dry { dry } else { act }).contains(&e.sig)
        });
        if seen {
            pm += 1;
        } else {
            let mut gaps: Vec<String> = near.iter().flat_map(|r| gaps_of(r)).collect();
            gaps.sort();
            gaps.dedup();
            let c = class_of(&gaps);
            *classes.entry(c.clone()).or_default() += 1;
            python_only.push(json!({"ts": e.ts, "dry": e.dry, "kind": e.sig.0, "name": e.sig.1, "reason": e.sig.2,
                                    "class": c}));
        }
    }
    json!({"sid": sid, "rows": rows.len(), "errors": errors, "skipped": skipped,
           "shadow_compared": sc, "shadow_matched": sm, "python_compared": pc, "python_matched": pm, "shadow_only": shadow_only, "python_only": python_only, "classes": classes})
}
