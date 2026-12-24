//! C7 dilim 13: `chat_dump.raw_to_remote` / `upload_files` / `prune_remote_archives` (rclone + arşiv budama) ↔ Python parite.
//! Gerçek rclone/ağ YOK: Python tarafında PATH'e konan `rclone` kılıfı argv'yi günlüğe yazar (src'sinde `codex` geçen çağrı rc=3 + stderr),
//! Rust tarafında aynı davranışı veren sahte `Sys`. Ev/ayna geçici dizin; gerçek `~/.claude`a dokunulmaz.
use cops_periodic::chat_backup_run::{Hooks, Sys};
use cops_periodic::chat_dump::LocalDump;
use cops_periodic::exec::system_hostname;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

fn py(script: &str, args: &[&str], path: &str) -> String {
    let o = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C.UTF-8")
        .env("PATH", path)
        .output()
        .expect("python3");
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

struct Fake(Arc<Mutex<Vec<Vec<String>>>>);
impl Sys for Fake {
    fn run(
        &self,
        argv: &[String],
        _c: Option<&Path>,
        _e: &[(String, String)],
        _t: u64,
        merge: bool,
    ) -> (i32, String) {
        assert!(merge, "rclone hatası stderr'den okunur");
        self.0.lock().unwrap().push(argv.to_vec());
        if argv.iter().any(|a| a.contains("codex")) {
            (3, "boom\n".repeat(60))
        } else {
            (0, String::new())
        }
    }
}

fn mk(home: &Path) {
    for d in [
        ".gemini/a/conversations",
        ".codex",
        ".copilot",
        ".claude/claudeops/backups/chat-mirror/gemini/b/conversations",
        ".claude/claudeops/backups/chat-mirror/node_b/extract/.gemini",
        ".claude/claudeops/backups/chat-mirror/yu hem2/extract/.codex",
        ".claude/claudeops/backups/chat-mirror/reviewer/agy/agy_home2/.gemini",
        ".claude/claudeops/steward/stewards/reviewer/agy_home1/.gemini",
    ] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
}

const PY_RAW: &str = r#"
import sys, os
sys.path.insert(0, sys.argv[1])
from claudeops import chat_dump as c
home = sys.argv[2]
print(repr(c.raw_to_remote("gdrive:chat/", home)))
print(repr(c.upload_files("gdrive:chat/", [("/x/a.db", "d/a.db"), ("/x/codex.db", "d/b.db")])))
"#;

#[test]
fn raw_to_remote_and_upload_match_python() {
    let td = tempfile::tempdir().unwrap();
    let home = td.path().join("home");
    mk(&home);
    let bin = td.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let log = td.path().join("log");
    let shim = format!(
        "#!/bin/sh\necho \"$@\" >> {}\ncase \"$*\" in *codex*) i=0; while [ $i -lt 60 ]; do echo boom >&2; i=$((i+1)); done; exit 3;; esac\nexit 0\n",
        log.display()
    );
    let sp = bin.join("rclone");
    std::fs::write(&sp, shim).unwrap();
    std::fs::set_permissions(&sp, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let py_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let out = py(
        PY_RAW,
        &[py_dir.to_str().unwrap(), home.to_str().unwrap()],
        &format!("{}:/usr/bin:/bin", bin.display()),
    );
    let py_calls: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();

    let calls = Arc::new(Mutex::new(Vec::new()));
    let host = system_hostname();
    let h = LocalDump::for_home(home.to_str().unwrap())
        .with_claudeops_dir(home.join(".claude/claudeops").to_str().unwrap())
        .with_rclone(Box::new(Fake(calls.clone())), &host);
    let err = h.raw_to_remote("gdrive:chat/").unwrap();
    let up = h
        .upload_files(
            "gdrive:chat/",
            &[
                ("/x/a.db".into(), "d/a.db".into()),
                ("/x/codex.db".into(), "d/b.db".into()),
            ],
        )
        .unwrap();
    let rs_calls: Vec<String> = calls
        .lock()
        .unwrap()
        .iter()
        .map(|a| a[1..].join(" "))
        .collect();
    assert_eq!(rs_calls, py_calls);
    let mut it = out.lines();
    let py_err = it.next().unwrap();
    assert_eq!(
        py_err.trim_matches('\''),
        format!("{err:?}").trim_matches('"'),
        "hata metni"
    );
    let py_up = it.next().unwrap();
    let rs_up = format!(
        "{{{}}}",
        up.iter()
            .map(|(k, v)| format!("{k:?}: {v:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    assert_eq!(py_up.replace('\'', "\""), rs_up.replace('\'', "\""));
    assert!(py_calls.len() >= 6);
    // rclone kapısı yoksa güvenli varsayılan
    let h0 = LocalDump::for_home(home.to_str().unwrap());
    assert!(h0.raw_to_remote("gdrive:x").is_err());
}

/// Gönderilen dosyayı kopyalayan sahte rclone.
struct Capture(std::path::PathBuf);
impl Sys for Capture {
    fn run(
        &self,
        argv: &[String],
        _c: Option<&Path>,
        _e: &[(String, String)],
        _t: u64,
        _m: bool,
    ) -> (i32, String) {
        let name = argv[3].rsplit('/').next().unwrap();
        std::fs::copy(&argv[2], self.0.join(name)).unwrap();
        (0, String::new())
    }
}

/// B6: canlı SQLite `-wal`deki yazımlarla birlikte yüklenir; öteki dosyalar olduğu gibi; kaynağın yanına dosya bırakılmaz.
#[test]
fn upload_includes_wal_rows() {
    let td = tempfile::tempdir().unwrap();
    let (d, up) = (td.path().join("d"), td.path().join("up"));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::create_dir_all(&up).unwrap();
    let p = |n: &str| d.join(n).to_str().unwrap().to_string();
    let live = rusqlite::Connection::open(p("data.db")).unwrap();
    live.execute_batch(
        "pragma journal_mode=wal; pragma wal_autocheckpoint=0; create table t(v); insert into t values('eski');
         pragma wal_checkpoint(truncate); insert into t values('yeni');",
    )
    .unwrap();
    let idle = rusqlite::Connection::open(p("idle.db")).unwrap();
    idle.execute_batch("pragma journal_mode=wal; create table t(v);")
        .unwrap();
    drop(idle);
    std::fs::write(p("Thumbs.db"), b"sqlite degil").unwrap();
    std::fs::write(p("bozuk.db"), b"SQLite format 3\0veri").unwrap();
    // ayrı dizinde: SQLite salt okunur açışta bozuk ana dosyanın yanına da -shm bırakır (Python'da da öyle)
    let broken = td.path().join("bozuk2.db").to_str().unwrap().to_string();
    std::fs::write(&broken, b"SQLite format 3\0veri").unwrap();
    std::fs::write(format!("{broken}-wal"), b"dolu").unwrap();
    let names = |x: &Path| {
        let mut v: Vec<_> = std::fs::read_dir(x)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        v.sort();
        v
    };
    let before = names(&d);
    let mut files: Vec<(String, String)> = ["data.db", "idle.db", "Thumbs.db", "bozuk.db"]
        .iter()
        .map(|n| (p(n), format!("a/{n}")))
        .collect();
    files.push((broken.clone(), "a/bozuk2.db".into()));
    let h = LocalDump::for_home(td.path().to_str().unwrap())
        .with_rclone(Box::new(Capture(up.clone())), "h");
    let bad = h.upload_files("r:x", &files).unwrap();
    assert_eq!(bad.keys().collect::<Vec<_>>(), [&broken], "{bad:?}");
    assert_eq!(names(&d), before);
    let c = rusqlite::Connection::open(up.join("data.db")).unwrap();
    let n: i64 = c
        .query_row("select count(*) from t", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 2);
    for n in ["idle.db", "Thumbs.db", "bozuk.db"] {
        assert_eq!(
            std::fs::read(up.join(n)).unwrap(),
            std::fs::read(p(n)).unwrap(),
            "{n}"
        );
    }
    drop(live);
}

const PY_PRUNE: &str = r#"
import sys, os
sys.path.insert(0, sys.argv[1])
from claudeops import chat_dump as c
mir = sys.argv[2]
r = c.prune_remote_archives(mir, int(sys.argv[3]), apply=(sys.argv[4] == "1"))
for p, n in r: print(os.path.relpath(p, mir), n)
"#;

fn mk_archives(mir: &Path, host: &str, n: usize, verify: bool) {
    let hd = mir.join(host);
    std::fs::create_dir_all(hd.join("extract")).unwrap();
    for i in 0..n {
        let p = hd.join(format!("2026-12-0{}.tgz", i + 1));
        std::fs::write(&p, vec![b'x'; 10 + i]).unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH
            + std::time::Duration::new(1_700_000_000 + 1000 * i as u64, 123_456_789);
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }
    if verify {
        let p = hd.join(format!("2026-12-0{n}.tgz"));
        let m = std::fs::metadata(&p).unwrap();
        use std::os::unix::fs::MetadataExt;
        std::fs::write(
            hd.join("extract/.done"),
            format!(
                "{}:{}:{}",
                p.file_name().unwrap().to_string_lossy(),
                m.len(),
                m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128
            ),
        )
        .unwrap();
    }
}

#[test]
fn prune_remote_archives_matches_python() {
    let td = tempfile::tempdir().unwrap();
    let mir = td.path().join("m");
    mk_archives(&mir, "node_b", 6, true);
    mk_archives(&mir, "acme", 6, false); // doğrulanmamış: hiçbir şey silinmez
    mk_archives(&mir, "few", 2, true); // keep altında
    let py_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let h = LocalDump::for_home("/nonexistent");
    for keep in [3i64, 1, 0] {
        let out = py(
            PY_PRUNE,
            &[
                py_dir.to_str().unwrap(),
                mir.to_str().unwrap(),
                &keep.to_string(),
                "0",
            ],
            "/usr/bin:/bin",
        );
        let rs = h
            .prune_remote_archives(mir.to_str().unwrap(), keep, false)
            .unwrap();
        let rs_txt: String = rs
            .iter()
            .map(|(p, n)| {
                format!(
                    "{} {n}\n",
                    Path::new(p).strip_prefix(&mir).unwrap().display()
                )
            })
            .collect();
        assert_eq!(out, rs_txt, "keep={keep}");
    }
    // apply: gerçekten siler, Python ile aynı küme
    let rs = h
        .prune_remote_archives(mir.to_str().unwrap(), 3, true)
        .unwrap();
    assert_eq!(rs.len(), 3);
    for (p, _) in &rs {
        assert!(!Path::new(p).exists());
    }
    assert!(h
        .prune_remote_archives(mir.to_str().unwrap(), 3, true)
        .unwrap()
        .is_empty());
}
