//! Sürdürme koşucusu (C6c dilim 2, IO8/IO10): sahte `ucli` betiği; kehanet gerçek Python `ucli_resume_approval`.
//! Aynı betik iki yalıtılmış durum dizininde (biri Rust, biri Python) koşar; dönen sözlük ve kayıt (`state`, `result`)
//! eşit olmalı.

#[path = "g8/support.rs"]
mod support;

use cops_providers::approval::NewRun;
use cops_providers::pyjson::Py;
use cops_providers::real::approval::ApprovalStore;
use cops_providers::real::diaglog::DiagLog;
use cops_providers::real::resume::ResumeRunner;
use std::fs;
use std::process::{Command, Stdio};
use support::Tmp;

const REPO_PY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../py");
const KEY: &str = "sekret-key-12345";

fn setup(t: &Tmp, script: &str) -> ApprovalStore {
    let a = ApprovalStore::new(&t.paths());
    let argv = vec![script.to_string(), "chat".to_string()];
    let run = NewRun {
        cwd: "/c",
        session: "",
        argv_resume: &argv,
        owner: "",
    };
    a.register_suspended("k1", run).unwrap();
    a
}

fn record(t: &Tmp) -> String {
    let raw = fs::read_to_string(format!("{}/ucli_approval/index.json", t.path("state"))).unwrap();
    let rec = Py::parse(&raw).unwrap().get("k1").unwrap().clone();
    format!(
        "{}|{}",
        rec.get("state").unwrap().dumps(),
        rec.get("result").map_or("-".into(), Py::dumps)
    )
}

fn rust(t: &Tmp, script: &str, timeout: f64) -> (String, String) {
    let a = setup(t, script);
    let env = t.env(&[("UCLI_API_KEY", KEY)]);
    let diag = DiagLog::new(t.path("state/diag.jsonl"));
    let runner = ResumeRunner {
        env: &env,
        approvals: &a,
        diag: &diag,
    };
    let _g = support::spawn_guard();
    (runner.resume("k1", "a1", timeout, None).dumps(), record(t))
}

fn python(t: &Tmp, script: &str, timeout: f64) -> (String, String) {
    setup(t, script);
    let _g = support::spawn_guard();
    let code = format!(
        "import json\nfrom claudeops import ucli_client as c\nprint(json.dumps(c.ucli_resume_approval('k1','a1',timeout={timeout:?})))"
    );
    let out = Command::new("/usr/bin/python3")
        .args(["-s", "-B", "-W", "ignore", "-c", &code])
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", t.path("bin")))
        .env("HOME", t.path("home"))
        .env("CLAUDEOPS_DIR", t.path("state"))
        .env("CLAUDEOPS_EXTENSIONS", "0")
        .env("CLAUDEOPS_STORE_BACKEND", "files")
        .env("UCLI_API_KEY", KEY)
        .env("PYTHONPATH", REPO_PY)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value = Py::parse(String::from_utf8(out.stdout).unwrap().trim()).unwrap();
    (value.dumps(), record(t))
}

fn same(body: &str, timeout: f64) {
    let (a, b) = (Tmp::new(), Tmp::new());
    // aynı betik yolu iki tarafta da geçerli olsun
    let script = a.script("bin/ucli", body);
    let r = rust(&a, &script, timeout);
    let p = python(&b, &script, timeout);
    assert_eq!(r, p, "{body}");
}

#[test]
fn done_with_answer() {
    same(r#"echo '{"answer":"merhaba","error":""}'"#, 30.0);
}

#[test]
fn done_with_non_string_and_missing_fields() {
    same(r#"echo '{"answer":5,"error":null}'"#, 30.0);
    same(r#"echo '{}'"#, 30.0);
}

#[test]
fn chained_suspension() {
    same(
        r#"echo '{"suspended":{"id":"a2","state":"/s","resume":"r"}}'; exit 75"#,
        30.0,
    );
}

#[test]
fn exit_75_without_suspended_line_is_a_failure() {
    same(r#"echo hata >&2; exit 75"#, 30.0);
}

#[test]
fn failure_stderr_is_redacted_and_empty_stderr_gets_exit_code() {
    same(&format!("echo 'bad {KEY} here' >&2; exit 3"), 30.0);
    same("exit 4", 30.0);
}

#[test]
fn non_json_output() {
    same("echo not json", 30.0);
    // geçerli ama nesne olmayan JSON: kayıt `resuming`de kalmaz
    for body in ["[1]", "3", "\"x\"", "null"] {
        same(&format!("echo '{body}'"), 30.0);
    }
}

#[test]
fn timeout_kills_the_group_and_records_done() {
    same("sleep 30", 1.0);
}

#[test]
fn only_one_resume_runs_and_a_second_call_is_refused() {
    let t = Tmp::new();
    let script = t.script("bin/ucli", "echo '{\"answer\":\"x\"}'");
    let a = setup(&t, &script);
    let env = t.env(&[]);
    let diag = DiagLog::new(t.path("state/diag.jsonl"));
    let runner = ResumeRunner {
        env: &env,
        approvals: &a,
        diag: &diag,
    };
    let first = runner.resume("k1", "a1", 30.0, None);
    assert_eq!(first.get("ok").unwrap().dumps(), "true");
    let second = runner.resume("k1", "a1", 30.0, None);
    assert_eq!(
        second.dumps(),
        r#"{"ok": false, "error": "run is not suspended"}"#
    );
}

#[test]
fn the_resume_argv_comes_from_the_record_and_carries_the_flag() {
    let t = Tmp::new();
    let script = t.script("bin/ucli", "echo \"$@\" > \"$0.args\"; echo '{}'");
    let a = setup(&t, &script);
    let env = t.env(&[]);
    let diag = DiagLog::new(t.path("state/diag.jsonl"));
    ResumeRunner {
        env: &env,
        approvals: &a,
        diag: &diag,
    }
    .resume("k1", "ab-1", 30.0, None);
    assert_eq!(
        fs::read_to_string(format!("{script}.args")).unwrap().trim(),
        "chat --resume-approval ab-1"
    );
}

#[test]
fn a_missing_binary_closes_the_run_with_the_os_error() {
    let t = Tmp::new();
    let a = setup(&t, "/yok/ucli");
    let env = t.env(&[]);
    let diag = DiagLog::new(t.path("state/diag.jsonl"));
    let out = ResumeRunner {
        env: &env,
        approvals: &a,
        diag: &diag,
    }
    .resume("k1", "a1", 30.0, None);
    assert_eq!(out.dumps(), r#"{"ok": false, "error": "resume failed"}"#);
    assert!(
        record(&t).contains("FileNotFoundError: [Errno 2] No such file or directory: '/yok/ucli'"),
        "{}",
        record(&t)
    );
}
