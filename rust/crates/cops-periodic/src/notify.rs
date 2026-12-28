//! Periyodik işlerin telefon bildirimi (Python `periodic` -> `web_steward.notify_phone`): ortak `ntfy_topic.txt`, kendi başlığı.
//! İstek ve gönderim tek göndericidedir (`cops_review_core::ntfy`, D16): gövde maskelenir, topic/gövde ARGV'ye girmez.
use cops_review_core::ntfy::{self, Post};
use std::path::Path;

pub(crate) use cops_review_core::ntfy::esc;

fn post(state_dir: &Path, text: &str, title: &str) -> Option<Post> {
    let mut p = ntfy::plan(state_dir, "default", "", text, "")?;
    p.title = title.to_string();
    Some(p)
}

/// Topic yoksa `false`. Gönderim hatası `false` (iş bozulmaz).
pub fn notify_phone(state_dir: &Path, text: &str, title: &str) -> bool {
    post(state_dir, text, title).is_some_and(|p| ntfy::send_wait(&p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_topic(topic: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("ntfy_topic.txt"), topic).unwrap();
        d
    }

    #[test]
    fn post_uses_shared_topic_and_own_title() {
        let d = with_topic("tp\n");
        let p = post(d.path(), "a \"b\"", "claudeops periyodik").unwrap();
        assert_eq!(p.url, "https://ntfy.sh/tp");
        assert_eq!(p.title, "claudeops periyodik");
        assert_eq!(p.click, None);
        assert_eq!(p.body, "a \"b\"");
    }

    /// S24: gövde üçüncü tarafa gider; iş hatasındaki kimlik bilgisi maskelenmeden yollanmaz.
    #[test]
    fn body_secrets_are_masked() {
        let d = with_topic("tp");
        let c = ntfy::curl_config(
            &post(
                d.path(),
                "HATA fatal: https://u:hunter2secret@git.example.com/r sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
                "t",
            )
            .unwrap(),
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
