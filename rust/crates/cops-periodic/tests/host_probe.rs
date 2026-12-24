//! C7 dilim 6: `host_probe` yürütücüsü ↔ Python `host_probe.run_probe` (aynı host'lar, aynı yoklama sonuçları, iki tur: aynı depo dosyası, aynı özet).
//! Ağ yok: yoklama ve adres kuralı iki tarafta da aynı sahte. Python `round` yarıdan çifte yuvarlar: `avg_ms` buna dokunan girdilerle sınanır.
use cops_periodic::exec::{run_job_hooks, ExecError, Hooks};
use cops_periodic::handover::handover;
use cops_periodic::host_probe::{self, HostProbeHooks};
use cops_periodic::state::State;
use cops_state::StateDir;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops import host_probe
from claudeops.commands import web_hosts as wh
wh._candidate_allowed = lambda base, u, extras=(): not (any(str(x).lower().startswith("https://") for x in (base, *extras)) and not u.lower().startswith("https://"))
case = json.load(sys.stdin)
path = os.path.join(os.environ["CLAUDEOPS_DIR"], "host_probe.json")
script = case["script"]
count = {}
def fake(url, token):
    i = count.get(url, 0)
    count[url] = i + 1
    outs = script[url]
    ms, err = outs[i % len(outs)]
    return (None if ms is None else ms / 1000.0), err
rounds = []
for r in case["rounds"]:
    host_probe._cache["mtime"] = None
    if r.get("prev") is not None:
        open(path, "w").write(json.dumps(r["prev"]))
    res = host_probe.run_probe(r["hosts"], probe=fake, now=r["now"])
    rounds.append({"res": res, "file": json.load(open(path))})
