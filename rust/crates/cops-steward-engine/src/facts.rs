//! `LocalFacts` için altı SAF/dosya ilkeli (C8b dilim 3c); Python karşılıkları `web_steward.py` (`context_tokens_for`,
//! `owner_dialog_for`, `subagent_active_for` (a) kolu, `_ucli_idle_info`) ve `owner_dialog.py` (`owner_dialog_state`).
//! Hepsi SALT OKUMA; tmux/süreç açma yok.
use cops_steward_core::pyc;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// py: `context_tokens_for` okuma penceresi.
pub const CONTEXT_TAIL_BYTES: u64 = 262_144;

/// py: web_steward.context_tokens_for. `path` = transkript (sid yoksa çağıran `None` verir). Son asistan `usage`ının girdi +
/// cache okuma + cache yazma toplamı; yok/okunamayan = `None`.
pub fn context_tokens(path: &Path) -> Option<i64> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(CONTEXT_TAIL_BYTES)))
        .ok()?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).ok()?;
    context_tokens_from(&String::from_utf8_lossy(&raw))
}

pub fn context_tokens_from(tail: &str) -> Option<i64> {
    for line in pyc::splitlines(tail).into_iter().rev() {
        if !line.contains("\"usage\"") || !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(m) = o
            .get("message")
            .filter(|m| pyc::truthy(m))
            .and_then(Value::as_object)
        else {
            continue;
        };
        if m.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(u) = m
            .get("usage")
            .filter(|u| pyc::truthy(u))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let n = |k: &str| {
            u.get(k).map_or(Some(0), |v| {
                v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))
            })
        };
        // Python `int()` sayı olmayana istisna atar; çağıran onu yutup `None` görür
        return Some(
            n("input_tokens")? + n("cache_read_input_tokens")? + n("cache_creation_input_tokens")?,
        );
    }
    None
}

/// `owner_dialog._epoch`: ISO-8601 (`Z` = UTC; saat dilimsiz = yerel); bozuk = 0.
pub fn iso_epoch(v: &Value) -> f64 {
    let s = pyc::str_of(v).replace('Z', "+00:00");
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(&s) {
        return d.timestamp() as f64 + f64::from(d.timestamp_subsec_micros()) / 1e6;
    }
    use chrono::TimeZone;
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d"] {
        let nd = chrono::NaiveDateTime::parse_from_str(&s, fmt)
            .ok()
            .or_else(|| {
                chrono::NaiveDate::parse_from_str(&s, fmt)
                    .ok()
                    .and_then(|d| d.and_hms_opt(0, 0, 0))
            });
        if let Some(nd) = nd {
            if let Some(l) = chrono::Local.from_local_datetime(&nd).earliest() {
                return l.timestamp() as f64 + f64::from(l.timestamp_subsec_micros()) / 1e6;
            }
        }
    }
    0.0
}

const DIALOG_TOOLS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// py: owner_dialog.owner_dialog_state -> (diyalog açık, son kullanıcı girdisi epoch'u).
pub fn dialog_state<'a>(lines: impl IntoIterator<Item = &'a str>) -> (bool, f64) {
    let mut pending: std::collections::HashMap<String, String> = Default::default();
    let mut last = 0.0_f64;
    for ln in lines {
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(ln) else {
            continue;
        };
        let kind = o.get("type").and_then(Value::as_str);
        if !matches!(kind, Some("assistant" | "user"))
            || o.get("isSidechain").is_some_and(pyc::truthy)
        {
            continue;
        }
        let msg = o.get("message").and_then(Value::as_object);
        let blocks: &[Value] = msg
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice);
        if kind == Some("assistant") {
            let mid = msg
                .and_then(|m| m.get("id"))
                .filter(|v| pyc::truthy(v))
                .map(pyc::str_of)
                .unwrap_or_default();
            pending.retain(|_, m| *m == mid);
            for b in blocks.iter().filter_map(Value::as_object) {
                if b.get("type").and_then(Value::as_str) == Some("tool_use")
                    && b.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| DIALOG_TOOLS.contains(&n))
                {
                    if let Some(id) = b.get("id").filter(|v| pyc::truthy(v)) {
                        pending.insert(pyc::str_of(id), mid.clone());
                    }
                }
            }
            continue;
        }
        let ts = o.get("timestamp").map(iso_epoch).unwrap_or(0.0);
        for b in blocks.iter().filter_map(Value::as_object) {
            if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                let id = b
                    .get("tool_use_id")
                    .map(pyc::str_of)
                    .unwrap_or_else(|| "None".into());
                if pending.remove(&id).is_some() {
                    last = last.max(ts);
                }
            }
        }
        let human = o
            .get("origin")
            .and_then(Value::as_object)
            .and_then(|x| x.get("kind"))
            .and_then(Value::as_str)
            == Some("human");
        if human && !o.get("isMeta").is_some_and(pyc::truthy) {
            pending.clear();
            last = last.max(ts);
        }
    }
    (!pending.is_empty(), last)
}

