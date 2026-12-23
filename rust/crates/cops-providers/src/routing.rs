//! `routing.py`: işe göre model/effort yönergesi. claude'a her açılışta dosya bayrağı; codex/agy küresel dosyalarında
//! işaretli blok.

use crate::probe::{BuildOutput, Effect};
use crate::provider::Providers;
use crate::pyfmt::strip;
use crate::settings::Settings;
use serde_json::json;

pub const BLOCK_BEGIN: &str = "<!-- claudeops-routing:begin -->";
pub const BLOCK_END: &str = "<!-- claudeops-routing:end -->";

/// Etkin yönerge: ayardaki metin, yoksa paketlenmiş dosya içeriği (okunamadıysa "").
pub fn routing_text(settings: &Settings, bundled: Option<&str>) -> String {
    let over = settings.routing_guidance_text();
    if over.is_empty() {
        bundled.unwrap_or("").to_string()
    } else {
        over + "\n"
    }
}

/// `--append-system-prompt-file` yolu; kapalıysa ya da metin boşsa None. Override varsa dosyaya yazma istenir.
pub fn claude_guidance_path(p: &Providers<'_>, out: &mut BuildOutput) -> Option<String> {
    if !p.settings.routing_guidance_enabled() {
        return None;
    }
    let bundled_path = p.paths.routing_bundled();
    let text = routing_text(p.settings, p.probe.read_text(&bundled_path).as_deref());
    if strip(&text).is_empty() {
        return None;
    }
    if p.settings.routing_guidance_text().is_empty() {
        return Some(bundled_path);
    }
    let path = p.paths.routing_override();
    let current = p.probe.read_text(&path);
    // Okunamayan (bozuk UTF-8) var olan dosya EZİLMEZ: bayraksız açılır, günlüğe yazılır.
    if current.is_none() && p.probe.is_file(&path) {
        out.diag(
            "routing_guidance_unreadable",
            vec![
                ("path", json!(path)),
                ("error", json!("UnicodeDecodeError")),
            ],
        );
        return None;
    }
    // Yazılamazsa bayrak EKLENMEZ (spawn yönerge yüzünden düşmez).
    if current.as_deref() != Some(text.as_str())
        && out
            .apply_now(
                p.probe,
                Effect::WriteAtomic {
                    path: path.clone(),
                    content: text,
                },
            )
            .is_err()
    {
        return None;
    }
    Some(path)
}

/// `text` içindeki bloğumuzun `(BEGIN, END)` başlangıçları: BEGIN'i olan ilk END. BEGIN'siz (yetim) END atlanır, BEGIN END'e en
/// yakın olandan seçilir (yetim bir BEGIN kullanıcı metnini götürmesin).
fn find_block(text: &str) -> Option<(usize, usize)> {
    let mut pos = 0;
    while let Some(end) = text[pos..].find(BLOCK_END).map(|i| pos + i) {
        if let Some(begin) = text[pos..end].rfind(BLOCK_BEGIN) {
            return Some((pos + begin, end));
        }
        pos = end + BLOCK_END.len();
    }
    None
}

/// İşaretli bloğu değiştir (`None` = kaldır); blok yoksa sona ekle. Dosyanın satır sonu (CRLF) korunur.
pub fn with_block(existing: &str, body: Option<&str>) -> String {
    const EOL: [char; 2] = ['\r', '\n'];
    let eol = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut text = existing.to_string();
    if let Some((begin, end)) = find_block(existing) {
        let head = existing[..begin].trim_end_matches(EOL);
        let tail = existing[end + BLOCK_END.len()..].trim_start_matches(EOL);
        let sep = if !head.is_empty() && !tail.is_empty() {
            eol.repeat(2)
        } else {
            String::new()
        };
        text = format!("{head}{sep}{tail}");
    }
    let Some(body) = body else {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push_str(eol);
        }
        return text;
    };
    // gövdedeki işaretler atılır (dosyadan Ayarlar'a yapıştırılmış metin): yoksa sonraki eşitleme bloğu yanlış yerden keser
    let body = body.replace(BLOCK_BEGIN, "").replace(BLOCK_END, "");
    let body = body
        .trim_matches(EOL)
        .trim_end_matches(crate::pyfmt::py_isspace);
    let block = format!("{BLOCK_BEGIN}\n{body}\n{BLOCK_END}\n")
        .replace("\r\n", "\n")
        .replace('\n', eol);
    if strip(&text).is_empty() {
        block
    } else {
        format!("{}{eol}{eol}{block}", text.trim_end_matches(EOL))
    }
}

