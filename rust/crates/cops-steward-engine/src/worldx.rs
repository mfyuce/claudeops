//! `_tick_once_inner` dünya eklentileri (C8b dilim 3e), SALT OKUMA: `models.tsv` `# CLOSED` (`close.is_closed_in_models`) ve kota
//! bekçisinin SON kararı (`steward/quota.json`, Python `_QUOTA["decision"]` kalıcı aynası; bellekteki taze karar bir yoklama
//! kadar önde olabilir).
use cops_steward_core::types::{Config, World};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// `session._NAME_RE` = `^([a-z]+)\d*(?:_\d+)*$` taban adı; uymazsa ad olduğu gibi.
pub fn base_name(name: &str) -> &str {
    let letters = name.bytes().take_while(u8::is_ascii_lowercase).count();
    if letters == 0 {
        return name;
    }
    let rest = &name[letters..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let mut tail = &rest[digits..];
    while let Some(t) = tail.strip_prefix('_') {
        let d = t.bytes().take_while(u8::is_ascii_digit).count();
        if d == 0 {
            return name;
        }
        tail = &t[d..];
    }
    if tail.is_empty() {
        &name[..letters]
    } else {
        name
    }
}

fn first_field(line: &str) -> &str {
    let s = line.trim();
    if s.is_empty() {
        return "";
    }
    match s.split_once('\t') {
        Some((a, _)) => a.trim(),
        None => s.split_whitespace().next().unwrap_or("").trim(),
    }
}

/// py: close.is_closed_in_models (dosya yok/okunamayan = false)
pub fn closed_in_models(models_tsv: &Path, name: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(models_tsv) else {
        return false;
    };
    let base = base_name(name);
    let mut closed = false;
    for line in text.lines() {
        let s = line.trim_start();
        if let Some(rest) = s.strip_prefix('#') {
            if s.trim_end().ends_with("# CLOSED")
                && matches!(first_field(rest), f if f == base || f == name)
            {
                closed = true;
            }
        } else if matches!(first_field(line), f if f == base || f == name) {
            return false;
        }
    }
    closed
}

/// py: `world.closed` (yalnız yerel projeler)
pub fn closed_set<'a>(
    models_tsv: &Path,
    local_projects: impl Iterator<Item = &'a str>,
) -> BTreeSet<String> {
    local_projects
        .filter(|n| closed_in_models(models_tsv, n))
        .map(str::to_string)
        .collect()
}

/// py: `quota_blocking()` (kalıcı kayıt): son karar `drain`/`shutdown`/`stop`.
pub fn quota_blocking(quota_json: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(quota_json) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    matches!(
        v.pointer("/decision/action").and_then(Value::as_str),
        Some("drain" | "shutdown" | "stop")
    )
}

/// py: `quota_scoped(cfg)`: beyin ucli'deyse yalnız sayaçlı (claude) projeler tutulur.
pub fn quota_scoped(cfg: &Config) -> bool {
    cfg.brain_cli == "ucli"
}

/// py: `quota_held_projects`: başlatma CLI'ı sayaçlı (claude) olanlar; bilinmeyen = claude.
pub fn quota_held<'a>(
    names: impl Iterator<Item = &'a str>,
    cli_of: &dyn Fn(&str) -> String,
) -> BTreeSet<String> {
    names
        .filter(|n| cli_of(n) == "claude")
        .map(str::to_string)
        .collect()
}

/// Kota uygulaması: `(cfg', world')`. Python sırası: engelliyor + drain değil -> kapsamlıysa `quota_held`, değilse `drain=true`.
pub fn apply_quota(
    blocking: bool,
    mut cfg: Config,
    mut world: World,
    held: impl FnOnce() -> BTreeSet<String>,
) -> (Config, World) {
    if blocking && !cfg.drain {
        if quota_scoped(&cfg) {
            world.quota_held = held();
        } else {
            cfg.drain = true;
        }
    }
    (cfg, world)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_names() {
        assert_eq!(base_name("cops20261213_1"), "cops");
        assert_eq!(base_name("rsstew20261213_4"), "rsstew");
        assert_eq!(base_name("cops_x"), "cops_x");
        assert_eq!(base_name("A1"), "A1");
        assert_eq!(base_name("ab_"), "ab_");
    }

    #[test]
    fn closed_and_quota() {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("models.tsv");
        std::fs::write(
            &m,
            "alfa\tsonnet\n#beta\tsonnet\t# CLOSED\n#gamma\tx\n#alfa2\tx\t# CLOSED\nalfa2\ty\n",
        )
        .unwrap();
        assert!(!closed_in_models(&m, "alfa"));
        assert!(closed_in_models(&m, "beta20261201"));
        assert!(!closed_in_models(&m, "gamma"));
        assert!(!closed_in_models(&m, "alfa2"), "aktif satır kazanır");
        assert!(!closed_in_models(&d.path().join("yok"), "beta"));
        let q = d.path().join("quota.json");
        assert!(!quota_blocking(&q));
        std::fs::write(&q, r#"{"decision":{"action":"drain"}}"#).unwrap();
        assert!(quota_blocking(&q));
        std::fs::write(&q, r#"{"decision":{"action":"ok"}}"#).unwrap();
        assert!(!quota_blocking(&q));
        let (c, w) = apply_quota(true, Config::default(), World::default(), BTreeSet::new);
        assert!(c.drain && w.quota_held.is_empty());
        let cfg = Config {
            brain_cli: "ucli".into(),
            ..Config::default()
        };
        let (c, w) = apply_quota(true, cfg, World::default(), || ["p".to_string()].into());
        assert!(!c.drain && w.quota_held.contains("p"));
    }
}
