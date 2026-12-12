//! `cops label` (CLI-2; Python `commands/label_cmd.py` + `labels.py`), YALNIZ salt okunur kipler. Rust hiçbir dosya yazmaz.
//!
//! Rust'ta: `label` (tüm atamalar), `label NAME`, `label --find ETİKET`, `label defs`.
//! Python'a devir (aynı argv): `NAME +x -y`, `defs add|rm`, kullanım hataları, `-h/--help`, `-` ile başlayan ya da boş ad,
//! kısaltılmış/`--find=` biçimleri, ASCII dışı ya da denetim karakterli ad, UTF-8 olmayan argüman; `labels.json` UTF-8 olmayan,
//! BOM'lu, NaN/Infinity içeren, çok derin, yinelenen anahtarlı, yalnız-vekil (lone surrogate) kaçışlı, çok uzun sayılı ya da
//! `desc`i dize/null/false dışı olan dosya. Dosya yok ya da kesin geçersiz JSON/nesne olmayan kök = boş depo (Python gibi).

use std::io::ErrorKind;

#[derive(Debug, Clone, PartialEq)]
pub enum LabelArgs {
    All,
    Of(String),
    Find(String),
    Defs,
}

/// `None` = Python'a.
pub fn parse(args: &[String]) -> Option<LabelArgs> {
    match args {
        [] => Some(LabelArgs::All),
        [f, x] if f == "--find" => {
            (!x.is_empty() && !x.starts_with('-') && plain(x)).then(|| LabelArgs::Find(x.clone()))
        }
        [d] if d == "defs" => Some(LabelArgs::Defs),
        [n] if !n.is_empty() && !n.starts_with('-') && n != "defs" && plain_name(n) => {
            Some(LabelArgs::Of(n.clone()))
        }
        _ => None,
    }
}

/// Denetim karakteri yok (`\n` dahil: Python `$` sondaki satır sonunu geçirir).
fn plain(s: &str) -> bool {
    !s.chars().any(|c| c.is_control())
}

/// Ad: yazdırılabilir ASCII (Python `\d` Unicode rakamı da eşler; ASCII dışı devredilir).
fn plain_name(s: &str) -> bool {
    s.bytes().all(|b| (0x20..0x7f).contains(&b))
}

// ---------------------------------------------------------------- JSON (Python `json` ile aynı dilbilgisi)

