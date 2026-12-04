//! Soket sınıflandırması (Python `orphan_watch.scan_sockets`/`_server_alive`, aşama 2): geçici soket dizini, sahte
//! `/proc` ve sahte yoklama. Kullanıcının `/tmp/tmux-*` soketlerine dokunmaz, tmux sunucusu açmaz/kapatmaz.

use cops_procscan::leftovers::{classify_probe, scan_sockets, tmux_probe, Server, SocketsReport, UnknownReason, SOCKET_PREFIXES};
use cops_procscan::Config;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::{CString, OsStr};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, MetadataExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const NOW: f64 = 1_000_000.0;
const ME: u32 = 1000;

struct Fx {
    tmp: TempDir,
    cfg: Config,
}

impl Fx {
    fn new() -> Self {
        // AF_UNIX yolu en çok 107 bayt: uzun TMPDIR'de bind düşmesin
        let tmp = tempfile::Builder::new().prefix("cops-ow-").tempdir_in("/tmp").unwrap();
        fs::create_dir_all(tmp.path().join("proc")).unwrap();
        fs::create_dir_all(tmp.path().join("s")).unwrap();
        fs::write(tmp.path().join("proc/stat"), "cpu 0\nbtime 1000000\n").unwrap();
        let mut cfg = Config::for_dirs(tmp.path(), tmp.path());
        cfg.proc_root = tmp.path().join("proc");
        cfg.uid = ME;
        Fx { tmp, cfg }
    }

    fn dir(&self) -> PathBuf {
        self.tmp.path().join("s")
    }

    fn alive_pid(&self, pid: u64, uid: u32) {
        let d = self.cfg.proc_root.join(pid.to_string());
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("status"), format!("Uid:\t{uid}\t{uid}\t{uid}\t{uid}\n")).unwrap();
    }

    fn mk(&self, name: &str, age: f64) -> PathBuf {
        let path = self.dir().join(name);
        drop(UnixListener::bind(&path).unwrap());
        set_age(&path, age);
        path
    }

    fn scan(&self, probe: impl Fn(&str) -> Server) -> SocketsReport {
        scan_sockets(&self.cfg, &self.dir(), NOW, &mut |n| probe(n)).unwrap()
    }

    fn listing(&self) -> Vec<(PathBuf, u64)> {
        let mut v: Vec<_> = fs::read_dir(self.dir())
            .unwrap()
            .map(|e| e.unwrap().path())
            .map(|p| (p.clone(), fs::symlink_metadata(&p).unwrap().ino()))
            .collect();
        v.sort();
        v
    }
}

fn set_age(path: &Path, age: f64) {
    let c = CString::new(path.as_os_str().as_bytes()).unwrap();
    let t = NOW - age;
    let ts = libc::timespec {
        tv_sec: t.floor() as libc::time_t,
        tv_nsec: ((t - t.floor()) * 1e9) as _,
    };
    let times = [ts, ts];
    // SAFETY: geçerli, NUL sonlu yol ve iki öğeli dizi.
    assert_eq!(unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), times.as_ptr(), 0) }, 0);
}

fn names(v: &[cops_procscan::leftovers::SocketOrphan]) -> Vec<&str> {
    v.iter().map(|o| o.name.as_str()).collect()
}

#[test]
fn dead_server_socket_is_candidate_and_stays() {
    let f = Fx::new();
    let p = f.mk("cops_e2e_x", 0.0);
    let r = f.scan(|_| Server::Dead);
    assert_eq!(r.would_delete, ["cops_e2e_x"]);
    assert!(r.would_kill.is_empty() && r.orphans.is_empty() && r.unknown.is_empty());
    assert!(p.exists(), "Rust silmez");
}

#[test]
fn unknown_server_state_is_listed_not_a_candidate() {
    let f = Fx::new();
    f.mk("cops-usage-copilot-424242", 7200.0);
    let r = f.scan(|_| Server::Unknown);
    assert!(r.would_delete.is_empty() && r.would_kill.is_empty() && r.orphans.is_empty());
    assert_eq!(r.unknown.len(), 1);
    assert_eq!(r.unknown[0].reason, UnknownReason::Probe);
}

