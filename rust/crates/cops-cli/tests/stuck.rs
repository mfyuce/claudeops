//! `cops stuck` (yalnız tespit/listeleme): Python ile bayt bayt aynı çıktı ve çıkış kodu.
//!
//! Her şey sahtedir: `/proc` geçici dizinde (Python tarafı `psutil.PROCFS_PATH`), HOME/CLAUDEOPS_DIR geçici, `tmux`
//! yalnız argümanlarını günlüğe yazan bir betik. Gerçek süreç taranmaz, gerçek tmux soketine ulaşılmaz.

mod common;
use common::{bin, repo, write_exe};
use cops_cli::stuck_cmd::{self, Sources, StuckArgs};
use cops_procscan::{Config, Session};
use cops_tmux::Tmux;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

const USER: &str = r#"{"type":"user","message":{"role":"user","content":"yap"}}"#;
const ASSISTANT: &str = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"tamam"}]}}"#;

struct World {
    t: tempfile::TempDir,
}

/// Sahte süreç.
struct P<'a> {
    pid: u32,
    ppid: u32,
    cmd: Vec<&'a str>,
    env: Vec<String>,
    open: Vec<PathBuf>,
}

fn p<'a>(pid: u32, cmd: &[&'a str]) -> P<'a> {
    P {
        pid,
        ppid: 1,
        cmd: cmd.to_vec(),
        env: Vec::new(),
        open: Vec::new(),
    }
}

fn uid() -> u32 {
    // SAFETY: argümansız libc çağrısı.
    unsafe { libc::getuid() }
}