#[derive(Debug, Clone, PartialEq)]
enum J {
    Null,
    Bool,
    Num,
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

enum PErr {
    /// Python da ValueError verir (boş depo).
    Bad,
    /// Python'la aynı davrandığımızdan emin değiliz.
    Delegate,
}

const MAX_DEPTH: usize = 100;

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while matches!(self.b.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn lit(&mut self, s: &str, v: J) -> Result<J, PErr> {
        if self.b[self.i..].starts_with(s.as_bytes()) {
            self.i += s.len();
            Ok(v)
        } else {
            Err(PErr::Bad)
        }
    }

    fn value(&mut self, depth: usize) -> Result<J, PErr> {
        if depth > MAX_DEPTH {
            return Err(PErr::Delegate);
        }
        self.ws();
        match self.b.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut v: Vec<(String, J)> = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(J::Obj(v));
                }
                loop {
                    self.ws();
                    if self.b.get(self.i) != Some(&b'"') {
                        return Err(PErr::Bad);
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return Err(PErr::Bad);
                    }
                    self.i += 1;
                    let val = self.value(depth + 1)?;
                    if v.iter().any(|(kk, _)| *kk == k) {
                        return Err(PErr::Delegate); // yinelenen anahtar
                    }
                    v.push((k, val));
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(J::Obj(v));
                        }
                        _ => return Err(PErr::Bad),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(J::Arr(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(J::Arr(v));
                        }
                        _ => return Err(PErr::Bad),
                    }
                }
            }
            Some(b'"') => Ok(J::Str(self.string()?)),
            Some(b't') => self.lit("true", J::Bool),
            Some(b'f') => self.lit("false", J::Bool),
            Some(b'n') => self.lit("null", J::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            // NaN / Infinity: Python kabul eder, biz bilmeyiz
            Some(b'N' | b'I') => Err(PErr::Delegate),
            _ => Err(PErr::Bad),
        }
    }

    fn number(&mut self) -> Result<J, PErr> {
        let start = self.i;
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
            if self.b.get(self.i) == Some(&b'I') {
                return Err(PErr::Delegate); // -Infinity
            }
        }
        match self.b.get(self.i) {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.b.get(self.i), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => return Err(PErr::Bad),
        }
        if self.b.get(self.i) == Some(&b'.') && matches!(self.b.get(self.i + 1), Some(b'0'..=b'9'))
        {
            self.i += 1;
            while matches!(self.b.get(self.i), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            let mut j = self.i + 1;
            if matches!(self.b.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            if matches!(self.b.get(j), Some(b'0'..=b'9')) {
                while matches!(self.b.get(j), Some(b'0'..=b'9')) {
                    j += 1;
                }
                self.i = j;
            }
        }
        if self.i - start > 1000 {
            return Err(PErr::Delegate); // Python int basamak sınırı
        }
        Ok(J::Num)
    }

    fn hex4(&mut self) -> Result<u32, PErr> {
        let s = self.b.get(self.i..self.i + 4).ok_or(PErr::Bad)?;
        if !s.iter().all(u8::is_ascii_hexdigit) {
            return Err(PErr::Bad);
        }
        let t = std::str::from_utf8(s).map_err(|_| PErr::Bad)?;
        self.i += 4;
        u32::from_str_radix(t, 16).map_err(|_| PErr::Bad)
    }

    fn string(&mut self) -> Result<String, PErr> {
        self.i += 1; // açılış "
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = *self.b.get(self.i).ok_or(PErr::Bad)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).map_err(|_| PErr::Delegate),
                b'\\' => {
                    let e = *self.b.get(self.i).ok_or(PErr::Bad)?;
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            if (0xD800..0xDC00).contains(&hi) {
                                if self.b.get(self.i) == Some(&b'\\')
                                    && self.b.get(self.i + 1) == Some(&b'u')
                                {
                                    self.i += 2;
                                    let lo = self.hex4()?;
                                    if !(0xDC00..0xE000).contains(&lo) {
                                        return Err(PErr::Delegate);
                                    }
                                    char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00))
                                        .ok_or(PErr::Delegate)?
                                } else {
                                    return Err(PErr::Delegate);
                                }
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return Err(PErr::Delegate);
                            } else {
                                char::from_u32(hi).ok_or(PErr::Delegate)?
                            }
                        }
                        _ => return Err(PErr::Bad),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                0..=0x1f => return Err(PErr::Bad), // ham denetim karakteri
                _ => out.push(c),
            }
        }
    }
}

// ---------------------------------------------------------------- labels.py

pub const DEFAULT_COLOR: &str = "#6b7280";

/// Python `SYSTEM` (ad, renk, desc), tanım sırasıyla.
pub const SYSTEM: [(&str, &str, &str); 7] = [
    ("stuck", "#dc2626", "Sahip girdisi olmadan ilerleyemez (karar, onay, bilgi bekliyor). Değnekçi projeye girince kalkar."),
    ("waiting-owner", "#d97706", "Sahibin yanıtını/incelemesini bekliyor. Değnekçi projeye girince kalkar."),
    ("waiting-external", "#7c3aed", "Dış taraf bekleniyor (hukukçu, kurum, veri, üçüncü kişi); sahibin yapacağı bir şey yok."),
    ("blocked-budget", "#0e7490", "Kota/bütçe yüzünden duruyor; sahip kararı ya da kota sıfırlanması gerekir."),
    ("needs-review", "#2563eb", "Çıktı hazır, sahibin gözden geçirmesi gerekiyor."),
    ("paused-by-owner", "#6b7280", "Sahip bilerek durdurdu; kendiliğinden devam etmez."),
    ("periodic", "#15803d", "Periyodik iş: cadence'lı projede \"iş yok\" kapanışı paused yapmaz, sıradaki tur açılır."),
];

/// `^[a-z0-9][a-z0-9_-]{0,31}$` (fullmatch).
pub fn valid_name(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 32 {
        return false;
    }
    let first = b[0].is_ascii_lowercase() || b[0].is_ascii_digit();
    first
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn is_system(n: &str) -> bool {
    SYSTEM.iter().any(|s| s.0 == n)
}

/// `#[0-9a-fA-F]{6}` (fullmatch).
fn valid_color(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit)
}

