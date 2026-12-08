//! `chat-mirror`: sahte `rclone` ile; uzağa yalnız değişenler gider, filtreler korunur, hata damgayı ilerletmez.

use cops_cli::chat_mirror_cmd::{run, Cfg};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const FAKE: &str = r#"#!/bin/bash
[ -f "$(dirname "$0")/fail" ] && exit 1
[ "$1" = copy ] || exit 0
n=$#; dst=${!n}; i=$((n-1)); src=${!i}; i=$((n-2)); list=${!i}
while IFS= read -r x; do t="$(dirname "$0")/up/${dst#*:}/$x"; mkdir -p "$(dirname "$t")"; cp "$src/$x" "$t"; done < "$list"
"#;

fn put(root: &Path, rel: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, "x").unwrap();
}

fn uploaded(dir: &Path) -> BTreeSet<String> {
    fn walk(d: &Path, base: &Path, out: &mut BTreeSet<String>) {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), base, out);
            } else {
                let rel = e.path().strip_prefix(base).unwrap().display().to_string();
                out.insert(rel);
            }
        }
    }
    let mut out = BTreeSet::new();
    let base = dir.join("up/chat-mirror/makine/live");
    walk(&base, &base, &mut out);
    out
}

fn set(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn only_changed_files_filters_kept_and_stamp_held_on_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let rclone = bin.join("rclone");
    fs::write(&rclone, FAKE).unwrap();
    fs::set_permissions(&rclone, fs::Permissions::from_mode(0o755)).unwrap();
    for rel in [
        ".claude/projects/p/konuşma 1.jsonl",
        ".claude/projects/p/settings.json",
        ".codex/cache/atla.jsonl",
        ".gemini/antigravity-cli/antigravity-oauth-token",
        ".gemini/antigravity-cli/conversations/a.pb",
        ".copilot/data.db",
        ".copilot/config.json",
        ".copilot/session-state/s1/events.jsonl",
        "co/steward/stewards/reviewer/agy_home_1/.gemini/antigravity-cli/conversations/c.db",
        "co/steward/stewards/reviewer/agy_home_1/.rustup/junk",
        "work/a/b/c/e/.ucli/chat/s.jsonl",
        "work/a/b/c/e/f/.ucli/chat/derin.jsonl",
    ] {
        put(&home, rel);
    }
    let cfg = Cfg {
        home: home.clone(),
        claudeops_dir: home.join("co"),
        remote: "r:chat-mirror".to_string(),
        rclone,
        host: "makine".to_string(),
    };
    let state = home.join(".claude/claudeops/backups/chat-mirror");

    fs::write(bin.join("fail"), "").unwrap();
    assert_eq!(run(&cfg), 1);
    assert!(!state.join("last_ok").exists());
    assert_eq!(uploaded(&bin), set(&[]));

    fs::remove_file(bin.join("fail")).unwrap();
    assert_eq!(run(&cfg), 0);
    assert!(state.join("last_ok").exists());
    assert_eq!(
        uploaded(&bin),
        set(&[
            "claude-projects/p/konuşma 1.jsonl",
            "gemini/antigravity-cli/conversations/a.pb",
            "copilot/data.db",
            "copilot/session-state/s1/events.jsonl",
            "reviewer/agy/agy_home_1/.gemini/antigravity-cli/conversations/c.db",
            "ucli/work__a__b__c__e/s.jsonl",
        ])
    );
    let log = fs::read_to_string(state.join("mirror.log")).unwrap();
    assert!(log.contains(" done r:chat-mirror/makine/live/"), "{log}");

    // ikinci koşu: yalnız yeni dosya; canlıdan silinen uzakta kalır
    fs::remove_dir_all(bin.join("up")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    put(&home, ".claude/projects/p/yeni.jsonl");
    assert_eq!(run(&cfg), 0);
    assert_eq!(uploaded(&bin), set(&["claude-projects/p/yeni.jsonl"]));
}
