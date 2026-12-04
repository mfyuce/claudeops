//! `leftovers` (Python `orphan_watch.scan_procs`/`scan_cpu_hogs`): sahte `/proc` ağacı ve Python altın vektörleri.
//! Gerçek süreçlere dokunmaz.

use cops_procscan::leftovers::{scan_cpu_hogs, scan_procs, CpuSample, CpuSamples, HogReport, ProcsInput, HOG_PCT};
use cops_procscan::Config;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const ME: u32 = 1000;
const OTHER: u32 = 1001;
const BTIME: f64 = 1_000_000.0;
/// Testlerin "şimdi"si; `OLD` başlangıçlı süreç 2 saatliktir.
const NOW: f64 = BTIME + 7300.0;
const OLD: u64 = 10_000;

struct Fake {
    _tmp: TempDir,
    cfg: Config,
}

#[derive(Clone)]
struct P<'a> {
    pid: u32,
    ppid: u32,
    uid: u32,
    comm: &'a str,
    cmd: Vec<&'a str>,
    start: u64,
    utime: u64,
    stime: u64,
}

fn p(pid: u32, comm: &str) -> P<'_> {
    P {
        pid,
        ppid: 1,
        uid: ME,
        comm,
        cmd: vec![comm],
        start: OLD,
        utime: 0,
        stime: 0,
    }
}

impl Fake {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        fs::create_dir_all(tmp.path().join("proc")).unwrap();
        fs::write(tmp.path().join("proc/stat"), "cpu 0\nbtime 1000000\n").unwrap();
        let mut cfg = Config::for_dirs(tmp.path(), tmp.path());
        cfg.proc_root = tmp.path().join("proc");
        cfg.uid = ME;
        cfg.clk_tck = 100;
        Fake { _tmp: tmp, cfg }
    }

    fn dir(&self, pid: u32) -> PathBuf {
        self.cfg.proc_root.join(pid.to_string())
    }

    fn add(&self, p: &P) {
        let d = self.dir(p.pid);
        fs::create_dir_all(&d).unwrap();
        let u = p.uid;
        fs::write(d.join("status"), format!("Uid:\t{u}\t{u}\t{u}\t{u}\n")).unwrap();
        if u != ME {
            // başkasının içeriği FIFO: okumaya kalkan kod takılır
            for file in ["stat", "cmdline"] {
                let c = CString::new(d.join(file).as_os_str().as_bytes()).unwrap();
                // SAFETY: geçerli, NUL sonlu yol.
                assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
            }
            return;
        }
        let stat = format!(
            "{} ({}) S {} 0 0 0 -1 0 0 0 0 0 {} {} 0 0 20 0 1 0 {} 0 0\n",
            p.pid, p.comm, p.ppid, p.utime, p.stime, p.start
        );
        fs::write(d.join("stat"), stat).unwrap();
        let cmd: String = p.cmd.iter().map(|a| format!("{a}\0")).collect();
        fs::write(d.join("cmdline"), cmd).unwrap();
        symlink("/tmp/x", d.join("cwd")).unwrap();
    }

    fn procs(&self, known: &[u32], panes: &[u32]) -> Vec<u32> {
        self.run(known, panes, 999_999, NOW).procs.iter().map(|x| x.pid).collect()
    }

    fn run(&self, known: &[u32], panes: &[u32], me: u32, now: f64) -> cops_procscan::leftovers::ProcsReport {
        let known: HashSet<u32> = known.iter().copied().collect();
        let panes: HashSet<u32> = panes.iter().copied().collect();
        scan_procs(
            &self.cfg,
            &ProcsInput {
                known: &known,
                panes: &panes,
                own_pid: me,
                now,
            },
        )
        .unwrap()
    }

    fn hogs(&self, prev: &CpuSamples, now: f64) -> HogReport {
        scan_cpu_hogs(&self.cfg, prev, 999_999, now, HOG_PCT).unwrap()
    }
}

fn with<'a>(pids: impl IntoIterator<Item = P<'a>>) -> Fake {
    let f = Fake::new();
    pids.into_iter().for_each(|x| f.add(&x));
    f
}

