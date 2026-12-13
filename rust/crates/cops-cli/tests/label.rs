//! CLI-2 `label` (salt okunur kipler): Rust ↔ Python PARİTE (stdout, stderr, çıkış kodu). Sahte `labels.json` varyantları
//! geçici CLAUDEOPS_DIR altında; gerçek `~/.claude` yok. Rust hiçbir şey yazmaz (dosya önce/sonra eşit).
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;

fn put(sb: &Sandbox, body: &[u8]) {
    fs::write(sb.state().join("labels.json"), body).unwrap();
}

/// Python'un okuma-yalnız kiplerinde Rust ile aynı çıktıyı verdiği argüman listeleri.
const READ_ARGS: &[&[&str]] = &[
    &[],
    &["defs"],
    &["proj"],
    &["ae20261101"],
    &["ae20261101x_y"],
    &["cops2026120712"],
    &["ab123456789"],
    &["z12345678"],
    &["yok"],
    &["Tür"],
    &["a b"],
    &["--find", "stuck"],
    &["--find", "yok"],
    &["--find", "periodic"],
    &["--find", "x"],
];

fn parity_all(sb: &Sandbox, what: &str) {
    let before = fs::read(sb.state().join("labels.json")).ok();
    for args in READ_ARGS {
        let mut a = vec!["label"];
        a.extend_from_slice(args);
        let py = sb.run(&py_cops(), &a);
        let rs = sb.run(&bin(), &a);
        same(&py, &rs, &format!("{what}: {args:?}"));
    }
    assert_eq!(
        before,
        fs::read(sb.state().join("labels.json")).ok(),
        "{what}: dosya değişti"
    );
}

fn many_labels() -> String {
    let mut assign = String::new();
    for i in 0..26 {
        if i > 0 {
            assign.push(',');
        }
        assign.push_str(&format!("\"proj{i:02}\":[\"stuck\",\"l{i}\",\"periodic\"]"));
    }
    format!("{{\"version\":1,\"defs\":{{}},\"assign\":{{{assign}}}}}")
}

#[test]
fn parity_variants() {
    let long = "ş".repeat(250);
    let fancy = format!(
        r##"{{"version":1,
 "defs":{{
  "ozel":{{"color":"#AbCdEf","desc":"Türkçe açıklama: çğıöşü ÇĞİÖŞÜ"}},
  "badcolor":{{"color":"red","desc":"x"}},
  "nocolor":{{"desc":"y"}},
  "intcolor":{{"color":5,"desc":null}},
  "long":{{"color":"#000000","desc":"{long}"}},
  "emoji":{{"color":"#123456","desc":"😀 açık \"tırnak\" \\ ters"}},
  "stuck":{{"color":"#ffffff","desc":"sistem ezilmez"}},
  "Bad-Name":{{"color":"#ffffff","desc":"geçersiz ad"}},
  "{n33}":{{"desc":"33 karakter"}},
  "nonobj":5,
  "nulldef":null,
  "-lead":{{}},
  "ok-name_1":{{"color":"#00ff00"}}
 }},
 "assign":{{
  "proj":["stuck","ozel","Bad","stuck",5,null,"ok-name_1"],
  "ae":["periodic"],
  "ab":["needs-review"],
  "":["stuck"],
  "empty":[],
  "allbad":["A","-x"],
  "notlist":"stuck",
  "objval":{{"a":1}},
  "Türkçe-proje":["stuck","needs-review"],
  "z":["stuck"],
  "ae20261101":["blocked-budget"],
  "a b":["stuck"],
  "cops":["x"]
 }}}}"##,
        n33 = "a".repeat(33)
    );
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("boş nesne", b"{}".to_vec()),
        ("yalnız boşluk/boş dosya", b"".to_vec()),
        ("boşluk", b"  \n".to_vec()),
        ("bozuk json", b"{\"defs\": ".to_vec()),
        ("artık veri", b"{} x".to_vec()),
        ("dizi kök", b"[1,2]".to_vec()),
        ("dize kök", b"\"x\"".to_vec()),
        ("sayı kök", b"5".to_vec()),
        ("null kök", b"null".to_vec()),
        (
            "defs/assign yanlış tür",
            br#"{"defs":[1],"assign":"x"}"#.to_vec(),
        ),
        (
            "boş atama listesi",
            br#"{"defs":{},"assign":{"p":[],"q":["stuck"]}}"#.to_vec(),
        ),
        ("karışık", fancy.into_bytes()),
        ("24+ etiket", many_labels().into_bytes()),
        ("tek tırnak ve sondaki virgül", b"{'defs':{},}".to_vec()),
        (
            "ham denetim karakteri",
            b"{\"defs\":{\"a\":{\"desc\":\"x\ty\"}}}".to_vec(),
        ),
        (
            "kaçışlı vekil çifti",
            br#"{"defs":{"a":{"desc":"\ud83d\ude00"}}}"#.to_vec(),
        ),
        (
            "ondalık/üstel sayılar",
            br#"{"x":[1.5e3,-0,0.0,1E+2],"assign":{"p":["stuck"]}}"#.to_vec(),
        ),
        ("bozuk sayı", br#"{"x":01}"#.to_vec()),
    ];
    for (name, body) in &cases {
        let sb = Sandbox::new();
        put(&sb, body);
        parity_all(&sb, name);
    }
    // dosya yok
    parity_all(&Sandbox::new(), "dosya yok");
}

