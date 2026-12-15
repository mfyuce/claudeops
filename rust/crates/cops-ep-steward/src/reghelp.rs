//! G9 (docs/rs-stew.md) kayıt/proje yönetimi yardımcılarının SAF kısmı (`commands/web_steward.py`):
//! `_resource_blocked`, `_normalize_review_slots`, `_normalize_model_list`, `_prefix_warning`.
//! Yazım/dış dünya yok; çağıran (G7 `register`/`config`) bağlar. Python'un farklı davranabileceği girdide `None` (= Python'a).
//! `note_conflicts` (`_note_conflicts`, günlük/tanı yazımı çağırana bırakılır) ve `project_running_anywhere`
//! (`_project_running_anywhere`, süreç taraması + uzak önbellek `RunningIo` portu arkasında) da burada.
//! KALAN G9: `_register_remote` (uzak roster, sahiplik, `upsert_project`): rs/stew G7b `register` ile birlikte.

use regex::Regex;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

const SECRET_DIRS: [&str; 15] = [
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".docker",
    ".config/gh",
    ".config/glab-cli",
    ".netrc",
    ".pgpass",
    ".claude",
    ".codex",
    ".copilot",
    ".gemini",
    ".local/share/keyrings",
    ".password-store",
];

/// Python `_SECRET_NAME_RE` (`re.I`); `$` Python'da sondaki `\n`den önce de eşleşir: `\n?\z`.
fn secret_name() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"(?i)(^\.env(\..*)?\n?\z|\.(pem|key|p12|pfx|kdbx|keystore|jks)\n?\z|^id_(rsa|dsa|ecdsa|ed25519)|credential|secret|token|passw|api[_-]?key|\.credentials\.json\n?\z)",
        )
        .expect("regex")
    })
}

/// `os.path.normpath` (Python): `//` başı korunur (tam iki), `.` ve `..` katlanır.
fn normpath(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let slashes = if p.starts_with("//") && !p.starts_with("///") {
        2
    } else {
        usize::from(p.starts_with('/'))
    };
    let mut out: Vec<&str> = Vec::new();
    for c in p.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".." || (slashes == 0 && out.is_empty()) || out.last().is_some_and(|l| *l == "..") {
            out.push(c);
        } else if !out.is_empty() {
            out.pop();
        }
    }
    let body = out.join("/");
    let r = format!("{}{}", "/".repeat(slashes), body);
    if r.is_empty() {
        ".".into()
    } else {
        r
    }
}

/// `os.path.abspath`.
fn abspath(p: &str, cwd: &Path) -> String {
    if p.starts_with('/') {
        normpath(p)
    } else {
        normpath(&format!("{}/{}", cwd.to_string_lossy(), p))
    }
}

/// `os.path.realpath` (katı değil): var olan en uzun önek çözülür, kalan normalleşir.
fn realpath(p: &str, cwd: &Path) -> Option<String> {
    let abs = abspath(p, cwd);
    let mut base = PathBuf::from(&abs);
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match std::fs::canonicalize(&base) {
            Ok(c) => {
                let mut out = c;
                for r in rest.iter().rev() {
                    out.push(r);
                }
                return Some(normpath(out.to_str()?));
            }
            Err(_) => {
                let name = base.file_name()?.to_os_string();
                if base.components().all(|c| matches!(c, Component::RootDir)) {
                    return Some(abs);
                }
                rest.push(name);
                if !base.pop() {
                    return Some(abs);
                }
            }
        }
    }
}

/// `os.path.relpath(cand, home)` yalnız `cand == home` ya da `home/` altında çağrılır: bağıl yol ya da `.`.
fn rel_under(cand: &str, home: &str) -> Option<String> {
    if cand == home {
        return Some(".".into());
    }
    cand.strip_prefix(&format!("{home}/")).map(str::to_string)
}

/// `_resource_blocked(src)`. `home` = `realpath(expanduser("~"))`, `cwd` = süreç dizini. `None` = Python'a (UTF-8 dışı yol).
pub fn resource_blocked(src: &str, home: &str, cwd: &Path) -> Option<bool> {
    let mut cands = vec![abspath(src, cwd), realpath(src, cwd)?];
    cands.dedup();
    for cand in &cands {
        let base = cand.rsplit('/').next().unwrap_or("");
        if secret_name().is_match(base) {
            return Some(true);
        }
        if let Some(rel) = rel_under(cand, home) {
            if !rel.starts_with("..") {
                for d in SECRET_DIRS {
                    if rel == d || rel.starts_with(&format!("{d}/")) {
                        return Some(true);
                    }
                }
            }
        }
    }
    Some(false)
}

