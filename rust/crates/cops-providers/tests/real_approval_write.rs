//! Onay defterinin yazan yarısı (C6c dilim 1): `answer`, `begin_resume`, `set_result`, `list_runs`, consumed işareti.
//! Kehanet gerçek Python `ucli_approval` (alt süreç, yalıtılmış `CLAUDEOPS_DIR`): çapraz yazma/okuma ve iki süreçli
//! eşzamanlı `begin_resume` (yalnız biri alır).

#[path = "g8/support.rs"]
mod support;

use cops_providers::approval::NewRun;
use cops_providers::pyjson::Py;
use cops_providers::real::approval::ApprovalStore;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use support::Tmp;

const REPO_PY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../py");

/// Python `ucli_approval` üzerinde `code` çalıştırır (`a` = modül); stdout döner.
fn py(t: &Tmp, code: &str) -> String {
    let _guard = support::spawn_guard();
    let script = format!("import json,sys\nfrom claudeops import ucli_approval as a\n{code}");
    let out = Command::new("/usr/bin/python3")
        .args(["-s", "-B", "-W", "ignore", "-c", &script])
        .env_clear()
        .env("HOME", t.path("home"))
        .env("CLAUDEOPS_DIR", t.path("state"))
        .env("CLAUDEOPS_EXTENSIONS", "0")
        .env("CLAUDEOPS_STORE_BACKEND", "files")
        .env("PYTHONPATH", REPO_PY)
        .current_dir(&t.root)
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn store(t: &Tmp) -> ApprovalStore {
    ApprovalStore::new(&t.paths())
}

fn register(a: &ApprovalStore, key: &str, owner: &str) {
    let argv = vec!["/bin/ucli".to_string(), "--x".to_string(), "é".to_string()];
    let run = NewRun {
        cwd: "/c",
        session: "s",
        argv_resume: &argv,
        owner,
    };
    a.register_suspended(key, run).unwrap();
}

fn card(a: &ApprovalStore, key: &str, id: &str, status: &str, expires: &str) {
    let dir = a.dir_for(key, false).unwrap();
    let body = format!(
        r#"{{"id":"{id}","kind":"edit","tool":"write_file","summary":"s","expires_at":{expires},"status":"{status}"}}"#
    );
    fs::write(format!("{dir}/pending/{id}.json"), body).unwrap();
}

fn read(a: &ApprovalStore, key: &str, rel: &str) -> Vec<u8> {
    fs::read(format!("{}/{rel}", a.dir_for(key, false).unwrap())).unwrap()
}

#[test]
fn answer_errors_match_python_byte_for_byte() {
    let t = Tmp::new();
    let a = store(&t);
    register(&a, "k1", "");
    card(&a, "k1", "a1", "pending", "9e12");
    card(&a, "k1", "old", "pending", "1.0");
    let big = Py::Object(vec![("x".into(), Py::Str("é".repeat(11_000)))]); // ensure_ascii: 6 bayt/karakter
    let arr = Py::Array(vec![]);
    let cases: Vec<(&str, &str, Option<&Py>, String)> = vec![
        ("a1", "nope", None, String::new()),
        ("a1", "edit", None, String::new()),
        ("a1", "approve", Some(&arr), String::new()),
        ("a1", "edit", Some(&arr), String::new()),
        ("a1", "edit", Some(&big), String::new()),
        ("a1", "approve", None, "n".repeat(4097)),
        ("a1", "approve", None, "ğ".repeat(2049)),
        ("../x", "approve", None, String::new()),
        ("", "approve", None, String::new()),
        ("zz", "approve", None, String::new()),
        ("old", "approve", None, String::new()),
    ];
    for (id, decision, edited, note) in cases {
        let got = a.answer("k1", id, decision, edited, &note, None).unwrap();
        let edited_py = match edited {
            None => "None".to_string(),
            Some(e) => format!("json.loads({:?})", e.dumps()),
        };
        let want = py(
            &t,
            &format!(
                "print(json.dumps(a.answer('k1', {id:?}, {decision:?}, {edited_py}, {note:?})))"
            ),
        );
        let want = want.trim();
        let got_json = match got {
            Ok(()) => "[true, \"\"]".to_string(),
            Err(e) => format!("[false, \"{e}\"]"),
        };
        assert_eq!(got_json, want, "{id} {decision}");
    }
    assert!(!std::path::Path::new(&format!(
        "{}/answers/a1.json",
        a.dir_for("k1", false).unwrap()
    ))
    .exists());
}

#[test]
fn answer_file_is_identical_to_pythons_and_0600() {
    let t = Tmp::new();
    let a = store(&t);
    register(&a, "k1", "");
    card(&a, "k1", "a1", "pending", "9e12");
    let edited = Py::parse(r#"{"path":"/ü","n":[1,2.5,null,true]}"#).unwrap();
    a.answer("k1", "a1", "edit", Some(&edited), "bir not é", None)
        .unwrap()
        .unwrap();
    let rust = read(&a, "k1", "answers/a1.json");
    let mode = fs::metadata(format!(
        "{}/answers/a1.json",
        a.dir_for("k1", false).unwrap()
    ))
    .unwrap()
    .permissions()
    .mode();
    assert_eq!(mode & 0o777, 0o600);
    fs::remove_file(format!(
        "{}/answers/a1.json",
        a.dir_for("k1", false).unwrap()
    ))
    .unwrap();
    py(
        &t,
        r#"ok = a.answer('k1', 'a1', 'edit', {"path":"/ü","n":[1,2.5,None,True]}, 'bir not é')
assert ok == (True, ''), ok"#,
    );
    assert_eq!(read(&a, "k1", "answers/a1.json"), rust);
}

#[test]
fn rust_writes_python_reads_and_back() {
    let t = Tmp::new();
    let a = store(&t);
    register(&a, "k1", "u1");
    register(&a, "k2", "u2");
    card(&a, "k1", "a1", "pending", "9e12");
    let rust = a.list_runs("", true);
    let rust: Vec<String> = rust.iter().map(Py::dumps).collect();
    let want = py(
        &t,
        "print(json.dumps([json.dumps(r) for r in a.list_runs('', True)]))",
    );
    let want: Vec<String> = serde_json::from_str(want.trim()).unwrap();
    assert_eq!(rust, want);
    // owner süzgeci
    let mine = a.list_runs("u1", false);
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].get("run_key").unwrap().py_str(), "k1");
    // Python begin_resume (Rust yazdığı kaydı), sonra Rust set_result, Python okur
    let out = py(&t, "print(json.dumps(a.begin_resume('k1')))");
    assert_eq!(out.trim(), r#"["/bin/ucli", "--x", "\u00e9"]"#);
    let res = Py::parse(r#"{"answer":"x","junk":1,"error":"e"}"#).unwrap();
    assert!(a.set_result("k1", "done", &res).unwrap());
    assert!(!a.set_result("yok", "done", &res).unwrap());
    let got = py(
        &t,
        "r = a.get('k1'); print(json.dumps([r['state'], r['result'], 'finished_at' in r]))",
    );
    assert_eq!(
        got.trim(),
        r#"["done", {"answer": "x", "error": "e"}, true]"#
    );
    // Rust begin_resume, Python gören durum
    assert_eq!(
        a.begin_resume("k2").unwrap().unwrap(),
        ["/bin/ucli", "--x", "é"]
    );
    assert_eq!(py(&t, "print(a.get('k2')['state'])").trim(), "resuming");
    assert!(a.begin_resume("k2").unwrap().is_none());
    assert!(a.begin_resume("k1").unwrap().is_none());
    assert!(a.begin_resume("yok").unwrap().is_none());
}

#[test]
fn set_result_truncates_strings_to_4096_characters() {
    let t = Tmp::new();
    let a = store(&t);
    register(&a, "k1", "");
    let res = Py::Object(vec![("answer".into(), Py::Str("ğ".repeat(5000)))]);
    a.set_result("k1", "done", &res).unwrap();
    let n = py(&t, "print(len(a.get('k1')['result']['answer']))");
    assert_eq!(n.trim(), "4096");
}

#[test]
fn consumed_mark_blocks_both_sides() {
    let t = Tmp::new();
    let a = store(&t);
    register(&a, "k1", "");
    a.mark_consumed("k1");
    let mode = fs::metadata(format!("{}/consumed", a.dir_for("k1", false).unwrap()))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(a.begin_resume("k1").unwrap().is_none());
    assert_eq!(py(&t, "print(a.begin_resume('k1'))").trim(), "None");
    assert_eq!(py(&t, "print(a.get('k1')['state'])").trim(), "suspended");
}

#[test]
fn one_python_and_one_rust_process_race_for_begin_resume() {
    for round in 0..8 {
        let t = Tmp::in_memory();
        let a = store(&t);
        register(&a, "k1", "");
        let _guard = support::spawn_guard();
        let go = t.path("go");
        let script = format!(
            "import json,os,time\nfrom claudeops import ucli_approval as a\n\
             while not os.path.exists({go:?}): time.sleep(0.001)\n\
             print(json.dumps(a.begin_resume('k1')))"
        );
        let child = Command::new("/usr/bin/python3")
            .args(["-s", "-B", "-W", "ignore", "-c", &script])
            .env_clear()
            .env("HOME", t.path("home"))
            .env("CLAUDEOPS_DIR", t.path("state"))
            .env("CLAUDEOPS_EXTENSIONS", "0")
            .env("CLAUDEOPS_STORE_BACKEND", "files")
            .env("PYTHONPATH", REPO_PY)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400)); // Python içe aktarımı bitsin, bekleme döngüsüne girsin
        fs::write(&go, "").unwrap();
        let mine = a.begin_resume("k1").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let theirs = String::from_utf8(out.stdout).unwrap();
        let python_got = theirs.trim() != "null";
        assert!(
            mine.is_some() != python_got,
            "tur {round}: rust={mine:?} python={theirs}"
        );
    }
}
