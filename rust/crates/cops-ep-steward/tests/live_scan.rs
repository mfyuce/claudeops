//! `projdir::live_scan` (Python `find_sessions(measure_cpu=False)` -> `project_cwd` dördüncü kaynağı, `docs/rs-ep-steward.md` §29).
//! (1) Sahte `/proc` ağacıyla sıra/ad/cwd/boş cwd/başka uid/`proc_root_error`; (2) Python paritesi: Python gerçek `/proc` okur, sahte
//! ağaca bakamaz; bu yüzden TEST SÜRECİNİN KENDİ başlattığı, `claude` argv'li bir uyku sürecini (`sh -c 'read x'`, `arg0 = claude`,
//! `--remote-control <ad>`) hem Python hem Rust gerçek `/proc`ta görür; sonuçlar yalnız teste özgü ad önekiyle süzülür (makinedeki
//! gerçek oturumlar karşılaştırmaya girmez); süreç test sonunda stdin kapatılıp `Child` tutamacıyla beklenir (sinyal yok). Hiçbir canlı sürece/duruma dokunulmaz.
mod common;
use common::*;
use cops_ep_steward::projdir::{live_scan, project_cwd, LiveCwd};
use cops_procscan::Config;
use cops_state::{Json, StateDocs};
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

// ── sahte /proc ──────────────────────────────────────────────────────────────────────────────────────────────────────────

struct FakeProc {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    cfg: Config,
    uid: u32,
}

struct P<'a> {
    pid: u32,
    uid: Option<u32>,
    cmd: &'a str,
    /// `None` = `cwd` bağı hiç yok (okunamaz).
    cwd: Option<&'a str>,
}