fn put(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

impl World {
    fn new() -> World {
        let w = World {
            t: tempfile::tempdir().unwrap(),
        };
        for d in [
            "proc",
            "home/.claude",
            "state",
            "bin",
            "panes",
            "work",
            "sock",
        ] {
            fs::create_dir_all(w.path(d)).unwrap();
        }
        put(
            &w.path("proc/stat"),
            "cpu  0 0 0 0 0 0 0 0 0 0\nbtime 1000000\n",
        );
        // psutil boş süreç listesinde düşer: oturum olmayan tek süreç
        w.add(p(1, &["init"]));
        // yalnız argümanlarını günlüğe yazar; ekran `panes/<ad>` dosyasıdır, yoksa "oturum yok"
        write_exe(
            &w.path("bin/tmux"),
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{log}'\nt=\nwhile [ $# -gt 0 ]; do [ \"$1\" = -t ] && t=$2; shift; done\nt=${{t#=}}; t=${{t%:}}\ncat '{panes}'/\"$t\"\n",
                log = w.path("tmux.log").display(),
                panes = w.path("panes").display(),
            ),
        );
        w
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.t.path().join(rel)
    }

    fn cwd(&self) -> String {
        self.path("work")
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    fn add(&self, p: P) {
        let d = self.path(&format!("proc/{}", p.pid));
        fs::create_dir_all(d.join("fd")).unwrap();
        fs::create_dir_all(d.join("fdinfo")).unwrap();
        let u = uid();
        put(
            &d.join("status"),
            &format!("Name:\tx\nUid:\t{u}\t{u}\t{u}\t{u}\nGid:\t{u}\t{u}\t{u}\t{u}\n"),
        );
        let mut stat = format!("{} (x) S {} ", p.pid, p.ppid);
        // alan 5..21 sıfır, starttime = pid*10, sonrası sıfır (psutil 40+ alan ister)
        stat += &"0 ".repeat(17);
        stat += &format!("{} ", u64::from(p.pid) * 10);
        stat += &"0 ".repeat(30);
        put(&d.join("stat"), &stat);
        let nul = |v: &[String]| v.iter().map(|s| format!("{s}\0")).collect::<String>();
        let cmd: Vec<String> = p.cmd.iter().map(|s| s.to_string()).collect();
        put(&d.join("cmdline"), &nul(&cmd));
        put(&d.join("environ"), &nul(&p.env));
        symlink(self.cwd(), d.join("cwd")).unwrap();
        // var olmayan tty: testler gerçek bir terminale bağ kurmaz
        symlink("/dev/pts/cops-test-yok", d.join("fd/0")).unwrap();
        for (i, f) in p.open.iter().enumerate() {
            symlink(f, d.join(format!("fd/{}", i + 3))).unwrap();
            put(
                &d.join(format!("fdinfo/{}", i + 3)),
                "pos:\t0\nflags:\t0100000\n",
            );
        }
    }

    /// `tmux -L cops` sunucusu görünen sahte ata süreç.
    fn tmux_server(&self, pid: u32) {
        self.add(p(pid, &["tmux", "-L", "cops", "new-session"]));
    }

    fn pane(&self, name: &str, text: &str) {
        put(&self.path(&format!("panes/{name}")), text);
    }

    fn project(&self) -> PathBuf {
        let enc = cops_procscan::transcript::encode_cwd(&self.cwd());
        self.path("home/.claude/projects").join(enc)
    }

    fn transcript(&self, sid: &str, lines: &[&str]) {
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        put(&self.project().join(format!("{sid}.jsonl")), &body);
    }

    /// claude süreç kaydı (`sessions/<pid>.json`).
    fn record(&self, pid: u32, sid: &str, start: u64, extra: &str) {
        put(
            &self.path(&format!("home/.claude/sessions/{pid}.json")),
            &format!(
                "{{\"pid\":{pid},\"sessionId\":\"{sid}\",\"procStart\":\"{start}\",\"cwd\":\"{}\"{extra}}}",
                self.cwd()
            ),
        );
    }

    fn claude(&self, pid: u32, ppid: u32, name: &str) {
        self.add(P {
            ppid,
            ..p(pid, &["claude", "--remote-control", name])
        });
    }

    /// Kaydı ve transkripti olan claude oturumu.
    fn claude_with(&self, pid: u32, ppid: u32, name: &str, lines: &[&str]) {
        self.claude(pid, ppid, name);
        let sid = format!("sid-{pid}");
        self.record(pid, &sid, u64::from(pid) * 10, "");
        self.transcript(&sid, lines);
    }

    fn copilot(&self, pid: u32, name: &str, resume: Option<&str>, held: &[&str]) {
        let open = held
            .iter()
            .map(|sid| {
                let f = self.path(&format!(
                    "home/.copilot/session-state/{sid}/inuse.{pid}.hold"
                ));
                put(&f, "");
                f
            })
            .collect();
        let mut cmd = vec!["copilot"];
        if let Some(sid) = resume {
            cmd.extend(["--resume", sid]);
        }
        self.add(P {
            env: vec![format!("COPS_NAME={name}")],
            open,
            ..p(pid, &cmd)
        });
    }

    fn copilot_db(&self, turns: &[(&str, &str, &str)]) {
        let db = self.path("home/.copilot/session-store.db");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let c = rusqlite::Connection::open(db).unwrap();
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS turns(session_id TEXT, turn_index INTEGER, user_message TEXT, assistant_response TEXT)",
        )
        .unwrap();
        for (i, (sid, user, reply)) in turns.iter().enumerate() {
            c.execute(
                "INSERT INTO turns VALUES(?1, ?2, ?3, ?4)",
                rusqlite::params![sid, i as i64, user, reply],
            )
            .unwrap();
        }
    }

    fn ucli(&self, pid: u32, ppid: u32, name: &str, last_role: &str, activity: Option<&str>) {
        self.add(P {
            ppid,
            ..p(pid, &["ucli", "chat", "--repl", "--session", name])
        });
        let dir = self.path("work/.ucli/chat");
        put(
            &dir.join(format!("{name}.jsonl")),
            &format!("{{\"role\":\"{last_role}\",\"content\":\"x\"}}\n"),
        );
        if let Some(a) = activity {
            put(
                &dir.join(format!("{name}.status.json")),
                &format!("{{\"activity\":\"{a}\"}}"),
            );
        }
    }

    fn config(&self) -> Config {
        Config {
            proc_root: self.path("proc"),
            claude_dir: self.path("home/.claude"),
            agy_cache: self.path("agy_cache.json"),
            agy_sids: self.path("state/agy_sids.json"),
            agy_conversations: self.path("state/agy_conversations"),
            uid: uid(),
            clk_tck: 100,
        }
    }

    fn sources(&self) -> Sources {
        let tmux = Tmux::with_socket("cops")
            .program(self.path("bin/tmux"))
            .tmpdir(self.path("sock"));
        Sources::new(
            &self.config(),
            self.path("home").to_str().unwrap(),
            self.path("state").to_str().unwrap(),
            tmux,
        )
    }

    fn rust(&self, args: &StuckArgs) -> (String, i32) {
        stuck_cmd::run(&self.config(), &self.sources(), args).unwrap()
    }

    fn python(&self, args: &[&str]) -> (String, i32) {
        let out = Command::new("/usr/bin/python3")
            .env_clear()
            .env("HOME", self.path("home"))
            .env("CLAUDEOPS_DIR", self.path("state"))
            .env("CLAUDEOPS_EXTENSIONS", "off")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.path("bin").display()),
            )
            .env("TMUX_TMPDIR", self.path("sock"))
            .env("LANG", "C.UTF-8")
            .env("PYTHONPATH", repo().join("py"))
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("PYTHONUSERBASE", common::user_base())
            .arg(repo().join("rust/crates/cops-cli/tests/py_stuck_oracle.py"))
            .arg(self.path("proc"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            String::from_utf8(out.stdout).unwrap(),
            out.status.code().unwrap(),
        )
    }

    /// Python ile aynı çıktı ve kod; listelenen adlar `want` (sırayla).
    fn check(&self, base: Option<&str>, want: &[&str]) -> String {
        let args = StuckArgs {
            no_cpu: true,
            base: base.map(str::to_string),
        };
        let mut argv = vec!["--no-cpu"];
        if let Some(b) = base {
            argv.extend(["--base", b]);
        }
        let py = self.python(&argv);
        let rs = self.rust(&args);
        assert_eq!(rs, py, "Python'dan farklı");
        let names: Vec<&str> =
            rs.0.lines()
                .skip(3)
                .take_while(|l| !l.is_empty())
                .filter_map(|l| l.split_whitespace().next())
                .collect();
        assert_eq!(names, want, "{}", rs.0);
        assert_eq!(rs.1, i32::from(!want.is_empty()), "{}", rs.0);
        rs.0
    }

    fn tmux_log(&self) -> Vec<String> {
        fs::read_to_string(self.path("tmux.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[test]
fn empty_fleet_message_and_exit_code() {
    let w = World::new();
    let out = w.check(None, &[]);
    assert_eq!(
        out,
        "✓ stuck session yok (CPU eşiği: 2.0%, 0 session kontrol edildi)\n"
    );
}

#[test]
fn claude_is_judged_only_by_its_own_record() {
    let w = World::new();
    w.claude_with(1000, 1, "takili", &[USER]);
    w.claude_with(1001, 1, "cevapli", &[USER, ASSISTANT]);
    // onay kutusunda bekliyor
    w.claude(1002, 1, "kutuda");
    w.record(
        1002,
        "sid-1002",
        10020,
        r#","status":"waiting","waitingFor":"permission prompt""#,
    );
    w.transcript("sid-1002", &[USER]);
    // kayıt yok: komut satırı kimliği karar vermez
    w.add(p(
        1003,
        &[
            "claude",
            "--remote-control",
            "kayitsiz",
            "--resume",
            "sid-1000",
        ],
    ));
    // bayat kayıt (procStart tutmuyor)
    w.claude(1004, 1, "bayat");
    w.record(1004, "sid-1000", 1, "");
    // son satır nesne değil: rol bilinmiyor
    w.claude_with(1005, 1, "nesnedegil", &[USER, "[1]"]);
    // yarım JSON satırı: rol bilinmiyor, takılı sayılmaz
    w.claude_with(1008, 1, "yarim", &[USER, "{yarim"]);
    // kaydın cwd'si başka
    w.claude(1006, 1, "baskacwd");
    put(
        &w.path("home/.claude/sessions/1006.json"),
        r#"{"pid":1006,"sessionId":"sid-1000","procStart":"10060","cwd":"/baska"}"#,
    );
    // transkripti yok
    w.claude(1007, 1, "yoktr");
    w.record(1007, "sid-yok", 10070, "");
    let out = w.check(None, &["takili"]);
    assert!(
        out.starts_with("⚠ 1 stuck session (son=user, CPU<2.0%):\n"),
        "{out}"
    );
    assert!(
        out.ends_with("\n\n  Kurtarmak için: py/cops stuck --recover [--dry-run]\n"),
        "{out}"
    );
    assert!(w.tmux_log().is_empty(), "tmux'ta olmayan oturum yakalanmaz");
}

#[test]
fn busy_screen_excludes_only_tmux_backed_sessions() {
    let w = World::new();
    w.tmux_server(900);
    for (pid, name) in [
        (1000, "donuyor"),
        (1001, "kirpik"),
        (1002, "bosta"),
        (1003, "ekransiz"),
        (1004, "renkli"),
    ] {
        w.claude_with(pid, 900, name, &[USER]);
    }
    w.claude_with(1005, 1, "disarida", &[USER]);
    w.pane("donuyor", "✻ Thinking (3s · esc to interrupt)\n");
    w.pane("kirpik", "✻ Thinking (3s · esc to inte…\n");
    w.pane("bosta", "> \n  ? for shortcuts\n");
    w.pane("renkli", "\x1b[2mesc\x1b[0m \x1b[2mto interrupt\x1b[0m\n");
    w.pane("disarida", "esc to interrupt\n");
    w.check(None, &["bosta", "ekransiz", "disarida"]);
    let log = w.tmux_log();
    assert!(!log.is_empty());
    for line in &log {
        assert!(
            line.starts_with("-L cops capture-pane -t ") && line.ends_with(" -e -p -S -8"),
            "yalnız ekran okunur: {line}"
        );
        assert!(!line.contains("disarida"), "{line}");
    }
}

#[test]
fn copilot_needs_the_single_held_conversation() {
    let w = World::new();
    w.copilot(1000, "tutuyor", Some("c1"), &["c1"]);
    w.copilot(1001, "ikisini", Some("c1"), &["c1", "c2"]);
    w.copilot(1002, "hicbiri", Some("c1"), &[]);
    w.copilot(1003, "baskasi", Some("c1"), &["c2"]);
    w.copilot(1004, "kimliksiz", None, &["c1"]);
    w.copilot(1005, "cevapli", Some("c3"), &["c3"]);
    w.copilot_db(&[
        ("c1", "soru", ""),
        ("c2", "soru", ""),
        ("c3", "soru", "yanit"),
    ]);
    w.check(None, &["tutuyor"]);
}

#[test]
fn ucli_uses_status_file_and_other_clis_are_never_stuck() {
    let w = World::new();
    w.tmux_server(900);
    w.ucli(1000, 1, "ucli-takili", "user", None);
    w.ucli(1001, 1, "ucli-mesgul", "user", Some("waiting_for_model"));
    w.ucli(1002, 900, "ucli-bosta", "user", Some("waiting_for_stdin"));
    w.ucli(1003, 900, "ucli-tmux", "user", None);
    w.ucli(1004, 1, "ucli-cevapli", "assistant", None);
    w.add(P {
        env: vec!["COPS_NAME=kabuk".into()],
        ..p(1005, &["claudeops-shell"])
    });
    w.add(P {
        env: vec!["COPS_NAME=kodeks".into()],
        ..p(1006, &["codex", "resume", "x1"])
    });
    let out = w.check(None, &["ucli-takili", "ucli-bosta", "ucli-tmux"]);
    assert!(out.contains("        ucli\n"), "{out}");
    assert!(w.tmux_log().is_empty(), "ucli'de ekran deseni yok");
}

#[test]
fn base_filter_and_checked_count() {
    let w = World::new();
    w.claude_with(1000, 1, "hc1", &[USER]);
    w.claude_with(1001, 1, "hc", &[ASSISTANT]);
    w.claude_with(1002, 1, "mo", &[USER]);
    w.claude_with(1003, 1, "çok-uzun-oturum-adı", &[USER]);
    w.check(Some("hc"), &["hc1"]);
    w.check(None, &["hc1", "mo", "çok-uzun-oturum-adı"]);
    let out = w.check(Some("yok"), &[]);
    assert!(out.contains("0 session kontrol edildi"), "{out}");
    let args = StuckArgs {
        no_cpu: false,
        base: None,
    };
    assert_eq!(w.rust(&args), w.python(&[]), "CPU ölçümlü yol");
}

#[test]
fn cpu_threshold_and_column_format() {
    let w = World::new();
    w.claude_with(1000, 1, "a", &[USER]);
    let at = |cpu| Session {
        name: "a".into(),
        pid: 1000,
        cwd: w.cwd(),
        cpu,
        cli: "claude".into(),
        ..Default::default()
    };
    let (out, code) = stuck_cmd::answer(&w.sources(), vec![at(1.9)], None).unwrap();
    assert_eq!(
        (out.lines().nth(3), code),
        (Some("a                1000     1.9      claude"), 1),
        "{out}"
    );
    assert_eq!(
        out.lines().nth(1),
        Some("NAME              PID    CPU%         CLI")
    );
    assert_eq!(out.lines().nth(2), Some("-".repeat(55).as_str()));
    let (out, code) = stuck_cmd::answer(&w.sources(), vec![at(2.0)], None).unwrap();
    assert!(out.contains("1 session kontrol edildi"), "{out}");
    assert_eq!(code, 0);
}

#[test]
fn doubtful_input_is_delegated() {
    let w = World::new();
    let s = Session {
        name: "a".into(),
        pid: 1000,
        cwd: w.cwd(),
        sid: Some("x\u{fffd}".into()),
        cli: "copilot".into(),
        ..Default::default()
    };
    assert!(stuck_cmd::answer(&w.sources(), vec![s], None).is_err());
    put(
        &w.path("home/.claude/sessions/1.json"),
        r#"{"pid": 1, "x": NaN}"#,
    );
    let args = StuckArgs {
        no_cpu: true,
        base: None,
    };
    assert!(stuck_cmd::run(&w.config(), &w.sources(), &args).is_err());
}

/// Listeleme hiçbir şey yazmaz: sahte ev, durum dizini ve `/proc` bayt bayt aynı kalır.
#[test]
fn listing_writes_nothing() {
    fn snapshot(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for e in fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                out.push((path.clone(), Vec::new()));
                snapshot(&path, out);
            } else if meta.is_symlink() {
                // bağ İZLENMEZ: yalnız hedefin adı (hedef aygıt olabilir, okumak başkasının girdisini yutar)
                let target = fs::read_link(&path).unwrap();
                out.push((path, target.into_os_string().into_encoded_bytes()));
            } else {
                assert!(meta.is_file(), "{}", path.display());
                out.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    let w = World::new();
    w.claude_with(1000, 1, "takili", &[USER]);
    w.copilot(1001, "cop", Some("c1"), &["c1"]);
    w.copilot_db(&[("c1", "soru", "")]);
    w.ucli(1002, 1, "uc", "user", None);
    let take = || {
        let mut v = Vec::new();
        for d in ["home", "state", "proc", "work"] {
            snapshot(&w.path(d), &mut v);
        }
        v.sort();
        v
    };
    let before = take();
    let args = StuckArgs {
        no_cpu: true,
        base: None,
    };
    assert_eq!(w.rust(&args).1, 1);
    assert!(take() == before, "bir dosya yazıldı ya da silindi");
}

/// `--recover` içeren HER çağrı, argümanları değiştirmeden Python'a gider; Rust tarama bile yapmaz.
#[test]
fn recover_is_always_delegated_unchanged() {
    let w = World::new();
    write_exe(
        &w.path("bin/cops"),
        &format!(
            "#!/bin/sh\nprintf '<%s>' \"$@\" > '{}'\nexit 7\n",
            w.path("argv").display()
        ),
    );
    for args in [
        &["stuck", "--recover"][..],
        &["stuck", "--recover", "--dry-run"],
        &["stuck", "--dry-run", "--recover"],
        &["stuck", "--rec"],
        &["stuck", "--no-cpu", "--r", "--base", "hc"],
        &[
            "stuck",
            "--base=hc",
            "--recover",
            "--grace",
            "2.5",
            "--display=:0",
        ],
        &["stuck", "--base=--recover"],
        &["stuck", "--help"],
        &["stuck", "fazla"],
    ] {
        let out = Command::new(bin())
            .env_clear()
            .env("HOME", w.path("home"))
            .env("CLAUDEOPS_DIR", w.path("state"))
            .env("PATH", format!("{}:/usr/bin:/bin", w.path("bin").display()))
            .env("TMUX_TMPDIR", w.path("sock"))
            .env("COPS_PY", w.path("bin/cops"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(7), "{args:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{args:?}");
        let want: String = args.iter().map(|a| format!("<{a}>")).collect();
        assert_eq!(fs::read_to_string(w.path("argv")).unwrap(), want);
    }
    assert!(w.tmux_log().is_empty());
}
