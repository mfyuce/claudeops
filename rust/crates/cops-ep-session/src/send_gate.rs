//! `send_gate.py` ikizi: canlı pane'e komut/mesaj yazan `compact` ve `handover` için oturum başına dosya kilidi + ekran
//! denetimi. Kilit yolu (`<CLAUDEOPS_DIR>/send-locks/<ad>.lock`) Python web ile AYNI dosya.
use crate::trust;
use cops_providers::tui::{menu_guide_below_box, switch_dialog_open};
use cops_providers::Cli;
use cops_state::fsutil::FileLock;
use cops_tmux::Tmux;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LOCK_NAME_MAX: usize = 200;

/// `lock_path(name)`.
pub fn lock_path(claudeops_dir: &Path, name: &str) -> PathBuf {
    let mut safe = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-".contains(&b) {
            safe.push(char::from(b));
        } else {
            safe.push_str(&format!("%{b:02X}"));
        }
    }
    safe.truncate(LOCK_NAME_MAX);
    claudeops_dir.join("send-locks").join(safe + ".lock")
}

/// `send_lock(name)`: BEKLEMEYEN özel `flock`. `None` = başka bir çağrı yazıyor ya da kilit alınamadı.
pub fn try_lock(claudeops_dir: &Path, name: &str) -> Option<FileLock> {
    FileLock::exclusive_within(&lock_path(claudeops_dir, name), Duration::ZERO).ok()
}

/// `screen_refusal(raw)`: `"question_open"`, `"input_draft"` ya da `""`.
pub fn screen_refusal(raw: &str) -> &'static str {
    let text = cops_tmux::strip_ansi(raw);
    if switch_dialog_open(&text) {
        return "question_open";
    }
    let Some(input) = cops_tmux::input_box(raw) else {
        return if trust::classify_kind(&text).is_some() {
            "question_open"
        } else {
            ""
        };
    };
    if menu_guide_below_box(&text) {
        return "question_open";
    }
    if !input.typed.replace(['❯', '│'], "").trim().is_empty() {
        return "input_draft";
    }
    ""
}

/// `pane_refusal(name, cli)`.
pub fn pane_refusal(tmux: &Tmux, name: &str, cli: &str) -> &'static str {
    if tmux.pane_is_masked_input(name) == Some(true) {
        return "secret_prompt";
    }
    if Cli::parse(cli) != Cli::Claude {
        return "";
    }
    tmux.snapshot(name)
        .map_or("", |snap| screen_refusal(&snap.text))
}
