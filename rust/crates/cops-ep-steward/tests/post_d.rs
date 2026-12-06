//! C4 HAZIRLIK (kırmızı testler): D sınıfı 8 POST ucunun Rust eşi, gerçek `web_steward.http_post` ile aynı istek dizisinde
//! BAYT BAYT parite (yanıt + yazılan belgeler + günlük + dual/db satırları). Uygulama yok (`post::handle` hep `None`) ve `copsd`e
//! bağlı değil: testler `#[ignore]`; kırmızıyı görmek için `cargo test -p cops-ep-steward --test post_d -- --ignored`.
//! Python ve Rust AYNI başlangıç belgeleriyle iki ayrı yalıtılmış dizinde koşar; saat/kimlik sabit (Python'da `time.time`,
//! `time.strftime`, `steward._new_id` yamalanır, Rust `post::Clock` alır).
mod common;
use common::*;
use cops_ep_state::pyjson;
use cops_ep_steward::post::{handle, Clock, D_PATHS};
use cops_state::{Backend, Json, StateDocs};

const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#;

/// Rust'ın BİLEREK Python'a bıraktığı senaryolar (`None`, hiçbir şey yazılmaz): bilinmeyen kimlikte `unknown steward` yanıtını ve
/// bozuk depoda kanıt yedeğini (`*.corrupt-<ts>`, `diag.log`) Python üretir.
const PY_ONLY: [&str; 2] = ["lr bilinmeyen kimlik", "rf bozuk depo"];

fn clock() -> Clock {
    Clock {
        now: 1_800_000_000.0,
        stamp: "2027-01-15T08:00:00".into(),
        id_suffix: "20270115_080000_abcd".into(),
    }
}

struct Sc {
    name: &'static str,
    path: &'static str,
    query: &'static str,
    body: &'static str,
    files: Vec<(&'static str, &'static str)>,
}

const PY: &str = "import time
from urllib.parse import parse_qs
from claudeops import steward as sw
from claudeops.commands import web_steward as ws
time.time = lambda: 1800000000.0
_real = time.strftime
time.strftime = lambda fmt, t=None: _real(fmt, time.gmtime(1800000000))
sw._new_id = lambda p: p + '20270115_080000_abcd'
req = json.loads(sys.stdin.read())
print(json.dumps(ws.http_post(req['path'], req['body'], parse_qs(req['query']))))";

