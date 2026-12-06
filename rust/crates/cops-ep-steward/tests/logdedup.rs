//! `logwrite::LogDedup` ile Python `steward._log_dedup` paritesi: aynı olay dizisi, aynı yazılan/bastırılan kararlar ve
//! `repeated`/`repeated_prev` sayaçları (C4 kararı bölüm 14a). Ayrıca `log_event` satır biçimi ve dosya kilidi.
mod common;
use common::*;
use cops_ep_steward::logwrite::{log_event, LogDedup};
use cops_state::{Backend, Json, Map, StateDocs};

/// (olay, veri JSON, zaman).
const SEQ: &[(&str, &str, f64)] = &[
    ("idea", r#"{"id": "a"}"#, 1000.0),
    ("idea", r#"{"id": "a"}"#, 1100.0), // bastırılır
    ("idea", r#"{"id": "a"}"#, 1200.0), // bastırılır
    ("idea", r#"{"id": "b"}"#, 1300.0), // içerik değişti: repeated_prev 2
    ("idea", r#"{"id": "b"}"#, 2300.0), // pencere doldu (>= 900): yazılır
    ("idea", r#"{"id": "b"}"#, 2400.0), // bastırılır
    ("idea", r#"{"id": "b"}"#, 3400.0), // pencere doldu: repeated 1
    ("tick", r#"{"n": 1}"#, 3401.0),    // muaf
    ("tick", r#"{"n": 1}"#, 3402.0),
    ("ticks", r#"{"n": 1}"#, 3402.0),
    ("x_denied", r#"{"n": 1}"#, 3403.0), // `*denied` hep yazılır
    ("x_denied", r#"{"n": 1}"#, 3404.0),
    ("act", r#"{"name": "p1", "k": 1}"#, 4000.0),
    ("act", r#"{"name": "p2", "k": 1}"#, 4001.0), // farklı konu
    ("act", r#"{"name": "p1", "k": 1}"#, 4002.0), // p1 bastırılır
    ("act", r#"{"project": "p1", "k": 1}"#, 4003.0), // konu aynı ('p1') ama içerik farklı
    ("act", r#"{"z": 1, "a": {"y": 2, "b": 3}}"#, 4004.0),
    ("act", r#"{"a": {"b": 3, "y": 2}, "z": 1}"#, 4005.0), // anahtar sırası önemsiz: bastırılır
    ("act", r#"{"z": 1.0}"#, 4006.0),
    ("act", r#"{"z": 1}"#, 4007.0), // 1.0 != 1 içerikte
    ("act", r#"{"name": 5}"#, 4008.0),
    ("act", r#"{"name": "5"}"#, 4009.0), // konu `str(5)` == "5"
    ("act", r#"{"name": "ç😀"}"#, 4010.0),
    ("act", r#"{"name": "ç😀"}"#, 4011.0),
];

const PY: &str = "from claudeops import steward as sw
sw._LOG_SEEN.clear()
for ev, data, now in json.loads(sys.stdin.read()):
    print(json.dumps(sw._log_dedup('L', ev, data, now)))";

#[test]
fn dedup_matches_python() {
    let e = env(Backend::Files);
    let req = Json::Array(
        SEQ.iter()
            .map(|(ev, d, now)| {
                Json::Array(vec![
                    Json::from(*ev),
                    Json::parse(d).unwrap(),
                    Json::Float(*now),
                ])
            })
            .collect(),
    )
    .to_compact();
    let (ok, out, err) = e.py_try("files", PY, &req, &[]);
    assert!(ok, "python hata:\n{err}");
    let py: Vec<String> = out.lines().map(str::to_string).collect();
    assert_eq!(py.len(), SEQ.len());
    let mut d = LogDedup::default();
    for (i, (ev, data, now)) in SEQ.iter().enumerate() {
        let data: Map = Json::parse(data).unwrap().as_object().unwrap().clone();
        let r = d.check("L", ev, &data, *now);
        let rs = match r {
            None => "null".to_string(),
            Some(extra) => {
                let mut m = Map::new();
                for (k, n) in extra {
                    m.insert(k.into(), Json::Int(n));
                }
                cops_ep_state::pyjson::dumps(&Json::Object(m))
            }
        };
        assert_eq!(rs, py[i], "adım {i}: {ev} {data:?}");
    }
}

#[test]
fn log_event_line_format_and_dedup() {
    let e = env(Backend::Files);
    let docs = StateDocs::isolated(e.dir(), Some(Backend::Files), "");
    let root = e.state.join("steward");
    let f = || vec![("id", Json::from("ç x")), ("n", Json::Int(3))];
    log_event(
        &docs,
        &root,
        "unit_test_a",
        f(),
        "2027-01-15T08:00:00",
        5000.0,
    );
    log_event(
        &docs,
        &root,
        "unit_test_a",
        f(),
        "2027-01-15T08:00:01",
        5001.0,
    ); // bastırılır
    let log = std::fs::read_to_string(root.join("log.jsonl")).unwrap();
    assert_eq!(
        log,
        "{\"ts\": \"2027-01-15T08:00:00\", \"event\": \"unit_test_a\", \"id\": \"ç x\", \"n\": 3}\n"
    );
    assert!(root.join("log.jsonl.lock").exists());
}
