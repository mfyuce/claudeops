//! `steward answer` yardımcıları ve `steward fix-answered-by` (Python `commands/steward.py` `_in_claude_session`, `_answer_by`,
//! `cmd_fix_answered_by`).
//!
//! `answer_by(as_owner, on_behalf)`: `--as-owner` -> `owner_cli`; `--on-behalf` -> `cops`; ikisi de yoksa claude oturumunun
//! içinden (`COPS_NAME`, `CLAUDECODE`/`CLAUDE_CODE_*` ya da ata süreçte `claude`) = `cops`, düz kabuk = `owner_cli`.
//! `fix-answered-by ID [ID...] [--to X]`: CEVAPLANMIŞ soruların `answered_by` alanını düzeltir (cevap/iletim durumuna
//! dokunmaz). Python'a devir: `--to=X` biçimi, yinelenen `--to`, `-` ile başlayan kimlik, bozuk/şekilsiz `questions.json`.

use cops_ep_steward::lists::questions_records;
use cops_ep_steward::store;
use cops_state::fsutil::FileLock;
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::consts_gen::ANSWERED_BY;
use std::path::Path;
use std::time::Duration;

/// `handover.ancestor_pids()`: bu sürecin ata zinciri (kendisi hariç; `ppid <= 1` ya da okunamayınca durur; en çok 64).
pub fn real_ancestors() -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut pid = std::process::id();
    for _ in 0..64 {
        let Ok(ppid) = cops_state::paths::proc_ppid(pid) else {
            break;
        };
        if ppid <= 1 {
            break;
        }
        let ppid = ppid as u32;
        if !out.contains(&ppid) {
            out.push(ppid);
        }
        pid = ppid;
    }
    out
}