#[test]
fn probe_classification_is_tri_state() {
    assert_eq!(classify_probe(true, b""), Server::Alive);
    assert_eq!(classify_probe(false, b"no server running on /x\n"), Server::Dead);
    for err in [
        &b""[..],
        b"lost server\n",
        b"error connecting to /x (Permission denied)\n",
        b" no server running on /x",
        b"x\nno server running on /x",
        b"no server running on /\xff",
    ] {
        assert_eq!(classify_probe(false, err), Server::Unknown, "{err:?}");
    }
}

#[test]
fn live_owner_dead_old_reported_or_kill_candidate() {
    let f = Fx::new();
    f.mk("cops_e2e_y123", 7200.0);
    f.mk("cops-usage-copilot-424242", 7200.0);
    let r = f.scan(|_| Server::Alive);
    assert_eq!(names(&r.orphans), ["cops_e2e_y123"]);
    assert_eq!(names(&r.would_kill), ["cops-usage-copilot-424242"]);
    assert_eq!((r.would_kill[0].age_s, r.would_kill[0].owner_pid), (7200, 424242));
    assert!(r.would_delete.is_empty());
}

#[test]
fn young_or_owner_alive_not_reported() {
    let f = Fx::new();
    f.mk("cops_e2e_a1", 60.0);
    f.mk("cops_e2e_b2", 7200.0);
    f.mk("cops-usage-x-3", 7200.0);
    f.mk("cops-usage-x-4", 3600.0);
    f.alive_pid(2, ME);
    // başka kullanıcının süreci de "canlı" (Python: EPERM)
    f.alive_pid(3, ME + 1);
    assert_eq!(f.scan(|_| Server::Alive), SocketsReport::default());
}

#[test]
fn unreadable_owner_status_counts_as_alive() {
    let f = Fx::new();
    f.mk("cops-usage-x-5", 7200.0);
    fs::create_dir_all(f.cfg.proc_root.join("5")).unwrap();
    fs::write(f.cfg.proc_root.join("5/status"), "garbage\n").unwrap();
    assert_eq!(f.scan(|_| Server::Alive), SocketsReport::default());
}

#[test]
fn impossible_owner_pid_is_unknown_not_killed() {
    let f = Fx::new();
    f.mk("cops-usage-x-99999999999", 7200.0);
    let r = f.scan(|_| Server::Alive);
    assert!(r.would_kill.is_empty() && r.orphans.is_empty());
    assert_eq!(r.unknown[0].reason, UnknownReason::OwnerPid);
}

#[test]
fn main_and_foreign_sockets_ignored_and_never_probed() {
    let f = Fx::new();
    f.mk("cops", 99999.0);
    f.mk("default", 99999.0);
    fs::create_dir(f.dir().join("cops_e2e_dir")).unwrap();
    symlink(f.dir().join("gone"), f.dir().join("cops_e2e_dangling")).unwrap();
    let r = f.scan(|n| panic!("yoklanmamalı: {n}"));
    assert_eq!(r, SocketsReport::default());
}

#[test]
fn non_utf8_name_and_symlink_loop_are_unknown() {
    let f = Fx::new();
    fs::write(f.dir().join(OsStr::from_bytes(b"cxtest\xff")), "").unwrap();
    symlink("cxtest_loop", f.dir().join("cxtest_loop")).unwrap();
    let r = f.scan(|n| panic!("yoklanmamalı: {n}"));
    let got: Vec<_> = r.unknown.iter().map(|u| u.reason).collect();
    assert_eq!(got, [UnknownReason::Stat, UnknownReason::Name]);
}

#[test]
fn missing_dir_is_empty_unreadable_roots_are_errors() {
    let f = Fx::new();
    let mut probe = |_: &str| Server::Dead;
    let r = scan_sockets(&f.cfg, &f.tmp.path().join("none"), NOW, &mut probe).unwrap();
    assert_eq!(r, SocketsReport::default());
    fs::write(f.tmp.path().join("file"), "").unwrap();
    assert!(scan_sockets(&f.cfg, &f.tmp.path().join("file"), NOW, &mut probe).is_err());
    let mut cfg = f.cfg.clone();
    cfg.proc_root = f.tmp.path().join("noproc");
    assert!(scan_sockets(&cfg, &f.dir(), NOW, &mut probe).is_err());
}

