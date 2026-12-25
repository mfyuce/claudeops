//! C8d dilim 12: `run_pre_steps` (`_maintain_owned` + `_sync_tbd_questions` + `_check_outcomes`) Python ile aynı dosyaları ve bildirimleri
//! üretir (`parity/tickprep_golden.py`). Her adımdan sonra state/questions/log/projects metni BİREBİR eşit olmalı.
use cops_steward_core::types::SessionView;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::shadow::PreCtx;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tickprep::run_pre_steps;
use serde_json::Value;

#[test]
fn pre_steps_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/tickprep_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let proj_root = tempfile::tempdir().unwrap();
    let cwd_of = |n: &str| -> String {
        let p = proj_root.path().join(n);
        std::fs::create_dir_all(&p).unwrap();
        p.to_string_lossy().into_owned()
    };
    let reader = Reader::new(d);
    let store = StoreWriter::new(d, "default");
    let mut n = g["seed_n"].as_u64().unwrap();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        for (p, text) in c["docs"].as_object().unwrap() {
            std::fs::write(
                std::path::Path::new(&cwd_of(p)).join("TOBEDECIDED.md"),
                text.as_str().unwrap(),
            )
            .unwrap();
        }
        if let Some(pre) = c["state_pre"].as_str() {
            std::fs::write(d.join("steward/state.json"), pre).unwrap();
        }
        for (p, text) in c["todo"].as_object().into_iter().flatten() {
            std::fs::write(
                std::path::Path::new(&cwd_of(p)).join("TODO.md"),
                text.as_str().unwrap(),
            )
            .unwrap();
        }
        let idle: Vec<String> = c["idle"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        for (f, t) in c["pre"].as_object().into_iter().flatten() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
        let now = c["now"].as_f64().unwrap();
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, "default").unwrap();
        cfg.lang = c["lang"].as_str().unwrap().into();
        cfg.mode = c["mode"].as_str().unwrap().into();
        let projects = reader.projects("default").unwrap();
        let index = reader.ownership_index(&settings).unwrap();
        let state = reader.state("default").unwrap();
        let world = reader.world("default", &cfg, &index, &state, None);
        let views: Vec<SessionView> = serde_json::from_value(c["views"].clone()).unwrap();
        let mut notes: Vec<String> = vec![];
        let mut hex = |k: usize| {
            n += 1;
            format!("{:0width$x}", n, width = 2 * k)
        };
        run_pre_steps(
            &store,
            &PreCtx {
                cfg: &cfg,
                views: &views,
                projects: &projects,
                world: &world,
                now,
                cwd_of: &cwd_of,
                idle_confirmed: &|n: &str| idle.iter().any(|x| x == n),
            },
            &mut |t| {
                notes.push(t.to_string());
                true
            },
            &mut hex,
        );
        let want_notes: Vec<String> = c["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(notes, want_notes, "{name}: bildirimler");
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}
