//! C4: `kill.is_window_wrapper` paritesi. Aynı argv listesi Python ve Rust'a verilir; beklenen değer ayrıca sabittir
//! (iki taraf birlikte kaysa da test düşer). Süreç öldürülmez, yalnız saf işlev çağrılır.
use cops_ep_session::kill::is_window_wrapper;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn cases() -> Vec<(Vec<String>, bool)> {
    let tail = cops_providers::spawn::WINDOW_TAIL;
    let now = format!("cd '/x y' && FOO=1 claude --model m{tail}");
    let raw: Vec<(Vec<&str>, bool)> = vec![
        (vec!["bash", "-c", &now], true),
        (vec!["/bin/bash", "-c", &now], true),
        (vec!["bash", "-c", "cd /x && claude; exec bash"], true),
        (vec!["bash", "-c", "claude"], false),
        (vec!["bash", "-c", "cd /x && claude"], false),
        (vec!["bash", "-c", "claude; exec bash"], false),
        (vec!["bash", "-c", "cd /x; exec bash"], false),
        (vec!["bash", "-lc", "cd /x && claude; exec bash"], false),
        (vec!["bash", "-c"], false),
        (
            vec!["bash", "-c", "cd /x && claude; exec bash", "ek"],
            false,
        ),
        (vec!["bash", "/x/run.sh", "-c"], false),
        (vec!["sh", "-c", "cd /x && claude; exec bash"], false),
        (vec!["-bash"], false),
        (vec![], false),
    ];
    raw.into_iter()
        .map(|(a, w)| (a.into_iter().map(str::to_string).collect(), w))
        .collect()
}

#[test]
fn window_wrapper_rules() {
    for (argv, want) in cases() {
        assert_eq!(is_window_wrapper(&argv), want, "{argv:?}");
    }
}

#[test]
fn window_wrapper_matches_python() {
    let argvs: Vec<Vec<String>> = cases().into_iter().map(|(a, _)| a).collect();
    let state = tempfile::tempdir().unwrap();
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let mut child = Command::new("python3")
        .args([
            "-c",
            "import json, sys\nfrom claudeops.kill import is_window_wrapper as f\n\
             print(json.dumps([f(a) for a in json.load(sys.stdin)]))",
        ])
        .env("PYTHONPATH", &py)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("CLAUDEOPS_DIR", state.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(serde_json::to_string(&argvs).unwrap().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let python: Vec<bool> = serde_json::from_slice(&out.stdout).unwrap();
    let rust: Vec<bool> = argvs.iter().map(|a| is_window_wrapper(a)).collect();
    assert_eq!(rust, python);
}
