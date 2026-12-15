//! `web._ticket_file_headers`: bilet kipi yanıt başlıkları (etkin içerik türleri düz metin, `sandbox` CSP, inline).

const TEXT_EXTS: [&str; 14] = [
    "html", "htm", "xhtml", "svg", "xml", "js", "mjs", "css", "json", "md", "markdown", "tex",
    "txt", "py",
];

/// Python `mimetypes.guess_type` yaygın alt kümesi; bilinmeyen = None (`application/octet-stream`). Fark: yalnız
/// tabloda olmayan nadir uzantılar (parite denetimi tabloyu genişletir).
pub(crate) fn guess(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "html" | "htm" => "text/html",
        "xhtml" => "application/xhtml+xml",
        "svg" => "image/svg+xml",
        "xml" => "text/xml",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "md" | "markdown" => "text/markdown",
        "tex" => "application/x-tex",
        "txt" => "text/plain",
        "py" => "text/x-python",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "pdf" => "application/pdf",
        "csv" => "text/csv",
        "zip" => "application/zip",
        _ => return None,
    })
}

pub fn ticket_file_headers(filename: &str, image_ok: bool) -> Vec<(&'static str, String)> {
    let ext = filename
        .rsplit_once('.')
        .filter(|(h, _)| !h.is_empty())
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    let mut ctype = guess(&ext)
        .unwrap_or("application/octet-stream")
        .to_string();
    if ext == "svg" && image_ok {
        ctype = "image/svg+xml".into();
    } else if TEXT_EXTS.contains(&ext.as_str())
        || ctype.starts_with("text/")
        || matches!(
            ctype.as_str(),
            "application/json" | "application/javascript" | "image/svg+xml" | "application/xml"
        )
    {
        ctype = "text/plain; charset=utf-8".into();
    }
    vec![
        ("Content-Type", ctype),
        ("Content-Disposition", "inline".into()),
        ("Content-Security-Policy", "sandbox".into()),
        ("X-Content-Type-Options", "nosniff".into()),
        ("Cache-Control", "no-store".into()),
        ("Referrer-Policy", "no-referrer".into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_types_become_plain_text() {
        let ct = |f: &str, i| ticket_file_headers(f, i)[0].1.clone();
        assert_eq!(ct("a.html", false), "text/plain; charset=utf-8");
        assert_eq!(ct("a.svg", false), "text/plain; charset=utf-8");
        assert_eq!(ct("a.svg", true), "image/svg+xml");
        assert_eq!(ct("a.png", false), "image/png");
        assert_eq!(ct("a.pdf", false), "application/pdf");
        assert_eq!(ct("a.bin", false), "application/octet-stream");
        assert_eq!(ticket_file_headers("a", false).len(), 6);
    }
}
