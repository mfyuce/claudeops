//! Ortak giriş vektörleri (yalnız GİRDİ; beklenen çıktıyı her testte Python `labels.py` üretir). `labels.valid_name` ve
//! `labels.key_for` karşılaştırmaları üç crate'te aynı listeyi kullanır (`#[path]` ile eklenir).
#![allow(dead_code)]

/// Etiket/ad adayları: sınırlar, Unicode, satır sonları, türev (tarihli) adlar.
pub fn names() -> Vec<String> {
    let mut v: Vec<String> = [
        // geçerli
        "a",
        "0",
        "9",
        "ab",
        "a-b",
        "a_b",
        "0a_-b",
        "stuck",
        "waiting-owner",
        "paused-by-owner",
        "a1",
        "z9_-",
        // geçersiz biçim
        "",
        "A",
        "Z",
        "-",
        "_",
        "-a",
        "_a",
        "a b",
        " a",
        "a ",
        "a.b",
        "a/b",
        "a:b",
        "a,b",
        "a\tb",
        "a\u{0}",
        // satır sonları (fullmatch/`$` tuzağı)
        "a\n",
        "\na",
        "ab\n",
        "a\n\n",
        "a\r",
        "a\r\n",
        "a\u{85}",
        "a\u{2028}",
        "a\u{b}",
        "a\u{c}",
        // Unicode harf/rakam
        "ü",
        "ş",
        "İ",
        "ı",
        "ſ",
        "\u{212a}",
        "ａ",
        "ａｂ",
        "٣",
        "a٣",
        "٣a",
        "²",
        "a²",
        "١٢٣",
        "😀",
        "a😀",
        "é",
        "e\u{301}",
        // türev adlar (key_for)
        "ae20261101",
        "ae20261101_1",
        "ae20261101x_y",
        "ae20261101\n",
        "ae20261101\n\n",
        "ae20261101\nx",
        "ae٢٠٢٦١١٠١",
        "ae２０２６１１０１",
        "ae2026110٢",
        "a12345678",
        "ab123456789",
        "a1234567",
        "a123456789",
        "A12345678",
        "20261101",
        "1a20261101",
        "a-b20261101",
        "a b20261101",
        "ae20261101X",
        "ae20261101-x",
        "cops2026120712",
        "a2026110",
        "a20261101a20261101",
        "a2a20261101",
        "ab2026110x",
        "x20261101\u{0660}",
        "stuck20261101",
        "ü20261101",
        "aü20261101",
        "a20261101ü",
        "_a20261101",
        "a_20261101",
        "a20261101_",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa20261101",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // uzunluk sınırları
    for n in [30usize, 31, 32, 33, 34, 64, 200] {
        v.push("a".repeat(n));
        v.push(format!("0{}", "b".repeat(n - 1)));
        v.push(format!("{}-", "c".repeat(n - 1)));
        v.push(format!("{}\n", "d".repeat(n - 1)));
    }
    v.push("ş".repeat(32));
    v.push("ş".repeat(17));
    v
}

/// JSON olarak verilen dize-olmayan değerler (Python `valid_name(değer)` hep False).
pub fn non_str_json() -> Vec<&'static str> {
    vec![
        "null",
        "5",
        "0",
        "true",
        "false",
        "1.5",
        "[]",
        "[\"a\"]",
        "{}",
        "{\"a\": 1}",
    ]
}
