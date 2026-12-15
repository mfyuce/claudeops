//! G9 `note_conflicts` + `project_running_anywhere`: Python `web_steward` işlevleriyle PARİTE (gerçek işlevler; yalnız dış dünya
//! yamalı: `find_sessions`, `_remote.status`, `sw.log_event`, `diag_log`, `time.time`).
use cops_ep_steward::reghelp::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::process::{Command, Stdio};

type ConfCase<'a> = (
    Vec<(&'a str, Vec<&'a str>)>,
    Vec<&'a str>,
    Vec<(&'a str, &'a str)>,
    f64,
);

fn repo() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

const PY: &str = "import json, sys, types
from claudeops.commands import web_steward as ws
d = json.loads(sys.stdin.read())
ev = []
ws.sw.log_event = lambda kind, **kw: ev.append([kind, kw['name'], kw['stewards']])
ws.diag_log = lambda *a, **kw: None
out = {'conf': []}
for c in d['conf']:
    ctx = types.SimpleNamespace(conflicts=[], conflict_logged=dict(c['logged']), paths=None, sid='x')
    ev.clear()
    ws._note_conflicts(ctx, {'conflicts': dict(c['conflicts'])}, set(c['own']), c['now'])
    out['conf'].append({'mine': ctx.conflicts, 'logged': ctx.conflict_logged, 'events': list(ev)})
out['run'] = []
NOW = 1000.0
ws.time = types.SimpleNamespace(time=lambda: NOW)
for r in d['run']:
    ws.find_sessions = (lambda locals_: (lambda measure_cpu=False: [types.SimpleNamespace(name=n) for n in locals_]))(r['local'])
    ws._remote = types.SimpleNamespace(status=(lambda hosts: (lambda h: hosts.get(h)))(r['hosts']))
    out['run'].append(ws._project_running_anywhere(r['name'], r['query']))
print(json.dumps(out))";

struct Fake {
    local: Vec<String>,
    hosts: BTreeMap<String, HostSnapshot>,
}
impl RunningIo for Fake {
    fn local_session_names(&self) -> Vec<String> {
        self.local.clone()
    }
    fn host_status(&self, h: &str) -> Option<HostSnapshot> {
        self.hosts.get(h).cloned()
    }
    fn now(&self) -> f64 {
        1000.0
    }
}

fn snap(ok: bool, last: f64, rows: &[(&str, bool)]) -> (Value, HostSnapshot) {
    (
        json!({"ok": ok, "last_ok_at": last, "sessions": rows.iter().map(|(n, r)| json!({"name": n, "running": r})).collect::<Vec<_>>()}),
        HostSnapshot {
            ok,
            last_ok_at: last,
            rows: rows.iter().map(|(n, r)| (n.to_string(), *r)).collect(),
        },
    )
}

