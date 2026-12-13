//! CLI-2 `label` yazan kipler: Rust ↔ Python PARİTE (stdout, stderr, çıkış kodu) VE sonuç `labels.json` baytları.
//! İki ayrı yalıtık CLAUDEOPS_DIR (biri Python, biri Rust) aynı tohumdan aynı komut dizisini koşar; gerçek `~/.claude` ve panel yok.
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;

fn seq(seed: Option<&[u8]>, steps: &[&[&str]], what: &str) {
    let (py, rs) = (Sandbox::new(), Sandbox::new());
    if let Some(b) = seed {
        fs::write(py.state().join("labels.json"), b).unwrap();
        fs::write(rs.state().join("labels.json"), b).unwrap();
    }
    for s in steps {
        let mut a = vec!["label"];
        a.extend_from_slice(s);
        let p = py.run(&py_cops(), &a);
        let r = rs.run(&bin(), &a);
        same(&p, &r, &format!("{what}: {s:?}"));
    }
    let f = |sb: &Sandbox| fs::read(sb.state().join("labels.json")).ok();
    assert_eq!(f(&py), f(&rs), "{what}: labels.json baytları");
}

#[test]
fn update_modes() {
    seq(
        None,
        &[
            &["proj", "+stuck", "+ozel", "-yok"],
            &["proj"],
            &["proj", "-stuck"],
            &["proj", "-ozel"],
            &["proj", "+a", "-a"],
            &["ae20261101", "+periodic"],
            &["--find", "periodic"],
            &["", "+x"],
            &["proj", "+Bad"],
            &["proj", "+"],
            &["proj", "x"],
            &["proj", "+ok", "x"],
            &["defs"],
            &["a b", "+x"],
        ],
        "update",
    );
}

#[test]
fn limits() {
    let mut steps: Vec<Vec<String>> = vec![];
    let ops: Vec<String> = (0..25).map(|i| format!("+l{i}")).collect();
    let mut a = vec!["big".to_string()];
    a.extend(ops);
    steps.push(a);
    let mut b = vec!["big2".to_string()];
    b.extend((0..24).map(|i| format!("+m{i}")));
    steps.push(b);
    steps.push(vec!["big2".into(), "+one-more".into()]);
    let refs: Vec<Vec<&str>> = steps
        .iter()
        .map(|s| s.iter().map(String::as_str).collect())
        .collect();
    let r2: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    seq(None, &r2, "limits");
}

#[test]
fn defs_modes() {
    seq(
        None,
        &[
            &["defs", "add", "yeni"],
            &[
                "defs",
                "add",
                "renkli",
                "#AbCdEf",
                "Türkçe",
                "açıklama",
                "çğış",
            ],
            &["defs", "add", "aciklama", "sadece", "metin"],
            &["defs", "add", "kotu", "#12345"],
            &["defs", "add", "kotu2", "#12345g", "x"],
            &["defs", "add", "stuck", "#ffffff"],
            &["defs", "add", "Bad"],
            &["defs", "add", "renkli", "#000000"],
            &["defs"],
            &["defs", "rm", "yeni"],
            &["defs", "rm", "yeni"],
            &["defs", "rm", "stuck"],
            &["defs", "rm", "Bad"],
            &["defs", "rm"],
            &["defs", "add"],
            &["defs", "zzz"],
            &["x", "+renkli"],
            &["defs", "rm", "renkli"],
            &["x"],
            &["--find", "renkli"],
        ],
        "defs",
    );
    let long = "ş".repeat(300);
    seq(
        None,
        &[
            &["defs", "add", "uzun", "#112233", long.as_str()],
            &["defs"],
        ],
        "uzun desc",
    );
}

#[test]
fn seeds() {
    let seeds: Vec<(&str, Vec<u8>)> = vec![
        ("bozuk", b"{\"defs\": ".to_vec()),
        ("boş", b"".to_vec()),
        ("dizi kök", b"[1]".to_vec()),
        ("utf8 değil", b"\xff\xfe{}".to_vec()),
        (
            "karışık",
            br##"{"version":1,"defs":{"ozel":{"color":"#AbCdEf","desc":"x"},"Bad":{},"n":5},"assign":{"p":["stuck","A",5,"ozel"],"q":[],"r":"x"}}"##.to_vec(),
        ),
        ("yinelenen", br#"{"assign":{"p":["stuck"],"p":["periodic"]}}"#.to_vec()),
        ("NaN", br#"{"x":NaN,"assign":{"p":["stuck"]}}"#.to_vec()),
    ];
    for (n, s) in &seeds {
        seq(
            Some(s),
            &[
                &["p", "+periodic", "-stuck"],
                &["defs", "add", "zz"],
                &["defs", "rm", "ozel"],
                &["p"],
            ],
            n,
        );
    }
}