const REVIEW_MODES: [&str; 6] = ["agy", "evren", "claude", "codex", "copilot", "anthropic"];

/// `_normalize_review_slots(value)`: `Some(Some(metin))` kanonik, `Some(None)` bozuk (Python `None`), `None` = Python'a
/// (ASCII dışı: `lower()`/`isdigit()` Unicode davranışı).
pub fn normalize_review_slots(value: &str) -> Option<Option<String>> {
    if !value.is_ascii() {
        return None;
    }
    let t: String = value
        .trim_matches(|c: char| {
            c.is_ascii_whitespace() || c == '\x0b' || ('\x1c'..='\x1f').contains(&c)
        })
        .to_ascii_lowercase()
        .replace(' ', "");
    if t.is_empty() || t == "off" {
        return Some(Some(t));
    }
    let mut out = Vec::new();
    for part in t.split(',') {
        let Some((k, v)) = part.split_once('=') else {
            return Some(None);
        };
        if !REVIEW_MODES.contains(&k) || v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
            return Some(None);
        }
        let Ok(n) = v.parse::<u64>() else {
            return Some(None);
        };
        if n > 10 {
            return Some(None);
        }
        out.push(format!("{k}={n}"));
    }
    Some(Some(out.join(",")))
}

fn model_list_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z0-9_.:/@\[\]-]{1,120}\n?\z").expect("regex"))
}

/// `_normalize_model_list(value)`: aynı sözleşme (`Some(None)` = Python `None`; ASCII dışı = Python'a).
pub fn normalize_model_list(value: &str) -> Option<Option<String>> {
    if !value.is_ascii() {
        return None;
    }
    let ws = |c: char| c.is_ascii_whitespace() || c == '\x0b' || ('\x1c'..='\x1f').contains(&c);
    let items: Vec<&str> = value
        .split(',')
        .map(|x| x.trim_matches(ws))
        .filter(|x| !x.is_empty())
        .collect();
    if items.len() > 40 || items.iter().any(|x| !model_list_re().is_match(x)) {
        return Some(None);
    }
    let mut seen: Vec<&str> = Vec::new();
    for i in items {
        if !seen.contains(&i) {
            seen.push(i);
        }
    }
    Some(Some(seen.join(",")))
}

/// `_prefix_warning(name, sid, index)`: `owners` = `index["owners"]` (proje -> kimlik). Boş = uyarı yok.
pub fn prefix_warning(name: &str, sid: &str, owners: &[(String, String)]) -> String {
    let mut hits: Vec<String> = owners
        .iter()
        .filter(|(p, s)| {
            s != sid && p != name && (p.starts_with(name) || name.starts_with(p.as_str()))
        })
        .map(|(p, s)| format!("{p} ({s})"))
        .collect();
    if hits.is_empty() {
        return String::new();
    }
    hits.sort();
    format!(
        "name shares a prefix with project(s) of other stewards: {}; sessions resolve to the longest matching project name across all stewards",
        hits.join(", ")
    )
}

// ── sahiplik çakışması notu ──────────────────────────────────────────────────────────────────────────────────────────

