//! C8d dilim 16: `question_detail` (anahtar, istem, önbellek/tavan/hata, `set_question_detail`) Python ile aynı (`parity/qdetail_golden.py`),
//! ve `RealEffects::auto_detail` uçtan uca (sahte çalıştırıcı, eşzamanlı).
use cops_steward_core::store::Ask;
use cops_steward_engine::question_detail::{generate_detail, key, prompt};
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::Value;
use std::path::Path;

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn key_prompt_cache_cap_match_python() {
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/qdetail_golden.json")).unwrap();
    for k in g["keys"].as_array().unwrap() {
        let (t, o, p) = (
            k["text"].as_str().unwrap(),
            strs(&k["options"]),
            k["project"].as_str().unwrap(),
        );
        assert_eq!(key(t, &o), k["key"].as_str().unwrap());
        assert_eq!(prompt(p, t, &o), k["prompt"].as_str().unwrap());
    }
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("question_detail_cache.json");
    for s in g["steps"].as_array().unwrap() {
        let name = s["name"].as_str().unwrap();
        let out = s["out"].as_str().map(str::to_string);
        let calls = std::cell::Cell::new(0);
        let got = generate_detail(
            s["text"].as_str().unwrap(),
            s["project"].as_str().unwrap(),
            &strs(&s["options"]),
            &|_| {
                calls.set(calls.get() + 1);
                out.clone().ok_or_else(|| "boom".to_string())
            },
            &cache,
            s["cap"].as_i64().unwrap(),
            s["now"].as_f64().unwrap(),
        );
        assert_eq!(got, s["result"].as_str().unwrap(), "{name}");
        assert_eq!(
            calls.get() as i64,
            s["calls"].as_i64().unwrap(),
            "{name}: çağrı"
        );
        let have: Value = serde_json::from_str(&std::fs::read_to_string(&cache).unwrap()).unwrap();
        assert_eq!(have["days"], s["cache"]["days"], "{name}: days");
        let (he, we) = (
            have["entries"].as_object().unwrap(),
            s["cache"]["entries"].as_object().unwrap(),
        );
        assert_eq!(
            he.keys().collect::<Vec<_>>().len(),
            we.len(),
            "{name}: entries"
        );
        for (k, v) in we {
            assert_eq!(he[k]["detail"], v["detail"], "{name}: {k}");
        }
    }
}

fn add(w: &StoreWriter, text: &str, n: &mut u64) -> String {
    let opts = serde_json::json!([]);
    let mut hex = |k: usize| {
        *n += 1;
        format!("{:0width$x}", *n, width = 2 * k)
    };
    w.add_question_ex(
        Ask {
            project: "p1",
            text,
            source: "x",
            options: &opts,
            routine: false,
            detail: "",
        },
        1_700_000_000.0,
        &mut hex,
    )
    .unwrap()
    .0
    .id
}

#[test]
fn set_question_detail_matches_python() {
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/qdetail_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("steward")).unwrap();
    let w = StoreWriter::new(dir.path(), "default");
    let mut n = 0;
    let ids: Vec<String> = g["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| add(&w, t.as_str().unwrap(), &mut n))
        .collect();
    for s in g["sets"].as_array().unwrap() {
        let id = match s["which"].as_u64().unwrap() {
            0 => ids[0].clone(),
            1 => ids[1].clone(),
            3 => ids[2].clone(),
            _ => "q-yok".to_string(),
        };
        let ok = w
            .set_question_detail(&id, s["detail"].as_str().unwrap())
            .unwrap();
        assert_eq!(ok, s["ok"].as_bool().unwrap(), "{s}");
    }
    for q in w.reader().questions("default").unwrap() {
        assert_eq!(
            q.detail,
            g["final"][&q.text].as_str().unwrap(),
            "{}",
            q.text
        );
    }
    let _ = Path::new("");
}

#[test]
fn real_effects_auto_detail_end_to_end() {
    use cops_steward_engine::apply::Effects;
    use cops_steward_engine::realfx::RealEffects;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("steward")).unwrap();
    let w = StoreWriter::new(dir.path(), "default");
    let mut n = 0;
    let id = add(&w, "Ne yapalim?", &mut n);
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = calls.clone();
    let mut fx = RealEffects::new(
        dir.path(),
        "default",
        "",
        Default::default(),
        Box::new(|| 1_700_000_000.0),
        Box::new(|_| "00".into()),
    )
    .with_detail_runner(
        Arc::new(move |_| {
            c2.fetch_add(1, Ordering::SeqCst);
            Ok(" **Durum** iyi ".into())
        }),
        true,
    );
    fx.auto_detail(&id);
    let q = w.reader().questions("default").unwrap().remove(0);
    assert_eq!(q.detail, "**Durum** iyi");
    fx.auto_detail(&id); // detay dolu: çalıştırıcı çağrılmaz
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(dir
        .path()
        .join("steward/question_detail_cache.json")
        .exists());
}
