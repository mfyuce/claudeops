//! U3: `usage_tui` (TUI kullanım okuması) ↔ Python `web._usage_fresh_tui` / `usage_tui_sweep` / `_usage_fresh_tui_run`.
//! YALITIM: gerçek CLI YOK (yalnız bu dosyanın yazdığı sahte betikler); tmux yalnız testin kendi geçici `TMUX_TMPDIR`ında;
//! `-L cops` ve varsayılan sokete, `~/.claude`ye dokunulmaz.
use cops_ep_session::trust::{self, Trust, TrustIo};
use cops_periodic::usage_fresh::Entry;
use cops_periodic::usage_tui::{
    is_isolated, run_once, sweep, sweep_with, Cache, Pane, Reader, Timing, TuiEnv,
};
use cops_providers::provider::Cli;
use cops_state::json::{Json, Map};
use std::cell::RefCell;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

/// Yalıtık Python: HOME/CLAUDEOPS_DIR/TMUX_TMPDIR geçici; `TMUX` mirası yok.
fn python(script: &str, home: &Path, input: &serde_json::Value) -> serde_json::Value {
    let mut ch = Command::new("/usr/bin/python3")
        .args(["-c", script])
        .arg(py_dir())
        .env_clear()
        .env("HOME", home)
        .env("CLAUDEOPS_DIR", home.join("state"))
        .env("TMUX_TMPDIR", home)
        // Python yolu yalnız bash `default-shell`de çalışır (dash `exec`lemez; Rust tarafı testlerde `/bin/sh` = dash ile koşar).
        .env("SHELL", "/bin/bash")
        .env("LANG", "C.UTF-8")
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn js(v: Option<Json>) -> serde_json::Value {
    v.map_or(serde_json::Value::Null, |j| {
        serde_json::from_str(&j.to_compact()).unwrap()
    })
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Sandbox {
    d: tempfile::TempDir,
    env: TuiEnv,
}

impl Sandbox {
    fn new() -> Sandbox {
        let d = tempfile::tempdir().unwrap();
        let mut env = TuiEnv::system(d.path().join("state"));
        env.live_dir = d.path().join("live");
        env.tmux_tmpdir = d.path().to_path_buf();
        env.extra_env = vec![
            ("HOME".into(), d.path().into()),
            ("SHELL".into(), "/bin/sh".into()),
            ("LANG".into(), "C.UTF-8".into()),
        ];
        assert_ne!(env.tmux_tmpdir, Path::new("/tmp"));
        Sandbox { d, env }
    }
    fn path(&self) -> &Path {
        self.d.path()
    }
    /// Sahte CLI: `$LOG` günlük dosyası.
    fn cli(&self, body: &str) -> String {
        let p = self.path().join("fakecli");
        let log = self.path().join("log");
        script(
            &p,
            &format!(
                "#!/usr/bin/env bash\nLOG='{}'\n{body}\n",
                log.to_str().unwrap()
            ),
        );
        p.to_str().unwrap().to_string()
    }
    fn log_words(&self) -> Vec<String> {
        std::fs::read_to_string(self.path().join("log"))
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    }
    fn tmux(&self, sock: &str, args: &[&str]) -> bool {
        Command::new("tmux")
            .args(["-L", sock])
            .args(args)
            .env("TMUX_TMPDIR", self.path())
            .env("HOME", self.path())
            .env_remove("TMUX")
            .stdin(Stdio::null())
            .output()
            .unwrap()
            .status
            .success()
    }
    /// Bu okumanın sunucusu ve soket dosyası kalmadı.
    fn assert_clean(&self, name: &str) {
        let sock = format!("cops-usage-{name}-{}", std::process::id());
        assert!(!self.tmux(&sock, &["has-session"]), "sunucu açık kaldı");
        assert!(
            !self.env.sock_dir().join(&sock).exists(),
            "soket dosyası kaldı"
        );
    }
}

struct Io<'a, 'b>(&'a Pane<'b>);
impl TrustIo for Io<'_, '_> {
    fn capture(&self, _: &str) -> Option<String> {
        self.0.capture()
    }
    fn send_key(&self, _: &str, key: &str) -> bool {
        self.0.send_key(key)
    }
    fn send_raw(&self, _: &str, text: &str) -> bool {
        self.0.send_raw(text)
    }
    fn strip(&self, text: &str) -> String {
        text.to_string()
    }
    fn log(&self, event: &str, _: &str) {
        self.0.log(event)
    }
    fn alive(&self) -> bool {
        true
    }
    fn sleep(&self, secs: f64) {
        self.0.sleep(secs)
    }
}

fn handle_trust(p: &Pane, wait: f64, step: f64) -> bool {
    trust::handle(&Io(p), p.name(), true, wait, step, 3) != Trust::Unregistered
}

fn parse(t: &str) -> Option<Vec<Entry>> {
    Cli::Copilot.parse_fresh_usage(t).map(|v| {
        v.into_iter()
            .map(|e| (e.label, e.percent, e.detail))
            .collect()
    })
}

fn reader(argv: Vec<String>) -> Reader<'static> {
    Reader {
        name: "fakecli",
        argv,
        command: Some("/usage"),
        parse: &parse,
        is_trust_dialog: &trust::is_trust_dialog,
        handle_trust: &handle_trust,
    }
}

/// Başarısızlık senaryoları için kısa süreler (Python değerleri `Timing::default`).
fn quick() -> Timing {
    Timing {
        ready: Duration::from_secs(4),
        ready_pause: 0.2,
        trust_wait: 1.0,
        trust_step: 0.2,
        type_pause: 0.2,
        parse: Duration::from_secs(2),
        parse_step: 0.2,
        ..Timing::default()
    }
}

type Events = RefCell<Vec<(String, Map)>>;

fn run(sb: &Sandbox, r: &Reader, t: &Timing) -> (Option<Json>, Vec<String>) {
    let ev: Events = RefCell::default();
    let got = run_once(r, &sb.env, t, &|e, m| ev.borrow_mut().push((e.into(), m)));
    (got, ev.into_inner().into_iter().map(|x| x.0).collect())
}

#[test]
fn default_timing_is_python() {
    let t = Timing::default();
    assert_eq!(t.cmd, Duration::from_secs(10));
    assert_eq!(t.ready, Duration::from_secs(25));
    assert_eq!(t.parse, Duration::from_secs(15));
    assert_eq!(
        (
            t.ready_pause,
            t.trust_wait,
            t.trust_step,
            t.type_pause,
            t.parse_step
        ),
        (0.5, 10.0, 0.5, 0.5, 1.0)
    );
    let e = TuiEnv::system(PathBuf::from("/x/state"));
    assert_eq!(e.tmux_tmpdir, Path::new("/tmp"));
    assert!(e.sock_dir().starts_with("/tmp"));
    assert!(e.live_dir.ends_with(".claude/claudeops"));
}

const PY_TTL: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web
steps = json.load(sys.stdin)
class P:
    def __init__(s, n): s.name = n
res, calls = [], []
for name, now, out in steps:
    def run(provider, _o=out):
        calls.append(len(res))
        return None if _o is None else {"available": True, "n": _o}
    web._usage_fresh_tui_run = run
    res.append(web._usage_fresh_tui(P(name), now=now))
json.dump({"res": res, "calls": calls}, sys.stdout)
"#;

#[test]
fn ttl_cache_matches_python() {
    let steps: Vec<(&str, f64, Option<i64>)> = vec![
        ("a", 1000.0, None),
        ("a", 1000.0, Some(1)),
        ("a", 1100.0, Some(2)),
        ("b", 1100.0, Some(9)),
        ("a", 2799.9, Some(2)),
        ("a", 2800.0, None),
        ("a", 2801.0, None),
        ("a", 4599.9, None),
        ("a", 4600.0, None),
        ("a", 4600.0, Some(3)),
        ("a", 100.0, Some(4)), // saat geri gitti: fark negatif, önbellek
        ("a", 6400.0, Some(5)),
        ("b", 99999.0, None),
    ];
    let d = tempfile::tempdir().unwrap();
    let py = python(PY_TTL, d.path(), &serde_json::json!(steps));
    let mut c = Cache::default();
    let mut calls = vec![];
    for (i, (name, t, out)) in steps.iter().enumerate() {
        let got = c.read(name, *t, || {
            calls.push(i);
            out.map(|n| {
                Json::Object(
                    [
                        ("available".to_string(), Json::Bool(true)),
                        ("n".to_string(), Json::Int(n)),
                    ]
                    .into_iter()
                    .collect(),
                )
            })
        });
        assert_eq!(js(got), py["res"][i], "adım {i}");
    }
    assert_eq!(serde_json::json!(calls), py["calls"]);
}

const PY_SWEEP: &str = r#"
import sys, json, os, subprocess
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web
c = json.load(sys.stdin)
d, now = c["dir"], c["now"]
for name, age, kind in c["entries"]:
    name = name.replace("SELF", str(os.getpid()))
    p = os.path.join(d, name)
    if kind == "dangling":
        os.symlink(os.path.join(d, "yok-hedef"), p)
        continue
    if kind == "dir":
        os.mkdir(p)
    else:
        open(p, "w").close()
    os.utime(p, (now - age, now - age))
calls, events = [], []
subprocess.run = lambda argv, **k: calls.append(argv)
web.diag_log = lambda ev, **kw: events.append([ev, kw["sock"].replace(str(os.getpid()), "SELF"), kw["age"], kw["pid_alive"]])
n = web.usage_tui_sweep(now=now, sock_dir=d)
norm = lambda s: s.replace(str(os.getpid()), "SELF")
assert all(a[0] == "tmux" and a[1] == "-L" and a[3] == "kill-server" for a in calls)
json.dump({"n": n, "calls": sorted(norm(a[2]) for a in calls), "left": sorted(norm(x) for x in os.listdir(d)),
           "events": sorted(events), "missing": web.usage_tui_sweep(now=now, sock_dir=os.path.join(d, "yok"))}, sys.stdout)
"#;

#[test]
fn sweep_selection_matches_python() {
    let now = 1_000_000.0;
    // (ad, yaş, tür). pid 1: canlı ama sinyal yetkisi yok (PermissionError = canlı); 999999999: yok.
    let entries: Vec<(&str, f64, &str)> = vec![
        ("cops-usage-dead-999999999", 5.0, "file"),
        ("cops-usage-init-1", 30.0, "file"),
        ("cops-usage-initold-1", 3600.0, "file"),
        ("cops-usage-edge-1", 600.0, "file"),
        ("cops-usage-mine-SELF", 5.0, "file"),
        ("cops-usage-mineold-SELF", 3600.0, "file"),
        ("cops-usage-zero-0", 5.0, "file"),
        ("cops-usage-text-abc", 5.0, "file"),
        ("cops-usage-", 5.0, "file"),
        ("cops-usage-plus-+1", 5.0, "file"),
        ("cops-usage-under-999_999_999", 5.0, "file"),
        ("cops-usage-space- 1", 5.0, "file"),
        ("cops-usage-adir-999999999", 5.0, "dir"),
        ("cops-usage-dangling-999999999", 5.0, "dangling"),
        ("cops", 99999.0, "file"),
        ("default", 99999.0, "file"),
        ("xcops-usage-dead-999999999", 99999.0, "file"),
    ];
    let pyd = tempfile::tempdir().unwrap();
    let rsd = tempfile::tempdir().unwrap();
    let pys = pyd.path().join("s");
    let rss = rsd.path().join("s");
    std::fs::create_dir_all(&pys).unwrap();
    std::fs::create_dir_all(&rss).unwrap();
    let py = python(
        PY_SWEEP,
        pyd.path(),
        &serde_json::json!({"dir": pys, "now": now, "entries": entries}),
    );
    let me = std::process::id().to_string();
    for (name, age, kind) in &entries {
        let p = rss.join(name.replace("SELF", &me));
        match *kind {
            "dangling" => {
                symlink(rss.join("yok-hedef"), &p).unwrap();
                continue;
            }
            "dir" => std::fs::create_dir(&p).unwrap(),
            _ => std::fs::write(&p, "").unwrap(),
        }
        std::fs::File::open(&p)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs_f64(now - age))
            .unwrap();
    }
    let mut calls = vec![];
    let ev: Events = RefCell::default();
    let n = sweep_with(
        &rss,
        now,
        &mut |s| calls.push(s.replace(&me, "SELF")),
        &|e, m| ev.borrow_mut().push((e.into(), m)),
    );
    calls.sort();
    let mut left: Vec<String> = std::fs::read_dir(&rss)
        .unwrap()
        .map(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .replace(&me, "SELF")
        })
        .collect();
    left.sort();
    let mut events: Vec<serde_json::Value> = ev
        .into_inner()
        .into_iter()
        .map(|(e, m)| {
            let v = js(Some(Json::Object(m)));
            serde_json::json!([
                e,
                v["sock"].as_str().unwrap().replace(&me, "SELF"),
                v["age"],
                v["pid_alive"]
            ])
        })
        .collect();
    events.sort_by_key(|v| v[1].as_str().unwrap().to_string());
    let mut pe = py["events"].as_array().unwrap().clone();
    pe.sort_by_key(|v| v[1].as_str().unwrap().to_string());
    assert_eq!(n as u64, py["n"].as_u64().unwrap());
    assert_eq!(serde_json::json!(calls), py["calls"]);
    assert_eq!(serde_json::json!(left), py["left"]);
    assert_eq!(events, pe);
    assert_eq!(
        sweep_with(&rss.join("yok"), now, &mut |_| panic!(), &|_, _| {}),
        0
    );
}