#[test]
fn app_server_child_skipped() {
    let server = P {
        cmd: vec!["codex", "app-server"],
        ..p(9, "node")
    };
    let child = P {
        ppid: 9,
        ..p(10, "codex")
    };
    assert!(with([server, child.clone()]).procs(&[], &[]).is_empty());
    assert_eq!(with([p(9, "bash"), child]).procs(&[], &[]), [10]);
}

#[test]
fn old_unknown_cli_flagged_young_and_known_not() {
    let young = P {
        start: 724_000,
        ..p(11, "claude")
    };
    let f = with([p(10, "claude"), young, p(12, "codex"), p(13, "bash")]);
    let r = f.run(&[12], &[], 999_999, NOW);
    assert_eq!(r.procs.len(), 1);
    let got = &r.procs[0];
    assert_eq!(
        (got.pid, got.name.as_str(), got.age_s, got.cwd.as_str()),
        (10, "claude", 7200, "/tmp/x")
    );
    assert_eq!(r.diag, Default::default());
}

#[test]
fn under_cops_pane_or_known_ancestor_not_flagged() {
    let child = P {
        ppid: 100,
        ..p(20, "copilot")
    };
    let f = with([p(100, "bash"), child]);
    assert!(f.procs(&[], &[100]).is_empty());
    assert!(f.procs(&[100], &[]).is_empty());
    assert_eq!(f.procs(&[], &[]), [20]);
    assert!(f.run(&[], &[], 100, NOW).procs.is_empty(), "panelin kendi altı");
}

#[test]
fn chrome_native_host_and_app_server_ignored() {
    let host = P {
        cmd: vec!["claude", "--chrome-native-host"],
        ..p(30, "claude")
    };
    let server = P {
        cmd: vec!["codex", "app-server"],
        ..p(40, "codex")
    };
    assert!(with([host, server]).procs(&[], &[]).is_empty());
}

/// Python `ForeignProcessContentTest` (TBD#365): başkasının süreci ve atası okunmaz (FIFO).
#[test]
fn foreign_content_never_read() {
    let foreign = P {
        uid: OTHER,
        ..p(10, "claude")
    };
    let root = P {
        uid: OTHER,
        ..p(1, "sshd")
    };
    let f = with([root, foreign, p(11, "claude")]);
    assert_eq!(f.procs(&[], &[]), [11]);
    let prev: CpuSamples = [10, 11].map(|pid| (pid, CpuSample(0.0, NOW - 600.0, BTIME + 100.0))).into();
    let busy = P {
        utime: 600_000,
        ..p(11, "claude")
    };
    f.add_over(&busy);
    let r = f.hogs(&prev, NOW);
    assert_eq!(r.hogs.iter().map(|h| h.pid).collect::<Vec<_>>(), [11]);
    assert_eq!(r.samples.keys().copied().collect::<Vec<_>>(), [11]);
}

impl Fake {
    /// Var olan sahte sürecin `stat`/`cmdline`ını yeniler.
    fn add_over(&self, p: &P) {
        fs::remove_dir_all(self.dir(p.pid)).unwrap();
        self.add(p);
    }
}

fn cpu(pid: u32, comm: &str, seconds: u64) -> P<'_> {
    P {
        utime: seconds * 100,
        ..p(pid, comm)
    }
}

#[test]
fn hog_detected_after_window() {
    let f = with([cpu(10, "moss", 100), cpu(11, "calm", 100)]);
    let first = f.hogs(&CpuSamples::new(), NOW);
    assert!(first.hogs.is_empty());
    f.add_over(&cpu(10, "moss", 100 + 720 * 5));
    f.add_over(&cpu(11, "calm", 110));
    let r = f.hogs(&first.samples, NOW + 720.0);
    let got: Vec<_> = r.hogs.iter().map(|h| (h.pid, h.pct, h.name.as_str())).collect();
    assert_eq!(got, [(10, 500, "moss")]);
    assert!(r.samples.contains_key(&10));
}

#[test]
fn short_window_keeps_old_sample_and_no_alarm() {
    let f = with([cpu(10, "moss", 100)]);
    let first = f.hogs(&CpuSamples::new(), NOW);
    f.add_over(&cpu(10, "moss", 100 + 60 * 8));
    let r = f.hogs(&first.samples, NOW + 60.0);
    assert!(r.hogs.is_empty());
    assert_eq!(r.samples[&10], first.samples[&10]);
}