impl FakeProc {
    fn new() -> FakeProc {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["proc", "claude/sessions", "claude/projects"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::write(root.join("proc/stat"), "cpu 0\nbtime 1000000\n").unwrap();
        // SAFETY: argümansız, salt okuma libc çağrısı.
        let uid = unsafe { libc::getuid() };
        let cfg = Config {
            proc_root: root.join("proc"),
            claude_dir: root.join("claude"),
            agy_cache: root.join("agy_cache.json"),
            agy_sids: root.join("agy_sids.json"),
            agy_conversations: root.join("agy_conversations"),
            uid,
            clk_tck: 100,
        };
        FakeProc {
            _tmp: tmp,
            root,
            cfg,
            uid,
        }
    }

    fn add(&self, p: P) {
        let d = self.root.join("proc").join(p.pid.to_string());
        fs::create_dir_all(d.join("fd")).unwrap();
        let u = p.uid.unwrap_or(self.uid);
        fs::write(
            d.join("status"),
            format!("Name:\tx\nUid:\t{u}\t{u}\t{u}\t{u}\n"),
        )
        .unwrap();
        fs::write(
            d.join("stat"),
            format!(
                "{} (x y)) S 1 0 0 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {} 0 0\n",
                p.pid,
                u64::from(p.pid) * 10
            ),
        )
        .unwrap();
        let nul = |v: Vec<&str>| v.iter().map(|s| format!("{s}\0")).collect::<String>();
        fs::write(
            d.join("cmdline"),
            nul(p.cmd.split(' ').filter(|s| !s.is_empty()).collect()),
        )
        .unwrap();
        fs::write(d.join("environ"), "").unwrap();
        if let Some(c) = p.cwd {
            symlink(c, d.join("cwd")).unwrap();
        }
        symlink("/dev/pts/3", d.join("fd/0")).unwrap();
    }
}

fn pairs(v: &[LiveCwd]) -> Vec<(&str, &str)> {
    v.iter()
        .map(|s| (s.name.as_str(), s.cwd.as_str()))
        .collect()
}

#[test]
fn fake_proc_order_names_and_cwds() {
    let f = FakeProc::new();
    // pid sırası: 30 < 20 DEĞİL; tarama pid'e göre sıralıdır, tablo ekleme sırasını korur
    f.add(P {
        pid: 30,
        uid: None,
        cmd: "claude --remote-control zeta --model m",
        cwd: Some("/w/zeta"),
    });
    f.add(P {
        pid: 20,
        uid: None,
        cmd: "/usr/bin/claude --remote-control alfa",
        cwd: Some("/w/alfa"),
    });
    // aynı ad, iki canlı süreç: ikisi de listede, ilk (düşük pid) ilk
    f.add(P {
        pid: 25,
        uid: None,
        cmd: "claude --remote-control alfa",
        cwd: Some("/w/alfa2"),
    });
    // adsız claude görünmez; claude olmayan süreç görünmez
    f.add(P {
        pid: 40,
        uid: None,
        cmd: "claude",
        cwd: Some("/w/anon"),
    });
    f.add(P {
        pid: 41,
        uid: None,
        cmd: "vim claude",
        cwd: Some("/w/vim"),
    });
    // başka kullanıcının süreci görünmez
    f.add(P {
        pid: 42,
        uid: Some(f.uid + 1),
        cmd: "claude --remote-control yabanci",
        cwd: Some("/w/yabanci"),
    });
    // cwd okunamayan süreç taramanın kendisince atlanır (boş cwd satırı yok)
    f.add(P {
        pid: 43,
        uid: None,
        cmd: "claude --remote-control cwdyok",
        cwd: None,
    });
    // codex adsız: yedek ad
    f.add(P {
        pid: 50,
        uid: None,
        cmd: "codex",
        cwd: Some("/w/cx"),
    });
    let got = live_scan(&f.cfg)().expect("tarama");
    assert_eq!(
        pairs(&got),
        vec![
            ("alfa", "/w/alfa"),
            ("alfa", "/w/alfa2"),
            ("zeta", "/w/zeta"),
            ("codex-50", "/w/cx"),
        ],
        "{got:?}"
    );
}

#[test]
fn fake_proc_session_json_source_keeps_order() {
    let f = FakeProc::new();
    f.add(P {
        pid: 60,
        uid: None,
        cmd: "claude --remote-control jsonad",
        cwd: Some("/w/json"),
    });
    // json kaynağı (Kaynak 1) proc-scan'dan ÖNCE tabloya girer; aynı (ad, pid) proc-scan'da rafine edilir
    fs::write(
        f.root.join("claude/sessions/60.json"),
        r#"{"name": "jsonad", "pid": 60, "sessionId": "S1", "cwd": "/w/eski"}"#,
    )
    .unwrap();
    f.add(P {
        pid: 61,
        uid: None,
        cmd: "claude --remote-control sonra",
        cwd: Some("/w/sonra"),
    });
    let got = live_scan(&f.cfg)().expect("tarama");
    assert_eq!(
        pairs(&got),
        vec![("jsonad", "/w/json"), ("sonra", "/w/sonra")]
    );
}

#[test]
fn fake_proc_empty_scan_is_some_empty() {
    let f = FakeProc::new();
    assert_eq!(live_scan(&f.cfg)(), Some(vec![]));
}

#[test]
fn proc_root_error_is_none() {
    let f = FakeProc::new();
    let mut cfg = f.cfg.clone();
    cfg.proc_root = f.root.join("yok-boyle-bir-proc");
    assert_eq!(live_scan(&cfg)(), None);
    // dizin değil dosya: listelenemez
    fs::write(f.root.join("dosya"), "x").unwrap();
    cfg.proc_root = f.root.join("dosya");
    assert_eq!(live_scan(&cfg)(), None);
}

/// `project_cwd` dördüncü kaynağı: ilk eşleşme + dolu cwd, tarama düşerse `None` (Python'a), tembellik.
#[test]
fn project_cwd_uses_live_scan_lazily() {
    let f = FakeProc::new();
    f.add(P {
        pid: 20,
        uid: None,
        cmd: "claude --remote-control sadece",
        cwd: Some("/w/sadece"),
    });
    f.add(P {
        pid: 21,
        uid: None,
        cmd: "claude --remote-control sadece",
        cwd: Some("/w/ikinci"),
    });
    let e = env(cops_state::Backend::Files);
    e.write("settings.json", r#"{"stewards": {"iso": {}}}"#);
    let docs = StateDocs::isolated(e.dir(), Some(cops_state::Backend::Files), "").into_read_only();
    let fleet = || Some(Default::default());
    // canlıda var: ilk eşleşme
    assert_eq!(
        project_cwd(&docs, "sadece", fleet, live_scan(&f.cfg)),
        Some("/w/sadece".to_string())
    );
    // canlıda yok: ""
    assert_eq!(
        project_cwd(&docs, "yokki", fleet, live_scan(&f.cfg)),
        Some(String::new())
    );
    // tarama düştü: Python'a
    let mut bad = f.cfg.clone();
    bad.proc_root = f.root.join("yok");
    assert_eq!(project_cwd(&docs, "sadece", fleet, live_scan(&bad)), None);
    // uzak/instance çözülürse tarama HİÇ çağrılmaz (kapanış kurulur ama çalışmaz): sayaç
    let calls = Cell::new(0);
    let counting = || {
        calls.set(calls.get() + 1);
        live_scan(&f.cfg)()
    };
    e.write(
        "instances.json",
        r#"{"version": 1, "instances": {"varinst": {"cwd": "/i/v"}}}"#,
    );
    let docs = StateDocs::isolated(e.dir(), Some(cops_state::Backend::Files), "").into_read_only();
    assert_eq!(
        project_cwd(&docs, "varinst", fleet, counting),
        Some("/i/v".into())
    );
    assert_eq!(calls.get(), 0, "instance cwd verdi: tarama çağrılmamalı");
}

// ── gerçek süreç: Python ile aynı /proc ──────────────────────────────────────────────────────────────────────────────────

const PY: &str = "from claudeops.discovery import find_sessions
print(json.dumps([[s.name, s.cwd] for s in find_sessions(measure_cpu=False)]))";

fn marked(all: Vec<(String, String)>, marker: &str) -> Vec<(String, String)> {
    all.into_iter()
        .filter(|(n, _)| n.starts_with(marker))
        .collect()
}

#[test]
fn python_and_rust_see_the_same_real_process() {
    let e = env(cops_state::Backend::Files);
    let marker = format!("lsp{}x", std::process::id());
    let (na, nb) = (format!("{marker}a"), format!("{marker}b"));
    // iki ad + aynı adın ikinci süreci: sıra (pid) ve yinelenen ad Python ile aynı olmalı
    let _s1 = Sleeper::spawn(&na, &e.root.join("p1"));
    let _s2 = Sleeper::spawn(&nb, &e.root.join("p2"));
    let _s3 = Sleeper::spawn(&na, &e.root.join("p3"));
    let (ok, out, err) = e.py_try("files", PY, "", &[]);
    assert!(ok, "python hata:\n{err}");
    let py: Vec<(String, String)> = Json::parse(out.trim())
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let r = r.as_array().unwrap();
            (
                r[0].as_str().unwrap().to_string(),
                r[1].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let cfg = Config::for_dirs(&e.home, &e.state);
    let rs: Vec<(String, String)> = live_scan(&cfg)()
        .expect("tarama")
        .into_iter()
        .map(|s| (s.name, s.cwd))
        .collect();
    let (py, rs) = (marked(py, &marker), marked(rs, &marker));
    assert_eq!(py.len(), 3, "python süreçleri görmedi: {py:?}");
    assert_eq!(rs, py);
    // cwd gerçek (kök altında) ve ad eşleşmesi: ilk eşleşme p1
    assert!(py[0].1.ends_with("/p1"), "{py:?}");
    // `project_cwd` ilk eşleşmeyi seçer (Python `for s in find_sessions: if s.name == name and s.cwd`)
    e.write("settings.json", r#"{"stewards": {"iso": {}}}"#);
    let docs = StateDocs::isolated(e.dir(), Some(cops_state::Backend::Files), "").into_read_only();
    let got = project_cwd(&docs, &na, || Some(Default::default()), live_scan(&cfg));
    assert_eq!(got, Some(py[0].1.clone()));
}
