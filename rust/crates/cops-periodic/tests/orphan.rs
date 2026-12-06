//! C7 dilim 5: `orphan_watch` yürütücüsü. (1) `assemble` ↔ Python `run_orphan_watch` (aynı tarama sonucu, aynı durum/ileti/bildirim);
//! (2) soket eylemleri geçici dizinde; (3) `run_job` sözleşmesi (plan yazmaz, apply DB + `periodic_state.json` aynası, yürütücüsüz iş reddi).
use cops_periodic::exec::{run_job, run_job_with, ExecError};
use cops_periodic::handover::handover;
use cops_periodic::orphan::{assemble, Scanned};
use cops_periodic::state::State;
use cops_procscan::leftovers::{CpuHog, Leftover, Server, SocketOrphan};
use cops_state::json::Json;
use cops_state::StateDir;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json, time
sys.path.insert(0, sys.argv[1])
from claudeops import periodic, orphan_watch
from claudeops.commands import web_steward
cases = json.load(sys.stdin)
out = []
for c in cases:
    sent = []
    orphan_watch.check = lambda *a, **k: {"ok": True, "sockets": c["sockets"], "procs": c["procs"],
        "keys": [f"sock:{o['name']}" for o in c["sockets"]["orphans"]] + [f"proc:{p['pid']}" for p in c["procs"]]}
    orphan_watch.scan_cpu_hogs = lambda prev, *a, **k: (c["hogs"], {})
    web_steward.notify_phone = lambda text, **k: sent.append([text, k.get("title")]) or True
    time.time = lambda: c["now"]
    st = {"orphan_watch": {"notified": c["prev"]}}
    r = periodic.run_orphan_watch({"_name": "orphan_watch"}, True, st)
    e = st["orphan_watch"]
    out.append({"msg": r["msg"], "notified": e["notified"], "detail": e["detail"], "sent": sent})