#[test]
fn pid_reuse_not_counted() {
    let f = with([cpu(10, "a", 100)]);
    let first = f.hogs(&CpuSamples::new(), NOW);
    f.add_over(&P {
        start: OLD + 60_000,
        ..cpu(10, "b", 9000)
    });
    assert!(f.hogs(&first.samples, NOW + 1000.0).hogs.is_empty());
}

/// Okunamayan kök ya da `btime` "bir şey yok" değil hatadır; okunamayan alan sayılır.
#[test]
fn unreadable_is_not_nothing_found() {
    let f = with([p(10, "claude"), p(11, "claude"), p(12, "claude")]);
    fs::remove_file(f.dir(10).join("cmdline")).unwrap();
    fs::write(f.dir(11).join("stat"), "bozuk").unwrap();
    fs::write(f.dir(12).join("status"), "Name:\tx\n").unwrap();
    let r = f.run(&[], &[], 999_999, NOW);
    assert!(r.procs.is_empty());
    assert_eq!(
        (r.diag.procs_vanished + r.diag.read_errors, r.diag.procs_unreadable),
        (2, 1),
        "{:?}",
        r.diag
    );

    let broken = |cfg: &Config| {
        let none = HashSet::new();
        let input = ProcsInput {
            known: &none,
            panes: &none,
            own_pid: 1,
            now: NOW,
        };
        assert!(scan_procs(cfg, &input).is_err());
        assert!(scan_cpu_hogs(cfg, &CpuSamples::new(), 1, NOW, HOG_PCT).is_err());
    };
    fs::write(f.cfg.proc_root.join("stat"), "cpu 0\n").unwrap();
    broken(&f.cfg);
    let mut cfg = f.cfg.clone();
    cfg.proc_root = cfg.proc_root.join("yok");
    broken(&cfg);
}

// ── Python altın vektörleri ─────────────────────────────────────────────────

fn golden(key: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/python.json");
    let all: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    all[key].as_array().unwrap().clone()
}

fn num(v: &Value) -> u64 {
    v.as_u64().unwrap()
}

fn from_spec(case: &Value) -> Fake {
    let f = Fake::new();
    for s in case["procs"].as_array().unwrap() {
        f.add(&P {
            pid: num(&s["pid"]) as u32,
            ppid: num(&s["ppid"]) as u32,
            uid: if s["own"].as_bool().unwrap() { ME } else { OTHER },
            comm: s["comm"].as_str().unwrap(),
            cmd: s["cmd"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect(),
            start: num(&s["start"]),
            utime: num(&s["utime"]),
            stime: num(&s["stime"]),
        });
    }
    f
}

fn pids(v: &Value) -> Vec<u32> {
    v.as_array().unwrap().iter().map(|x| num(x) as u32).collect()
}

#[test]
fn golden_leftovers() {
    let cases = golden("leftovers");
    assert!(cases.len() >= 19);
    for pair in cases {
        let (c, python) = (&pair[0], &pair[1]);
        let r = from_spec(c).run(
            &pids(&c["known"]),
            &pids(&c["panes"]),
            num(&c["me"]) as u32,
            c["now"].as_f64().unwrap(),
        );
        let rust = json!(r.procs);
        if c["deviation"].as_bool().unwrap() {
            // sapma 15: Python yabancı atanın üstündeki pane'i görür, Rust görmez
            assert_ne!(&rust, python, "{}: bilinen sapma kayboldu", c["name"]);
            assert_eq!(rust.as_array().unwrap().len(), 1);
        } else {
            assert_eq!(&rust, python, "{}", c["name"]);
        }
    }
}

#[test]
fn golden_cpu_hogs() {
    let cases = golden("cpu_hogs");
    assert!(cases.len() >= 9);
    for pair in cases {
        let (c, python) = (&pair[0], &pair[1]);
        let prev: CpuSamples = serde_json::from_value(c["prev"].clone()).unwrap();
        let f = from_spec(c);
        let r = scan_cpu_hogs(
            &f.cfg,
            &prev,
            num(&c["me"]) as u32,
            c["now"].as_f64().unwrap(),
            c["threshold"].as_f64().unwrap(),
        )
        .unwrap();
        assert_eq!(json!(r.hogs), python[0], "{}", c["name"]);
        let want: CpuSamples = serde_json::from_value(python[1].clone()).unwrap();
        assert_eq!(r.samples, want, "{}", c["name"]);
    }
}