/// Python `os.kill` `OverflowError` verirdi (süpürme düşer): Rust o girdiye dokunmaz.
#[test]
fn sweep_leaves_pid_that_cannot_exist_as_pid_t() {
    let d = tempfile::tempdir().unwrap();
    for n in [
        "cops-usage-x-2147483648",
        "cops-usage-x-99999999999999999999",
    ] {
        std::fs::write(d.path().join(n), "").unwrap();
    }
    let n = sweep_with(d.path(), now() + 9999.0, &mut |_| panic!(), &|_, _| {});
    assert_eq!(n, 0);
    assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 2);
}

#[test]
fn sweep_closes_real_orphan_server_but_never_follows_symlink() {
    let sb = Sandbox::new();
    let orphan = "cops-usage-x-999999999";
    assert!(sb.tmux(orphan, &["new-session", "-d", "sleep 60"]));
    assert!(sb.tmux("victim", &["new-session", "-d", "sleep 60"]));
    let link = "cops-usage-link-999999999";
    symlink(
        sb.env.sock_dir().join("victim"),
        sb.env.sock_dir().join(link),
    )
    .unwrap();
    assert_eq!(sweep(&sb.env, now(), &|_, _| {}), 2);
    assert!(!sb.tmux(orphan, &["has-session"]));
    assert!(!sb.env.sock_dir().join(orphan).exists());
    assert!(std::fs::symlink_metadata(sb.env.sock_dir().join(link)).is_err());
    assert!(
        sb.tmux("victim", &["has-session"]),
        "bağ izlenip başka sunucu kapatıldı"
    );
    assert!(sb.tmux("victim", &["kill-server"]));
}

