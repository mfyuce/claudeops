//! `cops steward brain [status]` ve `steward summary [--date D] [--lang L]` (CLI-2 dilim E1; Python `commands/steward.py`
//! `cmd_api` brain `status` kolu ve `cmd_summary`). YALNIZ salt okunur: Rust hiçbir dosya/DB yazmaz, alt süreç başlatmaz
//! (süreç taraması salt okunur `/proc` okumasıdır).
//!
//! Python'a devir (argv aynen): `brain start|stop` (POST), `brain --port`, `-s/--steward`, `-h`,
//! kısaltmalar, `--opt=değer`, yinelenen seçenek, boş/katı `YYYY-MM-DD` olmayan ya da takvimde geçersiz `--date` (Python
//! hata metnini ve çıkış 1'i kendisi verir), `--lang` değeri `tr`/`en` dışı, `COPS_STEWARD`/`CLAUDEOPS_DB_URL` dolu,
//! `steward` ayar bloğunda dize olmayan `brain_*` alanı, bozuk/UTF-8 olmayan/BOM'lu/NaN'lı belge, `i64` dışı sayı, zorunlu
//! alanı eksik ya da türü uyuşmayan soru/fikir kaydı, günlükte gün satırı ayrıştırılamayan/17+ haneli sayılı kayıt,
//! gün kaydında Python'un `str()` biçimine güvenilemeyen alan türü (kesirli sayı, dizi, nesne), ayrıştırılamayan
//! `periodic_state.json`, 64 MiB üstü günlük, süreç taramasında kuşku (`list::delegate_reason`, agy aynası).

use cops_ep_steward::store;
use cops_procscan::{find_sessions, Config, CpuMode};
use cops_state::settings::Settings;
use cops_state::{Json, StateDocs};
use cops_steward_core::identity::{from_dict, FromDict};
use cops_steward_core::report;
use cops_steward_core::types::{Idea, Question};
use serde_json::Value;
use std::path::Path;

/// Günlük bundan büyükse Python'a.
const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;
/// `periodic_state.json` bundan büyükse Python'a.
const MAX_STATE_BYTES: u64 = 256 * 1024 * 1024;

/// `YYYY-MM-DD` (ASCII, 4 haneli yıl 1000..=9999, takvimde geçerli); değilse Python'a (hata metnini o verir).
pub fn strict_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let t = &s[r];
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())
            .flatten()
    };
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else {
        return false;
    };
    if !(1000..=9999).contains(&y) || !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    d <= days
}

/// `--date D` / `--lang L` (herhangi sırada, her biri en çok bir kez); değilse `None` (Python'a).
pub fn parse_summary(rest: &[&str]) -> Option<(Option<String>, Option<String>, bool)> {
    let (mut date, mut lang, mut save) = (None, None, false);
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == "--save" && !save {
            save = true;
            i += 1;
            continue;
        }
        let v = rest.get(i + 1)?;
        match rest[i] {
            "--date" if date.is_none() && strict_date(v) => date = Some((*v).to_string()),
            "--lang" if lang.is_none() && matches!(*v, "tr" | "en") => {
                lang = Some((*v).to_string());
            }
            _ => return None,
        }
        i += 2;
    }
    Some((date, lang, save))
}

/// `steward` bloğunda `key` yok ya da dize mi (Python `str(val).strip()` ile Rust ayarı aynı çıksın).
pub(crate) fn plain_string(settings: &Settings, sid: &str, key: &str) -> bool {
    let ok = |b: Option<&Json>| match b {
        Some(Json::Object(m)) => matches!(m.get(key), None | Some(Json::Str(_))),
        _ => true,
    };
    // `default`: `steward` bloğu; özel kimlik: kimliğin kendi bloğu (+ makine geneli anahtarlar `steward`tan): ikisi de denetlenir
    ok(settings.get("steward"))
        && (sid == "default" || ok(settings.get("stewards").and_then(|s| s.get(sid))))
}

/// `_sflag(sid)`.
pub(crate) fn sflag(sid: &str) -> String {
    if sid == "default" {
        String::new()
    } else {
        format!(" -s {sid}")
    }
}

/// `brain` (status) satırı. `running`: `_project_running(brain_adı)`; `None` = Python'a.
pub fn brain_status(
    settings: &Settings,
    sid: &str,
    running: &dyn Fn(&str) -> Option<bool>,
) -> Option<String> {
    for k in ["brain_name", "brain_cli", "brain_model", "brain_effort"] {
        if !plain_string(settings, sid, k) {
            return None;
        }
    }
    let cfg = settings.steward_config(sid).ok()?;
    let name = cfg.str_of("brain_name");
    let up = running(name)?;
    let model = match cfg.str_of("brain_model") {
        "" => "varsayılan",
        m => m,
    };
    Some(format!(
        "beyin {name}: {}  ({} {model} {}); başlatmak için: py/cops steward{} brain start\n",
        if up {
            "çalışıyor"
        } else {
            "çalışmıyor"
        },
        cfg.str_of("brain_cli"),
        cfg.str_of("brain_effort"),
        sflag(sid),
    ))
}

