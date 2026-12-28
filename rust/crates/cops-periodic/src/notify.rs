//! ntfy bildirimi (Python `web_steward.notify_phone`: `ntfy_topic.txt` + `https://ntfy.sh/<topic>` POST, en iyi çaba). Rust'ta HTTP istemcisi
//! yok: `curl` çocuk süreci; topic ve gövde ARGV'ye GİRMEZ (curl yapılandırması stdin'den, `-K -`).
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub(crate) fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o
}

/// curl yapılandırması (stdin). Test edilebilir saf parça. Gövde üçüncü tarafa gider: anahtar/token/DSN parolası kalıpları maskelenir (S24).
pub fn curl_config(topic: &str, text: &str, title: &str) -> String {
    format!(
        "url = \"https://ntfy.sh/{}\"\nrequest = \"POST\"\nheader = \"Title: {}\"\ndata-raw = \"{}\"\nmax-time = 10\nsilent\nfail\n",
        esc(topic),
        esc(title),
        esc(&cops_review_core::redact::redact_secrets(text, &[]))
    )
}

/// Topic yoksa `false`. Gönderim hatası `false` (iş bozulmaz).
pub fn notify_phone(state_dir: &Path, text: &str, title: &str) -> bool {
    let topic = std::fs::read_to_string(state_dir.join("ntfy_topic.txt")).unwrap_or_default();
    let topic = topic.trim();
    if topic.is_empty()
        || topic
            .chars()
            .any(|c| c.is_control() || c == '/' || c == ' ')
    {
        return false;
    }
    let Ok(mut ch) = Command::new("curl")
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut si) = ch.stdin.take() {
        let _ = si.write_all(curl_config(topic, text, title).as_bytes());
    }
    ch.wait().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_escapes_and_keeps_secrets_out_of_argv() {
        let c = curl_config("tp", "a \"b\"\nc\\", "t");
        assert!(c.contains("data-raw = \"a \\\"b\\\"\\nc\\\\\""));
        assert!(c.contains("url = \"https://ntfy.sh/tp\""));
    }
    /// S24: gövde üçüncü tarafa gider; iş hatasındaki kimlik bilgisi maskelenmeden yollanmaz.
    #[test]
    fn body_secrets_are_masked() {
        let c = curl_config(
            "tp",
            "HATA fatal: https://u:hunter2secret@git.example.com/r sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            "t",
        );
        assert!(!c.contains("hunter2secret"), "{c}");
        assert!(!c.contains("abcdefghijklmnopqrstuvwxyz"), "{c}");
        assert!(c.contains("[REDACTED]"), "{c}");
    }
    #[test]
    fn no_topic_is_false() {
        let d = tempfile::tempdir().unwrap();
        assert!(!notify_phone(d.path(), "x", "t"));
        std::fs::write(d.path().join("ntfy_topic.txt"), "bad/topic").unwrap();
        assert!(!notify_phone(d.path(), "x", "t"));
    }
}
