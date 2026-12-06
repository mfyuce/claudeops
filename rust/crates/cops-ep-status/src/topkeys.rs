//! Büyük JSON belgesinden yalnız istenen ÜST DÜZEY anahtarları okur (D2a bellek düzeltmesi).
//!
//! Neden: `periodic_state.json` canlıda 19 MB (`chat_backup.manifest` 18 MB) ve `/api/status` yalnız `orphan_watch` ile
//! `disk_clean`i ister; belgenin tamamını `Json` ağacına çevirmek istek başına ~100 MB RssAnon tutuyordu (glibc arenası
//! belleği geri vermez). Burada dosya 64 KB'lık parçalarla akıtılır, istenmeyen değerler yalnız yapısal olarak atlanır
//! (ağaç/kopya yok), istenenler `Json::parse_lossy` ile okunur.
//!
//! Sözleşme: `None` = "bu yolla güvenle cevaplanamadı" (yok/okunamaz/yapı bozuk/UTF-8 değil/üst düzey nesne değil/
//! istenen değer ayrıştırılamadı); çağıran ESKİ tam-ayrıştırma yoluna düşer, böylece bozuk belgede davranış değişmez.
//! Bilinen fark: atlanan değerlerin İÇ sözdizimi (ör. `nul`) doğrulanmaz, yalnız ayraç/dize yapısı ve UTF-8.
use cops_state::Json;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const CHUNK: usize = 64 * 1024;

struct Src<R: Read> {
    r: R,
    buf: Vec<u8>,
    pos: usize,
    len: usize,
    /// Parça sonunda yarım kalan UTF-8 baytları.
    carry: Vec<u8>,
    eof: bool,
    bad: bool,
}

impl<R: Read> Src<R> {
    fn new(r: R) -> Self {
        Src {
            r,
            buf: vec![0; CHUNK],
            pos: 0,
            len: 0,
            carry: Vec::new(),
            eof: false,
            bad: false,
        }
    }

    fn fill(&mut self) -> bool {
        if self.eof {
            return false;
        }
        let keep = self.carry.len();
        self.buf[..keep].copy_from_slice(&self.carry);
        self.carry.clear();
        let n = loop {
            match self.r.read(&mut self.buf[keep..]) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => {
                    self.bad = true;
                    self.eof = true;
                    return false;
                }
            }
        };
        if n == 0 {
            self.eof = true;
            if keep > 0 {
                self.bad = true; // dosya yarım bir UTF-8 karakterle bitti
            }
            return false;
        }
        let total = keep + n;
        match std::str::from_utf8(&self.buf[..total]) {
            Ok(_) => {}
            Err(e) if e.error_len().is_none() => {
                // yalnız sondaki yarım karakter: sonraki parçaya devret
                let valid = e.valid_up_to();
                self.carry.extend_from_slice(&self.buf[valid..total]);
                self.pos = 0;
                self.len = valid;
                return valid > 0 || self.fill();
            }
            Err(_) => {
                self.bad = true;
                self.eof = true;
                return false;
            }
        }
        self.pos = 0;
        self.len = total;
        true
    }

    fn peek(&mut self) -> Option<u8> {
        if self.pos == self.len && !self.fill() {
            return None;
        }
        Some(self.buf[self.pos])
    }

    fn next(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    /// Bir JSON değerini tüketir; `out` doluysa baytları oraya da biriktirir. Başarısızlık = yapı bozuk.
    fn value(&mut self, mut out: Option<&mut Vec<u8>>) -> Option<()> {
        let take = |b: u8, out: &mut Option<&mut Vec<u8>>| {
            if let Some(o) = out.as_mut() {
                o.push(b);
            }
        };
        let first = self.next()?;
        take(first, &mut out);
        match first {
            b'"' => self.string_rest(&mut out),
            b'{' | b'[' => {
                let mut stack = vec![if first == b'{' { b'}' } else { b']' }];
                while let Some(&want) = stack.last() {
                    let b = self.next()?;
                    take(b, &mut out);
                    match b {
                        b'"' => self.string_rest(&mut out)?,
                        b'{' => stack.push(b'}'),
                        b'[' => stack.push(b']'),
                        b'}' | b']' => {
                            if b != want {
                                return None;
                            }
                            stack.pop();
                        }
                        _ => {}
                    }
                }
                Some(())
            }
            b'}' | b']' | b',' | b':' => None,
            _ => {
                // sayı / true / false / null: sınırlayıcıya dek
                while let Some(b) = self.peek() {
                    if matches!(b, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
                        break;
                    }
                    self.pos += 1;
                    take(b, &mut out);
                }
                Some(())
            }
        }
    }

    /// Açılış tırnağı tüketildi; kapanışa dek (kaçışlar dahil) tüketir.
    fn string_rest(&mut self, out: &mut Option<&mut Vec<u8>>) -> Option<()> {
        loop {
            let b = self.next()?;
            if let Some(o) = out.as_mut() {
                o.push(b);
            }
            match b {
                b'"' => return Some(()),
                b'\\' => {
                    let e = self.next()?;
                    if let Some(o) = out.as_mut() {
                        o.push(e);
                    }
                }
                _ => {}
            }
        }
    }
}

