//! `localcopy::parse_answer` = py `review_remote.parse_answer` (gerçek Python işleviyle).
use cops_review_run::localcopy::parse_answer;
use std::io::Write;
use std::process::{Command, Stdio};

const PY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../py");

#[test]
fn parse_answer_matches_python() {
    let cases = [
        "Yerel kopya (git pull --ff-only)",
        "YEREL",
        "local: ~/work/x/",
        "yerelde olsun",
        "uzak",
        "Uzak (uzak host'ta çalışsın)",
        "remote please /tmp/a",
        "uzakta",
        "Vazgeç",
        "vazgeçelim, /srv/x",
        "skip",
        "hayır",
        "HAYIR",
        "Hayir",
        "no",
        "no idea what you mean",
        "no idea /srv/x",
        "off for now",
        "off for right now",
        "~/a/b//",
        "şurada:\n /srv/depo/x/ olur",
        "yol/srv/x",
        "`/srv/x`",
        "/",
        "local /",
        "bilmem",
        "",
        "  ",
        "local\u{a0}/srv/ş",
    ];
    let mut child = Command::new("python3")
        .args(["-c", "import sys, json\nsys.path.insert(0, sys.argv[1])\nfrom claudeops.review_remote import parse_answer\nfor a in json.load(sys.stdin): print(json.dumps(parse_answer(a)))", PY])
        .env("HOME", "/ev")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let body = serde_json::to_string(&cases).unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(body.as_bytes()).unwrap();
    drop(pipe);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let want: Vec<(String, String)> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(want.len(), cases.len());
    for (case, w) in cases.iter().zip(want) {
        let (choice, path) = parse_answer(case, "/ev");
        assert_eq!((choice.to_string(), path), w, "{case:?}");
    }
}