#[test]
fn isolated_state_runs_nothing() {
    let mut sb = Sandbox::new();
    std::fs::create_dir_all(sb.env.sock_dir()).unwrap();
    let orphan = sb.env.sock_dir().join("cops-usage-x-999999999");
    std::fs::write(&orphan, "").unwrap();
    let cli = sb.cli("echo ran >> \"$LOG\"");
    sb.env.tmux = "/yok/tmux".into();
    // `Sandbox` varsayılanı: `live_dir` != `state_dir`, yani yalıtık panel.
    assert!(is_isolated(&sb.env.state_dir, &sb.env.live_dir));
    let (got, ev) = run(&sb, &reader(vec![cli]), &quick());
    assert_eq!(got, None);
    assert!(ev.is_empty() && sb.log_words().is_empty());
    assert!(orphan.exists(), "yalıtık panel süpürme de yapmaz");
    assert!(!sb.env.state_dir.exists());
}

#[test]
fn isolation_is_realpath_equality() {
    let d = tempfile::tempdir().unwrap();
    let live = d.path().join("claude/claudeops");
    std::fs::create_dir_all(&live).unwrap();
    symlink(&live, d.path().join("link")).unwrap();
    assert!(!is_isolated(&live, &live));
    assert!(!is_isolated(&d.path().join("link"), &live));
    assert!(!is_isolated(
        &d.path().join("claude/../claude/claudeops/"),
        &live
    ));
    assert!(is_isolated(&d.path().join("other"), &live));
}

