//! `steward panic [on|off|status] [--reason R]`: Rust <-> Python PARİTE (stdout, çıkış kodu, `steward/PANIC` içeriği;
//! saniye damgası maskelenir). Yalıtık CLAUDEOPS_DIR.
mod common;
use common::{bin, py_cops, Sandbox};
use std::fs;

fn flag(sb: &Sandbox) -> Option<String> {
    let t = fs::read_to_string(sb.state().join("steward/PANIC")).ok()?;
    // "YYYY-MM-DDTHH:MM:SS neden": damga 19 karakter
    assert!(t.len() > 19 && t.as_bytes()[10] == b'T', "{t:?}");
    Some(format!("#{}", &t[19..]))
}

fn run_seq(seqs: &[&[&str]], rust: bool) -> Vec<(Option<i32>, String, Option<String>)> {
    let sb = Sandbox::new();
    seqs.iter()
        .map(|args| {
            let mut a = vec!["steward"];
            a.extend_from_slice(args);
            let o = if rust {
                let mut c = sb.cmd(&bin());
                c.env("COPS_PY", "/yok/cops").args(&a);
                c.output().unwrap()
            } else {
                sb.run(&py_cops(), &a)
            };
            (
                o.status.code(),
                String::from_utf8_lossy(&o.stdout).into_owned(),
                flag(&sb),
            )
        })
        .collect()
}

#[test]
fn panic_parity() {
    let seqs: &[&[&str]] = &[
        &["panic"],
        &["panic", "status"],
        &["panic", "on", "--reason", "acil durum ş"],
        &["panic", "status"],
        &["panic", "on"],
        &["-s", "default", "panic", "status"],
        &["panic", "--reason", "x", "on"],
        &["panic", "off", "--reason", "yok sayılır"],
        &["panic", "off"],
        &["panic", "on", "--reason", ""],
        &["panic", "off"],
    ];
    assert_eq!(run_seq(seqs, false), run_seq(seqs, true));
}

#[test]
fn panic_delegated() {
    for args in [
        &["panic", "zz"][..],
        &["panic", "on", "off"],
        &["panic", "--reason=x"],
        &["panic", "--reason", "-x"],
        &["panic", "--reason"],
        &["-s", "iso", "panic", "status"],
    ] {
        let sb = Sandbox::new();
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").arg("steward").args(args);
        assert_eq!(c.output().unwrap().status.code(), Some(125), "{args:?}");
        assert!(flag(&sb).is_none());
    }
}