fn scan<R: Read>(r: R, want: &[&str]) -> Option<HashMap<String, Json>> {
    let mut s = Src::new(r);
    let mut found = HashMap::new();
    s.ws();
    if s.next()? != b'{' {
        return None;
    }
    s.ws();
    if s.peek()? == b'}' {
        s.pos += 1;
    } else {
        loop {
            s.ws();
            if s.peek()? != b'"' {
                return None;
            }
            let mut key = Vec::new();
            s.value(Some(&mut key))?;
            let key = match Json::parse(std::str::from_utf8(&key).ok()?).ok()? {
                Json::Str(k) => k,
                _ => return None,
            };
            s.ws();
            if s.next()? != b':' {
                return None;
            }
            s.ws();
            if want.contains(&key.as_str()) {
                let mut raw = Vec::new();
                s.value(Some(&mut raw))?;
                let (v, _lossy) = Json::parse_lossy(std::str::from_utf8(&raw).ok()?).ok()?;
                found.insert(key, v);
            } else {
                s.value(None)?;
            }
            s.ws();
            match s.next()? {
                b',' => {}
                b'}' => break,
                _ => return None,
            }
        }
    }
    s.ws();
    if s.peek().is_some() || s.bad {
        return None; // artık içerik ya da UTF-8/IO hatası
    }
    Some(found)
}

/// Dosyadaki üst düzey nesneden `want` anahtarlarının değerleri (yinelenen anahtarda SON, Python gibi); belgede olmayan
/// anahtar sonuçta yoktur. Bkz. modül sözleşmesi.
pub(crate) fn top_level(path: &Path, want: &[&str]) -> Option<HashMap<String, Json>> {
    scan(File::open(path).ok()?, want)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn via_scan(text: &[u8], want: &[&str]) -> Option<HashMap<String, Json>> {
        // 7 baytlık parçalar: sınırlar her yere düşsün
        struct Slow<'a>(&'a [u8]);
        impl Read for Slow<'_> {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.len().min(b.len()).min(7);
                b[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        scan(Slow(text), want)
    }

    fn via_full(text: &str, want: &[&str]) -> HashMap<String, Json> {
        let Ok(Json::Object(m)) = Json::parse(text) else {
            panic!("tam ayrıştırma nesne vermedi")
        };
        m.into_iter()
            .filter(|(k, _)| want.contains(&k.as_str()))
            .collect()
    }

    #[test]
    fn same_as_full_parse() {
        let docs = [
            r#"{}"#,
            r#" { } "#,
            r#"{"a": 1, "b": {"x": [1, 2, {"y": "}]\"{"}]}, "c": "s\\", "d": null, "e": true, "f": -1.5e3}"#,
            r#"{"big": {"k": "\"}{[]\\"}, "a": [], "d": {"detail": {"procs": [1, 2]}}}"#,
            "{\"a\":\n[\n1\n]\n,\"d\"\t:\r\n{\"n\":\"ü\u{1F600}\"}\n}\n",
            r#"{"a": 1, "a": 2, "d": 3, "d": {"z": 4}}"#,
            r#"{"\u0061": 9, "d": "\ud83d\ude00"}"#,
        ];
        for d in docs {
            let want = ["a", "d", "f", "missing"];
            assert_eq!(
                via_scan(d.as_bytes(), &want),
                Some(via_full(d, &want)),
                "{d}"
            );
        }
    }

    #[test]
    fn broken_documents_fall_back() {
        for d in [
            "",
            "[]",
            "\"x\"",
            "{",
            r#"{"a": 1"#,
            r#"{"a": 1,}"#,
            r#"{"a" 1}"#,
            r#"{a: 1}"#,
            r#"{"a": [1, 2}"#,
            r#"{"a": {"b": 1]}"#,
            r#"{"a": "x}"#,
            r#"{"a": 1} x"#,
            r#"{"a": 1}{"b": 2}"#,
            r#"{"a": ]}"#,
            r#"{"a": nul}"#,
            r#"{"d": nul}"#,
        ] {
            let want = ["d"];
            // `{"a": nul}` yapısal olarak geçerli (iç sözdizimi atlananda doğrulanmaz): yalnız bilinen fark
            if d == r#"{"a": nul}"# {
                assert!(via_scan(d.as_bytes(), &want).is_some());
                continue;
            }
            assert_eq!(via_scan(d.as_bytes(), &want), None, "{d}");
        }
    }

    #[test]
    fn invalid_utf8_falls_back() {
        assert_eq!(via_scan(b"{\"a\": \"\xff\"}", &["d"]), None);
        assert_eq!(via_scan(b"{\"a\": \"\xc3", &["d"]), None);
    }

    #[test]
    fn huge_skipped_value_is_not_kept() {
        // 5 MB'lık atlanan değer: sonuç yalnız istenen anahtar
        let blob = "ab\\\"}{ ".repeat(700_000);
        let text =
            format!(r#"{{"manifest": {{"files": ["{blob}", 1, 2]}}, "d": {{"last_ok": true}}}}"#);
        let got = via_scan(text.as_bytes(), &["d"]).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got["d"], Json::parse(r#"{"last_ok": true}"#).unwrap());
    }

    #[test]
    fn file_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.json");
        assert_eq!(top_level(&p, &["a"]), None);
        std::fs::write(&p, r#"{"a": [1], "b": 2}"#).unwrap();
        assert_eq!(
            top_level(&p, &["a"]).unwrap()["a"],
            Json::parse("[1]").unwrap()
        );
    }
}
