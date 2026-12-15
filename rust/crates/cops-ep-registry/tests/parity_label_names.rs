//! `labels.py::valid_name` <-> `cops_ep_registry::labels::valid_name`: aynı girdiler Python'a (gerçek `claudeops.labels`)
//! verilir, çıktı eşit olmalı. Dize olmayan JSON değerler Python'da hep False; Rust'ta karşılığı çağıranın
//! `Json::as_str()` süzgecidir (`labels.rs` okuyucuları): burada sözleşme olarak sınanır.
mod common;
#[path = "common/label_vectors.rs"]
mod label_vectors;
use common::Env;
use cops_ep_registry::labels::valid_name;
use cops_state::Json;

#[test]
fn valid_name_matches_python() {
    let names = label_vectors::names();
    assert!(names.len() >= 100, "{}", names.len());
    let mut items: Vec<Json> = names.iter().map(|s| Json::from(s.as_str())).collect();
    for t in label_vectors::non_str_json() {
        items.push(Json::parse(t).unwrap());
    }
    let e = Env::new();
    let out = e.py_in(
        "files",
        "from claudeops import labels as L\nvals = json.loads(sys.stdin.read())\nprint(json.dumps([L.valid_name(v) for v in vals]))",
        &Json::Array(items.clone()).to_compact(),
    );
    let want = Json::parse(out.trim_end()).unwrap();
    let want = want.as_array().unwrap();
    assert_eq!(want.len(), items.len());
    let mut accepted = 0;
    for (item, w) in items.iter().zip(want) {
        // Rust tarafı: dize değilse False (okuyucu `as_str()` süzgeci)
        let got = item.as_str().is_some_and(valid_name);
        assert_eq!(Some(got), w.as_bool(), "{item:?}");
        accepted += usize::from(got);
    }
    eprintln!("valid_name: {} vektör, {accepted} kabul", items.len());
    assert!(accepted >= 15, "kabul edilen vektör az: {accepted}");
}
