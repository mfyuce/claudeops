//! C8d dilim 5: `StoreWriter` state/projects yazımları Python ile aynı dosyaları üretir (`parity/state_golden.py`).
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::Value;

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn state_writes_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../fixtures/state_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let iso = d.join("steward/stewards/iso");
    std::fs::create_dir_all(&iso).unwrap();
    std::fs::write(iso.join("projects.json"), g["iso"].to_string()).unwrap();
    let w = StoreWriter::new(d, "default");
    for (i, op) in g["ops"].as_array().unwrap().iter().enumerate() {
        let a = &op["args"];
        let now = op["now"].as_f64().unwrap();
        let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
        let got: Result<Value, String> = match op["op"].as_str().unwrap() {
            "set_phase" => w
                .set_phase(&s("project"), &s("phase"), now)
                .map(|_| Value::Null),
            "reopen" => w.reopen_state(&s("project"), now).map(|_| Value::Null),
            "seed_state" => {
                std::fs::write(d.join("steward/state.json"), op["state"].as_str().unwrap())
                    .unwrap();
                Ok(Value::Null)
            }
            "tour_fail" => w
                .tour_fail_set(a["n"].as_i64().unwrap())
                .map(|_| Value::Null),
            "sent" => w
                .lesson_mark_sent(&strs(&a["hashes"]), now)
                .map(|_| Value::Null),
            "failed" => w
                .lesson_mark_failed(&strs(&a["hashes"]))
                .map(|_| Value::Null),
            "done" => w
                .lesson_mark_done(&s("id"), &s("status"), &s("note"), &s("session"), now)
                .map(Value::from),
            "seed_jobs" => {
                std::fs::write(d.join("steward/jobs.json"), op["jobs"].as_str().unwrap()).unwrap();
                Ok(Value::Null)
            }
            "attempt" => w.job_mark_attempt(&a["id"], &s("service")).map(Value::from),
            o => panic!("{o}"),
        };
        assert_eq!(
            got.is_err(),
            op["err"].as_bool().unwrap(),
            "adım {i} hata: {got:?}"
        );
        if !op["err"].as_bool().unwrap() && (op["op"] == "done" || op["op"] == "attempt") {
            assert_eq!(got.unwrap(), op["ret"], "adım {i} dönüş");
        }
        let read = |f: &str| std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
        assert_eq!(
            read("state.json"),
            op["state"].as_str().unwrap(),
            "adım {i} state.json"
        );
        assert_eq!(
            read("projects.json"),
            op["projects"].as_str().unwrap(),
            "adım {i} projects.json"
        );
    }
    assert_eq!(w.tour_fail_get().unwrap(), 0);
    assert_eq!(w.lessons_sent().unwrap(), vec!["h1", "h2", "h3", "h9"]);
}

#[test]
fn set_phase_refuses_label_cleanup_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let w = StoreWriter::new(d, "default");
    w.set_phase("p", "paused", 1.0).unwrap();
    std::fs::write(
        d.join("labels.json"),
        r#"{"defs":{},"assign":{"p":["stuck"]}}"#,
    )
    .unwrap();
    let before = std::fs::read_to_string(d.join("steward/projects.json")).unwrap();
    let e = w.set_phase("p", "planned", 2.0).unwrap_err();
    assert!(e.contains("unimplemented"), "{e}");
    assert_eq!(
        std::fs::read_to_string(d.join("steward/projects.json")).unwrap(),
        before
    );
}