/// `_project_running(name)` gerçek süreç taramasıyla (`find_sessions(measure_cpu=False)`); kuşkuda `None`.
pub fn running_in(cfg: &Config, name: &str) -> Option<bool> {
    let docs = StateDocs::new(cops_state::StateDir::at(cfg.agy_sids.parent()?));
    if crate::list::agy_mirror_reason(&docs, &cfg.agy_sids).is_some() {
        return None;
    }
    let scan = find_sessions(cfg, CpuMode::Skip);
    if crate::list::delegate_reason(&scan).is_some() {
        return None;
    }
    Some(scan.sessions.iter().any(|s| s.name == name))
}

/// serde_json değeri (cops_state `Json` -> `serde_json::Value`, sayılar `i64`/`f64` aralığında: çağıran `unsafe_number`ı eler).
pub(crate) fn to_value(j: &Json) -> Option<Value> {
    serde_json::from_str(&j.to_compact()).ok()
}

/// Soru/fikir listesi: kök dizi değilse boş; kimliği doğru-benzeri olmayan ya da nesne olmayan öğe atlanır; zorunlu alan
/// eksik/tür uyuşmuyorsa `None`.
pub(crate) fn records<T: FromDict>(docs: &StateDocs, sid: &str, file: &str) -> Option<Vec<T>> {
    let path = store::root(docs, sid).join(file);
    let doc = store::load(docs, &path)?;
    if doc.as_ref().is_some_and(store::unsafe_number) {
        return None;
    }
    let Some(Json::Array(rows)) = doc else {
        return Some(vec![]);
    };
    let mut out = Vec::new();
    for r in &rows {
        let Json::Object(m) = r else { continue };
        if !m.get("id").is_some_and(Json::truthy) {
            continue;
        }
        let Value::Object(v) = to_value(r)? else {
            return None;
        };
        out.push(from_dict::<T>(&v).ok()?);
    }
    Some(out)
}

/// `load_questions`.
pub(crate) fn questions(docs: &StateDocs, sid: &str) -> Option<Vec<Question>> {
    let qs = records::<Question>(docs, sid, "questions.json")?;
    Some(
        qs.into_iter()
            .map(cops_steward_core::questions::own_source)
            .collect(),
    )
}

