//! CLI-1 (docs/rust-cli-inventory.md): salt okur komutlar Python ile PARİTE (stdout, stderr, çıkış kodu). Yalıtık HOME/CLAUDEOPS_DIR.
mod common;
use common::*;

fn both(sb: &Sandbox, args: &[&str]) -> (std::process::Output, std::process::Output) {
    (sb.run(&py_cops(), args), sb.run(&bin(), args))
}

#[test]
fn parity_config() {
    let sb = Sandbox::new();
    let (p, r) = both(&sb, &["config"]);
    same(&p, &r, "dosya yok");
    assert_eq!(r.status.code(), Some(1));
    let f = sb.home().join(".claude.json");
    std::fs::write(&f, "{\"a\": 1}").unwrap();
    let (p, r) = both(&sb, &["config"]);
    same(&p, &r, "geçerli");
    assert_eq!(r.status.code(), Some(0));
    for bad in [&b"{"[..], b"", b"NaN", b"\xef\xbb\xbf{}", b"[1,]"] {
        std::fs::write(&f, bad).unwrap();
        let (p, r) = both(&sb, &["config"]);
        same(&p, &r, &format!("bozuk {bad:?}"));
    }
    let (p, r) = both(&sb, &["config", "-h"]);
    same(&p, &r, "yardım");
}
