//! Sinyal yasağının clippy'nin göremediği yarısı (`rust/clippy.toml`): dış komutla öldürme (`Command::new("kill")` vb.)
//! hiçbir crate'in `src/` ağacında yok; hiçbir crate kendi `clippy.toml`ıyla ortak yasağı gölgelemiyor.

use std::fs;
use std::path::{Path, PathBuf};

/// Gerekçeli istisnalar (`crates/` altına göre yol). Şu an yok.
const ALLOWED: &[&str] = &[];

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Boşluk ve satır sonları atılır: birden çok satıra bölünmüş çağrı da yakalanır. `/bin/kill` gibi yollar dahil.
fn spawns_killer(text: &str) -> bool {
    let code: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(|l| l.chars().filter(|c| !c.is_whitespace()))
        .collect();
    code.split("Command::new(\"").skip(1).any(|rest| {
        let program = rest.split('"').next().unwrap_or_default();
        let name = program.rsplit('/').next().unwrap_or_default();
        matches!(name, "kill" | "pkill" | "killall")
    })
}

#[test]
fn scanner_catches_killers() {
    assert!(spawns_killer("Command::new(\"kill\")"));
    assert!(spawns_killer("std::process::Command::new(\n    \"/usr/bin/pkill\",\n)"));
    assert!(spawns_killer("Command::new(\"killall\")"));
    assert!(!spawns_killer("// Command::new(\"kill\")"));
    assert!(!spawns_killer("Command::new(\"git\").arg(\"kill\")"));
}

#[test]
fn no_crate_runs_a_kill_command_or_shadows_the_lint() {
    let root = crates_dir();
    assert!(root.parent().unwrap().join("clippy.toml").is_file());
    let mut bad = Vec::new();
    let mut scanned = 0;
    for e in fs::read_dir(&root).unwrap() {
        let krate = e.unwrap().path();
        for name in ["clippy.toml", ".clippy.toml"] {
            assert!(
                !krate.join(name).exists(),
                "{} ortak yasağı gölgeler",
                krate.join(name).display()
            );
        }
        let mut files = Vec::new();
        rust_files(&krate.join("src"), &mut files);
        for f in files {
            scanned += 1;
            let rel = f.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
            if !ALLOWED.contains(&rel.as_str()) && spawns_killer(&fs::read_to_string(&f).unwrap()) {
                bad.push(rel);
            }
        }
    }
    assert!(scanned > 0);
    assert_eq!(bad, Vec::<String>::new());
}