#[test]
fn parity() {
    let conf_cases: Vec<ConfCase> = vec![
        (
            vec![("a", vec!["x", "y"]), ("b", vec!["x", "z"])],
            vec!["a", "c", "b"],
            vec![],
            1_700_000_000.0,
        ),
        (
            vec![("a", vec!["x", "y"])],
            vec!["a"],
            vec![("a", "2023-11-14")],
            1_700_000_000.0,
        ),
        (
            vec![("a", vec!["x", "y"])],
            vec!["a"],
            vec![("a", "2023-11-13")],
            1_700_000_000.0,
        ),
        (vec![], vec!["a"], vec![], 1_700_000_000.0),
        (
            vec![("ş", vec!["x"]), ("a", vec!["q"])],
            vec!["ş", "a", "A"],
            vec![("a", "old")],
            1_700_100_000.0,
        ),
    ];
    let conf_js: Vec<Value> = conf_cases
        .iter()
        .map(|(c, o, l, n)| json!({"conflicts": c, "own": o, "logged": l, "now": n}))
        .collect();
    let (fresh, fresh_s) = snap(true, 990.0, &[("ncs20261019", true), ("other", true)]);
    let (idle, idle_s) = snap(true, 990.0, &[("ncs", false)]);
    let (stale, stale_s) = snap(true, 900.0, &[("ncs", false)]);
    let (down, down_s) = snap(false, 999.0, &[("ncs", true)]);
    let (zero, zero_s) = snap(true, 0.0, &[]);
    let (edge, edge_s) = snap(true, 940.0, &[("ncs_2", false)]);
    let host_defs: Vec<(&str, Value, HostSnapshot)> = vec![
        ("fresh", fresh, fresh_s),
        ("idle", idle, idle_s),
        ("stale", stale, stale_s),
        ("down", down, down_s),
        ("zero", zero, zero_s),
        ("edge", edge, edge_s),
    ];
    let run_cases: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        ("ncs", vec![], vec![]),
        ("ncs", vec!["ncs"], vec![]),
        ("ncs", vec!["ncs20261019_1"], vec![]),
        ("ncs", vec!["ncschr20261017", "ncs2026"], vec![]),
        ("ncs", vec![], vec!["fresh"]),
        ("ncs", vec![], vec!["idle"]),
        ("ncs", vec![], vec!["stale"]),
        ("ncs", vec![], vec!["down"]),
        ("ncs", vec![], vec!["zero"]),
        ("ncs", vec![], vec!["edge", "idle"]),
        ("ncs", vec![], vec!["missing"]),
        ("ncs", vec![], vec!["idle", "", "idle"]),
        ("ncs", vec![], vec!["idle", "stale"]),
        ("ncs", vec![], vec!["stale", "fresh"]),
        ("ncs", vec!["ncs"], vec!["stale"]),
        ("", vec!["x"], vec!["idle"]),
    ];
    let hosts_js: serde_json::Map<String, Value> = host_defs
        .iter()
        .map(|(k, v, _)| (k.to_string(), v.clone()))
        .collect();
    let run_js: Vec<Value> = run_cases
        .iter()
        .map(|(n, l, q)| json!({"name": n, "local": l, "query": q, "hosts": hosts_js}))
        .collect();
    let input = json!({"conf": conf_js, "run": run_js});
    let mut c = Command::new("python3")
        .args(["-c", PY])
        .current_dir(repo().join("py"))
        .env_clear()
        .env("HOME", tempfile::tempdir().unwrap().path())
        .env("TZ", "UTC")
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONPATH", repo().join("py"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env(
            "PYTHONUSERBASE",
            String::from_utf8(
                Command::new("/usr/bin/python3")
                    .args(["-c", "import site; print(site.getuserbase())"])
                    .output()
                    .unwrap()
                    .stdout,
            )
            .unwrap()
            .trim(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let py: Value = serde_json::from_slice(&o.stdout).unwrap();

    for (i, (c, own, logged, now)) in conf_cases.iter().enumerate() {
        let conflicts: Vec<(String, Vec<String>)> = c
            .iter()
            .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
            .collect();
        let own: BTreeSet<String> = own.iter().map(|s| s.to_string()).collect();
        let mut lg: BTreeMap<String, String> = logged
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let day = day_utc(*now);
        let r = note_conflicts(&conflicts, &own, &day, &mut lg);
        let p = &py["conf"][i];
        assert_eq!(json!(r.mine), p["mine"], "mine #{i}");
        assert_eq!(json!(lg), p["logged"], "logged #{i}");
        let ev: Vec<Value> = r
            .events
            .iter()
            .map(|e| json!(["ownership_conflict", e.name, e.stewards]))
            .collect();
        assert_eq!(json!(ev), p["events"], "events #{i}");
    }
    for (i, (name, local, query)) in run_cases.iter().enumerate() {
        let io = Fake {
            local: local.iter().map(|s| s.to_string()).collect(),
            hosts: host_defs
                .iter()
                .map(|(k, _, s)| (k.to_string(), s.clone()))
                .collect(),
        };
        let q: Vec<String> = query.iter().map(|s| s.to_string()).collect();
        let got = project_running_anywhere(&io, name, &q);
        assert_eq!(
            got.map(Value::from).unwrap_or(Value::Null),
            py["run"][i],
            "run #{i} {name} {local:?} {query:?}"
        );
    }
}

/// UTC `%Y-%m-%d` (TZ=UTC ile Python `localtime`a eşit).
fn day_utc(t: f64) -> String {
    let days = (t / 86400.0).floor() as i64;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}
