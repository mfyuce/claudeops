//! `questions`, `ideas`, `card`: gerçek `web_steward.http_get` ile bayt bayt parite (files/dual/db) ve "Python'a bırak" durumları.
mod common;
use common::*;
use cops_ep_steward::Endpoint::{Card, Ideas, Questions};
use cops_state::Backend;

const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#;

const QUESTIONS: &str = r#"[
 {"id": "q1", "project": "a", "text": "ç😀 soru", "created_at": 1700000000.5, "status": "open", "options": ["x", "y"], "key": "gizli-k1", "routine": true, "zzz": 1},
 {"id": "q2", "project": "", "text": "t", "created_at": 5, "status": "answered", "key": "gizli-k2", "answer": "ok", "answered_at": 9.0, "answered_by": "brain", "prev_texts": ["e"]},
 {"id": "q3", "project": "b", "text": "t3", "created_at": 6, "status": "weird", "detail": "d"},
 {"id": "q6", "project": "b", "text": "oturum sorusu", "created_at": 8, "source": "owned_adopt", "extra_texts": ["sizin açtığınız 'x'"]},
 {"id": "q7", "project": "b", "text": "projede sizin açtığınız 'x' çalışıyor", "created_at": 8, "source": "owned_adopt"},
 {"id": "q8", "project": "b", "text": "oturum sorusu", "created_at": 8, "source": "reviewer-where"},
 {"id": "q9", "project": "b", "text": "b projesi h uzak host'unda. Reviewer üzerinde nerede çalışsın: x", "created_at": 8, "source": "reviewer-where"},
 {"id": "", "project": "b", "text": "kimliksiz", "created_at": 1},
 {"id": "q4", "project": "b", "text": "t4", "created_at": 7, "status": 3},
 "atla", 5, {"id": "q5", "project": "p", "text": "dup", "created_at": 1, "status": "open", "status": "answered"}
]"#;

#[test]
fn questions_parity() {
    for b in BACKENDS {
        let e = env(b);
        e.write("settings.json", SETTINGS);
        assert_same(&e, b, Questions, &["", "status=all", "steward=iso"]); // belge yok
        e.write("steward/questions.json", QUESTIONS);
        e.write(
            "steward/stewards/iso/questions.json",
            r#"[{"id": "i1", "project": "p", "text": "x", "created_at": 2}]"#,
        );
        let out = assert_same(
            &e,
            b,
            Questions,
            &[
                "",
                "status=open",
                "status=answered",
                "status=all",
                "status=bos&x=1",
                "status=",
                "status=%20open",
                "steward=iso",
                "steward=iso&status=all",
                "status=answered&status=open",
            ],
        );
        for o in &out {
            assert!(!o.contains("\"key\"") && !o.contains("gizli-k"), "{o}"); // WS-1
        }
        assert!(
            out[0].contains("q1") && !out[0].contains("q2"),
            "{}",
            out[0]
        );
    }
}

#[test]
fn questions_passes_to_python() {
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    assert_eq!(rust(&e, Backend::Files, Questions, "steward=yok"), None);
    // zorunlu alan eksik: Python TypeError
    e.write("steward/questions.json", r#"[{"id": "q", "text": "t"}]"#);
    assert_eq!(rust(&e, Backend::Files, Questions, ""), None);
    e.write(
        "steward/questions.json",
        r#"[{"id": "q", "project": "", "text": "t", "created_at": 1e400}]"#,
    );
    assert_eq!(rust(&e, Backend::Files, Questions, ""), None);
    e.write("steward/questions.json", "{bozuk");
    assert_eq!(rust(&e, Backend::Files, Questions, ""), None);
}

#[test]
fn ideas_parity() {
    for b in BACKENDS {
        let e = env(b);
        e.write("settings.json", SETTINGS);
        assert_same(&e, b, Ideas, &["", "status=all"]);
        e.write(
            "steward/ideas.json",
            r#"[{"id": "i1", "text": "a", "created_at": 1.5}, {"id": "i2", "text": "b", "created_at": 2, "status": "dropped", "reason": "r", "exported": [{"kind": "todo", "at": 1.0}]},
                {"id": "i3", "text": "c", "created_at": 3, "status": "project", "project": "p", "source": "s"}, [1], {"text": "no id", "created_at": 1}]"#,
        );
        e.write("steward/stewards/iso/ideas.json", "{}");
        let out = assert_same(
            &e,
            b,
            Ideas,
            &[
                "",
                "status=all",
                "status=dropped",
                "status=project",
                "status=yok",
                "status=",
                "steward=iso",
            ],
        );
        assert!(out[0].contains("i1") && !out[0].contains("i2"));
    }
    let e = env(Backend::Files);
    e.write("steward/ideas.json", r#"[{"id": "i", "created_at": 1}]"#);
    assert_eq!(rust(&e, Backend::Files, Ideas, ""), None);
}

#[test]
fn card_parity() {
    for b in BACKENDS {
        let e = env(b);
        e.write("settings.json", SETTINGS);
        assert_same(
            &e,
            b,
            Card,
            &[
                "",
                "name=yok",
                "name=Bad",
                "name=a%0A",
                "name=a--b",
                "name=%20x%20",
                "name=../x",
            ],
        );
        e.write(
            "steward/cards/proj-a.json",
            r#"{"next_step": "ç", "n": 1.0, "blockers": []}"#,
        );
        e.write("steward/cards/liste.json", "[1]");
        e.write("steward/cards/x_1.json", "5");
        let out = assert_same(
            &e,
            b,
            Card,
            &[
                "name=proj-a",
                "name=%20proj-a%20",
                "name=liste",
                "name=x_1",
                "name=proj-a&name=x",
            ],
        );
        assert!(out[0].contains("next_step"));
    }
    // başka kimlik: proje sahipliği Python'da
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    assert_eq!(rust(&e, Backend::Files, Card, "steward=iso&name=a"), None);
    e.write("steward/cards/b.json", "{bozuk");
    assert_eq!(rust(&e, Backend::Files, Card, "name=b"), None);
}