#[test]
fn parity_whitespace_and_crlf() {
    let sb = Sandbox::new();
    put(
        &sb,
        b" \r\n\t{\"assign\" :\r\n {\"p\" : [ \"stuck\" , \"a\" ] } ,\r\n \"defs\":{ \"a\" : { \"desc\" : \"x\" } } }\r\n",
    );
    parity_all(&sb, "crlf");
}

#[test]
fn delegated_json_edge_cases_match_python() {
    // Rust'ın bilmediği bozukluklar Python'a gider; sonuç Python ile bayt eşit olmalı.
    let deep_ok = format!("{}1{}", "[".repeat(150), "]".repeat(150));
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("NaN", br#"{"x":NaN,"assign":{"p":["stuck"]}}"#.to_vec()),
        ("Infinity", br#"{"x":[Infinity,-Infinity]}"#.to_vec()),
        (
            "yinelenen anahtar",
            br#"{"assign":{"p":["stuck"],"p":["periodic"]},"assign":{"q":["stuck"]}}"#.to_vec(),
        ),
        (
            "yinelenen def",
            br#"{"defs":{"a":{"desc":"1"},"b":{},"a":{"desc":"2"}}}"#.to_vec(),
        ),
        ("derin", deep_ok.into_bytes()),
        ("BOM", b"\xef\xbb\xbf{\"assign\":{\"p\":[\"stuck\"]}}".to_vec()),
        (
            "UTF-8 olmayan",
            b"{\"assign\":{\"p\\xff\":[\"stuck\"]}}\xff".to_vec(),
        ),
        (
            "yalnız vekil",
            br#"{"defs":{"a":{"desc":"\ud800"}}}"#.to_vec(),
        ),
        (
            "desc sayı",
            br#"{"defs":{"a":{"desc":123},"b":{"desc":1.50},"c":{"desc":0}}}"#.to_vec(),
        ),
        (
            "desc bool/liste",
            br#"{"defs":{"a":{"desc":true},"b":{"desc":[1,"x"]},"c":{"desc":false},"d":{"desc":{}}}}"#
                .to_vec(),
        ),
        (
            "çok uzun sayı",
            format!("{{\"x\":{}}}", "9".repeat(5000)).into_bytes(),
        ),
    ];
    for (name, body) in &cases {
        let sb = Sandbox::new();
        put(&sb, body);
        parity_all(&sb, name);
    }
}

#[test]
fn labels_json_is_a_directory_or_unreadable() {
    let sb = Sandbox::new();
    fs::create_dir(sb.state().join("labels.json")).unwrap();
    for args in READ_ARGS {
        let mut a = vec!["label"];
        a.extend_from_slice(args);
        same(
            &sb.run(&py_cops(), &a),
            &sb.run(&bin(), &a),
            &format!("{args:?}"),
        );
    }
}

#[test]
fn usage_errors_and_help_match_python() {
    // Yazmayan devredilmiş biçimler (başarılı yazma kipi HİÇ koşulmaz).
    let sb = Sandbox::new();
    put(
        &sb,
        br#"{"defs":{},"assign":{"proj":["stuck"],"ae":["periodic"]}}"#,
    );
    let before = fs::read(sb.state().join("labels.json")).unwrap();
    for args in [
        &["label", "-h"][..],
        &["label", "--help"],
        &["label", "--find"],
        &["label", "--find", ""],
        &["label", "--find=stuck"],
        &["label", "--fin", "stuck"],
        &["label", "--find", "stuck", "extra"],
        &["label", "--find", "-x"],
        &["label", "proj", "stuck"],
        &["label", "proj", "+Bad"],
        &["label", "proj", "+a", "b"],
        &["label", "defs", "x"],
        &["label", "defs", "add"],
        &["label", "defs", "rm"],
        &["label", "defs", "rm", "a", "b"],
        &["label", "defs", "add", "stuck"],
        &["label", "defs", "rm", "stuck"],
        &["label", "defs", "rm", "Bad"],
        &["label", "defs", "add", "Bad"],
        &["label", "defs", "add", "ok", "#12"],
        &["label", "defs", "rm", "yokboyle"],
        &["label", "proj", "+stuck", "-stuck", "-periodic", "x"],
        &["label", "-x"],
        &["label", "--", "proj"],
        &["label", ""],
        &["label", "proj\n"],
        &["label", "--bogus"],
    ] {
        same(
            &sb.run(&py_cops(), args),
            &sb.run(&bin(), args),
            &format!("{args:?}"),
        );
    }
    assert_eq!(
        before,
        fs::read(sb.state().join("labels.json")).unwrap(),
        "dosya değişti"
    );
}

#[test]
fn unknown_write_forms_are_delegated_and_nothing_is_written() {
    // Rust'un bilmediği yazma biçimleri Python'a gider; `COPS_PY` geçersiz: devir hata verir ve dosya DEĞİŞMEZ.
    // (Bilinen yazan kipler `tests/label_write.rs`.)
    let sb = Sandbox::new();
    put(&sb, br#"{"defs":{},"assign":{"proj":["stuck"]}}"#);
    let before = fs::read(sb.state().join("labels.json")).unwrap();
    for args in [
        &["label", "proj", "x"][..],
        &["label", "proj", "+Bad"],
        &["label", "defs", "zzz"],
        &["label", "-x", "+y"],
    ] {
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(args);
        let o = c.output().unwrap();
        assert_ne!(o.status.code(), Some(0), "{args:?}");
        assert_eq!(
            before,
            fs::read(sb.state().join("labels.json")).unwrap(),
            "{args:?}"
        );
    }
}

#[test]
fn read_modes_run_without_python() {
    let sb = Sandbox::new();
    put(
        &sb,
        br##"{"defs":{"ozel":{"color":"#abcdef","desc":"d"}},"assign":{"b":["x","stuck"],"a":["x"]}}"##,
    );
    let run = |args: &[&str]| {
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(args);
        let o = c.output().unwrap();
        (
            o.status.code(),
            String::from_utf8(o.stdout).unwrap(),
            o.stderr,
        )
    };
    let (c, t, e) = run(&["label"]);
    assert_eq!(
        (c, t.as_str(), e.is_empty()),
        (
            Some(0),
            "a                        x\nb                        x stuck\n",
            true
        )
    );
    let (c, t, _) = run(&["label", "--find", "x"]);
    assert_eq!((c, t.as_str()), (Some(0), "a\nb\n"));
    let (c, t, _) = run(&["label", "--find", "q"]);
    assert_eq!((c, t.as_str()), (Some(1), "(etiket yok: q)\n"));
    let (c, t, _) = run(&["label", "defs"]);
    assert_eq!(c, Some(0));
    assert!(
        t.lines().count() == 8 && t.contains("ozel               #abcdef  özel    d\n"),
        "{t}"
    );
    let (c, t, _) = run(&["label", "zzz"]);
    assert_eq!((c, t.as_str()), (Some(0), "(etiket yok)\n"));
}
