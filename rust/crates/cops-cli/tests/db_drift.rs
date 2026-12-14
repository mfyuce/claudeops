//! `db status --drift` ve `db materialize [AD...] [--apply]`: Rust <-> Python PARİTE (stdout, çıkış kodu, yazılan dosya baytları).
mod common;
use common::*;
use std::fs;

fn seed_db(sb: &Sandbox) {
    let py = repo().join("py");
    let code = r##"
import sys
sys.path.insert(0, sys.argv[1])
from claudeops import store
s = store.Store(sys.argv[2] + "/claudeops.db")
s.set_doc("hosts", {"a": 1, "b": [1.5, None, True], "ü": "türkçe   \"q\""})
s.set_doc("steward/cfg", {"mode": "act", "n": 3, "x": 1e-7, "big": 12345678901234567890})
s.set_doc("zz", [])
s.append_log("diag", {"k": "v", "t": 0.1})
s.append_log("diag", {"k": "w", "t": 1e22})
s.append_log("steward/log", {"é": 1})
s.replace_tsv("roster.tsv", "# c\nname\tcli\nx\ty\n")
s.replace_tsv("models.tsv", "a\tb\n")
"##;
    let o = std::process::Command::new("python3")
        .args(["-c", code])
        .arg(&py)
        .arg(sb.state())
        .env("CLAUDEOPS_DIR", sb.state())
        .env("HOME", sb.home())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

fn norm(o: &std::process::Output, sb: &Sandbox) -> (Option<i32>, String, String) {
    let s = sb.state().to_str().unwrap().to_string();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).replace(&s, "<S>"),
        String::from_utf8_lossy(&o.stderr).replace(&s, "<S>"),
    )
}

fn tree(sb: &Sandbox) -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    fn walk(d: &std::path::Path, root: &std::path::Path, v: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, v);
            } else if p.extension().is_some_and(|x| x == "json") {
                v.push((
                    p.strip_prefix(root).unwrap().display().to_string(),
                    fs::read(&p).unwrap(),
                ));
            }
        }
    }
    walk(&sb.state(), &sb.state(), &mut v);
    v.sort();
    v
}

/// Her kipte iki yalıtık kum havuzu: Python ve Rust aynı tohumdan başlar.
fn scenario(prep: &dyn Fn(&Sandbox), args: &[&str], expect_rust: bool) {
    let (p, r) = (Sandbox::new(), Sandbox::new());
    for sb in [&p, &r] {
        seed_db(sb);
        prep(sb);
    }
    let po = p.run(&py_cops(), args);
    let mut c = r.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(args);
    let ro = if expect_rust {
        c.output().unwrap()
    } else {
        r.run(&bin(), args)
    };
    if expect_rust {
        assert_eq!(norm(&po, &p), norm(&ro, &r), "{args:?}");
        assert_eq!(tree(&p), tree(&r), "dosyalar {args:?}");
    } else {
        assert_eq!(ro.status.code(), Some(125), "{args:?} devredilmeliydi");
    }
}

fn nothing(_: &Sandbox) {}

fn some_files(sb: &Sandbox) {
    let d = sb.state();
    fs::create_dir_all(d.join("steward")).unwrap();
    fs::write(
        d.join("hosts.json"),
        r#"{"a": 1.0, "b": [1.5, null, true], "ü": "türkçe   \"q\""}"#,
    )
    .unwrap(); // py_eq: 1 == 1.0
    fs::write(d.join("steward/cfg.json"), r#"{"mode": "observe"}"#).unwrap(); // fark
    fs::write(d.join("zz.json"), "[bozuk").unwrap(); // okunamadi
}

#[test]
fn drift_parity() {
    scenario(&nothing, &["db", "status", "--drift"], true);
    scenario(&some_files, &["db", "status", "--drift"], true);
}

#[test]
fn materialize_parity() {
    for prep in [&nothing as &dyn Fn(&Sandbox), &some_files] {
        for args in [
            &["db", "materialize"][..],
            &["db", "materialize", "--apply"],
            &["db", "materialize", "hosts", "zz"],
            &["db", "materialize", "--apply", "steward/cfg"],
            &["db", "materialize", "yok_boyle"],
            &["db", "materialize", "hosts", "yok_boyle", "--apply"],
        ] {
            scenario(prep, args, true);
        }
    }
}

#[test]
fn materialize_delegated() {
    for args in [
        &["db", "materialize", "../x"][..],
        &["db", "materialize", "/abs"],
        &["db", "materialize", "a//b"],
        &["db", "materialize", "--apply", "--apply"],
        &["db", "materialize", "-x"],
        &["db", "materialize", "hosts", "--apply", "zz"],
        &["db", "materialize", "yok_boyle", "--apply", "hosts"],
    ] {
        let sb = Sandbox::new();
        seed_db(&sb);
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(args);
        assert_eq!(c.output().unwrap().status.code(), Some(125), "{args:?}");
    }
}
