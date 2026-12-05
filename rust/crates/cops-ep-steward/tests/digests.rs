//! `digests` ve `digest/file`: gerçek `web_steward.http_get` ile bayt bayt parite (liste sırası, mtime, ad deseni, symlink,
//! kesme, sır maskeleme) ve "Python'a bırak" durumları.
mod common;
use common::*;
use cops_ep_steward::Endpoint::{DigestFile, Digests};
use cops_state::Backend;

const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": " reviewer "}}}"#;

/// Gerçek sır DEĞİL: biçim örnekleri (satırlar birleştirilerek kurulur).
fn secrets() -> String {
    [
        format!("anahtar sk-{}", "A1b2C3d4E5f6G7h8I9"),
        format!("gh ghp_{}", "abcdefghij0123456789XY"),
        format!("hf hf_{}", "abcdefghij0123456789XY"),
        format!("aws AKIA{}", "ABCDEFGH12345678"),
        format!("Authorization: Bearer {}", "abc.def-ghi_jkl012345"),
        format!(
            "dsn postgres://kul:{}@db.local/x ve yine {} geçti",
            "cokGizli123", "cokGizli123"
        ),
        format!("password = \"{}\"", "hunter2hunter2"),
        format!("--token {}", "abcd1234efgh"),
        format!("parola: {}", "Zx9!qq12ab"),
        format!(
            "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----",
            "MIIabc"
        ),
        "Türkçe İŞĞÜ ışık — “tırnak” 😀 düz metin".to_string(),
    ]
    .join("\n")
}

fn fixture(e: &Env) {
    e.write("settings.json", SETTINGS);
    for n in ["2026-12-01.md", "2026-12-05.md", "2026-11-30.md"] {
        e.write(&format!("steward/daily/{n}"), format!("# {n}\n"));
    }
    for n in [
        "tour-5.md",
        "tour-1796000000.md",
        "tour-007.md",
        "tour-7.md",
    ] {
        e.write(&format!("steward/workspace/tours/{n}"), "t\r\nur");
    }
    for n in ["notlar.md", "2026-12-05.md.bak", "tour-1.txt"] {
        e.write(&format!("steward/daily/{n}"), "x");
    }
    std::fs::create_dir_all(e.state.join("steward/daily/2026-10-10.md")).unwrap();
    std::os::unix::fs::symlink(
        e.state.join("settings.json"),
        e.state.join("steward/daily/2026-10-11.md"),
    )
    .unwrap();
    e.write("steward/daily/2026-12-02.md", secrets());
    e.write(
        "steward/daily/2026-12-03.md",
        b"bozuk \xff\xfe \xe2\x82 son",
    );
    let mut big = "ş".repeat(140 * 1024).into_bytes();
    big.extend_from_slice(b"son");
    e.write("steward/daily/2026-12-04.md", big);
    for i in 0..70 {
        e.write(
            &format!("steward/stewards/iso/workspace/tours/tour-{i}.md"),
            "x",
        );
    }
    e.write("steward/stewards/rev/daily/2026-12-05.md", "gizli kalır");
}

const FILE_QUERIES: [&str; 18] = [
    "",
    "kind=daily",
    "kind=x&name=2026-12-05.md",
    "kind=daily&name=2026-12-05.md",
    "kind=%20daily%20&name=%202026-12-05.md%0A",
    "kind=daily&name=2026-12-02.md",
    "kind=daily&name=2026-12-03.md",
    "kind=daily&name=2026-12-04.md",
    "kind=daily&name=2026-10-10.md",
    "kind=daily&name=2026-10-11.md",
    "kind=daily&name=2026-01-01.md",
    "kind=daily&name=../../settings.json",
    "kind=tours&name=tour-007.md",
    "kind=tours&name=2026-12-05.md",
    "kind=tours&name=tour-1.md&steward=iso",
    "kind=daily&name=2026-12-05.md&steward=rev",
    "kind=daily&name=x&steward=rev",
    "kind=daily&name=2026-12-05.md&steward=iso",
];