/// Yalıtım denetimini geçen sandbox (durum dizini = "canlı" dizin, ikisi de geçici).
fn live_sandbox() -> Sandbox {
    let mut sb = Sandbox::new();
    sb.env.live_dir = sb.env.state_dir.clone();
    sb
}

const TRUST_CLI: &str = r#"pwd >> "$LOG"
printf '\u256d\u2500\u2500\u256e\n\u2502 Do you trust the files in this folder?\n\u2502 \u276f 1. Yes\n\u2502   2. Yes, and remember\n\u2502   3. No (Esc)\n'
IFS= read -r -s -n1 k; [ -z "$k" ] && echo trusted >> "$LOG" || { echo typed-into-dialog >> "$LOG"; exit 1; }
printf '\033[2J\033[H\u276f \n'
IFS= read -r line; echo "cmd=$line" >> "$LOG"
printf '   Plan       \u25a0\u25a0 35%% used \u2022 resets in 11 days\n   530 / 1,500 AIC\n'
read -r -t 20 _"#;

const PY_RUN: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web
from claudeops.providers.copilot_provider import CopilotProvider
c = json.load(sys.stdin)
class Fake(CopilotProvider):
    name = "fakecli"
    def usage_fresh_tui_argv(self): return [c["cli"]]
web._isolated_state = lambda: False
web.usage_tui_sweep = lambda *a, **k: 0
web.diag_log = lambda *a, **k: None
json.dump(web._usage_fresh_tui_run(Fake()), sys.stdout)
"#;

