//! C8d dilim 4: `StoreWriter` Python `steward.py` ile aynı dosyaları yazar (`parity/store_golden.py` -> `fixtures/store_golden.json`).
use cops_steward_core::store::{Ask, Reply};
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::{json, Value};

#[test]
fn store_writes_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../../fixtures/store_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let iso = d.join("steward/stewards/iso");
    std::fs::create_dir_all(&iso).unwrap();
    std::fs::write(iso.join("questions.json"), g["iso"].to_string()).unwrap();
    let w = StoreWriter::new(d, "default");
    let mut n = 0u64;
    let mut hex = |k: usize| {
        n += 1;
        format!("{:0width$x}", n, width = 2 * k)
    };
    for (i, op) in g["ops"].as_array().unwrap().iter().enumerate() {
        let a = &op["args"];
        let now = op["now"].as_f64().unwrap();
        let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
        let ret = match op["op"].as_str().unwrap() {
            "add_q" => {
                let opts = a.get("options").cloned().unwrap_or(Value::Null);
                let (project, text, source, detail) =
                    (s("project"), s("text"), s("source"), s("detail"));
                let ask = Ask {
                    project: &project,
                    text: &text,
                    source: &source,
                    options: &opts,
                    routine: a["routine"].as_bool().unwrap_or(false),
                    detail: &detail,
                };
                let (q, kind) = w.add_question_ex(ask, now, &mut hex).unwrap();
                json!({"kind": kind.as_str(), "id": q.id})
            }
            "answer" => {
                let (id, answer, by, prefix) = (s("id"), s("answer"), s("by"), s("prefix"));
                let r = Reply {
                    question_id: &id,
                    answer: &answer,
                    by: &by,
                    only_open: a["only_open"].as_bool().unwrap_or(false),
                    prefix: &prefix,
                };
                json!({"id": w.answer_question(r, now, &mut hex).unwrap().map(|q| q.id)})
            }
            "escalate" => json!({"id": w.escalate_routine(&s("id")).unwrap().map(|q| q.id)}),
            "delivered" => {
                w.mark_delivered(&s("id"), now).unwrap();
                json!({})
            }
            "undeliverable" => {
                w.mark_undeliverable(&s("id"), &s("reason"), now).unwrap();
                json!({})
            }
            "idea" => {
                let i = w
                    .add_idea(&s("text"), &s("source"), &s("project"), now, &mut hex)
                    .unwrap();
                json!({"id": i.id})
            }
            o => panic!("{o}"),
        };
        assert_eq!(ret, op["ret"], "adım {i} dönüş");
        let read = |f: &str| std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
        assert_eq!(
            read("questions.json"),
            op["questions"].as_str().unwrap(),
            "adım {i} questions.json"
        );
        assert_eq!(
            read("ideas.json"),
            op["ideas"].as_str().unwrap(),
            "adım {i} ideas.json"
        );
    }
}