json.dump(out, sys.stdout)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn python(cases: &serde_json::Value) -> serde_json::Value {
    let home = tempfile::tempdir().unwrap();
    let mut ch = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDEOPS_DIR", home.path())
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
        .write_all(cases.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

fn orphan(n: &str, age: i64, pid: u32) -> SocketOrphan {
    SocketOrphan {
        name: n.into(),
        age_s: age,
        owner_pid: pid,
    }
}
fn left(pid: u32, name: &str) -> Leftover {
    Leftover {
        pid,
        name: name.into(),
        age_s: 7200,
        cwd: "/x/çalışma".into(),
    }
}
fn hog(pid: u32, pct: i64) -> CpuHog {
    CpuHog {
        pid,
        name: "claude".into(),
        cmd: "claude --x".into(),
        pct,
        span_s: 700,
    }
}

#[test]
fn assemble_matches_python() {
    let many: Vec<Leftover> = (100..110).map(|p| left(p, "codex")).collect();
    let scenarios: Vec<(Vec<String>, Scanned, Vec<CpuHog>)> = vec![
        (vec![], Scanned::default(), vec![]),
        (
            vec!["proc:5".into()],
            Scanned {
                deleted: vec!["cops_e2e_1".into()],
                killed: vec!["cops-usage-9".into(), "cops-usage-10".into()],
                orphans: vec![orphan("ctxprobe77", 4000, 77)],
                procs: vec![left(5, "claude"), left(6, "agy")],
            },
            vec![hog(6, 450), hog(8, 350), hog(9, 310), hog(10, 305)],
        ),
        (
            vec!["sock:ctxprobe77".into(), "cpu:6".into()],
            Scanned {
                orphans: vec![orphan("ctxprobe77", 4100, 77)],
                ..Scanned::default()
            },
            vec![hog(6, 400)],
        ),
        (
            vec![],
            Scanned {
                procs: many,
                ..Scanned::default()
            },
            vec![],
        ),
    ];
    let cases: Vec<serde_json::Value> = scenarios
        .iter()
        .map(|(prev, sc, hogs)| {
            serde_json::json!({
                "prev": prev, "now": 1700000123.5,
                "sockets": {"deleted": sc.deleted, "killed": sc.killed,
                    "orphans": sc.orphans.iter().map(|o| serde_json::json!({"name": o.name, "age_s": o.age_s, "owner_pid": o.owner_pid})).collect::<Vec<_>>()},
                "procs": sc.procs.iter().map(|p| serde_json::json!({"pid": p.pid, "name": p.name, "age_s": p.age_s, "cwd": p.cwd})).collect::<Vec<_>>(),
                "hogs": hogs.iter().map(|h| serde_json::json!({"pid": h.pid, "name": h.name, "cmd": h.cmd, "pct": h.pct, "span_s": h.span_s})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let py = python(&serde_json::Value::Array(cases));
    for ((prev, sc, hogs), p) in scenarios.iter().zip(py.as_array().unwrap()) {
        let a = assemble(prev, sc, hogs, 1700000123.5);
        assert_eq!(a.msg, p["msg"].as_str().unwrap());
        assert_eq!(serde_json::json!(a.notified), p["notified"]);
        let detail: serde_json::Value = serde_json::from_str(&a.detail.to_compact()).unwrap();
        assert_eq!(detail, p["detail"], "detail");
        let sent = p["sent"].as_array().unwrap();
        match &a.notify_text {
            Some(t) => {
                assert_eq!(sent.len(), 1);
                assert_eq!(sent[0], serde_json::json!([t, "claudeops sahipsiz"]));
            }
            None => assert!(sent.is_empty()),
        }
    }
}

fn setup() -> (tempfile::TempDir, StateDir, State, tempfile::TempDir) {
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    let st = State::open(&d.path().join("periodic.db")).unwrap();
    (d, dir, st, tempfile::tempdir().unwrap())
}

#[test]
fn run_job_contract() {
    let (d, dir, st, socks) = setup();
    assert_eq!(
        run_job(&dir, &st, "usage_refresh", true).unwrap_err(),
        ExecError::NotReady("usage_refresh".into())
    );
    assert_eq!(
        run_job(&dir, &st, "orphan_watch", true).unwrap_err(),
        ExecError::NotOwned
    );
    handover(&dir, &st, "orphan_watch").unwrap();
    // plan: hiçbir şey yazılmaz
    let r = run_job_with(
        &dir,
        &st,
        "orphan_watch",
        false,
        Some(socks.path().to_path_buf()),
    )
    .unwrap();
    assert!(r.ok && !r.applied && r.msg.starts_with("plan:"));
    assert!(st.get("orphan_watch").unwrap().is_none());
    assert!(!d.path().join("periodic_state.json").exists());
    // apply: DB + Python'un okuduğu dosya aynası
    let r = run_job_with(
        &dir,
        &st,
        "orphan_watch",
        true,
        Some(socks.path().to_path_buf()),
    )
    .unwrap();
    assert!(r.ok && r.applied, "{r:?}");
    let e = st.get("orphan_watch").unwrap().unwrap();
    for k in [
        "last_start",
        "last_end",
        "last_ok",
        "fail_streak",
        "last_msg",
        "detail",
        "notified",
        "cpu_prev",
    ] {
        assert!(e.contains_key(k), "{k}");
    }
    assert_eq!(e.get("fail_streak"), Some(&Json::Int(0)));
    let mirror =
        Json::parse(&std::fs::read_to_string(d.path().join("periodic_state.json")).unwrap())
            .unwrap();
    assert_eq!(mirror.get("orphan_watch"), Some(&Json::Object(e)));
    assert!(d.path().join("metrics.db").exists());
}

#[test]
fn socket_actions_in_temp_dir() {
    use cops_periodic::orphan::{run, Deps};
    use cops_procscan::Config;
    let socks = tempfile::tempdir().unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    for n in [
        "cops-usage-3999999",
        "cops-usage-3999998",
        "ctxprobe3999997",
        "cops_e2e_dead",
        "kendi_dosyam",
    ] {
        let f = std::fs::File::create(socks.path().join(n)).unwrap();
        f.set_modified(old).unwrap();
    }
    let home = tempfile::tempdir().unwrap();
    let cfg = Config::for_dirs(home.path(), home.path());
    let (known, panes) = (Default::default(), Default::default());
    let mut probe = |n: &str| {
        if n == "cops_e2e_dead" {
            Server::Dead
        } else {
            Server::Alive
        }
    };
    let mut killed = Vec::new();
    let mut kill = |n: &str| {
        killed.push(n.to_string());
        n == "cops-usage-3999999" // biri kapanır, öbürü kapanmaz -> orphans'a düşer
    };
    let mut sent = Vec::new();
    let mut notify = |t: &str, _: &str| {
        sent.push(t.to_string());
        true
    };
    let mut d = Deps {
        cfg: &cfg,
        known_pids: &known,
        panes: &panes,
        own_pid: 1,
        now: cops_state::now(),
        sock_dir: socks.path().to_path_buf(),
        probe: &mut probe,
        kill_server: &mut kill,
        notify: &mut notify,
    };
    let mut st = cops_state::json::Map::new();
    let r = run(&mut d, &mut st, true);
    assert!(r.ok, "{}", r.msg);
    assert!(
        !socks.path().join("cops_e2e_dead").exists(),
        "ölü soket silinir"
    );
    assert!(
        !socks.path().join("cops-usage-3999999").exists(),
        "kapatılan usage soketi silinir"
    );
    assert!(
        socks.path().join("cops-usage-3999998").exists(),
        "kapatılamayan kalır"
    );
    assert!(
        socks.path().join("ctxprobe3999997").exists(),
        "kendi olmayan sunucu kapatılmaz"
    );
    assert!(
        socks.path().join("kendi_dosyam").exists(),
        "ön eki tutmayan dosyaya dokunulmaz"
    );
    assert_eq!(killed, vec!["cops-usage-3999998", "cops-usage-3999999"]);
    assert_eq!(sent.len(), 1, "yeni anomalide TEK bildirim");
    assert!(
        sent[0].contains("sock:cops-usage-3999998") && sent[0].contains("sock:ctxprobe3999997")
    );
    assert!(
        r.msg.contains("2 sahipsiz sunucu")
            && r.msg
                .contains("1 ölü soket silindi, 1 usage sunucusu kapatıldı"),
        "{}",
        r.msg
    );
}