/// Python `key_for(name)` (blueprint yok): `^([a-z][a-z0-9]*?)(\d{8})([a-z0-9_]*)$` önü, yoksa ad. Ad yazdırılabilir ASCII.
pub fn key_for(name: &str) -> String {
    let b = name.as_bytes();
    if b.is_empty() || !b[0].is_ascii_lowercase() {
        return name.to_string();
    }
    let alnum = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let mut i = 1;
    loop {
        // grup 1 = b[..i]; i. konumdan 8 rakam + [a-z0-9_]* sonuna dek
        if b.len() >= i + 8
            && b[i..i + 8].iter().all(u8::is_ascii_digit)
            && b[i + 8..].iter().all(|c| alnum(*c) || *c == b'_')
        {
            return name[..i].to_string();
        }
        if i < b.len() && alnum(b[i]) {
            i += 1;
        } else {
            return name.to_string();
        }
    }
}

pub struct Store {
    /// (ad, renk, desc) kullanıcı tanımları, dosya sırasıyla.
    pub defs: Vec<(String, String, String)>,
    /// (anahtar, etiketler) dosya sırasıyla.
    pub assign: Vec<(String, Vec<String>)>,
}

/// `Err(())` = Python'a.
fn read_raw(claudeops_dir: &str) -> Result<Store, ()> {
    let empty = || Store {
        defs: vec![],
        assign: vec![],
    };
    let path = crate::pyenv::join(claudeops_dir, "labels.json");
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(empty()),
        Err(_) => return Err(()),
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| ())?;
    if text.starts_with('\u{feff}') {
        return Err(());
    }
    let mut p = P {
        b: text.as_bytes(),
        i: 0,
    };
    let root = match p.value(0) {
        Ok(v) => {
            p.ws();
            if p.i != p.b.len() {
                return Ok(empty()); // artık veri: Python ValueError
            }
            v
        }
        Err(PErr::Bad) => return Ok(empty()),
        Err(PErr::Delegate) => return Err(()),
    };
    let J::Obj(root) = root else {
        return Ok(empty());
    };
    let get = |k: &str| root.iter().find(|(kk, _)| kk == k).map(|(_, v)| v);
    let mut st = empty();
    if let Some(J::Obj(defs)) = get("defs") {
        for (k, v) in defs {
            if !valid_name(k) || is_system(k) {
                continue;
            }
            let J::Obj(fields) = v else { continue };
            let f = |n: &str| fields.iter().find(|(kk, _)| kk == n).map(|(_, v)| v);
            let color = match f("color") {
                Some(J::Str(c)) if valid_color(c) => c.clone(),
                _ => DEFAULT_COLOR.to_string(),
            };
            let desc = match f("desc") {
                None | Some(J::Null) => String::new(),
                Some(J::Str(s)) => s.chars().take(200).collect(),
                // bool/sayı/dizi/nesne: Python `str(v or "")` biçimi Rust'ta taklit edilmez
                Some(_) => return Err(()),
            };
            st.defs.push((k.clone(), color, desc));
        }
    }
    if let Some(J::Obj(assign)) = get("assign") {
        for (k, v) in assign {
            if k.is_empty() {
                continue;
            }
            let J::Arr(items) = v else { continue };
            let names: Vec<String> = items
                .iter()
                .filter_map(|x| match x {
                    J::Str(s) if valid_name(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            if !names.is_empty() {
                st.assign.push((k.clone(), names));
            }
        }
    }
    Ok(st)
}

/// Python'un `ljust` eşi (karakter sayısı; `str.format` `:N` kesmez).
fn pad(s: &str, n: usize) -> String {
    let len = s.chars().count();
    let mut o = s.to_string();
    for _ in len..n {
        o.push(' ');
    }
    o
}

/// `Ok((stdout, çıkış kodu))`; `Err` = Python'a (hiçbir şey yazılmadı).
pub fn run(a: &LabelArgs, claudeops_dir: &str) -> Result<(String, i32), &'static str> {
    let st = read_raw(claudeops_dir).map_err(|()| "labels.json Rust'ın bilmediği biçimde")?;
    let mut out = String::new();
    let mut code = 0;
    match a {
        LabelArgs::All => {
            let mut rows: Vec<&(String, Vec<String>)> = st.assign.iter().collect();
            rows.sort_by(|x, y| x.0.cmp(&y.0));
            for (k, v) in rows {
                out.push_str(&format!("{} {}\n", pad(k, 24), v.join(" ")));
            }
        }
        LabelArgs::Of(name) => {
            let key = key_for(name);
            let l = st
                .assign
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.join(" "))
                .unwrap_or_default();
            out.push_str(if l.is_empty() { "(etiket yok)" } else { &l });
            out.push('\n');
        }
        LabelArgs::Find(l) => {
            let mut names: Vec<&str> = st
                .assign
                .iter()
                .filter(|(_, v)| v.iter().any(|x| x == l))
                .map(|(k, _)| k.as_str())
                .collect();
            names.sort_unstable();
            if names.is_empty() {
                out.push_str(&format!("(etiket yok: {l})\n"));
                code = 1;
            } else {
                out.push_str(&names.join("\n"));
                out.push('\n');
            }
        }
        LabelArgs::Defs => {
            let mut row = |n: &str, color: &str, system: bool, desc: &str| {
                out.push_str(&format!(
                    "{} {color}  {}  {desc}\n",
                    pad(n, 18),
                    if system { "sistem" } else { "özel  " }
                ));
            };
            for (n, c, d) in SYSTEM {
                row(n, c, true, d);
            }
            for (n, c, d) in &st.defs {
                row(n, c, false, d);
            }
        }
    }
    Ok((out, code))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Option<LabelArgs> {
        parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn accepted_forms() {
        assert_eq!(p(&[]), Some(LabelArgs::All));
        assert_eq!(p(&["defs"]), Some(LabelArgs::Defs));
        assert_eq!(p(&["proj"]), Some(LabelArgs::Of("proj".into())));
        assert_eq!(
            p(&["--find", "stuck"]),
            Some(LabelArgs::Find("stuck".into()))
        );
    }

    #[test]
    fn everything_else_is_delegated() {
        for v in [
            &["x", "+a"][..],
            &["x", "-a"],
            &["x", "+a", "-b"],
            &["defs", "add", "x"],
            &["defs", "rm", "x"],
            &["defs", "x"],
            &["-h"],
            &["--help"],
            &["--find"],
            &["--find", ""],
            &["--find", "-x"],
            &["--find=x"],
            &["--fin", "x"],
            &["--find", "a", "b"],
            &["x", "--find", "a"],
            &["--"],
            &[""],
            &["-x"],
            &["ü"],
            &["a\nb"],
        ] {
            assert_eq!(p(v), None, "{v:?}");
        }
    }

    #[test]
    fn key_for_matches_regex() {
        assert_eq!(key_for("ae20261101"), "ae");
        assert_eq!(key_for("ae20261101x_y"), "ae");
        assert_eq!(key_for("cops2026120712"), "cops");
        assert_eq!(key_for("a12345678"), "a");
        assert_eq!(key_for("ab123456789"), "ab"); // lazy: 1. grup en kısa
        assert_eq!(key_for("plain"), "plain");
        assert_eq!(key_for("1a20261101"), "1a20261101");
        assert_eq!(key_for("a2026110"), "a2026110");
        assert_eq!(key_for("ae20261101-x"), "ae20261101-x");
        assert_eq!(key_for("a b20261101"), "a b20261101");
    }

    #[test]
    fn names_and_colors() {
        assert!(valid_name("a"));
        assert!(valid_name("0a_-b"));
        assert!(valid_name(&"a".repeat(32)));
        assert!(!valid_name(&"a".repeat(33)));
        assert!(!valid_name("-a") && !valid_name("A") && !valid_name("") && !valid_name("a b"));
        assert!(valid_color("#aBc123") && !valid_color("#abc12") && !valid_color("abc1234"));
    }

    fn parsed(s: &str) -> Result<J, bool> {
        let mut q = P {
            b: s.as_bytes(),
            i: 0,
        };
        q.value(0).map_err(|e| matches!(e, PErr::Delegate))
    }

    #[test]
    fn json_edge_cases() {
        assert!(parsed("{\"a\":[1,2.5e3,-0,true,null]}").is_ok());
        assert_eq!(parsed("NaN"), Err(true));
        assert_eq!(parsed("{\"a\":1,\"a\":2}"), Err(true));
        assert_eq!(parsed("\"\\ud800\""), Err(true));
        assert_eq!(parsed("\"\\ud83d\\ude00\""), Ok(J::Str("😀".into())));
        assert_eq!(parsed("{"), Err(false));
        assert_eq!(parsed("01x").map(|_| ()), Ok(())); // `01`: 0 sonra artık veri (run denetler)
        assert_eq!(parsed("\"a\nb\""), Err(false));
        assert_eq!(parsed(&"[".repeat(200)), Err(true));
    }
}
