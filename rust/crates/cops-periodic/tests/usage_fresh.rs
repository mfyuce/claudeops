//! U2: `usage_fresh::read` karar mantığı ↔ Python `web._usage_fresh` (sahte sağlayıcı, gerçek kısa süreçler) ve `prune_transcripts` ↔ `_prune_usage_transcripts`.
use cops_periodic::usage_fresh::{prune_transcripts, read, Entry, Reader};
use cops_state::Json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json, os, time
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web
web.USAGE_FRESH_TIMEOUT = 1.0
class P:
    name = "fake"
    def __init__(s, argv): s.argv = argv
    def usage_fresh_argv(s): return s.argv
    def parse_fresh_usage(s, text):
        out = [{"label": ln.split("=")[0], "percent": ln.split("=")[1], "detail": "d"} for ln in text.splitlines() if ln.startswith("L=") or ln.startswith("M=")]
        return out or None
    def usage_auth_missing(s, text): return "waiting for authentication" in text.lower()
cases = json.load(sys.stdin)
res = []
for c in cases["cases"]:
    res.append(web._usage_fresh(P(c["argv"])))
base = cases["prune_dir"]
n = web._prune_usage_transcripts(cases["since"], base)
res.append({"pruned": n, "left": sorted(os.listdir(base))})
json.dump(res, sys.stdout)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn sh(s: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), s.into()]
}

fn fixture(d: &Path) {
    std::fs::create_dir_all(d).unwrap();
    let w = |n: &str, t: &str| std::fs::write(d.join(n), t).unwrap();
    w("a.jsonl", "{\"x\":\"<command-name>/usage</command-name>\"}");
    w(
        "b.jsonl",
        "<command-name>/usage</command-name> {\"type\":\"assistant\"}",
    );
    w(
        "c.jsonl",
        "<command-name>/usage</command-name> {\"role\":\"assistant\"}",
    );
    w("d.jsonl", "baska bir sey");
    w("e.txt", "<command-name>/usage</command-name>");
    w(
        "big.jsonl",
        &format!("<command-name>/usage</command-name>{}", "x".repeat(25_000)),
    );
}

#[test]
fn matches_python() {
    let cases: Vec<Vec<String>> = vec![
        sh("printf 'L=12\\nM=30\\n'"),
        sh("printf 'hic eslesmez\\n'"),
        sh("echo 'Waiting for authentication' >&2; exit 3"),
        sh("echo boom >&2; exit 3"),
        sh("echo 'waiting for authentication'; exec sleep 30"),
        sh("exec sleep 30"),
        vec!["/yok/boyle/bir/ikili".into()],
        sh("printf '\\033[1mL=7\\033[0m\\n'"),
    ];
    let pyd = tempfile::tempdir().unwrap();
    let rsd = tempfile::tempdir().unwrap();
    fixture(&pyd.path().join("t"));
    fixture(&rsd.path().join("t"));
    let since = 0.0;
    let input = serde_json::json!({"cases": cases.iter().map(|a| serde_json::json!({"argv": a})).collect::<Vec<_>>(),
        "prune_dir": pyd.path().join("t"), "since": since});
    let mut ch = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", pyd.path())
        .env("CLAUDEOPS_DIR", pyd.path())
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
    let py: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();

    let parse = |t: &str| -> Option<Vec<Entry>> {
        let v: Vec<Entry> = t
            .lines()
            .filter(|l| l.starts_with("L=") || l.starts_with("M="))
            .map(|l| {
                let (k, p) = l.split_once('=').unwrap();
                (k.to_string(), p.to_string(), "d".to_string())
            })
            .collect();
        (!v.is_empty()).then_some(v)
    };
    let auth = |t: &str| t.to_lowercase().contains("waiting for authentication");
    let strip = |t: &str| t.replace("\u{1b}[1m", "").replace("\u{1b}[0m", "");
    for (i, argv) in cases.iter().enumerate() {
        let r = Reader {
            argv: argv.clone(),
            parse: &parse,
            auth_missing: &auth,
            strip_ansi: &strip,
        };
        let got = read(&r, Duration::from_secs(1), &rsd.path().join("none"), 0.0);
        let got: serde_json::Value = match got {
            Some(j) => serde_json::from_str(&j.to_compact()).unwrap(),
            None => serde_json::Value::Null,
        };
        assert_eq!(got, py[i], "olay {i}: {argv:?}");
    }
    let n = prune_transcripts(&rsd.path().join("t"), since);
    let mut left: Vec<String> = std::fs::read_dir(rsd.path().join("t"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let last = &py[cases.len()];
    assert_eq!(n as u64, last["pruned"].as_u64().unwrap());
    assert_eq!(serde_json::json!(left), last["left"]);
    let _ = Json::Null;
}