fn scenarios() -> Vec<Sc> {
    let state = r#"{"loop_guard": {"nudge|a": {"n": 3}, "nudge|b": {"n": 1}}, "other": 1}"#;
    let findings = r#"{"f1": {"project": "p", "state": "verified", "severity": "high", "ref": 1},
 "f2": {"project": "p", "state": "unclear", "severity": "low", "ref": 2},
 "f3": {"project": "q", "state": "new", "ref": 3},
 "f4": {"project": "p", "state": "dup", "dup_of": "f1", "ref": 4},
 "f5": {"project": "q", "state": "exported", "ref": 5}, "f6": 5}"#;
    let jobs = r#"[{"id": "j1", "service": "svc", "state": "done"}, {"id": "j2", "service": "svc", "state": "running"},
 {"id": 3, "service": "svc", "state": "failed"}, "atla"]"#;
    let projects = r#"{"proj": {"phase": "planned"}}"#;
    let lessons_state = r#"{"lessons_sent": ["aaaaaaaaaaaa", "bbbbbbbbbbbb"], "lessons_fail": {"aaaaaaaaaaaa": 2}, "lessons_done": {"cccccccccccc": 1}, "lessons_sent_at": {"aaaaaaaaaaaa": 5}}"#;
    vec![
        // loop-reset
        Sc {
            name: "lr tümü",
            path: "/api/steward/loop-reset",
            query: "",
            body: "{}",
            files: vec![("steward/state.json", state)],
        },
        Sc {
            name: "lr anahtar",
            path: "/api/steward/loop-reset",
            query: "",
            body: r#"{"key": "nudge|a"}"#,
            files: vec![("steward/state.json", state)],
        },
        Sc {
            name: "lr yok",
            path: "/api/steward/loop-reset",
            query: "",
            body: r#"{"key": "yok"}"#,
            files: vec![("steward/state.json", state)],
        },
        Sc {
            name: "lr beyin",
            path: "/api/steward/loop-reset",
            query: "",
            body: r#"{"actor": "brain"}"#,
            files: vec![("steward/state.json", state)],
        },
        Sc {
            name: "lr durumsuz",
            path: "/api/steward/loop-reset",
            query: "",
            body: "{}",
            files: vec![],
        },
        Sc {
            name: "lr iso",
            path: "/api/steward/loop-reset",
            query: "steward=iso",
            body: "{}",
            files: vec![("steward/stewards/iso/state.json", state)],
        },
        Sc {
            name: "lr bilinmeyen kimlik",
            path: "/api/steward/loop-reset",
            query: "steward=yok",
            body: "{}",
            files: vec![],
        },
        // idea
        Sc {
            name: "idea ekle",
            path: "/api/steward/idea",
            query: "",
            body: r#"{"text": "  merhaba ç😀 "}"#,
            files: vec![],
        },
        Sc {
            name: "idea proje",
            path: "/api/steward/idea",
            query: "",
            body: r#"{"text": "x", "project": "proj", "source": "cli"}"#,
            files: vec![("steward/projects.json", projects)],
        },
        Sc {
            name: "idea bilinmeyen proje",
            path: "/api/steward/idea",
            query: "",
            body: r#"{"text": "x", "project": "yok"}"#,
            files: vec![("steward/projects.json", projects)],
        },
        Sc {
            name: "idea boş",
            path: "/api/steward/idea",
            query: "",
            body: r#"{"text": "   "}"#,
            files: vec![],
        },
        Sc {
            name: "idea güncelle",
            path: "/api/steward/idea",
            query: "",
            body: r#"{"id": "i1", "status": "dropped", "reason": "  çok   uzun  "}"#,
            files: vec![(
                "steward/ideas.json",
                r#"[{"id": "i1", "text": "a", "created_at": 1.5}]"#,
            )],
        },
        Sc {
            name: "idea bilinmeyen id",
            path: "/api/steward/idea",
            query: "",
            body: r#"{"id": "yok", "status": "dropped"}"#,
            files: vec![(
                "steward/ideas.json",
                r#"[{"id": "i1", "text": "a", "created_at": 1.5}]"#,
            )],
        },
        Sc {
            name: "idea iso",
            path: "/api/steward/idea",
            query: "steward=iso",
            body: r#"{"text": "iso fikri"}"#,
            files: vec![],
        },
        // job/ack
        Sc {
            name: "ack bitmiş",
            path: "/api/steward/job/ack",
            query: "",
            body: r#"{"id": "j1", "service": "svc"}"#,
            files: vec![("steward/jobs.json", jobs)],
        },
        Sc {
            name: "ack açık",
            path: "/api/steward/job/ack",
            query: "",
            body: r#"{"id": "j2"}"#,
            files: vec![("steward/jobs.json", jobs)],
        },
        Sc {
            name: "ack sayısal id",
            path: "/api/steward/job/ack",
            query: "",
            body: r#"{"id": "3"}"#,
            files: vec![("steward/jobs.json", jobs)],
        },
        Sc {
            name: "ack yok",
            path: "/api/steward/job/ack",
            query: "",
            body: r#"{"id": "z"}"#,
            files: vec![("steward/jobs.json", jobs)],
        },
        Sc {
            name: "ack beyin",
            path: "/api/steward/job/ack",
            query: "",
            body: r#"{"id": "j1", "actor": "brain"}"#,
            files: vec![("steward/jobs.json", jobs)],
        },
        // service/rm
        Sc {
            name: "svc rm açık işli",
            path: "/api/steward/service/rm",
            query: "",
            body: r#"{"name": "svc"}"#,
            files: vec![
                (
                    "steward/services.json",
                    r#"{"svc": {"url": "http://x", "auth": {"token_file": "/yok"}}}"#,
                ),
                ("steward/jobs.json", jobs),
            ],
        },
        Sc {
            name: "svc rm",
            path: "/api/steward/service/rm",
            query: "",
            body: r#"{"name": "svc"}"#,
            files: vec![(
                "steward/services.json",
                r#"{"svc": {"url": "http://x"}, "baska": {"url": "http://y"}}"#,
            )],
        },
        Sc {
            name: "svc rm kayıtsız",
            path: "/api/steward/service/rm",
            query: "",
            body: r#"{"name": "yok"}"#,
            files: vec![("steward/services.json", r#"{"svc": {"url": "http://x"}}"#)],
        },
        // review/finding
        Sc {
            name: "rf onay",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "f1", "action": "approve"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf onay new",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "f3", "action": "approve"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf ret",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "f3", "action": "reject"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf ret exported",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "f5", "action": "reject"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf undup",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "f4", "action": "undup"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf bilinmeyen",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "yok", "action": "approve"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf kötü eylem",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "f1", "action": "x"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf id yok",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"action": "approve"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf reviewer değil",
            path: "/api/steward/review/finding",
            query: "",
            body: r#"{"id": "f1", "action": "approve"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rf bozuk depo",
            path: "/api/steward/review/finding",
            query: "steward=rev",
            body: r#"{"id": "f1", "action": "approve"}"#,
            files: vec![("steward/stewards/rev/findings.json", "{bozuk")],
        },
        // review/bulk
        Sc {
            name: "rb verified",
            path: "/api/steward/review/bulk",
            query: "steward=rev",
            body: r#"{"action": "approve"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rb proje+önem",
            path: "/api/steward/review/bulk",
            query: "steward=rev",
            body: r#"{"action": "reject", "project": "p", "severities": ["high"]}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rb fids",
            path: "/api/steward/review/bulk",
            query: "steward=rev",
            body: r#"{"action": "approve", "fids": ["f1", "f3", "yok", 7]}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        Sc {
            name: "rb kötü eylem",
            path: "/api/steward/review/bulk",
            query: "steward=rev",
            body: r#"{"action": "x"}"#,
            files: vec![("steward/stewards/rev/findings.json", findings)],
        },
        // review/lesson
        Sc {
            name: "rl resend",
            path: "/api/steward/review/lesson",
            query: "steward=rev",
            body: r#"{"action": "resend", "id": "AAAAAAAAAAAA"}"#,
            files: vec![
                ("steward/state.json", lessons_state),
                ("steward/stewards/iso/state.json", lessons_state),
            ],
        },
        Sc {
            name: "rl kayıt yok",
            path: "/api/steward/review/lesson",
            query: "steward=rev",
            body: r#"{"action": "resend", "id": "dddddddddddd"}"#,
            files: vec![("steward/state.json", lessons_state)],
        },
        Sc {
            name: "rl kötü id",
            path: "/api/steward/review/lesson",
            query: "steward=rev",
            body: r#"{"action": "resend", "id": "kisa"}"#,
            files: vec![],
        },
        Sc {
            name: "rl kötü eylem",
            path: "/api/steward/review/lesson",
            query: "steward=rev",
            body: r#"{"action": "x", "id": "aaaaaaaaaaaa"}"#,
            files: vec![],
        },
        // panic
        Sc {
            name: "panic aç",
            path: "/api/steward/panic",
            query: "",
            body: r#"{"on": true, "reason": "deneme ç"}"#,
            files: vec![],
        },
        Sc {
            name: "panic kapa",
            path: "/api/steward/panic",
            query: "",
            body: r#"{"on": false}"#,
            files: vec![("steward/PANIC", "2027-01-01T00:00:00 x\n")],
        },
        Sc {
            name: "panic durum",
            path: "/api/steward/panic",
            query: "",
            body: "{}",
            files: vec![("steward/PANIC", "2027-01-01T00:00:00 x\n")],
        },
        Sc {
            name: "panic beyin",
            path: "/api/steward/panic",
            query: "",
            body: r#"{"on": true, "actor": "brain"}"#,
            files: vec![],
        },
    ]
}

fn fresh(b: Backend, sc: &Sc) -> Env {
    let e = env(b);
    e.write("settings.json", SETTINGS);
    for (rel, data) in &sc.files {
        e.write(rel, data);
    }
    e
}

/// Dosya anlık görüntüsü (`.lock` içeriksiz sayılır) + dual/db için `docs` satırları.
fn state_of(e: &Env, b: Backend) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = snapshot(&e.state)
        .into_iter()
        .filter(|(k, _)| !k.starts_with("claudeops.db"))
        // `.lock` içeriksiz; `diag.log` gerçek saat ve geçici dizin yolu taşır (yalnız varlığı karşılaştırılır)
        .map(|(k, d)| {
            if k.ends_with(".lock") || k == "diag.log" {
                (k, vec![])
            } else {
                (k, d)
            }
        })
        .collect();
    if b != Backend::Files {
        let c = rusqlite::Connection::open(e.state.join("claudeops.db")).unwrap();
        let mut st = c
            .prepare("SELECT name, body FROM docs ORDER BY name")
            .unwrap();
        let rows = st
            .query_map([], |r| {
                Ok((
                    format!("db:{}", r.get::<_, String>(0)?),
                    r.get::<_, String>(1)?.into_bytes(),
                ))
            })
            .unwrap();
        v.extend(rows.map(Result::unwrap));
    }
    v
}