#[test]
fn trust_dialog_accepted_before_command_matches_python() {
    // Python tarafı
    let pyd = Sandbox::new();
    let pycli = pyd.cli(TRUST_CLI);
    let py = python(PY_RUN, pyd.path(), &serde_json::json!({"cli": pycli}));
    // Rust tarafı (Python süreleriyle)
    let sb = live_sandbox();
    let cli = sb.cli(TRUST_CLI);
    let (got, ev) = run(&sb, &reader(vec![cli]), &Timing::default());
    assert_eq!(js(got), py);
    assert_eq!(py["checked_via"], "fresh_tui");
    assert_eq!(py["entries"][0]["percent"], "35");
    let cwd = sb.env.state_dir.join("usage-cwd");
    let real = std::fs::canonicalize(&cwd).unwrap();
    assert_eq!(
        sb.log_words(),
        [real.to_str().unwrap(), "trusted", "cmd=/usage"]
    );
    assert_eq!(pyd.log_words()[1..], sb.log_words()[1..]);
    assert_eq!(
        std::fs::metadata(&cwd).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(ev, ["trust_dialog_accepted"]);
    sb.assert_clean("fakecli");
}

#[test]
fn run_sweeps_orphans_first() {
    let sb = live_sandbox();
    let orphan = "cops-usage-x-999999999";
    assert!(sb.tmux(orphan, &["new-session", "-d", "sleep 60"]));
    let cli = sb.cli("exit 0");
    let (got, ev) = run(&sb, &reader(vec![cli]), &quick());
    assert_eq!(got, None);
    assert_eq!(ev.first().unwrap(), "usage_tui_orphan_closed");
    assert!(!sb.tmux(orphan, &["has-session"]));
}

/// Okuma başarısız: `None`, CLI'ya hiçbir şey yazılmadı, sunucu kapandı.
fn fails_without_typing(body: &str) -> Vec<String> {
    let sb = live_sandbox();
    // Hazır olmadan gelen her satır/tuş günlüğe düşer.
    let cli = sb.cli(&format!(
        "{body}\nwhile IFS= read -r -s -n1 -t 20 k; do echo \"key=${{k:-ENTER}}\" >> \"$LOG\"; done"
    ));
    let (got, ev) = run(&sb, &reader(vec![cli]), &quick());
    assert_eq!(got, None);
    assert_eq!(sb.log_words(), Vec::<String>::new(), "kör tuş");
    sb.assert_clean("fakecli");
    ev
}

#[test]
fn unknown_dialog_without_prompt_gets_no_keys() {
    let ev = fails_without_typing(
        "printf 'Select login method:\\n  1. Account\\n  2. Key\\nEnter to confirm\\n'",
    );
    assert!(ev.is_empty());
}

#[test]
fn login_menu_with_cursor_gets_no_keys() {
    let ev = fails_without_typing(
        "printf 'Select login method:\\n\\xe2\\x9d\\xaf 1. Account\\n  2. Key\\n'",
    );
    assert!(ev.is_empty());
}

#[test]
fn blank_screen_gets_no_keys() {
    fails_without_typing(":");
}

#[test]
fn trust_dialog_without_yes_gets_no_keys() {
    let ev = fails_without_typing(
        "printf 'Do you trust the files in this folder?\\n  1. Maybe\\n  2. No\\n'",
    );
    assert_eq!(ev, ["trust_dialog_no_yes_option"]);
}

#[test]
fn cursor_that_does_not_reach_yes_gets_no_enter() {
    let sb = live_sandbox();
    let cli = sb.cli(
        "printf 'Do you trust the files in this folder?\\n\\xe2\\x9d\\xaf No, exit\\n  Yes, I trust this folder\\n'\n\
         while IFS= read -r -s -n1 -t 20 k; do [ -z \"$k\" ] && echo ENTER >> \"$LOG\"; done",
    );
    let (got, ev) = run(&sb, &reader(vec![cli]), &quick());
    assert_eq!(got, None);
    assert!(sb.log_words().is_empty());
    assert_eq!(ev, ["trust_dialog_cursor_not_on_yes"]);
    sb.assert_clean("fakecli");
}

#[test]
fn cli_that_exits_at_once_fails_and_cleans() {
    let sb = live_sandbox();
    let cli = sb.cli("exit 0");
    let (got, _) = run(&sb, &reader(vec![cli]), &quick());
    assert_eq!(got, None);
    sb.assert_clean("fakecli");
}

#[test]
fn no_usage_screen_times_out_sends_exit_and_cleans() {
    let sb = live_sandbox();
    let cli = sb.cli(
        "printf '\\xe2\\x9d\\xaf \\n'\nwhile IFS= read -r -t 20 line; do echo \"got=$line\" >> \"$LOG\"; done",
    );
    let (got, _) = run(&sb, &reader(vec![cli]), &quick());
    assert_eq!(got, None);
    assert_eq!(sb.log_words(), ["got=/usage", "got=/exit"]);
    sb.assert_clean("fakecli");
}

#[test]
fn panicking_parser_still_closes_server() {
    let sb = live_sandbox();
    let cli = sb.cli("printf '\\xe2\\x9d\\xaf \\n'; read -r -t 20 _; read -r -t 20 _");
    let boom = |_: &str| -> Option<Vec<Entry>> { panic!("ayrıştırıcı") };
    let mut r = reader(vec![cli]);
    r.parse = &boom;
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&sb, &r, &quick())));
    assert!(res.is_err());
    sb.assert_clean("fakecli");
}

