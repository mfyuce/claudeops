//! `cops steward quota mode|limit|shutdown|final|poll|budget|day ...` (CLI-2 B sınıfı, YAZAR; Python `commands/steward.py`
//! `cmd_quota` yazan kolları). Yama `settings.save_settings({"steward_quota": {...}})` ile AYNI birleştirmeyle yazılır
//! (`cops_ep_settings::merge::apply`, `POST /api/settings` kodu); ardından Python gibi `✓ kaydedildi ...` + `quota status`
//! çıktısı. Kesin bilinmeyen her biçim (geçersiz mod/gün/sayı, `--confirm`, boşluklu değer, `check`/`poll` kullanım okuması)
//! Python'a devreder: hata metni ve çıkış kodu onun. Gerçek kota bekçisi ayarına yalnız çağıran dizin yazılır
//! (`CLAUDEOPS_DIR`); testler geçici dizin kullanır.

use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::quota::{enable_needs_confirm, DAYS, MODES};

/// Ayrıştırılmış yazma isteği: `mode` ise (açma onayı denetimi için) yeni mod; `patch` = `steward_quota` alan -> değer.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct QuotaWrite {
    pub mode: Option<String>,
    pub patch: Vec<(String, String)>,
}

/// `12`, `95.5` (en çok 6+6 hane, işaret/üs/boşluk yok): Python `float()` ile kesin aynı yorumlanan biçim.
fn simple_number(s: &str) -> bool {
    let (a, b) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
    let ok = |t: &str, max: usize| {
        !t.is_empty() && t.len() <= max && t.bytes().all(|c| c.is_ascii_digit())
    };
    ok(a, 6) && b.is_none_or(|b| ok(b, 6))
}

/// `quota` SONRASI argümanlar; `None` = Python'a.
pub fn parse(rest: &[&str]) -> Option<QuotaWrite> {
    let (act, args) = rest.split_first()?;
    let field = match *act {
        "limit" => "manual_limit",
        "shutdown" => "shutdown_limit",
        "final" => "final_limit",
        "poll" => "poll_minutes",
        "budget" => "budget_pct",
        "mode" => {
            let [m] = args else { return None };
            return MODES.contains(m).then(|| QuotaWrite {
                mode: Some((*m).to_string()),
                patch: vec![("mode".into(), (*m).to_string())],
            });
        }
        "day" => {
            if args.is_empty() {
                return None;
            }
            let mut patch: Vec<(String, String)> = Vec::new();
            for a in args {
                let (k, v) = a.split_once('=')?;
                if !DAYS.contains(&k) || !(v.is_empty() || simple_number(v)) {
                    return None;
                }
                patch.push((format!("day_{k}"), v.to_string()));
            }
            return Some(QuotaWrite { mode: None, patch });
        }
        _ => return None,
    };
    let [v] = args else { return None };
    simple_number(v).then(|| QuotaWrite {
        mode: None,
        patch: vec![(field.to_string(), (*v).to_string())],
    })
}

/// Yazımı yap; başarıda `✓ kaydedildi ...\n` + `quota status` metni. `None` = Python'a (hiçbir şey yazılmadıysa güvenli;
/// yazım olduysa ama çıktı kurulamadıysa Python aynı yamayı idempotent yeniden yazar).
pub fn run(claudeops_dir: &str, w: &QuotaWrite, now: f64) -> Option<String> {
    let dir = StateDir::at(claudeops_dir);
    let ro = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    let settings = cops_ep_steward::store::settings(&ro)?;
    if let Some(m) = &w.mode {
        let cur = match settings.get("steward_quota") {
            None => serde_json::Map::new(),
            Some(j) if !j.truthy() => serde_json::Map::new(),
            Some(j @ Json::Object(_)) => match serde_json::from_str(&j.to_compact()).ok()? {
                serde_json::Value::Object(m) => m,
                _ => return None,
            },
            Some(_) => return None,
        };
        if enable_needs_confirm(&cur, m) {
            return None; // onay gerekir: Python hata metnini verir
        }
    }
    let mut blk = cops_state::Map::new();
    for (k, v) in &w.patch {
        blk.insert(k.clone(), Json::Str(v.clone()));
    }
    let mut body = cops_state::Map::new();
    body.insert("steward_quota".into(), Json::Object(blk));
    let body = Json::Object(body).to_compact();
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    match cops_ep_settings::merge::apply(
        &docs,
        &dir,
        cops_ep_settings::merge::SETTINGS_PATH,
        body.as_bytes(),
    ) {
        cops_ep_settings::merge::Outcome::Reply(_) => {}
        cops_ep_settings::merge::Outcome::Pass => return None,
    }
    let after = cops_ep_steward::store::settings(&ro)?;
    let status = crate::steward_cmd_b::quota_status(&ro, &after, now)?;
    Some(format!(
        "✓ kaydedildi (servis bir sonraki tick'te okur)\n{status}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_forms() {
        let p = |a: &[&str]| parse(a);
        assert_eq!(
            p(&["limit", "80"]).unwrap().patch,
            [("manual_limit".into(), "80".into())]
        );
        assert_eq!(p(&["final", "93.5"]).unwrap().patch[0].0, "final_limit");
        assert_eq!(p(&["mode", "auto"]).unwrap().mode.as_deref(), Some("auto"));
        let d = p(&["day", "mon=80", "tue="]).unwrap();
        assert_eq!(
            d.patch,
            [
                ("day_mon".into(), "80".into()),
                ("day_tue".into(), String::new())
            ]
        );
        for bad in [
            &[][..],
            &["limit"],
            &["limit", ""],
            &["limit", "-1"],
            &["limit", "1e3"],
            &["limit", "nan"],
            &["limit", " 5"],
            &["limit", "1", "2"],
            &["limit", ".5"],
            &["limit", "5."],
            &["mode", "x"],
            &["mode", "auto", "--confirm"],
            &["day"],
            &["day", "xyz=1"],
            &["day", "mon"],
            &["day", "mon=a"],
            &["poll", "1_0"],
            &["check"],
            &["status"],
        ] {
            assert!(p(bad).is_none(), "{bad:?}");
        }
    }
}
