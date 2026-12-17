//! `close`in bıraktığı `#<satır>\t# CLOSED` `models.tsv` kayıtlarını geri açma (Python `close.uncomment_models`); `cops-rs steward up`
//! ve `POST /api/steward/up` (`cops-ep-steward`) paylaşır.
use crate::fsutil::{atomic_write_text, FileLock};
use crate::pycompat;
use crate::roster::read_text;
use crate::StateDocs;

/// Python `close._first_field`.
fn first_field(line: &str) -> String {
    let s = pycompat::strip(line);
    if s.is_empty() {
        return String::new();
    }
    let f = if s.contains('\t') {
        s.split('\t').next().unwrap_or("")
    } else {
        s.split(pycompat::is_space)
            .find(|x| !x.is_empty())
            .unwrap_or("")
    };
    pycompat::strip(f).to_string()
}

/// `str.splitlines()`in Rust'ın `lines()`ından ayrıldığı karakterler (`\n` hariç: ona gerek yok, `\r` evrensel satır sonuyla zaten `\n`).
pub fn exotic_break(t: &str) -> bool {
    t.chars().any(|c| {
        matches!(
            c,
            '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        )
    })
}

#[derive(PartialEq, Debug)]
enum St {
    NotFound,
    Active,
    Restored,
}

/// `close.uncomment_models` dönüştürücüsü: (durum, yeni satırlar | None). Python gibi: yalnız İLK CLOSED eşleşmesi açılır.
fn transform(lines: &[String], base: &str, dry_run: bool) -> (St, Option<Vec<String>>) {
    let mut status = St::NotFound;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let stripped = line.trim_start_matches(pycompat::is_space);
        let mut cur = line.clone();
        if let Some(rest) = stripped.strip_prefix('#') {
            if status != St::Restored
                && stripped
                    .trim_end_matches(pycompat::is_space)
                    .ends_with("# CLOSED")
                && first_field(rest) == base
            {
                status = St::Restored;
                if !dry_run {
                    let body = rest.trim_end_matches(pycompat::is_space);
                    let body = &body[..body.len() - "# CLOSED".len()];
                    cur = body.trim_end_matches(['\t', ' ']).to_string();
                }
            }
        } else if first_field(line) == base && status == St::NotFound {
            status = St::Active;
        }
        out.push(cur);
    }
    let write = status == St::Restored && !dry_run;
    (status, write.then_some(out))
}

/// `Err` = Python'a devir (kilit/okuma/yazma sorunu); `Ok(true)` = geri açıldı.
pub fn uncomment(docs: &StateDocs, base: &str, dry_run: bool) -> Result<bool, &'static str> {
    let path = docs.dir().models_tsv();
    let _lock = FileLock::roster(&path).map_err(|_| "roster.lock alınamadı")?;
    let text = match read_text(&path) {
        Ok(Some(t)) => t,
        Ok(None) => return Ok(false), // OSError -> "notfound"
        Err(_) => return Err("models.tsv okunamadı"),
    };
    if exotic_break(&text) {
        return Err("models.tsv Python splitlines ek ayracı içeriyor");
    }
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let (st, out) = transform(&lines, base, dry_run);
    if let Some(out) = out {
        let body = format!("{}\n", out.join("\n"));
        atomic_write_text(&path, &body, None).map_err(|_| "models.tsv yazılamadı")?;
        docs.shadow_tsv(&path, true);
    }
    Ok(st == St::Restored)
}