/// Gerçek yoklama, yalnız geçici `TMUX_TMPDIR`de: sunucu başlatmaz, dosya silmez/eklemez.
#[test]
fn real_probe_is_read_only() {
    if std::process::Command::new("tmux").arg("-V").output().is_err() {
        eprintln!("tmux yok: atlandı");
        return;
    }
    let f = Fx::new();
    // SAFETY: argümansız libc çağrısı.
    let uid = unsafe { libc::getuid() };
    let dir = f.tmp.path().join(format!("tmux-{uid}"));
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    drop(UnixListener::bind(dir.join("cops_e2e_stale")).unwrap());
    fs::write(dir.join("cops_e2e_plain"), "x").unwrap();
    let list = || {
        let mut v: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| (e.file_name(), e.metadata().unwrap().ino()))
            .collect();
        v.sort();
        v
    };
    let before = list();
    for name in ["cops_e2e_stale", "cops_e2e_plain"] {
        assert_eq!(tmux_probe(f.tmp.path(), name), Server::Dead, "{name}");
    }
    // hiç olmayan soket: tmux sürümüne göre ileti değişebilir; canlı sayılmaz, dosya doğmaz
    assert_ne!(tmux_probe(f.tmp.path(), "cops_e2e_absent"), Server::Alive);
    assert_eq!(list(), before);
}

#[test]
fn golden_sockets() {
    let cases = golden("sockets");
    assert!(cases.len() >= 8);
    for pair in cases {
        let (c, python) = (&pair[0], &pair[1]);
        let f = Fx::new();
        let mut servers = HashMap::new();
        for file in c["files"].as_array().unwrap() {
            let name = file["name"].as_str().unwrap();
            let path = f.dir().join(name);
            let age = file["age"].as_f64().unwrap();
            match file["kind"].as_str().unwrap() {
                "sock" => {
                    f.mk(name, age);
                }
                "file" => {
                    fs::write(&path, "").unwrap();
                    set_age(&path, age);
                }
                "dir" => fs::create_dir(&path).unwrap(),
                "dangling" => symlink(f.dir().join("gone"), &path).unwrap(),
                other => panic!("{other}"),
            }
            servers.insert(name.to_owned(), file["server"].as_str().unwrap().to_owned());
        }
        for pid in c["alive"].as_array().unwrap() {
            f.alive_pid(pid.as_u64().unwrap(), ME);
        }
        let before = f.listing();
        let r = f.scan(|n| match servers[n].as_str() {
            "alive" => Server::Alive,
            "dead" => Server::Dead,
            _ => Server::Unknown,
        });
        assert_eq!(f.listing(), before, "Rust dosya sistemine dokunmaz");
        let killed: Vec<_> = names(&r.would_kill);
        let got: Value = json!({"deleted": r.would_delete, "killed": killed, "orphans": r.orphans});
        assert_eq!(&got, python, "{}", c["name"]);
        let unknown: Vec<_> = r.unknown.iter().map(|u| u.name.as_str()).collect();
        let mut want: Vec<_> = servers
            .iter()
            .filter(|(n, s)| *s == "unknown" && SOCKET_PREFIXES.iter().any(|p| n.starts_with(p)))
            .map(|(n, _)| n.as_str())
            .collect();
        want.sort_unstable();
        assert_eq!(unknown, want, "{}", c["name"]);
    }
}

#[test]
fn golden_server_probe() {
    let cases = golden("server_probe");
    assert!(cases.len() >= 8);
    for c in cases {
        // [ad, çıkış kodu (null: yoklama istisnası), stderr, Python sonucu]
        let got = match c[1].as_i64() {
            Some(rc) => classify_probe(rc == 0, c[2].as_str().unwrap().as_bytes()),
            None => Server::Unknown,
        };
        let want = match c[3].as_bool() {
            Some(true) => Server::Alive,
            Some(false) => Server::Dead,
            None => Server::Unknown,
        };
        assert_eq!(got, want, "{}", c[0]);
    }
}

fn golden(key: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/python.json");
    let all: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    all[key].as_array().unwrap().clone()
}
