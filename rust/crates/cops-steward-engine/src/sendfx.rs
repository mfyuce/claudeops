//! C8d dilim 25: `_send` / `_send_fail_result` (yerel oturuma metin gönderimi) Python ile aynı kararlarla: açık DİYALOG sınıflaması
//! (`trust_dialog.classify`), diyalogda KÖR tuş basmama + sahibe 6 saatte bir bildirim (`_DIALOG_STUCK`), art arda gönderim hatası
//! sayacı (`_SEND_FAILS`, 3 hata = olay + bildirim). Anahtar KAPALI. Güven diyaloğunu KAYITLI klasörde otomatik geçme
//! (`Local::recover_trust`) ve ucli giriş kutusu yeniden denemesi (`_ucli_box_recheck`) BAĞLANMADI (varsayılan: geçme/denetleme yok).
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const DIALOG_NOTIFY_SECONDS: f64 = 6.0 * 3600.0;
pub const SEND_FAIL_ALERT: i64 = 3;

const MARKERS: &[&str] = &[
    "is this a project you created or one you trust",
    "do you trust the files in this folder",
    "trust this folder",
];
const PROMPT_MARKERS: &[&str] = &[
    "? for shortcuts",
    "shift+tab to cycle",
    "bypass permissions",
    "accept edits",
    "auto mode",
    "esc to interrupt",
];
const RESUME_MARKERS: &[&str] = &[
    "resume a conversation",
    "select a conversation to resume",
    "resume session",
    "choose a conversation",
];
const LOGIN_MARKERS: &[&str] = &[
    "select login method",
    "paste code here",
    "choose the text style",
    "let's get started",
];

/// py `str.splitlines()` (yalnız \n, \r\n, \r yeterli: diyalog metni).
fn lines_of(text: &str) -> Vec<&str> {
    text.lines().collect()
}

fn nonblank(text: &str) -> Vec<&str> {
    lines_of(text)
        .into_iter()
        .filter(|l| !l.trim().is_empty())
        .collect()
}

fn tail_lower(lines: &[&str], n: usize) -> String {
    let from = lines.len().saturating_sub(n);
    lines[from..].join("\n").to_lowercase()
}

/// py `trust_dialog.is_trust_dialog`.
pub fn is_trust_dialog(text: &str) -> bool {
    let lines = nonblank(text);
    let low = tail_lower(&lines, 30);
    if !MARKERS.iter().any(|m| low.contains(m)) {
        return false;
    }
    let tail = tail_lower(&lines, 6);
    !PROMPT_MARKERS.iter().any(|m| tail.contains(m))
}

/// `^\s*[❯>›]?\s*\d\.\s+\S`
fn is_menu_line(l: &str) -> bool {
    let mut s = l.trim_start();
    if let Some(r) = s.strip_prefix(['❯', '>', '›']) {
        s = r.trim_start();
    }
    let mut it = s.chars();
    matches!(it.next(), Some(c) if c.is_ascii_digit())
        && it.next() == Some('.')
        && it.next().is_some_and(char::is_whitespace)
        && it.as_str().trim_start().chars().next().is_some()
}

/// py `trust_dialog.dialog_head(text, n)`.
pub fn dialog_head(text: &str, n: usize) -> String {
    let lines: Vec<&str> = lines_of(text)
        .into_iter()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut tail: Vec<&str> = lines[lines.len().saturating_sub(14)..].to_vec();
    if let Some(i) = tail.iter().position(|l| is_menu_line(l)) {
        tail = tail[i.saturating_sub(2)..].to_vec();
    }
    let joined = tail.iter().take(n).copied().collect::<Vec<_>>().join(" | ");
    joined.chars().take(240).collect()
}

/// py `trust_dialog.classify`: `(tür, ilk 2 satır)`.
pub fn classify(text: &str) -> Option<(String, String)> {
    let lines = nonblank(text);
    if lines.is_empty() {
        return None;
    }
    if is_trust_dialog(text) {
        return Some(("trust".into(), dialog_head(text, 2)));
    }
    let tail = tail_lower(&lines, 8);
    if PROMPT_MARKERS.iter().any(|m| tail.contains(m)) {
        return None;
    }
    let low30 = tail_lower(&lines, 30);
    if RESUME_MARKERS.iter().any(|m| low30.contains(m)) {
        return Some(("resume_picker".into(), dialog_head(text, 2)));
    }
    if LOGIN_MARKERS.iter().any(|m| low30.contains(m)) {
        return Some(("login".into(), dialog_head(text, 2)));
    }
    let last10 = &lines[lines.len().saturating_sub(10)..];
    let menu = last10.iter().filter(|l| is_menu_line(l)).count();
    if menu >= 2
        && [
            "enter to confirm",
            "esc to cancel",
            "to select",
            "use arrow",
        ]
        .iter()
        .any(|m| tail.contains(m))
    {
        if tail.contains("do you want to proceed") || tail.contains("do you want to allow") {
            return Some(("permission".into(), dialog_head(text, 2)));
        }
        return Some(("unknown_dialog".into(), dialog_head(text, 2)));
    }
    None
}