/// Sahte tmux: çağrıları günlüğe yazar, `case` gövdesi komut adına göre davranır.
fn fake_tmux(body: &str) -> (Sandbox, Vec<String>, Option<Json>) {
    let mut sb = live_sandbox();
    let p = sb.path().join("faketmux");
    let log = sb.path().join("calls");
    script(
        &p,
        &format!(
            "#!/bin/sh\necho \"$3\" >> '{}'\ncase \"$3\" in\n{body}\nesac\n",
            log.to_str().unwrap()
        ),
    );
    sb.env.tmux = p.into();
    std::fs::create_dir_all(sb.env.sock_dir()).unwrap();
    let sock = sb
        .env
        .sock_dir()
        .join(format!("cops-usage-fakecli-{}", std::process::id()));
    // kill-server sonrası kalan soket dosyası da silinir
    std::fs::write(&sock, "").unwrap();
    let mut t = quick();
    t.cmd = Duration::from_millis(500);
    let (got, _) = run(&sb, &reader(vec!["/yok/cli".into()]), &t);
    assert!(!sock.exists());
    let calls = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    (sb, calls, got)
}

/// Ön süpürme taze, kendi pid'li soket dosyasına dokunmaz: `kill-server` yalnız temizlikte.
fn assert_aborted(calls: &[String], got: Option<Json>) {
    assert_eq!(got, None);
    assert_eq!(calls.first().unwrap(), "new-session");
    assert_eq!(calls.last().unwrap(), "kill-server");
    assert!(!calls.iter().any(|c| c == "send-keys"), "{calls:?}");
}

