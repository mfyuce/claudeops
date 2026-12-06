//! `scripts/cops-rs-install.sh` (B5): yalıtık durum dizinine kurar; kurulan `cops-rs` + `bin/cops-py` bağı ile `list` ve
//! `front status` Python `py/cops` ile aynı çıktıyı verir; bağ kalkınca devredilen komut 125 ile düşer (geri dönüş).
//! Canlı durum dizinine dokunulmaz: `CLAUDEOPS_DIR` geçici dizin, `--root` onun altı.

mod common;
use common::*;
use std::process::Command;

fn install(sb: &Sandbox, state: &str) -> std::process::Output {
    let target = std::env::var("CARGO_TARGET_DIR")
        .unwrap_or_else(|_| format!("{}/.cargo-target/rs-prov", std::env::var("HOME").unwrap()));
    let mut c = Command::new("bash");
    c.arg(repo().join("scripts/cops-rs-install.sh"))
        .env_clear()
        .env("HOME", std::env::var("HOME").unwrap())
        .env("PATH", std::env::var("PATH").unwrap())
        .env("CARGO_TARGET_DIR", target)
        .env("CLAUDEOPS_DIR", state)
        .current_dir(sb.t.path());
    c.output().unwrap()
}

#[test]
fn install_links_cops_py_and_matches_python() {
    let sb = Sandbox::new();
    let state = sb.t.path().join("inst");
    let out = install(&sb, state.to_str().unwrap());
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let rs = state.join("bin/cops-rs");
    let link = state.join("bin/cops-py");
    assert!(rs.is_file(), "cops-rs kurulmadı");
    let target = std::fs::read_link(&link).expect("cops-py bağı yok");
    assert!(
        target.ends_with("py/cops") && target.is_absolute(),
        "{target:?}"
    );

    // Kurulan ikili, bağ üzerinden: COPS_PY verilmez, bulma bin/cops-py'ye düşer.
    let run = |prog: &std::path::Path, args: &[&str]| {
        let mut c = sb.cmd(prog);
        c.args(args).env_remove("COPS_PY");
        c.output().unwrap()
    };
    let (_l, busy, free) = ports();
    let fs = ["front", "status", "--listen", &busy, "--internal", &free];
    let py = sb.run(&py_cops(), fs);
    same(&py, &run(&rs, &fs), "front status");
    let ls = ["list", "--no-cpu", "--base", "zzb5nosuchbase"];
    let py = sb.run(&py_cops(), ls);
    same(&py, &run(&rs, &ls), "list");

    // Geri dönüş: bağı kaldır -> Python'a devredilen komut 125 (açık hata), yerel komutlar çalışır.
    std::fs::remove_file(&link).unwrap();
    let o = run(&rs, &["periodic", "run", "orphan_watch"]);
    assert_eq!(
        o.status.code(),
        Some(125),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn install_refuses_relative_state_dir() {
    let sb = Sandbox::new();
    let out = install(&sb, "gorece/dizin");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("mutlak olmalı"));
    assert!(!sb.t.path().join("gorece").exists());
}