/// `_in_claude_session`. `env`: (ad, değer) çiftleri; `ancestors`: ata pid'leri; `proc_root`: `/proc`.
pub fn in_claude_session(env: &[(String, String)], ancestors: &[u32], proc_root: &Path) -> bool {
    let set = |k: &str| env.iter().any(|(n, v)| n == k && !v.is_empty());
    if set("COPS_NAME") || set("CLAUDECODE") {
        return true;
    }
    if env.iter().any(|(n, _)| n.starts_with("CLAUDE_CODE_")) {
        return true;
    }
    for pid in ancestors {
        let dir = proc_root.join(pid.to_string());
        let Ok(cmd) = std::fs::read(dir.join("cmdline")) else {
            continue;
        };
        let Ok(comm) = std::fs::read(dir.join("comm")) else {
            continue;
        };
        let comm = String::from_utf8_lossy(&comm);
        let argv: Vec<String> = cmd
            .split(|b| *b == 0)
            .take(3)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let base = |a: &str| a.rsplit('/').next().unwrap_or("").to_string();
        if py_strip(&comm) == "claude" || argv.iter().any(|a| base(a) == "claude") {
            return true;
        }
    }
    false
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// `_answer_by(args)`.
pub fn answer_by(as_owner: bool, on_behalf: bool) -> &'static str {
    if as_owner {
        return "owner_cli";
    }
    if on_behalf {
        return "cops";
    }
    let env: Vec<(String, String)> = std::env::vars().collect();
    if in_claude_session(&env, &real_ancestors(), Path::new("/proc")) {
        "cops"
    } else {
        "owner_cli"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FixArgs {
    pub ids: Vec<String>,
    pub to: String,
}

/// `args`: `fix-answered-by`dan SONRAKİ argümanlar.
pub fn parse_fix(args: &[&str]) -> Option<FixArgs> {
    let mut ids = Vec::new();
    let mut to: Option<String> = None;
    let mut rest = args;
    while let Some((a, tail)) = rest.split_first() {
        if *a == "--to" {
            let (v, tail) = tail.split_first()?;
            if v.starts_with('-') || to.replace((*v).to_string()).is_some() {
                return None;
            }
            rest = tail;
            continue;
        }
        if a.starts_with('-') {
            return None;
        }
        ids.push((*a).to_string());
        rest = tail;
    }
    (!ids.is_empty()).then(|| FixArgs {
        ids,
        to: to.unwrap_or_else(|| "cops".into()),
    })
}

/// `None` = Python'a.
pub fn run_fix(claudeops_dir: &str, sid: &str, a: &FixArgs) -> Option<(String, i32)> {
    if !ANSWERED_BY.contains(&a.to.as_str()) {
        return Some((
            format!("hata: geçersiz --to; izinli: {}\n", ANSWERED_BY.join(", ")),
            1,
        ));
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let root = store::root(&docs, sid);
    if !root.is_dir() {
        return None;
    }
    let path = root.join("questions.json");
    let mut done: Vec<String> = Vec::new();
    {
        let _l = FileLock::exclusive_within(&root.join(".lock"), Duration::from_secs(10)).ok()?;
        let raw = store::load(&docs, &path)?;
        if raw.as_ref().is_some_and(store::has_big_int) {
            return None;
        }
        let mut rows = questions_records(raw)?;
        for q in rows.iter_mut() {
            let id = q.get("id").and_then(Json::as_str).map(str::to_string)?;
            if q.get("status").and_then(Json::as_str) == Some("answered") && a.ids.contains(&id) {
                q.insert("answered_by".into(), Json::from(a.to.as_str()));
                done.push(id);
            }
        }
        if !done.is_empty() {
            let out = Json::Array(rows.into_iter().map(Json::Object).collect());
            let name = docs.name_for(&path);
            docs.write(&name, &path, &out, Some(0o600)).ok()?;
        }
    }
    let mut text = String::new();
    for i in &done {
        text.push_str(&format!("✓ [{i}] answered_by -> {}\n", a.to));
    }
    let mut missing = false;
    for i in &a.ids {
        if !done.contains(i) {
            text.push_str(&format!("yok ya da cevapsız: {i}\n"));
            missing = true;
        }
    }
    Some((text, i32::from(missing)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_proc(entries: &[(u32, &[u8], &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (pid, cmd, comm) in entries {
            let p = d.path().join(pid.to_string());
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("cmdline"), cmd).unwrap();
            std::fs::write(p.join("comm"), comm).unwrap();
        }
        d
    }

    fn e(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect()
    }

    #[test]
    fn env_rules() {
        let none = tempfile::tempdir().unwrap();
        let p = none.path();
        assert!(!in_claude_session(&e(&[]), &[], p));
        assert!(in_claude_session(&e(&[("COPS_NAME", "x")]), &[], p));
        assert!(!in_claude_session(&e(&[("COPS_NAME", "")]), &[], p));
        assert!(in_claude_session(&e(&[("CLAUDECODE", "1")]), &[], p));
        assert!(in_claude_session(
            &e(&[("CLAUDE_CODE_ENTRYPOINT", "")]),
            &[],
            p
        ));
        assert!(!in_claude_session(&e(&[("CLAUDE_CODEX", "1")]), &[], p));
    }

    #[test]
    fn ancestor_rules() {
        let d = fake_proc(&[
            (10, b"bash\0-l\0", "bash\n"),
            (11, b"/usr/bin/node\0/opt/x/claude\0--flag\0", "node\n"),
            (12, b"python3\0a\0b\0/x/claude\0", "python3\n"),
            (13, b"sleep\0", "claude\n"),
            (14, b"", "sh\n"),
        ]);
        let p = d.path();
        assert!(!in_claude_session(&e(&[]), &[10], p));
        assert!(in_claude_session(&e(&[]), &[10, 11], p));
        assert!(!in_claude_session(&e(&[]), &[12], p)); // 4. argüman sayılmaz
        assert!(in_claude_session(&e(&[]), &[13], p));
        assert!(!in_claude_session(&e(&[]), &[14, 99], p)); // okunamayan atlanır
    }

    #[test]
    fn answer_by_flags() {
        assert_eq!(answer_by(true, true), "owner_cli");
        assert_eq!(answer_by(false, true), "cops");
    }

    #[test]
    fn fix_parse() {
        assert_eq!(
            parse_fix(&["q1", "q2"]),
            Some(FixArgs {
                ids: vec!["q1".into(), "q2".into()],
                to: "cops".into()
            })
        );
        assert_eq!(parse_fix(&["q1", "--to", "brain"]).unwrap().to, "brain");
        assert_eq!(parse_fix(&["--to", "brain", "q1"]).unwrap().ids, vec!["q1"]);
        assert!(parse_fix(&[]).is_none());
        assert!(parse_fix(&["--to", "x"]).is_none());
        assert!(parse_fix(&["q1", "--to=brain"]).is_none());
        assert!(parse_fix(&["q1", "--to", "a", "--to", "b"]).is_none());
        assert!(parse_fix(&["-q"]).is_none());
    }
}
