//! `claude_defaults.py`: canlı `/model` ve `/effort` claude'un GENEL varsayılanına (`~/.claude/settings.json`) yazar;
//! devir düşürmesi yalnız o oturum içindir. [`preserved`] önceki değeri alır, düşünce geri koyar. Canlı geçiş
//! işlevleri tutamacı parametre olarak ister: korumasız geçiş derlenmez.

use crate::probe::Paths;
use crate::tui::Pane;
use crate::Diag;
use cops_state::fsutil::{atomic_write_text, FileLock};
use cops_state::{Json, Map};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

/// Python süresiz bekler; burada başka bir devrin iki geçişinden çok daha uzun bir tavan.
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(300);

/// Tutulduğu sürece `claude_defaults.lock` kilitli (Python ile AYNI dosya). `Send` değil: async çağıran
/// `spawn_blocking` içinde alıp bırakır.
#[must_use = "tutamaç düşünce geri yükler: geçişler bitene dek tut"]
pub struct Preserved<'a> {
    pane: &'a dyn Pane,
    settings: PathBuf,
    before: Option<Map>,
    _lock: Option<FileLock>,
}

fn diag(pane: &dyn Pane, event: &'static str, key: &'static str, value: String) {
    pane.diag(&Diag {
        event,
        fields: vec![(key, json!(value))],
    });
}

fn load(path: &PathBuf) -> Option<Map> {
    let text = std::fs::read_to_string(path).ok()?;
    match Json::parse(&text).ok()? {
        Json::Object(map) => Some(map),
        _ => None,
    }
}

/// Kilit ya da okuma hatası devri ENGELLEMEZ; o durumda geri yükleme de yapılmaz.
pub fn preserved<'a>(pane: &'a dyn Pane, paths: &Paths) -> Preserved<'a> {
    let settings = PathBuf::from(&paths.home).join(".claude/settings.json");
    // `FileLock` yola `.lock` ekler.
    let base = PathBuf::from(&paths.claudeops_dir).join("claude_defaults");
    let (lock, before) = match FileLock::acquire_within(&base, LOCK_TIMEOUT) {
        Ok(lock) => (Some(lock), load(&settings)),
        Err(e) => {
            let error = e.to_string();
            diag(pane, "claude_defaults_snapshot_failed", "error", error);
            (None, None)
        }
    };
    Preserved {
        pane,
        settings,
        before,
        _lock: lock,
    }
}

/// Python `_put_back`: eksik anahtar ile `null` eşit sayılır.
fn put_back(now: &mut Map, before: Option<&Map>, key: &str) -> bool {
    let old = before.and_then(|m| m.get(key));
    let same = match (
        now.get(key).filter(|v| **v != Json::Null),
        old.filter(|v| **v != Json::Null),
    ) {
        (Some(a), Some(b)) => a.py_eq(b),
        (a, b) => a.is_none() && b.is_none(),
    };
    if same {
        return false;
    }
    match old {
        Some(v) => {
            now.insert(key.to_string(), v.clone());
        }
        None => {
            now.shift_remove(key);
        }
    }
    true
}

/// `now`yu yerinde düzeltir; değişen anahtar adları. `Err` = Python'un istisna attığı biçim: HİÇBİR ŞEY yazılmaz.
fn restore_into(now: &mut Map, before: &Map) -> Result<Vec<String>, &'static str> {
    const SHAPE: &str = "modelSettings beklenen biçimde değil";
    let mut changed: Vec<String> = ["model", "effortLevel"]
        .into_iter()
        .filter(|k| put_back(now, Some(before), k))
        .map(String::from)
        .collect();
    let old = before.get("modelSettings").filter(|v| v.truthy());
    let mut empty = true;
    if let Some(cur) = now.get_mut("modelSettings").filter(|v| v.truthy()) {
        let cur = cur.as_object_mut().ok_or(SHAPE)?;
        let models: Vec<String> = cur.keys().cloned().collect();
        for model in models {
            let old = match old {
                Some(v) => Some(v.as_object().ok_or(SHAPE)?),
                None => None,
            };
            let was = match old.and_then(|m| m.get(&model)).filter(|v| v.truthy()) {
                Some(v) => Some(v.as_object().ok_or(SHAPE)?),
                None => None,
            };
            let entry = cur
                .get_mut(&model)
                .and_then(Json::as_object_mut)
                .ok_or(SHAPE)?;
            if put_back(entry, was, "effortLevel") {
                changed.push(format!("modelSettings.{model}.effortLevel"));
                if entry.is_empty() && !old.is_some_and(|m| m.contains_key(&model)) {
                    cur.shift_remove(&model);
                }
            }
        }
        empty = cur.is_empty();
    }
    if !changed.is_empty() && empty && !before.contains_key("modelSettings") {
        now.shift_remove("modelSettings");
    }
    Ok(changed)
}

impl Preserved<'_> {
    fn restore(&self, before: &Map) -> Result<(), String> {
        let Some(mut now) = load(&self.settings) else {
            return Ok(());
        };
        let changed = restore_into(&mut now, before)?;
        if changed.is_empty() {
            return Ok(());
        }
        // Sembolik bağ korunur: hedefine yazılır.
        let target = std::fs::canonicalize(&self.settings).map_err(|e| e.to_string())?;
        let text = Json::Object(now).to_indented() + "\n";
        atomic_write_text(&target, &text, None).map_err(|e| e.to_string())?;
        let keys = changed.join(",");
        diag(self.pane, "claude_defaults_restored", "keys", keys);
        Ok(())
    }
}

impl Drop for Preserved<'_> {
    fn drop(&mut self) {
        if let Some(before) = self.before.take() {
            if let Err(error) = self.restore(&before) {
                diag(self.pane, "claude_defaults_restore_failed", "error", error);
            }
        }
    }
}