#[derive(Debug, Clone, Default)]
pub struct DialogStuck {
    pub kind: String,
    pub head: String,
    pub since: f64,
    pub notified_at: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SendFail {
    pub n: i64,
    pub since: f64,
    pub notified_at: f64,
    pub error: String,
}

/// py `_DIALOG_STUCK` / `_SEND_FAILS` (süreç içi; oturum adı anahtarı).
#[derive(Debug, Default)]
pub struct SendState {
    pub stuck: HashMap<String, DialogStuck>,
    pub fails: HashMap<String, SendFail>,
}

pub fn state() -> &'static Mutex<SendState> {
    static M: OnceLock<Mutex<SendState>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(SendState::default()))
}

/// py `_send_fail_result(name)`.
pub fn fail_result(name: &str) -> Value {
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    let err = st
        .fails
        .get(name)
        .map(|f| f.error.clone())
        .unwrap_or_default();
    if let Some(kind) = err.strip_prefix("dialog:") {
        let head: String = st
            .stuck
            .get(name)
            .map(|s| s.head.clone())
            .unwrap_or_default()
            .chars()
            .take(160)
            .collect();
        return json!({"ok": false, "error": format!("dialog_blocked:{kind}"), "code": "dialog_blocked", "dialog": head});
    }
    json!({"ok": false, "error": "send failed"})
}

/// Olay + bildirim çıktısı (çağıran yazar).
#[derive(Debug, Default, PartialEq)]
pub struct Out {
    /// `(olay, alanlar)`
    pub events: Vec<(String, Vec<(String, Value)>)>,
    pub notify: Vec<String>,
}

fn head160(s: &str) -> String {
    s.chars().take(160).collect()
}

/// py `_note_send_result(name, ok, error)`.
pub fn note_send_result(name: &str, ok: bool, error: &str, now: f64, en: bool) -> Out {
    let mut out = Out::default();
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if ok {
        st.fails.remove(name);
        return out;
    }
    let stuck_now = st.stuck.contains_key(name);
    let rec = st
        .fails
        .entry(name.to_string())
        .or_insert_with(|| SendFail {
            since: now,
            ..SendFail::default()
        });
    rec.n += 1;
    rec.error = error.to_string();
    if rec.n >= SEND_FAIL_ALERT && now - rec.notified_at >= DIALOG_NOTIFY_SECONDS && !stuck_now {
        rec.notified_at = now;
        let n = rec.n;
        let err: String = error.chars().take(120).collect();
        out.events.push((
            "send_failed_streak".into(),
            vec![
                ("name".into(), json!(name)),
                ("n".into(), json!(n)),
                ("error".into(), json!(err)),
            ],
        ));
        let e = if error.is_empty() {
            "send failed"
        } else {
            error
        };
        out.notify.push(if en {
            format!("Messages to {name} failed {n} times in a row ({e}); the session may be stuck.")
        } else {
            format!("{name} oturumuna {n} kezdir mesaj GİDEMİYOR ({e}); oturum takılı olabilir.")
        });
    }
    out
}

/// py `_recover_dialog` (güven diyaloğu geçilemeyen kol): kayıt + 6 saatte bir bildirim; dönen `false` = gönderme.
pub fn block_on_dialog(name: &str, kind: &str, head: &str, now: f64, en: bool) -> Out {
    let mut out = Out::default();
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    let rec = st
        .stuck
        .entry(name.to_string())
        .or_insert_with(|| DialogStuck {
            since: now,
            ..DialogStuck::default()
        });
    rec.kind = kind.to_string();
    rec.head = head.to_string();
    if now - rec.notified_at >= DIALOG_NOTIFY_SECONDS {
        rec.notified_at = now;
        let h = head160(head);
        out.notify.push(if en {
            format!("{name} is stuck at a dialog ({kind}): {head}. Open its terminal and answer by hand; the engine pressed no keys.")
        } else {
            format!("{name} oturumu diyalogda takılı ({kind}): {head}. Panelden terminali açıp elle geç; motor kör tuş basmadı.")
        });
        out.events.push((
            "dialog_stuck".into(),
            vec![
                ("name".into(), json!(name)),
                ("kind".into(), json!(kind)),
                ("head".into(), json!(h)),
            ],
        ));
    }
    out
}

/// py `_DIALOG_STUCK.pop(name)` (diyalog yok / geçildi).
pub fn clear_stuck(name: &str) {
    state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .stuck
        .remove(name);
}
