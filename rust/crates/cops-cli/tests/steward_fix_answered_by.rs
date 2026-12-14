//! CLI-2 `steward fix-answered-by ID... [--to X]`: Rust <-> Python PARİTE (stdout, çıkış kodu, `questions.json` baytı).
//! Geçici CLAUDEOPS_DIR; gerçek duruma dokunulmaz.
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;

const QS: &str = r#"[
 {"id":"q1","project":"p","text":"a","created_at":1.0,"status":"answered","answer":"e","answered_by":"owner_cli"},
 {"id":"q2","project":"p","text":"b","created_at":2.0,"status":"open"},
 {"id":"q3","project":"p","text":"ç","created_at":3.0,"status":"answered","answer":"x","answered_by":"brain","answered_at":5.0}
]"#;

fn seed(sb: &Sandbox, body: Option<&str>) {
    let dir = sb.state().join("steward");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    if let Some(b) = body {
        fs::write(dir.join("questions.json"), b).unwrap();
    }
}

fn doc(sb: &Sandbox) -> Option<Vec<u8>> {
    fs::read(sb.state().join("steward/questions.json")).ok()
}

fn case(body: Option<&str>, args: &[&str], expect_rust: bool) {
    let sb = Sandbox::new();
    let mut a = vec!["steward"];
    a.extend_from_slice(args);
    seed(&sb, body);
    let py = sb.run(&py_cops(), &a);
    let py_doc = doc(&sb);
    seed(&sb, body);
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(&a);
    let rs = c.output().unwrap();
    if expect_rust {
        same(&py, &rs, &format!("{args:?}"));
        assert_eq!(py_doc, doc(&sb), "questions.json {args:?}");
    } else {
        assert_eq!(rs.status.code(), Some(125), "{args:?} devredilmeliydi");
        assert_eq!(
            doc(&sb),
            body.map(|s| s.as_bytes().to_vec()),
            "devir yazmamalı {args:?}"
        );
    }
}

#[test]
fn fix_answered_by_parity() {
    for args in [
        &["fix-answered-by", "q1"][..],
        &["fix-answered-by", "q1", "q3"],
        &["fix-answered-by", "q1", "--to", "brain"],
        &["fix-answered-by", "--to", "motor", "q3", "q1"],
        &["fix-answered-by", "q2"], // cevapsız -> yok ya da cevapsız, çıkış 1
        &["fix-answered-by", "q1", "zz"], // karışık
        &["fix-answered-by", "zz"],
        &["fix-answered-by", "q1", "--to", "x"], // geçersiz --to
        &["fix-answered-by", "q1", "q1"],
    ] {
        case(Some(QS), args, true);
    }
    for body in [Some("[]"), Some("{}"), None] {
        case(body, &["fix-answered-by", "q1"], true);
    }
}

#[test]
fn fix_answered_by_delegated() {
    for args in [
        &["fix-answered-by"][..],
        &["fix-answered-by", "--to"],
        &["fix-answered-by", "q1", "--to=brain"],
        &["fix-answered-by", "q1", "--to", "a", "--to", "b"],
        &["fix-answered-by", "-q"],
    ] {
        case(Some(QS), args, false);
    }
    case(Some(""), &["fix-answered-by", "q1"], false);
    case(Some("[bozuk"), &["fix-answered-by", "q1"], false);
}