#[test]
fn parity_all_backends() {
    for b in BACKENDS {
        let e = env(b);
        // hiç dizin yok
        assert_same(&e, b, Digests, &["", "steward=default"]);
        fixture(&e);
        let out = assert_same(&e, b, Digests, &["", "steward=iso", "steward=rev"]);
        assert!(out[0].contains("tour-007.md"), "{}", out[0]);
        assert!(!out[0].contains("2026-10-11"), "symlink listelenmez");
        assert!(out[2].contains("\"daily\": []"), "{}", out[2]);
        let out = assert_same(&e, b, DigestFile, &FILE_QUERIES);
        assert!(out[5].contains("[REDACTED]"), "{}", out[5]);
        for secret in ["cokGizli123", "hunter2hunter2", "Zx9!qq12ab", "MIIabc"] {
            assert!(!out[5].contains(secret), "{secret}");
        }
        assert!(out[7].contains("\"truncated\": true"));
    }
}

#[test]
fn passes_to_python() {
    let e = env(Backend::Files);
    fixture(&e);
    let q = "kind=daily&name=2026-12-05.md";
    // maskeleme motorlarının ayrışabileceği karakter
    e.write(
        "steward/daily/2026-12-05.md",
        format!("e\u{301}sk-{}", "A1b2C3d4E5f6G7h8I9"),
    );
    assert_eq!(rust(&e, Backend::Files, DigestFile, q), None);
    for ep in [Digests, DigestFile] {
        assert_eq!(rust(&e, Backend::Files, ep, "steward=yok"), None);
    }
    e.write("settings.json", "{bozuk");
    assert_eq!(rust(&e, Backend::Files, Digests, "steward=iso"), None);
}

/// Süzgeçten geçen HER kod noktası (0..0x3FFFF) için, sırrın iki yanına konunca Python ile aynı maskeleme.
#[test]
fn redaction_every_accepted_codepoint() {
    use cops_ep_steward::digests::redaction_matches_python;
    use cops_state::Json;
    let key = format!("sk-{}", "A1b2C3d4E5f6G7h8I9");
    let inputs: Vec<String> = (0..0x40000u32)
        .filter_map(char::from_u32)
        .map(|c| {
            format!("{c}{key}{c} AKIA{}{c}|{c}Bearer{c}{key}{c}|token{c}={c}abcd1234efgh{c}|a://u{c}:p4ssw0rd{c}@h|parola{c}: Zx9!qq12ab{c}", "ABCDEFGH12345678")
        })
        .filter(|s| redaction_matches_python(s))
        .collect();
    assert!(inputs.len() > 2000, "{}", inputs.len());
    let e = env(Backend::Files);
    let json = Json::Array(inputs.iter().map(|s| Json::from(s.as_str())).collect()).to_compact();
    let (ok, out, err) = e.py_try(
        "files",
        "from claudeops import review as rv
out = [rv.redact_secrets(s) for s in json.loads(sys.stdin.buffer.read().decode('utf-8'))]
sys.stdout.buffer.write(json.dumps(out).encode())",
        &json,
        &[],
    );
    assert!(ok, "{err}");
    let py = Json::parse(&out).unwrap();
    let py = py.as_array().unwrap();
    assert_eq!(py.len(), inputs.len());
    let diff: Vec<String> = inputs
        .iter()
        .zip(py)
        .filter(|(s, p)| {
            Some(cops_review_core::redact::redact_secrets(s, &[]).as_str()) != p.as_str()
        })
        .map(|(s, _)| format!("U+{:04X}", s.chars().next().unwrap() as u32))
        .collect();
    assert!(
        diff.is_empty(),
        "{} ayrışan: {:?}",
        diff.len(),
        &diff[..diff.len().min(60)]
    );
}