json.dump(rounds, sys.stdout)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn python(case: &serde_json::Value) -> serde_json::Value {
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
        .write_all(case.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn hooks_for(script: serde_json::Value) -> HostProbeHooks {
    let count: Mutex<HashMap<String, usize>> = Mutex::default();
    HostProbeHooks {
        probe: Box::new(move |url, _t| {
            let i = {
                let mut c = count.lock().unwrap();
                let e = c.entry(url.to_string()).or_default();
                *e += 1;
                *e - 1
            };
            let outs = script[url].as_array().unwrap();
            let o = outs[i % outs.len()].as_array().unwrap();
            (
                o[0].as_f64().map(|ms| ms / 1000.0),
                o[1].as_str().unwrap().to_string(),
            )
        }),
        allowed: Box::new(|base, u| {
            !(base.to_lowercase().starts_with("https://")
                && !u.to_lowercase().starts_with("https://"))
        }),
    }
}

fn host(name: &str, base: &str, extra: &[&str]) -> serde_json::Value {
    serde_json::json!({"name": name, "base_url": base, "token": "tok", "extra_urls": extra, "note": "x"})
}

#[test]
fn matches_python_two_rounds() {
    let hosts1 = serde_json::json!([
        host("a", "https://a.example/", &["https://a2.example", "http://10.0.0.5:8765", "https://a.example", "http://pub.example"]),
        host("b", "http://b.example", &["http://b2.example/"]),
        host("solo", "http://solo.example", &[]),
        // LAN adresine terfi: https artık extra_urls'te, açık http aday yine elenir
        host("lan", "http://192.168.1.5:8765", &["https://lan.example", "http://pub.lan.example"]),
        {"name": "nobase", "base_url": "", "token": "t", "extra_urls": ["http://n1", "http://n2"]},
    ]);
    // yarıdan çifte yuvarlama: (1+2)/2=1.5 -> 2, (2+3)/2=2.5 -> 2; ms*1000 de .5'e düşer
    let script = serde_json::json!({
        "https://a.example": [[10, ""], [10, ""], [11, ""], [12, ""]],
        "https://a2.example": [[null, "boom"], [null, "boom"], [null, "x".repeat(200)], [5, ""]],
        "http://10.0.0.5:8765": [[1, ""], [2, ""], [2, ""], [3, ""]],
        "http://b.example": [[2, ""], [3, ""], [2, ""], [3, ""]],
        "http://b2.example": [[null, "unreachable"]],
        "http://192.168.1.5:8765": [[4, ""]],
        "https://lan.example": [[6, ""]],
        "http://pub.lan.example": [[1, ""]],
        "http://n1": [[7, ""]],
        "http://n2": [[8, ""]],
    });
    let hosts2 = serde_json::json!([
        host("a", "https://a.example", &["https://a2.example"]),
        host("b", "http://b.example", &["http://b2.example"]),
    ]);
    let case = serde_json::json!({"script": script, "rounds": [
        {"hosts": hosts1, "now": 1700000000.25},
        {"hosts": hosts2, "now": 1700000300.75},
    ]});
    let py = python(&case);
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    let hooks = hooks_for(script);
    for (i, round) in case["rounds"].as_array().unwrap().iter().enumerate() {
        let hosts: Vec<cops_state::json::Map> = round["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| {
                cops_state::Json::parse(&h.to_string())
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone()
            })
            .collect();
        let s = host_probe::run_probe(
            &dir,
            &hooks,
            Some(hosts),
            round["now"].as_f64().unwrap(),
            true,
        )
        .unwrap();
        let p = &py[i];
        assert_eq!(
            s.hosts as u64,
            p["res"]["hosts"].as_u64().unwrap(),
            "round {i} hosts"
        );
        assert_eq!(
            s.urls as u64,
            p["res"]["urls"].as_u64().unwrap(),
            "round {i} urls"
        );
        assert_eq!(
            s.ok as u64,
            p["res"]["ok"].as_u64().unwrap(),
            "round {i} ok"
        );
        let file: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(d.path().join("host_probe.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(file, p["file"], "round {i} dosya");
    }
}

#[test]
fn py_round_is_half_even() {
    for (x, want) in [
        (0.5, 0),
        (1.5, 2),
        (2.5, 2),
        (3.5, 4),
        (-0.5, 0),
        (-1.5, -2),
        (-2.5, -2),
        (2.4, 2),
        (2.6, 3),
    ] {
        assert_eq!(host_probe::py_round(x), want, "{x}");
    }
}

#[test]
fn run_job_contract() {
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    let st = State::open(&d.path().join("periodic.db")).unwrap();
    std::fs::write(
        d.path().join("hosts.json"),
        serde_json::json!([host("a", "http://a.example", &["http://a2.example"])]).to_string(),
    )
    .unwrap();
    let script =
        serde_json::json!({"http://a.example": [[3, ""]], "http://a2.example": [[null, "down"]]});
    let hooks = Hooks {
        model_fetch: None,
        host_probe: Some(hooks_for(script)),
        usage: None,
        ..Hooks::default()
    };
    assert_eq!(
        run_job_hooks(&dir, &st, "host_probe", true, None, &hooks).unwrap_err(),
        ExecError::NotOwned
    );
    handover(&dir, &st, "host_probe").unwrap();
    assert!(matches!(
        run_job_hooks(&dir, &st, "host_probe", true, None, &Hooks::default()).unwrap_err(),
        ExecError::NotReady(_)
    ));
    // plan: ağa gitmez, dosya yazılmaz
    let r = run_job_hooks(&dir, &st, "host_probe", false, None, &hooks).unwrap();
    assert!(r.ok && !r.applied && r.msg.starts_with("plan:"), "{r:?}");
    assert!(!d.path().join("host_probe.json").exists());
    let r = run_job_hooks(&dir, &st, "host_probe", true, None, &hooks).unwrap();
    assert!(r.ok && r.applied, "{r:?}");
    assert_eq!(r.msg, "1 host, 2 adres, 1 erişilebilir");
    let e = st.get("host_probe").unwrap().unwrap();
    assert_eq!(e.get("last_ok").and_then(|j| j.as_bool()), Some(true));
}
