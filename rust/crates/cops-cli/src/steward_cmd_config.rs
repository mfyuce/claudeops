//! `cops steward [-s SID] config KEY [VALUE]` (CLI-2 B sınıfı; Python `commands/steward.py` `cmd_config`).
//! Okuma kipi (VALUE yok) yalnız `steward_config(sid)`i yazdırır. Yazma kipi Rust'tadır (`cops_ep_settings::merge::apply`):
//! `default` için `{"steward": {KEY: VALUE}}`, kimlik için `{"stewards": {SID: {KEY: VALUE}}}` yamasını
//! `save_settings` ile aynı birleştirmeyle yazar, ardından `config` denetim olayını günlüğe ekler (`_audit_cli`).
//! Python `repr`ine güvenilemeyen değer (kesirli sayı sınır dışı, ASCII dışı/denetim karakterli dize, büyük tam sayı),
//! baştaki `-` içeren argüman, `COPS_STEWARD`/db kipi Python'a devredilir (hata metni ve çıkış kodu onun).

use cops_state::steward_settings::{defaults, MACHINE_KEYS};
use cops_state::{Json, StateDir, StateDocs};

const MODES: [&str; 2] = ["observe", "act"];

/// `repr(değer)` (Python); güvenilemeyen biçimde `None`.
pub fn py_repr(v: &Json) -> Option<String> {
    match v {
        Json::Bool(true) => Some("True".into()),
        Json::Bool(false) => Some("False".into()),
        Json::Int(i) => Some(i.to_string()),
        Json::Float(f) if f.is_finite() && (*f == 0.0 || (1e-4..1e15).contains(&f.abs())) => {
            Some(format!("{f:?}"))
        }
        Json::Str(s) => {
            if !s.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                return None;
            }
            let q = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(q);
            for c in s.chars() {
                if c == '\\' || c == q {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push(q);
            Some(out)
        }
        _ => None,
    }
}

fn label(sid: &str) -> String {
    if sid == "default" {
        "steward".into()
    } else {
        format!("stewards.{sid}")
    }
}

/// Python `str.isdigit()` ile kesin aynı olan ASCII alt kümesi (başka rakam sınıfı: devir).
fn ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `None` = Python'a. `(stdout, çıkış kodu)`.
pub fn run(
    claudeops_dir: &str,
    sid: &str,
    field: &str,
    value: Option<&str>,
    now: f64,
) -> Option<(String, i32)> {
    if field.starts_with('-') || value.is_some_and(|v| v.starts_with('-')) {
        return None; // argparse seçenek/negatif sayı yorumu
    }
    let ro = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    let settings = cops_ep_steward::store::settings(&ro)?;
    if let Some(v) = value {
        let err = |m: &str| Some((format!("{m}\n"), 1));
        if field == "mode" && !MODES.contains(&v) {
            return err("hata: mode observe | act olmalı");
        }
        if field == "ask_gate" && !["off", "shadow", "on"].contains(&v) {
            return err("hata: ask_gate off | shadow | on olmalı");
        }
        if field == "summary_hour" {
            if !v.is_ascii() {
                return None; // `str.isdigit()` Unicode rakamları: `int()` çökebilir
            }
            let ok = ascii_digits(v)
                && v.trim_start_matches('0').len() <= 2
                && v.parse::<u32>().is_ok_and(|n| n <= 23);
            if !ok {
                return err("hata: summary_hour 0-23 arası bir saat olmalı");
            }
        }
    }
    let hidden = |f: &str| {
        f == "history_warn_at"
            || f == "role"
            || (sid != "default" && (f == "sid" || f == "brain_name"))
    };
    if !defaults().contains_key(field) || hidden(field) {
        let names: Vec<&str> = defaults()
            .keys()
            .map(String::as_str)
            .filter(|f| !hidden(f))
            .collect();
        return Some((
            format!("bilinmeyen alan; geçerli: {}\n", names.join(", ")),
            1,
        ));
    }
    let cfg0 = settings.steward_config(sid).ok()?;
    let Some(value) = value else {
        let r = py_repr(cfg0.get(field)?)?;
        return Some((format!("{}.{field} = {r}\n", label(sid)), 0));
    };
    if sid != "default" && MACHINE_KEYS.contains(&field) {
        return Some((
            format!(
                "uyarı: '{field}' MAKİNE GENELİ bir anahtar: stewards.{sid} içinde yok sayılır, YAZILMADI. Makine geneli değer için: py/cops steward config {field} {value}  (default bloğu)\n"
            ),
            1,
        ));
    }
    // yazmadan ÖNCE: sonuç değerin Python `repr`i güvenilir kurulacak (yazım sonrası vazgeçilemez)
    let simple = |v: &str| {
        let (a, b) = v.split_once('.').map_or((v, None), |(a, b)| (a, Some(b)));
        let ok = |t: &str, n: usize| {
            !t.is_empty() && t.len() <= n && t.bytes().all(|c| c.is_ascii_digit())
        };
        ok(a, 9) && b.is_none_or(|b| ok(b, 6))
    };
    let safe = match defaults().get(field)? {
        Json::Str(_) => value.bytes().all(|b| (0x20..0x7f).contains(&b)),
        Json::Int(_) | Json::Float(_) => {
            value.is_empty()
                || (simple(value) && value.parse::<f64>().is_ok_and(|f| f == 0.0 || f >= 1e-4))
        }
        _ => true,
    };
    if !safe {
        return None;
    }
    let old_json = cfg0.get(field)?.clone();
    let mut blk = cops_state::Map::new();
    blk.insert(field.to_string(), Json::Str(value.to_string()));
    let mut body = cops_state::Map::new();
    if sid == "default" {
        body.insert("steward".into(), Json::Object(blk));
    } else {
        let mut per = cops_state::Map::new();
        per.insert(sid.to_string(), Json::Object(blk));
        body.insert("stewards".into(), Json::Object(per));
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    match cops_ep_settings::merge::apply(
        &docs,
        &StateDir::at(claudeops_dir),
        cops_ep_settings::merge::SETTINGS_PATH,
        Json::Object(body).to_compact().as_bytes(),
    ) {
        cops_ep_settings::merge::Outcome::Reply(_) => {}
        cops_ep_settings::merge::Outcome::Pass => return None,
    }
    let after = cops_ep_steward::store::settings(&ro)?
        .steward_config(sid)
        .ok()?;
    let new_json = after.get(field)?.clone();
    let new = py_repr(&new_json)?;
    if field == "enabled" && !new_json.truthy() {
        crate::steward_cmd_toggle::mark_human_off(&docs, sid, now);
    }
    // `_audit_cli`: caller/cwd/ppid + key/old/value (best-effort)
    if let Ok(cwd) = std::env::current_dir() {
        let root = cops_ep_steward::store::root(&docs, sid);
        let stamp = cops_steward_core::pyc::localtime(now)
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string();
        let caller = std::env::var("COPS_NAME").unwrap_or_default();
        #[allow(unsafe_code)]
        let ppid = i64::from(unsafe { libc::getppid() });
        cops_ep_steward::logwrite::log_event(
            &docs,
            &root,
            "config",
            vec![
                ("source", Json::from("cli")),
                ("caller", Json::Str(caller)),
                ("cwd", Json::Str(cwd.to_string_lossy().into_owned())),
                ("ppid", Json::Int(ppid)),
                ("key", Json::from(field)),
                ("old", old_json),
                ("value", new_json),
            ],
            &stamp,
            now,
        );
    }
    Some((format!("✓ {}.{field} = {new}\n", label(sid)), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprs() {
        assert_eq!(py_repr(&Json::Bool(true)).unwrap(), "True");
        assert_eq!(py_repr(&Json::Int(-3)).unwrap(), "-3");
        assert_eq!(py_repr(&Json::Float(0.9)).unwrap(), "0.9");
        assert_eq!(py_repr(&Json::Float(2.0)).unwrap(), "2.0");
        assert!(py_repr(&Json::Float(1e-7)).is_none());
        assert_eq!(py_repr(&Json::from("a")).unwrap(), "'a'");
        assert_eq!(py_repr(&Json::from("it's")).unwrap(), "\"it's\"");
        assert_eq!(py_repr(&Json::from("a'b\"c")).unwrap(), "'a\\'b\"c'");
        assert_eq!(py_repr(&Json::from("a\\b")).unwrap(), "'a\\\\b'");
        assert!(py_repr(&Json::from("ş")).is_none());
        assert!(py_repr(&Json::from("a\nb")).is_none());
    }
}
