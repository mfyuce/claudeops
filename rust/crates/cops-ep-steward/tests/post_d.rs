//! C4: D sınıfı 8 POST ucunun Rust eşi, gerçek `web_steward.http_post` ile aynı istek dizisinde BAYT BAYT parite (yanıt +
//! yazılan belgeler + günlük + dual/db satırları). `copsd`e henüz bağlı değil (C0+C3 sonrası).
//! Python ve Rust AYNI başlangıç belgeleriyle iki ayrı yalıtılmış dizinde koşar; saat/kimlik sabit (Python'da `time.time`,
//! `time.strftime`, `steward._new_id` yamalanır, Rust `post::Clock` alır).
mod common;
use common::*;
use cops_ep_state::pyjson;
use cops_ep_steward::post::{handle, handle_plus, Clock, D_PATHS, D_PLUS_PATHS};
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

/// D sınıfı 8 yol, 45 senaryo x 3 depo kipi: Rust yanıtı ve yazılan belgeler Python ile bayt bayt aynı.
#[test]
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

/// R2-05: toplu karar TEK yazımdır (yarıda kalan bulgu bulgu yazım, Rust'ın verdiği kararları günlüksüz bırakıyordu) ve
/// yazılan bütün kararlar günlükte geçer.
#[test]
fn review_bulk_is_one_write() {
    let findings = r#"{"f1": {"project": "p", "state": "verified"}, "f2": {"project": "p", "state": "verified"},
 "f3": {"project": "p", "state": "verified"}, "f4": {"project": "p", "state": "new"}}"#;
    let sc = Sc {
        name: "rb tek yazım",
        path: "/api/steward/review/bulk",
        query: "steward=rev",
        body: r#"{"action": "approve", "fids": ["f1", "f2", "f3", "f4", "f1"]}"#,
        files: vec![("steward/stewards/rev/findings.json", findings)],
    };
    let e = fresh(Backend::Db, &sc);
    let docs = StateDocs::isolated(e.dir(), Some(Backend::Db), "");
    let name = "steward/stewards/rev/findings";
    // satırı içe aktar (ilk okuma DB'ye yazar), sonra sürüm farkını ölç
    let path = e.state.join("steward/stewards/rev/findings.json");
    let _ = docs.read(name, &path);
    let before = docs.store().unwrap().doc_version(name).unwrap();
    assert_eq!(before, 1);
    let out = rust_side(&e, Backend::Db, &sc).unwrap();
    assert_eq!(
        out,
        r#"{"ok": true, "action": "approve", "done": ["f1", "f2", "f3"], "skipped": ["f4", "f1"]}"#
    );
    assert_eq!(docs.store().unwrap().doc_version(name).unwrap(), before + 1);
    let log = std::fs::read_to_string(e.state.join("steward/stewards/rev/log.jsonl")).unwrap();
    assert!(log.contains(r#""findings": ["f1", "f2", "f3"]"#), "{log}");
}

/// R2-05: yazım düşerse HİÇBİR karar yazılmamıştır (`None` = Python baştan işler).
#[test]
fn review_bulk_failed_write_leaves_nothing_decided() {
    use std::os::unix::fs::PermissionsExt;
    let findings = r#"{"f1": {"project": "p", "state": "verified"}, "f2": {"project": "p", "state": "verified"}}"#;
    let sc = Sc {
        name: "rb yazılamaz",
        path: "/api/steward/review/bulk",
        query: "steward=rev",
        body: r#"{"action": "approve"}"#,
        files: vec![
            ("steward/stewards/rev/findings.json", findings),
            ("steward/stewards/rev/.lock", ""),
        ],
    };
    let e = fresh(Backend::Files, &sc);
    let dir = e.state.join("steward/stewards/rev");
    let mode = |m: u32| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let out = rust_side(&e, Backend::Files, &sc);
    mode(0o700);
    assert_eq!(out, None);
    assert_eq!(
        std::fs::read_to_string(dir.join("findings.json")).unwrap(),
        findings
    );
}

/// R2-03: gövde sınırı Python'un `MAX_JSON_BODY_BYTES`ı; 100 KB'lık istek vekilde 413 olmaz, uçta işlenir.
#[test]
fn hook_accepts_bodies_python_accepts() {
    use cops_auth::authz::RequestView;
    use cops_ep_steward::posthook::StewardPostHook;
    use cops_proxy::gate::{RouteHook, RouteRequest, WakeSink};
    use std::sync::Arc;
    struct NoWake;
    impl WakeSink for NoWake {
        fn wake(&self) {}
    }
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    let docs = Arc::new(StateDocs::isolated(e.dir(), Some(Backend::Files), ""));
    let hook = StewardPostHook::new(docs, Arc::new(NoWake), false, None);
    let view = RequestView {
        method: "POST".into(),
        path: "/api/steward/idea".into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: "127.0.0.1".parse().unwrap(),
        peer_loopback: true,
    };
    let body = format!(r#"{{"text": "{}"}}"#, "x".repeat(100_000));
    let limit = hook.route(&view).unwrap();
    assert_eq!(limit, 2 * 1024 * 1024);
    assert!(body.len() < limit);
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let resp = rt
        .block_on(hook.handle_or_pass_body(RouteRequest {
            view,
            body: Ok(body.into()),
            https: false,
        }))
        .expect("Rust cevaplamalı");
    assert_eq!(resp.status, 200);
    assert!(String::from_utf8_lossy(&resp.body).starts_with(r#"{"ok": true"#));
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

// ── D+ (saf kısım): skip ────────────────────────────────────────────────────────────────────────────────────────────────

const PY_PLUS: &str = "import time
from urllib.parse import parse_qs
from claudeops import steward as sw
from claudeops.commands import web_steward as ws
time.time = lambda: 1800000000.0
_real = time.strftime
time.strftime = lambda fmt, t=None: _real(fmt, time.gmtime(1800000000))
sw._new_id = lambda p: p + '20270115_080000_abcd'
req = json.loads(sys.stdin.read())
alias = req['alias']
ws._resolved_local_name = lambda n, sid='default': alias.get(n, n)
print(json.dumps(ws.http_post(req['path'], req['body'], parse_qs(req['query']))))";

/// `(senaryo, takma ad eşlemesi)`; takma ad == ad olan senaryolar bayt bayt, farklı olanlar sözlük anlamıyla karşılaştırılır
/// (Python anahtar sırasını küme belirler).
type Alias = Vec<(&'static str, &'static str)>;

fn plus_scenarios() -> Vec<(Sc, Alias, bool)> {
    let sig = r#"{"last_directive_at": {"eski": 5.0}, "tour_sig": {"a": "imza1", "b": "", "c": {"x": 1}}, "x": 1}"#;
    let mk = |name: &'static str, query: &'static str, body: &'static str, st: &'static str| Sc {
        name,
        path: "/api/steward/skip",
        query,
        body,
        files: if st.is_empty() {
            vec![]
        } else {
            vec![("steward/state.json", st)]
        },
    };
    vec![
        (
            mk("sk imzasız", "", r#"{"name": "z", "reason": "neden"}"#, sig),
            vec![],
            true,
        ),
        (mk("sk imzalı", "", r#"{"name": "a"}"#, sig), vec![], true),
        (
            mk("sk imza boş", "", r#"{"name": "b", "reason": "r"}"#, sig),
            vec![],
            true,
        ),
        (
            mk("sk imza sözlük", "", r#"{"name": " c "}"#, sig),
            vec![],
            true,
        ),
        (mk("sk durum yok", "", r#"{"name": "n"}"#, ""), vec![], true),
        (mk("sk ad yok", "", "{}", sig), vec![], true),
        (
            mk(
                "sk kimlik gövde",
                "",
                r#"{"name": "n", "steward": "iso"}"#,
                sig,
            ),
            vec![],
            true,
        ),
        (
            mk("sk kimlik sorgu", "steward=iso", r#"{"name": "n"}"#, sig),
            vec![],
            true,
        ),
        (
            mk("sk takma", "", r#"{"name": "a"}"#, sig),
            vec![("a", "a20270101")],
            false,
        ),
        (
            mk(
                "sk bozuk lda",
                "",
                r#"{"name": "n"}"#,
                r#"{"last_directive_at": [1]}"#,
            ),
            vec![],
            true,
        ),
        (
            mk(
                "sk bozuk imza",
                "",
                r#"{"name": "n"}"#,
                r#"{"tour_sig": ["x"]}"#,
            ),
            vec![],
            true,
        ),
        (
            mk(
                "sk bozuk seen",
                "",
                r#"{"name": "a"}"#,
                r#"{"tour_sig": {"a": "s"}, "skip_seen": 3}"#,
            ),
            vec![],
            true,
        ),
        (
            mk("sk beyin", "", r#"{"name": "a", "actor": "brain"}"#, sig),
            vec![],
            true,
        ),
    ]
}

/// Python'un `TypeError`/`AttributeError` verdiği (500) ve Rust'ın BİLEREK Python'a bıraktığı senaryolar.
const PLUS_PY_ONLY: [&str; 3] = ["sk bozuk lda", "sk bozuk imza", "sk bozuk seen"];

fn python_plus(e: &Env, b: Backend, sc: &Sc, alias: &[(&str, &str)]) -> String {
    let al = Json::Object(
        alias
            .iter()
            .map(|(k, v)| (k.to_string(), Json::from(*v)))
            .collect(),
    );
    let req = format!(
        "{{\"path\": {}, \"query\": {}, \"body\": {}, \"alias\": {}}}",
        Json::from(sc.path).to_compact(),
        Json::from(sc.query).to_compact(),
        sc.body,
        al.to_compact()
    );
    let (ok, out, err) = e.py_try(mode(b), PY_PLUS, &req, &[]);
    assert!(ok, "python hata:\n{err}");
    out.trim_end().to_string()
}

fn rust_plus(e: &Env, b: Backend, sc: &Sc, alias: &[(&str, &str)]) -> Option<String> {
    let docs = StateDocs::isolated(e.dir(), Some(b), "");
    let body = Json::parse(sc.body).unwrap();
    let al: Vec<(String, String)> = alias
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let resolve = move |_sid: &str, n: &str| {
        Some(
            al.iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| n.to_string()),
        )
    };
    handle_plus(&docs, sc.path, sc.query, &body, &clock(), &resolve).map(|v| pyjson::dumps(&v))
}

#[test]
fn d_plus_skip_parity_with_python() {
    assert!(D_PLUS_PATHS.contains(&"/api/steward/skip"));
    for b in BACKENDS {
        for (sc, alias, exact) in plus_scenarios() {
            let (pe, re) = (fresh(b, &sc), fresh(b, &sc));
            if PLUS_PY_ONLY.contains(&sc.name) {
                // kilit dosyası (`.lock`) oluşabilir (içeriksiz); belgeler değişmemeli
                let strip = |mut m: std::collections::BTreeMap<String, Vec<u8>>| {
                    m.retain(|k, _| {
                        !k.ends_with(".lock") && k != "diag.log" && !k.starts_with("claudeops.db")
                    });
                    m
                };
                let before = strip(snapshot(&re.state).into_iter().collect());
                let rows_before = state_of(&re, b);
                assert_eq!(rust_plus(&re, b, &sc, &alias), None, "{b:?} {}", sc.name);
                let after = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(after, before, "{b:?} {}: yazmamalı", sc.name);
                let nolock = |v: Vec<(String, Vec<u8>)>| -> Vec<(String, Vec<u8>)> {
                    v.into_iter()
                        .filter(|(k, _)| {
                            !k.ends_with(".lock") && k != "diag.log" && !k.starts_with("db:")
                        })
                        .collect()
                };
                assert_eq!(
                    nolock(state_of(&re, b)),
                    nolock(rows_before),
                    "{b:?} {}: satırlar",
                    sc.name
                );
                continue;
            }
            let py = python_plus(&pe, b, &sc, &alias);
            let rs = rust_plus(&re, b, &sc, &alias);
            assert_eq!(rs.as_deref(), Some(py.as_str()), "{b:?} {}: yanıt", sc.name);
            if exact {
                assert_eq!(
                    state_of(&re, b),
                    state_of(&pe, b),
                    "{b:?} {}: belgeler",
                    sc.name
                );
            } else {
                let read = |e: &Env| {
                    Json::parse(
                        &std::fs::read_to_string(e.state.join("steward/state.json")).unwrap(),
                    )
                    .unwrap()
                };
                if b == Backend::Files {
                    assert_eq!(read(&re), read(&pe), "{b:?} {}: durum", sc.name);
                }
            }
        }
    }
}

#[test]
fn d_plus_ignores_other_paths() {
    let sc = &plus_scenarios()[0].0;
    let e = fresh(Backend::Files, sc);
    let docs = StateDocs::isolated(e.dir(), Some(Backend::Files), "");
    let r = |_: &str, n: &str| Some(n.to_string());
    for p in D_PATHS {
        assert_eq!(
            handle_plus(&docs, p, "", &Json::parse("{}").unwrap(), &clock(), &r),
            None
        );
    }
}

// ── D+ (saf kısım): service/add ─────────────────────────────────────────────────────────────────────────────────────────

/// Rust'ın BİLEREK Python'a bıraktığı senaryolar (URL kalıbı dışı, göreli/özel token yolu): Python karar verir.
const SVC_PY_ONLY: [&str; 8] = [
    "sa ftp",
    "sa kullanici bilgisi",
    "sa sorgu",
    "sa ipv6",
    "sa sema yok",
    "sa goreli token",
    "sa cift egik",
    "sa ~kullanici",
];

fn svc_scenarios(tok: &str) -> Vec<(Sc, bool)> {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let (t600, t644) = (format!("{tok}/tok600"), format!("{tok}/tok644"));
    let body = |name: &str, extra: &str| -> &'static str {
        leak(format!(
            r#"{{"name": {}, "url": "http://127.0.0.1:8080/", "token_file": {}{extra}}}"#,
            Json::from(name).to_compact(),
            Json::from(t600.as_str()).to_compact()
        ))
    };
    let raw = |s: String| -> &'static str { leak(s) };
    let tj = |p: &str| Json::from(p).to_compact();
    let svcs = r#"{"var": {"url": "http://x", "match": "prefix"}, "Bad": {"a": 1}, "kısa": {}, "ex": {"match": "exact"}, "num": 5}"#;
    let projects = r#"{"oiso": {"phase": "planned"}, "bad name": {}, "notdict": 3, "ortak": {}}"#;
    let iso = r#"{"ortak": {}, "isoproj": {}}"#;
    let mk =
        |name: &'static str, body: &'static str, files: Vec<(&'static str, &'static str)>| Sc {
            name,
            path: "/api/steward/service/add",
            query: "",
            body,
            files,
        };
    let full = || {
        vec![
            ("steward/services.json", svcs),
            ("steward/projects.json", projects),
            ("steward/stewards/iso/projects.json", iso),
            ("steward/stewards/rev/projects.json", r#"{"revproj": {}}"#),
        ]
    };
    vec![
        (mk("sa temel", body("varaka", ""), vec![]), false),
        (
            mk(
                "sa mevcut kayitlar",
                body("yeni", r#", "label": "Etiket", "match": "exact""#),
                full(),
            ),
            false,
        ),
        (
            mk(
                "sa izinli token",
                raw(format!(
                    r#"{{"name": "svc", "url": "https://h.example:8443/api/v1//", "token_file": {}}}"#,
                    tj(&t644)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa buyuk harf sema",
                raw(format!(
                    r#"{{"name": " svc ", "url": " HTTPS://Host:80 ", "token_file": {}, "label": "L"}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa yol normallesir",
                raw(format!(
                    r#"{{"name": "svc", "url": "https://h/p", "token_file": {}}}"#,
                    tj(&format!("{tok}/alt/../tok600"))
                )),
                vec![],
            ),
            false,
        ),
        (mk("sa gecersiz ad", body("Bad", ""), vec![]), false),
        (mk("sa cift tire", body("a--b", ""), vec![]), false),
        (
            mk(
                "sa sayi ad",
                raw(format!(
                    r#"{{"name": 5, "url": "https://h", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa ad yok",
                raw(format!(
                    r#"{{"url": "https://h", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk("sa kotu match", body("svc", r#", "match": "x""#), vec![]),
            false,
        ),
        (
            mk(
                "sa token yok",
                raw(format!(
                    r#"{{"name": "svc", "url": "https://h", "token_file": {}}}"#,
                    tj(&format!("{tok}/yok"))
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa token bos",
                raw(r#"{"name": "svc", "url": "http://h"}"#.into()),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa token dizin",
                raw(format!(
                    r#"{{"name": "svc", "url": "https://h", "token_file": {}}}"#,
                    tj(tok)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa ev dizini",
                raw(r#"{"name": "svc", "url": "https://h", "token_file": "~/__yok__/t"}"#.into()),
                vec![],
            ),
            false,
        ),
        (mk("sa zaten kayitli", body("var", ""), full()), false),
        (mk("sa beyin adi", body("degnekci", ""), vec![]), false),
        (mk("sa beyin oneki", body("deg", ""), vec![]), false),
        (
            mk("sa beyin uzantisi", body("degnekci_iso", ""), full()),
            false,
        ),
        (mk("sa servis oneki", body("varaka", ""), full()), false),
        (mk("sa servis exact bos", body("exakt", ""), full()), false),
        (
            mk("sa exact servis kapsam disi", body("exx", ""), full()),
            false,
        ),
        (mk("sa proje cakisma", body("oiso", ""), full()), false),
        (mk("sa proje onek", body("oi", ""), full()), false),
        (
            mk(
                "sa proje onek exact",
                body("oi", r#", "match": "exact""#),
                full(),
            ),
            false,
        ),
        (mk("sa ortak proje", body("ortak", ""), full()), false),
        (mk("sa ortak onek", body("ort", ""), full()), false),
        (
            mk("sa reviewer projesi sayilmaz", body("revproj", ""), full()),
            false,
        ),
        (
            mk("sa beyin", body("svc", r#", "actor": "brain""#), vec![]),
            false,
        ),
        (
            mk(
                "sa services liste",
                body("svc", ""),
                vec![("steward/services.json", "[1]")],
            ),
            false,
        ),
        (
            mk(
                "sa uzak http",
                raw(format!(
                    r#"{{"name": "svc", "url": " HTTP://Host:80 ", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa genel ip http",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://8.8.8.8/p", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa ozel ag http",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://10.1.2.3:8080/", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa ozel ag 172",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://172.31.0.1", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa 172 disi http",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://172.32.0.1", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa ozel ag 192",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://192.168.1.5", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa localhost http",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://LocalHost:9/a/", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa loopback aralik",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://127.9.9.9", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa bas sifir ip",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://010.0.0.1", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            false,
        ),
        (
            mk(
                "sa ftp",
                raw(format!(
                    r#"{{"name": "svc", "url": "ftp://h", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            true,
        ),
        (
            mk(
                "sa kullanici bilgisi",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://u:p@h", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            true,
        ),
        (
            mk(
                "sa sorgu",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://h?q=1", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            true,
        ),
        (
            mk(
                "sa ipv6",
                raw(format!(
                    r#"{{"name": "svc", "url": "http://[::1]:80", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            true,
        ),
        (
            mk(
                "sa sema yok",
                raw(format!(
                    r#"{{"name": "svc", "url": "host:80", "token_file": {}}}"#,
                    tj(&t600)
                )),
                vec![],
            ),
            true,
        ),
        (
            mk(
                "sa goreli token",
                raw(r#"{"name": "svc", "url": "https://h", "token_file": "tok"}"#.into()),
                vec![],
            ),
            true,
        ),
        (
            mk(
                "sa cift egik",
                raw(
                    r#"{"name": "svc", "url": "https://h", "token_file": "//etc/hostname"}"#.into(),
                ),
                vec![],
            ),
            true,
        ),
        (
            mk(
                "sa ~kullanici",
                raw(r#"{"name": "svc", "url": "https://h", "token_file": "~root/x"}"#.into()),
                vec![],
            ),
            true,
        ),
    ]
}

/// Üç kipte, gerçek `http_post` ile bayt bayt: yanıt, services.json, günlük, dual/db satırları.
#[test]
fn d_plus_service_add_parity_with_python() {
    use std::os::unix::fs::PermissionsExt;
    let tok = std::env::temp_dir().join(format!("svcadd-parity-{}", std::process::id()));
    std::fs::create_dir_all(&tok).unwrap();
    for (n, m) in [("tok600", 0o600), ("tok644", 0o644)] {
        std::fs::write(tok.join(n), "x").unwrap();
        std::fs::set_permissions(tok.join(n), std::fs::Permissions::from_mode(m)).unwrap();
    }
    let tok_s = tok.to_string_lossy().into_owned();
    for b in BACKENDS {
        for (sc, py_only) in svc_scenarios(&tok_s) {
            let (pe, re) = (fresh(b, &sc), fresh(b, &sc));
            if py_only {
                assert!(
                    PY_ONLY_CHECK.contains(&sc.name) || SVC_PY_ONLY.contains(&sc.name),
                    "{}",
                    sc.name
                );
                let strip = |mut m: std::collections::BTreeMap<String, Vec<u8>>| {
                    m.retain(|k, _| {
                        !k.ends_with(".lock") && k != "diag.log" && !k.starts_with("claudeops.db")
                    });
                    m
                };
                let before = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(rust_plus(&re, b, &sc, &[]), None, "{b:?} {}", sc.name);
                let after = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(after, before, "{b:?} {}: yazmamalı", sc.name);
                continue;
            }
            let py = python_plus(&pe, b, &sc, &[]);
            let rs = rust_plus(&re, b, &sc, &[]);
            assert_eq!(rs.as_deref(), Some(py.as_str()), "{b:?} {}: yanıt", sc.name);
            assert_eq!(
                state_of(&re, b),
                state_of(&pe, b),
                "{b:?} {}: belgeler",
                sc.name
            );
        }
    }
    std::fs::remove_dir_all(&tok).unwrap();
}

const PY_ONLY_CHECK: [&str; 0] = [];

// ── D+: review/pool (add | enable | focus | unfocus) ────────────────────────────────────────────────────────────────────

/// `disable|remove|only` çalışan işi iptal eder (`cancel_all`, Python `_JOBS`): koşucu Rust'a geçene kadar Python'da. Bozuk havuz,
/// uzak proje ve sahipsiz `add` (`project_cwd` çözücüsü) de Python'a.
const POOL_PY_ONLY: [&str; 9] = [
    "rp disable",
    "rp remove",
    "rp only",
    "rp bozuk havuz",
    "rp bozuk projects",
    "rp uzak add",
    "rp uzak enable",
    "rp sahipsiz add",
    "rp havuz dizisi",
];

fn pool_scenarios() -> Vec<Sc> {
    let projects = r#"{"oiso": {}, "cli": {}, "rem": {"host": "node_b"}}"#;
    let pool = r#"{"projects": {"oiso": {"enabled": true, "source": "auto", "added_at": 5.0, "focus": true}, "cli": {"enabled": false, "removed_at": 7.0, "source": "manual"}, "kapali": {"enabled": false}, "num": 3}, "extra": 1}"#;
    let mk = |name: &'static str, query: &'static str, body: &'static str, pool: &'static str| {
        let mut files = vec![
            ("steward/projects.json", projects),
            ("steward/stewards/rev/projects.json", r#"{"revx": {}}"#),
        ];
        if !pool.is_empty() {
            files.push(("steward/stewards/rev/review_pool.json", pool));
        }
        Sc {
            name,
            path: "/api/steward/review/pool",
            query,
            body,
            files,
        }
    };
    let q = "steward=rev";
    vec![
        mk(
            "rp add yeni",
            q,
            r#"{"action": "add", "project": "cli"}"#,
            "",
        ),
        mk(
            "rp add mevcut",
            q,
            r#"{"action": "add", "project": "cli"}"#,
            pool,
        ),
        mk(
            "rp add pasif",
            q,
            r#"{"action": "add", "project": "oiso"}"#,
            pool,
        ),
        mk(
            "rp enable",
            q,
            r#"{"action": "enable", "project": "cli"}"#,
            pool,
        ),
        mk(
            "rp enable yok",
            q,
            r#"{"action": "enable", "project": "yok"}"#,
            pool,
        ),
        mk(
            "rp enable havuzda yok",
            q,
            r#"{"action": "enable", "project": "oiso"}"#,
            "",
        ),
        mk(
            "rp focus",
            q,
            r#"{"action": "focus", "project": "kapali"}"#,
            pool,
        ),
        mk(
            "rp focus acik",
            q,
            r#"{"action": "focus", "project": "oiso"}"#,
            pool,
        ),
        mk(
            "rp focus yok",
            q,
            r#"{"action": "focus", "project": "yok"}"#,
            pool,
        ),
        mk(
            "rp unfocus",
            q,
            r#"{"action": "unfocus", "project": "oiso"}"#,
            pool,
        ),
        mk(
            "rp unfocus yok",
            q,
            r#"{"action": "unfocus", "project": "yok"}"#,
            pool,
        ),
        mk(
            "rp gecersiz ad",
            q,
            r#"{"action": "add", "project": "Bad Name"}"#,
            pool,
        ),
        mk("rp ad bos", q, r#"{"action": "add"}"#, pool),
        mk(
            "rp gecersiz eylem",
            q,
            r#"{"action": "sil", "project": "oiso"}"#,
            pool,
        ),
        mk(
            "rp kirpilir",
            q,
            r#"{"action": "enable", "project": " cli "}"#,
            pool,
        ),
        mk(
            "rp beyin",
            q,
            r#"{"action": "add", "project": "cli", "actor": "brain"}"#,
            pool,
        ),
        mk(
            "rp reviewer degil",
            "steward=iso",
            r#"{"action": "add", "project": "cli"}"#,
            pool,
        ),
        mk(
            "rp default",
            "",
            r#"{"action": "add", "project": "cli"}"#,
            pool,
        ),
        mk(
            "rp disable",
            q,
            r#"{"action": "disable", "project": "oiso"}"#,
            pool,
        ),
        mk(
            "rp remove",
            q,
            r#"{"action": "remove", "project": "oiso"}"#,
            pool,
        ),
        mk(
            "rp only",
            q,
            r#"{"action": "only", "project": "oiso"}"#,
            pool,
        ),
        mk(
            "rp bozuk havuz",
            q,
            r#"{"action": "add", "project": "cli"}"#,
            "[1]",
        ),
        mk(
            "rp bozuk projects",
            q,
            r#"{"action": "add", "project": "cli"}"#,
            r#"{"projects": 3}"#,
        ),
        mk(
            "rp uzak add",
            q,
            r#"{"action": "add", "project": "rem"}"#,
            pool,
        ),
        mk(
            "rp uzak enable",
            q,
            r#"{"action": "enable", "project": "rem"}"#,
            pool,
        ),
        mk(
            "rp sahipsiz add",
            q,
            r#"{"action": "add", "project": "baskasi"}"#,
            pool,
        ),
        mk(
            "rp havuz dizisi",
            q,
            r#"{"action": "enable", "project": "num"}"#,
            pool,
        ),
    ]
}

#[test]
fn d_plus_review_pool_parity_with_python() {
    for b in BACKENDS {
        for sc in pool_scenarios() {
            let (pe, re) = (fresh_pool(b, &sc), fresh_pool(b, &sc));
            if POOL_PY_ONLY.contains(&sc.name) {
                let strip = |mut m: std::collections::BTreeMap<String, Vec<u8>>| {
                    m.retain(|k, _| {
                        !k.ends_with(".lock") && k != "diag.log" && !k.starts_with("claudeops.db")
                    });
                    m
                };
                let before = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(rust_plus(&re, b, &sc, &[]), None, "{b:?} {}", sc.name);
                let after = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(after, before, "{b:?} {}: yazmamalı", sc.name);
                continue;
            }
            let py = python_plus(&pe, b, &sc, &[]);
            let rs = rust_plus(&re, b, &sc, &[]);
            assert_eq!(rs.as_deref(), Some(py.as_str()), "{b:?} {}: yanıt", sc.name);
            assert_eq!(
                state_of(&re, b),
                state_of(&pe, b),
                "{b:?} {}: belgeler",
                sc.name
            );
        }
    }
}

fn fresh_pool(b: Backend, sc: &Sc) -> Env {
    let e = env(b);
    e.write(
        "settings.json",
        r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#,
    );
    for (rel, data) in &sc.files {
        e.write(rel, data);
    }
    e
}

// ── D+: review/where ────────────────────────────────────────────────────────────────────────────────────────────────────

/// Rust'ın BİLEREK Python'a bıraktığı senaryolar (yazım yok): bilinmeyen kimlik, bozuk belge, yeniden yazımda Python'un farklı
/// çevireceği alan türleri.
const WHERE_PY_ONLY: [&str; 4] = [
    "rw bilinmeyen kimlik",
    "rw bozuk json",
    "rw faz dizi",
    "rw host sayi",
];

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn where_scenarios(git: &str, plain: &str, gitfile: &str) -> Vec<Sc> {
    let rem2 = format!(
        r#""rem2": {{"host": "node_b", "local_path": "{git}", "phase": "bogus", "extra": [1, {{"a": 2}}], "only_task": "on", "priority": "2", "goal": "g", "updated_at": 5, "review_where": "remote"}}"#
    );
    let projects = leak(format!(
        r#"{{"oiso": {{}}, "rem": {{"host": "node_b", "phase": "paused", "notes": "n"}}, {rem2}, "rem3": {{"host": "local", "local_path": null}}, "rem4": {{"host": " node_b ", "only_task": 1, "phase": "done"}}, "dup": {{"host": "node_b"}}, "junk": 5, "Bad Name": {{}}}}"#
    ));
    let iso_projects = r#"{"isorem": {"host": "node_b", "visits": 4}, "dup": {"host": "node_b"}}"#;
    let mk = |name: &'static str, query: &'static str, body: String| Sc {
        name,
        path: "/api/steward/review/where",
        query,
        body: leak(body),
        files: vec![
            ("steward/projects.json", projects),
            ("steward/stewards/iso/projects.json", iso_projects),
            (
                "steward/stewards/rev/projects.json",
                r#"{"revx": {"host": "node_b"}}"#,
            ),
        ],
    };
    let b = |project: &str, where_: &str, lp: Option<&str>| {
        let mut m = format!(
            r#"{{"project": {}, "where": {}"#,
            Json::from(project).to_compact(),
            Json::from(where_).to_compact()
        );
        if let Some(l) = lp {
            m += &format!(r#", "local_path": {}"#, Json::from(l).to_compact());
        }
        m + "}"
    };
    let mut v = vec![
        mk("rw where geçersiz", "", b("rem", "x", None)),
        mk("rw where boş", "", b("rem", "", None)),
        mk(
            "rw where sayı",
            "",
            r#"{"project": "rem", "where": 5}"#.into(),
        ),
        mk("rw proje yok", "", b("yok", "ask", None)),
        mk("rw proje boş", "", b("", "ask", None)),
        mk("rw yerel proje", "", b("oiso", "ask", None)),
        mk("rw reviewer projesi", "", b("revx", "ask", None)),
        mk("rw çakışan ad", "", b("dup", "off", None)),
        mk("rw ask", "", b("rem", "ask", None)),
        mk("rw remote", "", b("rem", "remote", None)),
        mk("rw off boşluklu", "", b(" rem ", " off ", None)),
        mk("rw local yolsuz", "", b("rem", "local", None)),
        mk("rw local göreli", "", b("rem", "local", Some("repo"))),
        mk(
            "rw local yok",
            "",
            b("rem", "local", Some("/nonexistent/zz")),
        ),
        mk("rw local git değil", "", b("rem", "local", Some(plain))),
        mk("rw local git", "", b("rem", "local", Some(git))),
        mk(
            "rw local git boşluklu",
            "",
            b("rem", "local", Some(&format!("  {git}  "))),
        ),
        mk(
            "rw local git eğik çizgi",
            "",
            b("rem", "local", Some(&format!("{git}/"))),
        ),
        mk("rw local .git dosya", "", b("rem", "local", Some(gitfile))),
        mk("rw local kayıtlı", "", b("rem2", "local", None)),
        mk("rw local boşluk girdi", "", b("rem2", "local", Some("  "))),
        mk(
            "rw local sayı yol",
            "",
            r#"{"project": "rem", "where": "local", "local_path": 5}"#.into(),
        ),
        mk(
            "rw ask kayıtlı kayıt normalleşir",
            "",
            b("rem2", "ask", None),
        ),
        mk("rw ask null yol", "", b("rem3", "ask", None)),
        mk("rw host boşluklu proje", "", b("rem4", "off", None)),
        mk(
            "rw iso projesi varsayılandan",
            "",
            b("isorem", "remote", None),
        ),
        mk(
            "rw iso projesi iso sorgusu",
            "steward=iso",
            b("isorem", "off", None),
        ),
        mk(
            "rw uzak proje reviewer sorgusu",
            "steward=rev",
            b("rem", "ask", None),
        ),
        mk(
            "rw brain",
            "",
            r#"{"project": "rem", "where": "ask", "actor": "brain"}"#.into(),
        ),
        mk("rw gövdesiz", "", "{}".into()),
        mk(
            "rw bilinmeyen kimlik",
            "steward=nope",
            b("rem", "ask", None),
        ),
    ];
    let mut bad = |name: &'static str, projects: &'static str| {
        v.push(Sc {
            name,
            path: "/api/steward/review/where",
            query: "",
            body: leak(b("rem", "ask", None)),
            files: vec![("steward/projects.json", projects)],
        });
    };
    bad("rw bozuk json", "{bad");
    bad(
        "rw faz dizi",
        r#"{"rem": {"host": "node_b", "phase": [1]}}"#,
    );
    bad("rw host sayi", r#"{"rem": {"host": 5}}"#);
    v
}

fn fresh_where(b: Backend, sc: &Sc) -> Env {
    let e = env(b);
    e.write(
        "settings.json",
        r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#,
    );
    for (rel, data) in &sc.files {
        e.write(rel, data);
    }
    e
}

#[test]
fn d_plus_review_where_parity_with_python() {
    assert!(D_PLUS_PATHS.contains(&"/api/steward/review/where"));
    let tmp = std::env::temp_dir().join(format!("rw-parity-{}", std::process::id()));
    let (git, plain, gitfile) = (tmp.join("g"), tmp.join("p"), tmp.join("f"));
    std::fs::create_dir_all(git.join(".git")).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::create_dir_all(&gitfile).unwrap();
    std::fs::write(gitfile.join(".git"), "gitdir: x").unwrap();
    let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let scs = where_scenarios(&s(&git), &s(&plain), &s(&gitfile));
    assert!(scs.len() >= 25);
    for bk in BACKENDS {
        for sc in &scs {
            let (pe, re) = (fresh_where(bk, sc), fresh_where(bk, sc));
            if WHERE_PY_ONLY.contains(&sc.name) {
                let strip = |mut m: std::collections::BTreeMap<String, Vec<u8>>| {
                    m.retain(|k, _| {
                        !k.ends_with(".lock") && k != "diag.log" && !k.starts_with("claudeops.db")
                    });
                    m
                };
                let before = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(rust_plus(&re, bk, sc, &[]), None, "{bk:?} {}", sc.name);
                let after = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(after, before, "{bk:?} {}: yazmamalı", sc.name);
                continue;
            }
            let py = python_plus(&pe, bk, sc, &[]);
            let rs = rust_plus(&re, bk, sc, &[]);
            assert_eq!(
                rs.as_deref(),
                Some(py.as_str()),
                "{bk:?} {}: yanıt",
                sc.name
            );
            assert_eq!(
                state_of(&re, bk),
                state_of(&pe, bk),
                "{bk:?} {}: belgeler",
                sc.name
            );
        }
    }
    std::fs::remove_dir_all(&tmp).unwrap();
}

// ── D+: note, project/remove ────────────────────────────────────────────────────────────────────────────────────────────

/// Python'un istisna verdiği (`ReviewerRefused`/`OwnedElsewhere`/`ValueError` 500) ya da Rust'ın BİLEREK bıraktığı senaryolar.
const NR_PY_ONLY: [&str; 6] = [
    "nt reviewer sahip",
    "nt çakışan ad",
    "nt bilinmeyen kimlik",
    "nt bozuk json",
    "rm bilinmeyen kimlik",
    "rm bozuk json",
];

fn nr_scenarios() -> Vec<Sc> {
    let projects = r#"{"alpha": {"phase": "paused", "notes": "eski", "host": "local", "only_task": "on", "extra": [1], "priority": "2", "updated_at": 5}, "beta-x": {"host": " node_b ", "visits": 3}, "dup": {}, "junk": 5, "Bad Name": {}, "gamma": {"phase": "bogus"}}"#;
    let iso = r#"{"isop": {"goal": "g"}, "dup": {"phase": "done"}}"#;
    let long = "x".repeat(4100);
    let uni = "ğüşiöçİ ".repeat(700);
    let mk = |name: &'static str, path: &'static str, query: &'static str, body: String| Sc {
        name,
        path,
        query,
        body: leak(body),
        files: vec![
            ("steward/projects.json", projects),
            ("steward/stewards/iso/projects.json", iso),
            (
                "steward/stewards/rev/projects.json",
                r#"{"revp": {"host": "node_b"}}"#,
            ),
        ],
    };
    let n = |name: &'static str, query: &'static str, body: &str| {
        mk(name, "/api/steward/note", query, body.to_string())
    };
    let r = |name: &'static str, query: &'static str, body: &str| {
        mk(name, "/api/steward/project/remove", query, body.to_string())
    };
    let mut v = vec![
        n(
            "nt tipik",
            "",
            r#"{"project": "alpha", "text": "yeni not"}"#,
        ),
        n(
            "nt name alanı",
            "",
            r#"{"name": "alpha", "text": "yeni not"}"#,
        ),
        n(
            "nt project öncelikli",
            "",
            r#"{"project": "beta-x", "name": "alpha", "text": "a"}"#,
        ),
        n(
            "nt project boş name",
            "",
            r#"{"project": "", "name": "alpha", "text": "a"}"#,
        ),
        n(
            "nt boşluklu",
            "",
            r#"{"project": " alpha ", "text": "  boşluk\n "}"#,
        ),
        n("nt metin yok", "", r#"{"project": "alpha"}"#),
        n("nt metin boş", "", r#"{"project": "alpha", "text": ""}"#),
        n(
            "nt metin boşluk",
            "",
            r#"{"project": "alpha", "text": " \t\n "}"#,
        ),
        n("nt ad geçersiz", "", r#"{"project": "Alpha", "text": "a"}"#),
        n("nt ad rakam", "", r#"{"project": 5, "text": "a"}"#),
        n("nt ad boş", "", r#"{"text": "a"}"#),
        n(
            "nt ad uzun",
            "",
            &format!(r#"{{"project": "{}", "text": "a"}}"#, "a".repeat(49)),
        ),
        n(
            "nt bilinmeyen proje",
            "",
            r#"{"project": "yok", "text": "a"}"#,
        ),
        n(
            "nt kirli ad kaydı",
            "",
            r#"{"project": "junk", "text": "a"}"#,
        ),
        n(
            "nt geçersiz ad kaydı",
            "",
            r#"{"project": "Bad Name", "text": "a"}"#,
        ),
        n("nt faz düzelir", "", r#"{"project": "gamma", "text": "a"}"#),
        n(
            "nt host düzelir",
            "",
            r#"{"project": "beta-x", "text": "a"}"#,
        ),
        n(
            "nt uzun not",
            "",
            &format!(r#"{{"project": "alpha", "text": "{long}"}}"#),
        ),
        n(
            "nt unicode",
            "",
            &format!(r#"{{"project": "alpha", "text": "{uni}"}}"#),
        ),
        n(
            "nt unicode kısa",
            "",
            r#"{"project": "alpha", "text": "ğ  x "}"#,
        ),
        n(
            "nt emoji",
            "",
            r#"{"project": "alpha", "text": "😀 tamam"}"#,
        ),
        n("nt sayı metin", "", r#"{"project": "alpha", "text": 42}"#),
        n(
            "nt liste metin",
            "",
            r#"{"project": "alpha", "text": [1, "a"]}"#,
        ),
        n("nt bool metin", "", r#"{"project": "alpha", "text": true}"#),
        n(
            "nt false metin",
            "",
            r#"{"project": "alpha", "text": false}"#,
        ),
        n(
            "nt iso projesi iso",
            "steward=iso",
            r#"{"project": "isop", "text": "n"}"#,
        ),
        n(
            "nt iso projesi iso gövde",
            "",
            r#"{"project": "isop", "text": "n", "steward": "iso"}"#,
        ),
        n(
            "nt iso projesi varsayılandan",
            "",
            r#"{"project": "isop", "text": "n"}"#,
        ),
        n(
            "nt actor brain",
            "",
            r#"{"project": "alpha", "text": "n", "actor": "brain"}"#,
        ),
        n("nt gövdesiz", "", "{}"),
        n("nt çakışan ad", "", r#"{"project": "dup", "text": "n"}"#),
        n(
            "nt reviewer sahip",
            "steward=rev",
            r#"{"project": "revp", "text": "n"}"#,
        ),
        n(
            "nt bilinmeyen kimlik",
            "steward=nope",
            r#"{"project": "alpha", "text": "n"}"#,
        ),
        r("rm tipik", "", r#"{"name": "alpha"}"#),
        r("rm kaynak", "", r#"{"name": "alpha", "source": "cli"}"#),
        r("rm kaynak boş", "", r#"{"name": "alpha", "source": ""}"#),
        r("rm kaynak sayı", "", r#"{"name": "alpha", "source": 7}"#),
        r("rm boşluklu", "", r#"{"name": "  beta-x "}"#),
        r("rm bilinmeyen", "", r#"{"name": "yok"}"#),
        r("rm ad boş", "", r#"{"name": ""}"#),
        r("rm ad yok", "", "{}"),
        r("rm ad sayı", "", r#"{"name": 5}"#),
        r("rm ad tırnaklı", "", r#"{"name": "it's"}"#),
        r("rm ad çift tırnaklı", "", r#"{"name": "a'b\"c"}"#),
        r("rm ad unicode", "", r#"{"name": "ğü\n\t\\"}"#),
        r("rm ad geçersiz kayıt", "", r#"{"name": "Bad Name"}"#),
        r("rm kirli kayıt", "", r#"{"name": "junk"}"#),
        r("rm kalanlar düzelir", "", r#"{"name": "dup"}"#),
        r("rm faz düzelir", "", r#"{"name": "gamma"}"#),
        r("rm iso projesi iso", "steward=iso", r#"{"name": "isop"}"#),
        r("rm iso projesi varsayılandan", "", r#"{"name": "isop"}"#),
        r(
            "rm iso başkasının adı",
            "steward=iso",
            r#"{"name": "alpha"}"#,
        ),
        r("rm reviewer kimliği", "steward=rev", r#"{"name": "revp"}"#),
        r(
            "rm actor brain",
            "",
            r#"{"name": "alpha", "actor": "brain"}"#,
        ),
        r(
            "rm bilinmeyen kimlik",
            "steward=nope",
            r#"{"name": "alpha"}"#,
        ),
    ];
    let mut bad =
        |name: &'static str, path: &'static str, body: &'static str, projects: &'static str| {
            v.push(Sc {
                name,
                path,
                query: "",
                body,
                files: vec![("steward/projects.json", projects)],
            });
        };
    bad(
        "nt bozuk json",
        "/api/steward/note",
        r#"{"project": "alpha", "text": "n"}"#,
        "{bad",
    );
    bad(
        "rm bozuk json",
        "/api/steward/project/remove",
        r#"{"name": "alpha"}"#,
        "{bad",
    );
    bad(
        "nt dosya liste",
        "/api/steward/note",
        r#"{"project": "alpha", "text": "n"}"#,
        "[1]",
    );
    bad(
        "rm dosya liste",
        "/api/steward/project/remove",
        r#"{"name": "alpha"}"#,
        "[1]",
    );
    bad(
        "nt dosya yok",
        "/api/steward/note",
        r#"{"project": "alpha", "text": "n"}"#,
        "null",
    );
    // son kayıt silinince boş sözlük yazılır
    bad(
        "rm son kayıt",
        "/api/steward/project/remove",
        r#"{"name": "alpha"}"#,
        r#"{"alpha": {}}"#,
    );
    bad(
        "nt boş kayıt",
        "/api/steward/note",
        r#"{"project": "alpha", "text": "n"}"#,
        r#"{"alpha": {}}"#,
    );
    v
}

#[test]
fn d_plus_note_and_project_remove_parity_with_python() {
    for p in ["/api/steward/note", "/api/steward/project/remove"] {
        assert!(D_PLUS_PATHS.contains(&p));
    }
    let scs = nr_scenarios();
    assert!(scs.len() >= 40);
    for bk in BACKENDS {
        for sc in &scs {
            let (pe, re) = (fresh_where(bk, sc), fresh_where(bk, sc));
            if NR_PY_ONLY.contains(&sc.name) {
                let strip = |mut m: std::collections::BTreeMap<String, Vec<u8>>| {
                    m.retain(|k, _| {
                        !k.ends_with(".lock") && k != "diag.log" && !k.starts_with("claudeops.db")
                    });
                    m
                };
                let before = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(rust_plus(&re, bk, sc, &[]), None, "{bk:?} {}", sc.name);
                let after = strip(snapshot(&re.state).into_iter().collect());
                assert_eq!(after, before, "{bk:?} {}: yazmamalı", sc.name);
                continue;
            }
            let py = python_plus(&pe, bk, sc, &[]);
            let rs = rust_plus(&re, bk, sc, &[]);
            assert_eq!(
                rs.as_deref(),
                Some(py.as_str()),
                "{bk:?} {}: yanıt",
                sc.name
            );
            assert_eq!(
                state_of(&re, bk),
                state_of(&pe, bk),
                "{bk:?} {}: belgeler",
                sc.name
            );
        }
    }
}
