//! `usage` (CLI-1): Python ile bayt bayt aynı; Rust'ın bilmediği biçimler ve şüpheli durumlar devredilir.
//! Sahte süreç/aracılar `list_bin.rs` ile aynı kalıp (argv'si `claude --remote-control AD --resume SID` olan bash).
mod common;
use common::*;
use std::ffi::OsStr;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Fake(Child);
impl Drop for Fake {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        #[allow(clippy::disallowed_methods)]
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn unique(tag: &str) -> String {
    let pid: String = std::process::id()
        .to_string()
        .bytes()
        .map(|b| char::from(b'a' + (b - b'0')))
        .collect();
    format!("zzrsusg{tag}{pid}")
}

fn fake_claude(sb: &Sandbox, name: &str, extra: &[&str]) -> Fake {
    let mut c = Command::new("/bin/bash");
    c.arg0("claude")
        .args(["--norc", "--noprofile", "-c", "echo hazir; read -r _"])
        .args(["--remote-control", name])
        .args(extra.iter().map(OsStr::new))
        .env_clear()
        .current_dir(sb.t.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut f = Fake(c.spawn().unwrap());
    let mut line = [0u8; 6];
    std::io::Read::read_exact(f.0.stdout.as_mut().unwrap(), &mut line).unwrap();
    f
}

/// Bu makinede çalışan gerçek agy süreçleri yalıtık durum dizininde "yeni öğrenilen" sayılıp devre yol açmasın.
fn seed_agy(sb: &Sandbox) {
    let cfg = cops_procscan::Config {
        proc_root: "/proc".into(),
        claude_dir: sb.home().join(".claude"),
        agy_cache: sb
            .home()
            .join(".gemini/antigravity-cli/cache/last_conversations.json"),
        agy_sids: sb.state().join("agy_sids.json"),
        agy_conversations: sb.state().join("agy_conversations"),
        // SAFETY: argümansız libc çağrısı.
        uid: unsafe { libc::getuid() },
        clk_tck: 100,
    };
    let learned = cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip).agy_learned;
    let map: serde_json::Map<String, serde_json::Value> = learned
        .into_iter()
        .map(|(n, s)| (n, serde_json::Value::String(s)))
        .collect();
    std::fs::write(
        &cfg.agy_sids,
        serde_json::to_vec(&serde_json::Value::Object(map)).unwrap(),
    )
    .unwrap();
}

/// Python `jsonl_path_for` dizin kodlaması: harf/rakam dışı her karakter `-`.
fn encode(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn row(id: &str, model: &str, i: u64, o: u64, cw: u64, cr: u64) -> String {
    format!(
        "{{\"type\":\"assistant\",\"requestId\":\"r{id}\",\"message\":{{\"id\":\"{id}\",\"model\":\"{model}\",\"usage\":{{\"input_tokens\":{i},\"output_tokens\":{o},\"cache_creation_input_tokens\":{cw},\"cache_read_input_tokens\":{cr}}}}}}}\n"
    )
}

fn transcript(sb: &Sandbox, sid: &str, body: &str) -> std::path::PathBuf {
    let cwd = sb.t.path().canonicalize().unwrap();
    let d = sb
        .home()
        .join(".claude/projects")
        .join(encode(cwd.to_str().unwrap()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(format!("{sid}.jsonl"));
    std::fs::write(&p, body).unwrap();
    p
}

fn without_python(sb: &Sandbox, args: &[&str]) -> std::process::Output {
    sb.cmd(&bin())
        .env("COPS_PY", "/yok/py/cops")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn usage_matches_python_bytes_and_is_answered_without_python() {
    let _sira = serial();
    let sb = Sandbox::new();
    let (a, b, c) = (unique("a"), unique("b"), unique("c"));
    let _fa = fake_claude(&sb, &a, &["--resume", "sida"]);
    let _fb = fake_claude(&sb, &b, &["--resume", "sidb"]);
    let _fc = fake_claude(&sb, &c, &["--resume", "sidc"]); // transkripti yok
    let big = row("m1", "claude-opus-5-5", 1500, 20000, 300, 4000000)
        + &row("m2", "claude-opus-5-5", 10, 5, 0, 7)
        + "bozuk satır\n";
    let p = transcript(&sb, "sida", &big);
    transcript(&sb, "sidb", &row("n1", "claude-sonnet-5-5", 3, 4, 5, 6));
    let sub = p.with_extension("").join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        sub.join("agent-1.jsonl"),
        row("s1", "claude-opus-5-5", 100, 200, 300, 400),
    )
    .unwrap();
    seed_agy(&sb);
    let names = format!("{a},{b},{c}");
    let yok = unique("yok");
    let cases: Vec<Vec<&str>> = vec![
        vec!["usage", &names],
        vec!["usage", &a, &b, "--top", "1"],
        vec!["usage", &names, "--json"],
        vec!["usage", "--json", &b],
        vec!["usage", &a, "--top", "0"],
        vec!["usage", &yok],
        vec!["usage", &yok, "--json"],
    ];
    for args in &cases {
        let mut r = without_python(&sb, args);
        for _ in 0..2 {
            if r.status.code() != Some(125) {
                break;
            }
            seed_agy(&sb);
            r = without_python(&sb, args);
        }
        assert_eq!(r.status.code(), Some(0), "{args:?}: Rust'ta cevaplanmalı");
        let p = sb.run(&py_cops(), args);
        same(&p, &r, &format!("{args:?}"));
    }
    // beklenen içerik (denetim boş geçmesin)
    let r = without_python(&sb, &["usage", &a, "--json"]);
    let t = String::from_utf8_lossy(&r.stdout);
    assert!(t.contains("\"cache_read\": 4000007"), "{t}");
    assert!(t.contains("\"n\": 1"), "{t}");
}

#[test]
fn usage_unknown_forms_and_other_modes_are_delegated() {
    let _sira = serial();
    let sb = Sandbox::new();
    seed_agy(&sb);
    for args in [
        &["usage", "--day"][..],
        &["usage", "--account"],
        &["usage", "-h"],
        &["usage", "--top", "x"],
        &["usage", "--top=3"],
    ] {
        let r = without_python(&sb, args);
        assert_eq!(r.status.code(), Some(125), "{args:?}");
        assert!(r.stdout.is_empty());
    }
}