/// `_note_conflicts` sonucu: `mine` = `ctx.conflicts` (sıralı), `events` = bugün yazılacak `ownership_conflict` olayları
/// (`sw.log_event` + `diag_log("steward_ownership_conflict")` çağırana ait).
#[derive(Debug, PartialEq, Eq, Default)]
pub struct ConflictNote {
    pub mine: Vec<String>,
    pub events: Vec<ConflictEvent>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ConflictEvent {
    pub name: String,
    pub stewards: Vec<String>,
}

/// py: `_note_conflicts(ctx, index, own_names, now)`. `conflicts` = `index["conflicts"]` (ad -> kimlikler), `day` = çağıranın
/// yerel saatle `%Y-%m-%d` hesabı, `logged` = `ctx.conflict_logged` (günde bir olay için güncellenir).
pub fn note_conflicts(
    conflicts: &[(String, Vec<String>)],
    own_names: &std::collections::BTreeSet<String>,
    day: &str,
    logged: &mut std::collections::BTreeMap<String, String>,
) -> ConflictNote {
    let find = |n: &str| conflicts.iter().rev().find(|(k, _)| k == n).map(|(_, v)| v);
    let mine: Vec<String> = own_names
        .iter()
        .filter(|n| find(n).is_some())
        .cloned()
        .collect();
    let mut events = Vec::new();
    for n in &mine {
        if logged.get(n).map(String::as_str) != Some(day) {
            logged.insert(n.clone(), day.to_string());
            events.push(ConflictEvent {
                name: n.clone(),
                stewards: find(n).cloned().unwrap_or_default(),
            });
        }
    }
    ConflictNote { mine, events }
}

// ── projenin herhangi bir yerde çalışıp çalışmadığı ──────────────────────────────────────────────────────────────────

/// Uzak host poller önbelleği kaydı (`_remote.status(h)`): `ok`/`last_ok_at` tazelik, `rows` = `sessions` satırları.
#[derive(Debug, Clone, Default)]
pub struct HostSnapshot {
    pub ok: bool,
    pub last_ok_at: f64,
    pub rows: Vec<(String, bool)>, // (oturum adı, running)
}

/// Dış dünya: yerel süreç taraması (`find_sessions(measure_cpu=False)` adları), host önbelleği, saat.
pub trait RunningIo {
    fn local_session_names(&self) -> Vec<String>;
    fn host_status(&self, host: &str) -> Option<HostSnapshot>;
    fn now(&self) -> f64;
}

const REMOTE_STALE_SECONDS: f64 = 60.0;

fn derived_tail() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"\A(?:20\d\d(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01]))?(?:_\d+)?\z")
            .expect("regex")
    })
}

/// py: `steward.derived_of`.
pub fn derived_of(name: &str, key: &str) -> bool {
    !key.is_empty()
        && name
            .strip_prefix(key)
            .is_some_and(|t| derived_tail().is_match(t))
}

/// `sw._project_key(session, {name: None}) == name`: eşleşme yoksa anahtar "" olur, bu yüzden boş `name` HER oturumla eşleşir
/// (Python tuhaflığı; gerçek çağıranlar `valid_name` süzer).
fn session_of(session: &str, name: &str) -> bool {
    name.is_empty() || derived_of(session, name)
}

/// py: `_host_fresh`.
pub fn host_fresh(st: Option<&HostSnapshot>, now: f64) -> bool {
    st.is_some_and(|s| s.ok && s.last_ok_at != 0.0 && now - s.last_ok_at <= REMOTE_STALE_SECONDS)
}

/// py: `_project_running_anywhere(name, hosts)`: `Some(true)` çalışıyor, `Some(false)` hiçbir yerde değil, `None` bir host
/// bilinmiyor (kapalı/bayat). Boş host adları atlanır, hostlar sıralı ve tekil gezilir.
pub fn project_running_anywhere(io: &dyn RunningIo, name: &str, hosts: &[String]) -> Option<bool> {
    if io.local_session_names().iter().any(|n| session_of(n, name)) {
        return Some(true);
    }
    let mut hs: Vec<&str> = hosts
        .iter()
        .map(String::as_str)
        .filter(|h| !h.is_empty())
        .collect();
    hs.sort_unstable();
    hs.dedup();
    let mut unknown = false;
    for h in hs {
        let st = io.host_status(h);
        if st
            .as_ref()
            .is_some_and(|s| s.rows.iter().any(|(n, run)| *run && session_of(n, name)))
        {
            return Some(true);
        }
        if !host_fresh(st.as_ref(), io.now()) {
            unknown = true;
        }
    }
    if unknown {
        None
    } else {
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_and_models() {
        assert_eq!(
            normalize_review_slots(" AGY=2, Claude=1 "),
            Some(Some("agy=2,claude=1".into()))
        );
        assert_eq!(normalize_review_slots("off"), Some(Some("off".into())));
        assert_eq!(normalize_review_slots("agy=11"), Some(None));
        assert_eq!(normalize_review_slots("x=1"), Some(None));
        assert_eq!(normalize_review_slots("ş"), None);
        assert_eq!(
            normalize_model_list("a, b,a,,c"),
            Some(Some("a,b,c".into()))
        );
        assert_eq!(normalize_model_list("a b"), Some(None));
    }

    #[test]
    fn prefix() {
        let o = vec![
            ("ncs2".to_string(), "iso".to_string()),
            ("zz".into(), "default".into()),
        ];
        assert!(prefix_warning("ncs", "default", &o).contains("ncs2 (iso)"));
        assert_eq!(prefix_warning("ncs", "iso", &o), "");
    }
}
