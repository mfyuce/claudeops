//! C8d dilim 4b: telefon bildirimi (`web_steward._notify` -> `notify_phone`). Karar ([`plan`]) saftır ve Python ile aynı isteği
//! üretir (`parity/ntfy_golden.py`); gönderim ([`send`]) `curl` çocuk süreci, topic ve gövde ARGV'ye GİRMEZ (yapılandırma stdin'den,
//! `-K -`). Python `notify_phone` iş parçacığı kurulunca `True` döner (gönderim hatası yalnız günlüğe); burada da süreç başlatılırsa `true`.
//! Fark (bilinçli, daha güvenli): topic'te denetim karakteri/boşluk varsa istek kurulmaz (`None`), Python urllib hatası günlüğe yazıp yine `True` derdi.
//! Anahtar KAPALI: bu modülü çağıran canlı yol yok.
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Gönderilecek istek.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post {
    pub url: String,
    pub title: String,
    pub click: Option<String>,
    pub body: String,
}

/// `_notify(cfg, text, click)` kararı: kimlik `default` ise başlık `claudeops degnekci`, değilse `claudeops degnekci:<sid>` ve (doluysa)
/// `cfg_topic`; topic boşsa ortak `ntfy_topic.txt`. Topic yoksa `None` (= Python `False`).
pub fn plan(state_dir: &Path, sid: &str, cfg_topic: &str, text: &str, click: &str) -> Option<Post> {
    let (title, own) = if sid != "default" {
        (format!("claudeops degnekci:{sid}"), cfg_topic.trim())
    } else {
        ("claudeops degnekci".to_string(), "")
    };
    let topic = if own.is_empty() {
        std::fs::read_to_string(state_dir.join("ntfy_topic.txt"))
            .ok()?
            .trim()
            .to_string()
    } else {
        own.to_string()
    };
    if topic.is_empty() || topic.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    Some(Post {
        url: format!("https://ntfy.sh/{topic}"),
        title,
        // main `4f4d0ca4` (sahip kararı 14 Ara): soru bağlantısı (cevap anahtarı) ntfy'ye ASLA gitmez
        click: (!click.is_empty() && !click.contains("/q/")).then(|| click.to_string()),
        // metin üçüncü tarafa gider: anahtar/token/DSN parolası kalıpları maskelenir (S1)
        body: cops_review_core::redact::redact_secrets(text, &[]),
    })
}

fn esc(s: &str) -> String {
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

/// curl yapılandırması (stdin). Saf, test edilebilir.
pub fn curl_config(p: &Post) -> String {
    let mut s = format!(
        "url = \"{}\"\nrequest = \"POST\"\nheader = \"Title: {}\"\n",
        esc(&p.url),
        esc(&p.title)
    );
    if let Some(c) = &p.click {
        s.push_str(&format!("header = \"Click: {}\"\n", esc(c)));
    }
    s.push_str(&format!(
        "data-raw = \"{}\"\nmax-time = 10\nsilent\nfail\n",
        esc(&p.body)
    ));
    s
}

/// Süreci başlatır ve BEKLEMEZ (Python arka plan iş parçacığı gibi); başlatıldıysa `true`.
pub fn send(p: &Post) -> bool {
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
        let _ = si.write_all(curl_config(p).as_bytes());
    }
    std::thread::spawn(move || {
        let _ = ch.wait();
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_escapes_and_orders() {
        let p = Post {
            url: "https://ntfy.sh/t".into(),
            title: "a\"b".into(),
            click: Some("https://x/y".into()),
            body: "l1\nl2\\".into(),
        };
        let c = curl_config(&p);
        assert!(c.contains("header = \"Title: a\\\"b\"\n"));
        assert!(c.contains("header = \"Click: https://x/y\"\n"));
        assert!(c.contains("data-raw = \"l1\\nl2\\\\\"\n"));
    }

    /// py: test_steward_cli.TestNtfy.test_notify_phone_never_sends_a_question_link_as_click
    #[test]
    fn question_link_never_becomes_click_other_links_do() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("ntfy_topic.txt"), "ortak\n").unwrap();
        let q = plan(
            d.path(),
            "default",
            "",
            "x",
            "https://tun.example.com/q/abc?k=gizli",
        )
        .unwrap();
        assert_eq!(q.click, None);
        assert_eq!(
            (q.title.as_str(), q.url.as_str()),
            ("claudeops degnekci", "https://ntfy.sh/ortak")
        );
        let o = plan(d.path(), "default", "", "y", "https://example.com/baska").unwrap();
        assert_eq!(o.click.as_deref(), Some("https://example.com/baska"));
        let none = plan(d.path(), "default", "", "z", "").unwrap();
        assert_eq!(none.click, None);
    }
}
