//! C8d dilim 18: `ticktail` (`maybe_daily_summary` + `maybe_pending_digest`) Python ile aynı dosyaları ve bildirimleri üretir
//! (`parity/ticktail_golden.py`): state, questions, log.jsonl(.1), `daily/*.md` BİREBİR.
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::ticktail::{
    maybe_daily_summary, maybe_dry_ask, maybe_pending_digest, TailCfg,
};
use serde_json::Value;

fn read(d: &std::path::Path, f: &str) -> String {
    let t = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
    t.replace(&d.join("steward").to_string_lossy().into_owned(), "<STEW>")
}

#[test]
fn tail_steps_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/ticktail_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward/daily")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        match f.as_str() {
            "daily" => {
                for (n, txt) in t.as_object().unwrap() {
                    std::fs::write(d.join("steward/daily").join(n), txt.as_str().unwrap()).unwrap();
                }
            }
            _ if !t.as_str().unwrap().is_empty() => {
                std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap()
            }
            _ => {}
        }
    }
    let store = StoreWriter::new(d, "default");
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        for (f, t) in c["pre"].as_object().unwrap() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
        let now = c["now"].as_f64().unwrap();
        let lang = c["lang"].as_str().unwrap();
        let cfg = TailCfg {
            sid: "default",
            lang,
            summary_hour: g["cfg"]["summary_hour"].as_i64().unwrap(),
            wake_gate: g["cfg"]["wake_gate"].as_str().unwrap(),
            keepwarm: g["cfg"]["keepwarm"].as_str().unwrap(),
            log_max_bytes: c["log_max"]
                .as_u64()
                .unwrap_or(cops_steward_engine::ticktail::LOG_MAX_BYTES),
        };
        let mut notes: Vec<String> = vec![];
        let mut notify = |t: &str| {
            notes.push(t.to_string());
            true
        };
        let orphans = c["orphans"].as_object().map(|_| c["orphans"].clone());
        let ret = maybe_daily_summary(&store, &cfg, now, orphans.as_ref(), &mut notify);
        let mut n = c["hex_n"].as_u64().unwrap();
        let mut hex = |k: usize| {
            n += 1;
            format!("{:0width$x}", n, width = 2 * k)
        };
        let asked = maybe_dry_ask(&store, &cfg, now, &mut hex, &mut notify);
        let sent = c["digest"]
            .as_bool()
            .unwrap()
            .then(|| maybe_pending_digest(&store, &cfg, now, &mut notify));
        let ret_name = ret
            .as_deref()
            .map(|p| p.rsplit('/').next().unwrap().to_string());
        assert_eq!(ret_name.as_deref(), c["ret"].as_str(), "{name}: ret");
        assert_eq!(sent, c["sent"].as_bool(), "{name}: sent");
        assert_eq!(asked.as_deref(), c["asked"].as_str(), "{name}: asked");
        let want_notes: Vec<String> = c["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(notes, want_notes, "{name}: bildirimler");
        for (f, want) in c["files"].as_object().unwrap() {
            if f == "daily" {
                let mut have = std::collections::BTreeMap::new();
                for e in std::fs::read_dir(d.join("steward/daily"))
                    .unwrap()
                    .flatten()
                {
                    have.insert(
                        e.file_name().to_string_lossy().into_owned(),
                        std::fs::read_to_string(e.path()).unwrap(),
                    );
                }
                let want: std::collections::BTreeMap<String, String> = want
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                    .collect();
                assert_eq!(have, want, "{name}: daily");
            } else {
                assert_eq!(&read(d, f), want.as_str().unwrap(), "{name}: {f}");
            }
        }
    }
}

#[test]
fn orphan_summary_reads_periodic_state() {
    use cops_steward_engine::ticktail::orphan_summary;
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        orphan_summary(dir.path()).unwrap(),
        serde_json::json!({"servers": 0, "procs": 0})
    );
    std::fs::write(
        dir.path().join("periodic_state.json"),
        r#"{"orphan_watch": {"detail": {"sockets": {"orphans": [1, 2]}, "procs": [1, 2, 3], "hogs": []}}}"#,
    )
    .unwrap();
    assert_eq!(
        orphan_summary(dir.path()).unwrap(),
        serde_json::json!({"servers": 2, "procs": 3})
    );
}