/// py: owner_dialog_for'un "kullanıcı diyaloğu açık" kararı: transkript ya da süreç kaydı "input needed".
pub fn question_open(transcript_open: bool, waiting_for: &str) -> bool {
    transcript_open || waiting_for == "input needed"
}

/// py: subagent_active_for (a) kolu: `<transkript .jsonl'siz>/subagents/agent-*.jsonl` son `quiet` sn içinde yazıldı mı.
pub fn subagent_dir_active(jsonl_path: &str, now: f64, quiet: f64) -> bool {
    let Some(stem) = jsonl_path.strip_suffix(".jsonl") else {
        return false;
    };
    let Ok(rd) = std::fs::read_dir(Path::new(stem).join("subagents")) else {
        return false;
    };
    rd.filter_map(Result::ok).any(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.starts_with("agent-")
            && n.ends_with(".jsonl")
            && e.metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|d| now - d.as_secs_f64() < quiet)
    })
}

/// py: `_ucli_idle_info` idle_since: durum dosyası `activity == waiting_for_stdin` ve `last_activity_unix` sayı (bool değil).
pub fn ucli_idle_since(status: Option<&Value>) -> f64 {
    let Some(st) = status.and_then(Value::as_object) else {
        return 0.0;
    };
    match st.get("last_activity_unix") {
        Some(Value::Number(n))
            if st.get("activity").and_then(Value::as_str) == Some("waiting_for_stdin") =>
        {
            n.as_f64().unwrap_or(0.0)
        }
        _ => 0.0,
    }
}

/// py: `_ucli_idle_info` cache_ttl: argv'deki SONUNCU `--cache-ttl`; `5m`/`1h` değilse `fallback` (`ucli_cost.cache_ttl`).
pub fn ucli_cache_ttl(argv: &[String], fallback: &str) -> String {
    let mut ttl = String::new();
    for (i, a) in argv.iter().enumerate() {
        if a == "--cache-ttl" && i + 1 < argv.len() {
            ttl = argv[i + 1].clone();
        } else if let Some(v) = a.strip_prefix("--cache-ttl=") {
            ttl = v.to_string();
        }
    }
    if ttl == "5m" || ttl == "1h" {
        ttl
    } else {
        fallback.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_from_last_assistant_usage() {
        let t = concat!(
            r#"{"message":{"role":"assistant","usage":{"input_tokens":1,"cache_read_input_tokens":10,"cache_creation_input_tokens":100}}}"#,
            "\n",
            r#"{"message":{"role":"assistant","usage":{"input_tokens":5,"cache_read_input_tokens":20}}}"#,
            "\n",
            r#"{"type":"user","note":"usage assistant"}"#
        );
        assert_eq!(context_tokens_from(t), Some(25));
        assert_eq!(context_tokens_from("{}"), None);
    }

    #[test]
    fn dialog_state_tracks_last_answer_time() {
        let ask = r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","name":"AskUserQuestion","id":"t1"}]}}"#;
        let ans = r#"{"type":"user","timestamp":"2026-12-14T10:00:00Z","message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}"#;
        assert_eq!(dialog_state([ask]), (true, 0.0));
        let (open, last) = dialog_state([ask, ans]);
        assert!(!open);
        assert_eq!(last, 1_797_242_400.0);
        let human = r#"{"type":"user","origin":{"kind":"human"},"timestamp":"2026-12-14T10:00:01.5+00:00","message":{"content":"x"}}"#;
        assert_eq!(dialog_state([ask, human]), (false, 1_797_242_401.5));
    }

    #[test]
    fn ucli_and_subagents() {
        let st = serde_json::json!({"activity":"waiting_for_stdin","last_activity_unix":12.5});
        assert_eq!(ucli_idle_since(Some(&st)), 12.5);
        assert_eq!(
            ucli_idle_since(Some(
                &serde_json::json!({"activity":"x","last_activity_unix":1})
            )),
            0.0
        );
        assert_eq!(
            ucli_idle_since(Some(
                &serde_json::json!({"activity":"waiting_for_stdin","last_activity_unix":true})
            )),
            0.0
        );
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            ucli_cache_ttl(&a(&["--cache-ttl", "1h", "--cache-ttl=5m"]), "x"),
            "5m"
        );
        assert_eq!(ucli_cache_ttl(&a(&["--cache-ttl=9m"]), "5m"), "5m");
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("s1/subagents");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("agent-a.jsonl"), "x").unwrap();
        let p = d.path().join("s1.jsonl").to_string_lossy().into_owned();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        assert!(subagent_dir_active(&p, now, 90.0));
        assert!(!subagent_dir_active(&p, now + 1000.0, 90.0));
        assert!(!subagent_dir_active("/x/y.txt", now, 90.0));
    }
}