/// Tek küresel dosya için karar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    /// Dosya yok ve oluşturulmayacak.
    SkippedNoFile,
    /// Dosya UTF-8 değil: dokunulmaz (çağıran `routing_guidance_unreadable` günlüğü yazar).
    SkippedBadUtf8,
    Unchanged,
    /// Dosyayı sil (biz oluşturduk, içinde başka şey kalmadı); bağlantıysa bağ kalır, hedefi boşaltılır.
    Remove,
    /// Yaz. `backup` = ilk yazımdan önce `<yol>.bak-routing` yoksa kopyala; `removed` = blok kaldırıldı.
    Write {
        content: String,
        backup: bool,
        removed: bool,
    },
}

/// `_sync_one`: `current` = dosyanın HAM içeriği (yoksa None), `create` = yoksa oluştur (agy). Satır sonları
/// çevrilmez (Python `newline=""`).
pub fn sync_plan(
    settings: &Settings,
    bundled: Option<&str>,
    current: Option<&[u8]>,
    create: bool,
) -> SyncAction {
    if current.is_none() && !create {
        return SyncAction::SkippedNoFile;
    }
    let exists = current.is_some();
    let Ok(current) = std::str::from_utf8(current.unwrap_or_default()) else {
        return SyncAction::SkippedBadUtf8;
    };
    let body = if settings.routing_guidance_enabled() {
        routing_text(settings, bundled)
    } else {
        String::new()
    };
    let has_body = !strip(&body).is_empty();
    let new = with_block(current, has_body.then_some(body.as_str()));
    if new == current {
        SyncAction::Unchanged
    } else if exists && strip(&new).is_empty() && create {
        SyncAction::Remove
    } else {
        SyncAction::Write {
            content: new,
            backup: exists,
            removed: !has_body,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beklenenler Python `routing._with_block`un aynı girdideki çıktısı (27 Kas elle koşuldu; geniş kapsam
    /// `parity_misc` `sync*`).
    #[test]
    fn with_block_matches_python() {
        let (b, e) = (BLOCK_BEGIN, BLOCK_END);
        let block = |body: &str| format!("{b}\n{body}\n{e}\n");
        assert_eq!(
            with_block("ust\n", Some("govde\n\n")),
            format!("ust\n\n{}", block("govde"))
        );
        assert_eq!(
            with_block(&format!("a\n{b}\neski\n{e}\nb"), None),
            "a\n\nb\n"
        );
        assert_eq!(with_block("", None), "");
        assert_eq!(with_block("x", None), "x\n");
        // Yetim BEGIN kullanıcı metni sayılır, silinmez.
        assert_eq!(
            with_block(&format!("{b}\nyetim\n{b}\neski\n{e}\n"), Some("yeni")),
            format!("{b}\nyetim\n\n{}", block("yeni"))
        );
        assert_eq!(with_block("  \n", Some("g")), block("g"));
        assert_eq!(
            with_block(&format!("a\n\n{b}\nx\n{e}\n\n\nb\n"), Some("y")),
            format!("a\n\nb\n\n{}", block("y"))
        );
        // CRLF korunur; bloğumuzdan önceki yetim END atlanır; gövdedeki işaretler atılır.
        assert_eq!(
            with_block("a\r\nb\r\n", Some("g\nh")),
            format!("a\r\nb\r\n\r\n{b}\r\ng\r\nh\r\n{e}\r\n")
        );
        assert_eq!(
            with_block(&format!("a\n{e}\nk\n{b}\nx\n{e}\n"), Some("y")),
            format!("a\n{e}\nk\n\n{}", block("y"))
        );
        assert_eq!(
            with_block("", Some(&format!("{b}\ng\n{e}\n"))),
            block("g")
        );
    }
}
