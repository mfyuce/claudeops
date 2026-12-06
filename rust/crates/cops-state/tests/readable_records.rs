//! D2a-2: nesne olmayan instances kaydı salt okuyucudan atılır (`instances._readable`), yazıcıya ham haliyle kalır.
use cops_state::instances::Instances;
use cops_state::{Backend, Json, StateDocs, TestEnv};

#[test]
fn non_object_record_is_dropped_for_readers_only() {
    let env = TestEnv::new().unwrap();
    let d = env.dir().clone();
    let docs = StateDocs::isolated(d.clone(), Some(Backend::Files), "");
    std::fs::create_dir_all(d.root()).unwrap();
    std::fs::write(
        d.instances_json(),
        r#"{"version": 1, "instances": {"a": 5, "b": {"cwd": "/x"}, "c": [1], "d": null}}"#,
    )
    .unwrap();
    let inst = Instances::new(&docs);
    let loaded = inst.load();
    assert_eq!(loaded.keys().collect::<Vec<_>>(), ["b"]);
    assert!(inst.get("a").is_none());
    let raw = inst.read_strict().unwrap();
    let all = raw.get("instances").and_then(Json::as_object).unwrap();
    assert_eq!(all.len(), 4, "yazıcı ham veriyi görmeli");
}