/// Gün kayıtlarında `str()` biçimine güvenilen türler: dize, tam sayı, bool, null.
fn plain_scalar(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(_) | Value::String(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn day_entry_safe(e: &Value) -> bool {
    const SHOWN: [&str; 12] = [
        "name", "id", "project", "mode", "reason", "kind", "question", "answer", "trigger",
        "event", "ts", "error",
    ];
    let Some(o) = e.as_object() else { return true };
    if !SHOWN.iter().all(|k| o.get(*k).is_none_or(plain_scalar)) {
        return false;
    }
    if !["n", "manual", "errors"].iter().all(|k| {
        o.get(*k)
            .is_none_or(|v| v.is_null() || v.as_i64().is_some())
    }) {
        return false;
    }
    match o.get("files") {
        Some(Value::Array(a)) => a.iter().all(Value::is_string),
        _ => true,
    }
}

/// `log.jsonl` o günün kayıtları; Python'dan farklı çıkabilecek her durumda `None`.
fn day_entries(bytes: &[u8], date: &str) -> Option<Vec<Value>> {
    let needle = format!("\"ts\": \"{date}");
    for ln in bytes
        .split(|b| matches!(b, b'\n' | b'\r'))
        .filter_map(|l| std::str::from_utf8(l).ok())
    {
        if !ln.contains(&needle) {
            continue;
        }
        // Python'un okuyup Rust'ın okuyamayacağı satır (NaN, yalnız vekil kaçışı, kapsam dışı sayı) ya da 17+ haneli sayı
        let mut run = 0;
        for c in ln.bytes() {
            run = if c.is_ascii_digit() { run + 1 } else { 0 };
            if run >= 17 {
                return None;
            }
        }
        serde_json::from_str::<Value>(ln).ok()?;
    }
    let entries = report::log_entries_for_date(bytes, date);
    entries.iter().all(day_entry_safe).then_some(entries)
}

/// `periodic.orphan_summary()` -> `{servers, procs}` (`load_state`: yok/okunamaz/UTF-8 değil = `{}`; ayrıştırılamayan
/// içerik Python'un kararı: `None`).
fn orphans(state_dir: &Path) -> Option<Value> {
    let path = state_dir.join("periodic_state.json");
    let mut counts = (0_usize, 0_usize);
    let read = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() > MAX_STATE_BYTES => return None,
        _ => std::fs::read(&path),
    };
    if let Ok(bytes) = read {
        if let Ok(text) = String::from_utf8(bytes) {
            let Json::Object(root) = Json::parse(&text).ok()? else {
                return Some(serde_json::json!({"servers": 0, "procs": 0}));
            };
            let dict = |v: Option<&Json>| match v {
                Some(Json::Object(m)) => Some(m.clone()),
                _ => None,
            };
            let len = |v: Option<&Json>| match v {
                Some(Json::Array(a)) => a.len(),
                _ => 0,
            };
            let st = dict(root.get("orphan_watch")).unwrap_or_default();
            let detail = dict(st.get("detail")).unwrap_or_default();
            let sockets = dict(detail.get("sockets")).unwrap_or_default();
            counts = (len(sockets.get("orphans")), len(detail.get("procs")));
        }
    }
    Some(serde_json::json!({"servers": counts.0, "procs": counts.1}))
}

/// `--save`: `sw.write_daily(date, text, sid)` (`steward/[stewards/<sid>/]daily/<tarih>.md`, `atomic_write_text`, izin
/// umask/var olan dosya); dönen `→ yol` satırı. Yazılamazsa `None` (Python kendi hata çıktısını verir).
pub fn save_daily(docs: &StateDocs, sid: &str, date: &str, text: &str) -> Option<String> {
    let path = store::root(docs, sid)
        .join("daily")
        .join(format!("{date}.md"));
    cops_state::fsutil::atomic_write_text(&path, text, None).ok()?;
    Some(format!("\n→ {}\n", path.display()))
}

/// `summary_text(date, lang, sid)` çıktısı (`print(text, end="")`).
pub fn summary(
    docs: &StateDocs,
    settings: &Settings,
    sid: &str,
    date: &str,
    lang: Option<&str>,
) -> Option<String> {
    let cfg = settings.steward_config(sid).ok()?;
    let lang = lang.unwrap_or_else(|| cfg.str_of("lang")).to_string();
    let root = store::root(docs, sid);

    let state_doc = store::load(docs, &root.join("state.json"))?;
    if state_doc.as_ref().is_some_and(store::unsafe_number) {
        return None;
    }
    let state = match state_doc {
        Some(j @ Json::Object(_)) => match to_value(&j)? {
            Value::Object(m) => m,
            _ => return None,
        },
        _ => serde_json::Map::new(),
    };
    let questions = questions(docs, sid)?;
    let ideas = records::<Idea>(docs, sid, "ideas.json")?;

    let log = root.join("log.jsonl");
    let bytes = match std::fs::metadata(&log) {
        Ok(m) if m.is_file() && m.len() > MAX_LOG_BYTES => return None,
        Ok(m) if m.is_file() => std::fs::read(&log).unwrap_or_default(),
        _ => Vec::new(),
    };
    let entries = day_entries(&bytes, date)?;
    let orph = orphans(docs.dir().root())?;
    Some(report::summary_text(
        date,
        &lang,
        &state,
        &questions,
        &ideas,
        &entries,
        Some(&orph),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_dates() {
        for ok in ["2026-12-12", "2024-02-29", "1000-01-01", "9999-12-31"] {
            assert!(strict_date(ok), "{ok}");
        }
        for bad in [
            "",
            "2026-1-5",
            "2026-12-1",
            "2026-13-01",
            "2026-00-10",
            "2026-02-29",
            "2026-04-31",
            "0999-01-01",
            "2026/12/12",
            "2026-12-12 ",
            " 2026-12-12",
            "٢٠٢٦-١٢-١٢",
            "2026-12-123",
            "+026-12-12",
        ] {
            assert!(!strict_date(bad), "{bad:?}");
        }
    }

    #[test]
    fn summary_args() {
        let p = |a: &[&str]| parse_summary(a);
        assert_eq!(p(&[]), Some((None, None, false)));
        assert_eq!(p(&["--save"]), Some((None, None, true)));
        assert_eq!(
            p(&["--date", "2026-12-12", "--save"]),
            Some((Some("2026-12-12".into()), None, true))
        );
        assert_eq!(
            p(&["--date", "2026-12-12"]),
            Some((Some("2026-12-12".into()), None, false))
        );
        assert_eq!(
            p(&["--lang", "en", "--date", "2026-12-12"]),
            Some((Some("2026-12-12".into()), Some("en".into()), false))
        );
        for bad in [
            &["--date"][..],
            &["--date", "x"],
            &["--date", "2026-12-12", "--date", "2026-12-11"],
            &["--lang", "fr"],
            &["--lang=en"],
            &["--save", "--save"],
            &["--dat", "2026-12-12"],
            &["--date", "2026-12-12", "extra"],
        ] {
            assert_eq!(p(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn day_entry_guards() {
        let e = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert!(day_entry_safe(&e(r#"{"name":"a","n":3}"#)));
        assert!(!day_entry_safe(&e(r#"{"name":1.5}"#)));
        assert!(!day_entry_safe(&e(r#"{"reason":["x"]}"#)));
        assert!(!day_entry_safe(&e(r#"{"n":2.5}"#)));
        assert!(!day_entry_safe(&e(r#"{"files":[1]}"#)));
    }
}