fn python(e: &Env, b: Backend, sc: &Sc) -> String {
    let req = format!(
        "{{\"path\": {}, \"query\": {}, \"body\": {}}}",
        Json::from(sc.path).to_compact(),
        Json::from(sc.query).to_compact(),
        sc.body
    );
    let (ok, out, err) = e.py_try(mode(b), PY, &req, &[]);
    assert!(ok, "python hata:\n{err}");
    out.trim_end().to_string()
}

fn rust_side(e: &Env, b: Backend, sc: &Sc) -> Option<String> {
    let docs = StateDocs::isolated(e.dir(), Some(b), "");
    let body = Json::parse(sc.body).unwrap();
    handle(&docs, sc.path, sc.query, &body, &clock()).map(|v| pyjson::dumps(&v))
}

#[test]
fn every_d_path_has_scenarios() {
    let all = scenarios();
    for p in D_PATHS {
        // `service/add` D+ olarak ayrıldı (D_PATHS'te yok); her D yolunun en az bir senaryosu olmalı
        assert!(all.iter().any(|s| s.path == p), "senaryo yok: {p}");
    }
}

/// KIRMIZI: uygulama yok. C0+C3 sonrası `#[ignore]` kalkar.
#[test]
#[ignore = "C4: C0+C3 sonrası; Rust uygulaması yok (post::handle hep None)"]
fn d_class_parity_with_python() {
    for b in BACKENDS {
        for sc in scenarios() {
            let (pe, re) = (fresh(b, &sc), fresh(b, &sc));
            if PY_ONLY.contains(&sc.name) {
                let before = snapshot(&re.state);
                assert_eq!(
                    rust_side(&re, b, &sc),
                    None,
                    "{b:?} {}: Python'a bırakmalı",
                    sc.name
                );
                assert_eq!(snapshot(&re.state), before, "{b:?} {}: yazmamalı", sc.name);
                continue;
            }
            let py = python(&pe, b, &sc);
            let rs = rust_side(&re, b, &sc);
            assert_eq!(rs.as_deref(), Some(py.as_str()), "{b:?} {}: yanıt", sc.name);
            assert_eq!(
                state_of(&re, b),
                state_of(&pe, b),
                "{b:?} {}: yazılan belgeler",
                sc.name
            );
        }
    }
}

