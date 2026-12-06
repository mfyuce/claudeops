//! `cops config` (CLI-1, docs/rust-cli-inventory.md): `~/.claude.json` doğrula. Python `commands/config.py` + `config.validate_config`.
//!
//! Yalnız KESİN sonuçları Rust verir: dosya yok (`not_found`) ve serde_json'un geçerli saydığı içerik (`valid`). serde_json
//! Python `json`dan SIKI (NaN/Infinity, tek başına vekil `\ud800`, derin iç içelik, BOM reddedilir), bu yüzden Rust'ın "bozuk"
//! dediği her şey `Delegate`: Python kendi `JSONDecodeError` metnini ve kararını verir. Okunamayan dosya da Python'a.

use std::io::Write;
use std::path::Path;

/// Karar.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Çıkış kodu; çıktı yazıldı.
    Done(i32),
    /// Hiçbir şey yazılmadı: Python'a devret.
    Delegate,
}

/// `claude_json`: `~/.claude.json`.
pub fn run(claude_json: &Path, out: &mut dyn Write) -> std::io::Result<Outcome> {
    match std::fs::read(claude_json) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(_) => {
                writeln!(out, "✓ ~/.claude.json geçerli")?;
                Ok(Outcome::Done(0))
            }
            Err(_) => Ok(Outcome::Delegate),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            writeln!(out, "✗ ~/.claude.json bulunamadı")?;
            Ok(Outcome::Done(1))
        }
        Err(_) => Ok(Outcome::Delegate),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(content: Option<&[u8]>) -> (Outcome, String) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(".claude.json");
        if let Some(c) = content {
            std::fs::write(&p, c).unwrap();
        }
        let mut o = Vec::new();
        let r = run(&p, &mut o).unwrap();
        (r, String::from_utf8(o).unwrap())
    }

    #[test]
    fn valid_and_missing_are_answered() {
        assert_eq!(
            go(Some(b"{\"a\": [1, 2.5, null]}")),
            (Outcome::Done(0), "✓ ~/.claude.json geçerli\n".into())
        );
        assert_eq!(
            go(None),
            (Outcome::Done(1), "✗ ~/.claude.json bulunamadı\n".into())
        );
    }

    #[test]
    fn anything_doubtful_goes_to_python() {
        for c in [
            &b"{"[..],
            b"",
            b"NaN",
            b"\xef\xbb\xbf{}",
            b"\xff\xfe",
            br#""\ud800""#,
        ] {
            assert_eq!(go(Some(c)), (Outcome::Delegate, String::new()), "{c:?}");
        }
    }

    #[test]
    fn directory_is_unreadable_goes_to_python() {
        let d = tempfile::tempdir().unwrap();
        let mut o = Vec::new();
        assert_eq!(run(d.path(), &mut o).unwrap(), Outcome::Delegate);
        assert!(o.is_empty());
    }
}