#[test]
fn new_session_failure_cleans() {
    let (_sb, calls, got) = fake_tmux("new-session) exit 1;;");
    assert_aborted(&calls, got);
    assert_eq!(calls, ["new-session", "kill-server"]);
}

#[test]
fn unreadable_screen_aborts_without_keys() {
    let (_sb, calls, got) = fake_tmux("capture-pane) printf '\\377\\376 \\342\\235\\257\\n';;");
    assert_aborted(&calls, got);
}

#[test]
fn hung_tmux_call_aborts_without_keys() {
    let (_sb, calls, got) = fake_tmux("capture-pane) exec sleep 30;;");
    assert_aborted(&calls, got);
}

#[test]
fn missing_tmux_argv_or_command_is_none() {
    let mut sb = live_sandbox();
    sb.env.tmux = "/yok/tmux".into();
    assert_eq!(run(&sb, &reader(vec!["/yok/cli".into()]), &quick()).0, None);
    let mut sb = live_sandbox();
    sb.env.tmux = "/yok/tmux".into();
    assert_eq!(run(&sb, &reader(vec![]), &quick()).0, None);
    for cmd in [None, Some("")] {
        let mut r = reader(vec!["/yok/cli".into()]);
        r.command = cmd;
        assert_eq!(run(&sb, &r, &quick()).0, None);
    }
    assert!(!sb.env.state_dir.exists());
}

/// Zaman aşımı, borusu bir torun süreçte açık kalan komutta da geçerli (Python `subprocess.run` beklemez).
#[test]
fn timeout_holds_when_a_grandchild_keeps_the_pipe() {
    let t0 = std::time::Instant::now();
    let (_sb, calls, got) = fake_tmux("capture-pane) sleep 8; :;;");
    assert_aborted(&calls, got);
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
}