/// Python'a bırakma sözleşmesi: bilinmeyen kimlik `unknown steward` yanıtını Python verir (Rust `None`), hiçbir şey yazılmaz.
#[test]
fn unknown_steward_passes_without_writing() {
    let sc = Sc {
        name: "x",
        path: "/api/steward/loop-reset",
        query: "steward=yok",
        body: "{}",
        files: vec![],
    };
    let e = fresh(Backend::Files, &sc);
    let before = snapshot(&e.state);
    assert_eq!(rust_side(&e, Backend::Files, &sc), None);
    assert_eq!(snapshot(&e.state), before);
}

/// Vektörlerin Python tarafı sağlam: her senaryo hatasız koşar, sabit saatle belirlenimlidir (iki koşu aynı baytı yazar) ve
/// başarılı yazan senaryo `log.jsonl`a sabit damgalı satır ekler.
#[test]
fn python_side_is_deterministic() {
    for sc in scenarios() {
        let (a, b2) = (fresh(Backend::Files, &sc), fresh(Backend::Files, &sc));
        let (ra, rb) = (
            python(&a, Backend::Files, &sc),
            python(&b2, Backend::Files, &sc),
        );
        assert_eq!(ra, rb, "{}", sc.name);
        assert_eq!(
            state_of(&a, Backend::Files),
            state_of(&b2, Backend::Files),
            "{}",
            sc.name
        );
        assert!(ra.starts_with('{'), "{}: {ra}", sc.name);
    }
    let sc = &scenarios()[1]; // lr anahtar
    let e = fresh(Backend::Files, sc);
    python(&e, Backend::Files, sc);
    let log = std::fs::read_to_string(e.state.join("steward/log.jsonl")).unwrap();
    assert!(
        log.contains("\"ts\": \"2027-01-15T08:00:00\", \"event\": \"loop_guard_reset\""),
        "{log}"
    );
}
