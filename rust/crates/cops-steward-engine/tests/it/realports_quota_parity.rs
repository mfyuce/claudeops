//! B3: `RealQuotaPorts` + `TzifZone` Python ile aynı sonucu üretir (`parity/realports_quota_golden.py`, oracle = main `py/`):
//! (1) `zoneinfo` ofsetleri, (2) `quota_read_usage()` (usage_state + sahte `claude -p /usage` betiği; argv/cwd/ortam kaydı),
//! (3) `_quota_poll()` zinciri (kapatma/sert durdurma/yeniden açma/boşta alarm) dosya sonucu bayt bayt.
use cops_ep_steward::setwrite::{self, Patch, StewardsOp};
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::quota::Zone;
use cops_steward_core::types::SessionView;
use cops_steward_engine::quotaguard::{QuotaGuard, QuotaPorts};
use cops_steward_engine::realports_quota::{QuotaHost, RealQuotaPorts};
use cops_steward_engine::realports_tz::ZoneRoots;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

fn golden() -> Value {
    serde_json::from_str(include_str!("../../fixtures/realports_quota_golden.json")).unwrap()
}

#[test]
fn tz_offsets_match_python() {
    let g = golden();
    let roots = ZoneRoots::default();
    let mut total = 0;
    let mut diffs = Vec::new();
    for z in g["tz"].as_array().unwrap() {
        let name = z["zone"].as_str().unwrap();
        let zone = roots
            .load(name)
            .unwrap_or_else(|| panic!("tzdata yok: {name}"));
        for p in z["offs"].as_array().unwrap() {
            let (ts, want) = (p[0].as_i64().unwrap(), p[1].as_i64().unwrap());
            total += 1;
            let got = zone.utcoffset(ts);
            if got != want {
                diffs.push(format!("{name} ts={ts}: Rust {got}, Python {want}"));
            }
        }
    }
    assert!(total > 10_000, "az örnek: {total}");
    assert!(
        diffs.is_empty(),
        "{} fark / {total}\n{}",
        diffs.len(),
        diffs[..diffs.len().min(20)].join("\n")
    );
    for n in g["bad_names"].as_array().unwrap() {
        assert!(roots.load(n.as_str().unwrap()).is_none(), "{n}");
    }
}

struct NullHost;
impl QuotaHost for NullHost {
    fn views(&mut self, _: &str) -> Option<Vec<SessionView>> {
        None
    }
    fn running_sessions(&mut self) -> i64 {
        0
    }
    fn stop_session(&mut self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
}

fn write_script(bin: &Path, body: &str, present: bool, out: &str) {
    let script = bin.join("claude");
    if present {
        std::fs::write(&script, body.replace("$BIN", bin.to_str().unwrap())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    } else {
        let _ = std::fs::remove_file(&script);
    }
    std::fs::write(bin.join("out.txt"), out).unwrap();
    std::fs::write(bin.join("claude.log"), "").unwrap();
}

#[test]
fn zone_names_cannot_escape_roots() {
    // kökün DIŞINDA geçerli bir TZif dosyası: `..` ile erişilememeli
    let src = std::fs::read("/usr/share/zoneinfo/UTC").expect("tzdata");
    let base = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(base.path().join("zones/Europe")).unwrap();
    std::fs::write(base.path().join("secret_utc"), &src).unwrap();
    std::fs::write(base.path().join("zones/UTC"), &src).unwrap();
    let roots = ZoneRoots(vec![base.path().join("zones")]);
    assert!(roots.load("UTC").is_some());
    for bad in [
        "../secret_utc",
        "Europe/../../secret_utc",
        "./UTC",
        "UTC/",
        "Europe//UTC",
    ] {
        assert!(roots.load(bad).is_none(), "{bad}");
    }
}

#[test]
fn usage_matches_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g = golden();
    let body = g["script_body"].as_str().unwrap();
    for c in g["usage_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let st = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let state = st.path();
        if let Some(t) = c["state"].as_str() {
            std::fs::write(state.join("usage_state.json"), t).unwrap();
        }
        write_script(
            bin.path(),
            body,
            c["script"].as_bool().unwrap(),
            c["out_text"].as_str().unwrap_or(""),
        );
        let path = format!("{}:/usr/bin:/bin", bin.path().display());
        // varsayılan ortam yolu (`new()`): SÜREÇ ortamından, `CLAUDE*` süzülerek (py `os.environ` süzgeci)
        std::env::set_var("CLAUDE_REAL_TEST_VAR", "must-not-leak");
        match c["exit_code"].as_i64() {
            Some(code) => std::env::set_var("FAKE_EXIT", code.to_string()),
            None => std::env::remove_var("FAKE_EXIT"),
        }
        let mut ports = RealQuotaPorts::new(state, Box::new(NullHost)).with_path_env(&path);
        let got = ports.read_usage(c["now"].as_f64().unwrap());
        let got = got.map_or(Value::Null, |u| serde_json::to_value(u).unwrap());
        assert_eq!(got, c["usage"], "{name}: kullanım");
        let log = std::fs::read_to_string(bin.path().join("claude.log"))
            .unwrap()
            .replace(state.to_str().unwrap(), "$STATE");
        assert_eq!(
            log,
            c["script_log"].as_str().unwrap(),
            "{name}: betik günlüğü"
        );
    }
}

type Calls = Rc<RefCell<Vec<Value>>>;

struct FakeHost {
    views: HashMap<String, Vec<SessionView>>,
    running: i64,
    calls: Calls,
}

impl QuotaHost for FakeHost {
    fn views(&mut self, sid: &str) -> Option<Vec<SessionView>> {
        Some(self.views.get(sid).cloned().unwrap_or_default())
    }
    fn running_sessions(&mut self) -> i64 {
        self.running
    }
    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(serde_json::json!(["stop", sid, name, "quota-hard"]));
        Ok(())
    }
}

fn jmap(v: &Value) -> cops_state::Map {
    match Json::parse(&v.to_string()).unwrap() {
        Json::Object(m) => m,
        _ => panic!("nesne bekleniyordu"),
    }
}

fn apply_patch(docs: &StateDocs, patch: &Value) {
    let mut p = Patch::default();
    if let Some(s) = patch.get("steward") {
        p.steward = Some(jmap(s));
    }
    if let Some(m) = patch.get("stewards").and_then(Value::as_object) {
        for (sid, f) in m {
            p.stewards.push(StewardsOp::Fields(sid.clone(), jmap(f)));
        }
    }
    setwrite::save(docs, &p).expect("ayar yazıldı");
}

fn collect(state: &Path) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    fn walk(dir: &Path, root: &Path, out: &mut std::collections::BTreeMap<String, String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if matches!(
                p.file_name().and_then(|n| n.to_str()),
                Some("state.json" | "log.jsonl" | "quota.json")
            ) {
                let rel = p.strip_prefix(root).unwrap().to_str().unwrap().to_string();
                let text = std::fs::read_to_string(&p)
                    .unwrap()
                    .replace(root.to_str().unwrap(), "<STATE>");
                out.insert(rel, text);
            }
        }
    }
    walk(&state.join("steward"), state, &mut out);
    out
}

#[test]
fn poll_chain_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g = golden();
    let st = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let state = st.path();
    for (rel, text) in g["seed"].as_object().unwrap() {
        if rel == "__todos__" {
            continue;
        }
        let p = state.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            &p,
            text.as_str()
                .unwrap()
                .replace("<ROOT>", root.path().to_str().unwrap()),
        )
        .unwrap();
    }
    for (n, t) in g["seed"]["__todos__"].as_object().unwrap() {
        let d = root.path().join(n);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("TODO.md"), t.as_str().unwrap()).unwrap();
    }
    let docs = StateDocs::new(StateDir::at(state));
    let mut guard = QuotaGuard::default();
    let path = format!("{}:/usr/bin:/bin", bin.path().display());
    let body = g["script_body"].as_str().unwrap();
    for s in g["steps"].as_array().unwrap() {
        let name = s["name"].as_str().unwrap();
        let now = s["now"].as_f64().unwrap();
        let sp = state.join("usage_state.json");
        let _ = std::fs::remove_file(&sp);
        if let Some(t) = s["state"].as_str() {
            std::fs::write(&sp, t).unwrap();
        }
        write_script(
            bin.path(),
            body,
            s["cmd_text"].is_string(),
            s["cmd_text"].as_str().unwrap_or(""),
        );
        if !s["patch"].is_null() {
            apply_patch(&docs, &s["patch"]);
        }
        let calls: Calls = Rc::default();
        let views: HashMap<String, Vec<SessionView>> = s["views"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(sid, vs)| {
                (
                    sid.clone(),
                    vs.as_array()
                        .unwrap()
                        .iter()
                        .map(|v| serde_json::from_value(v.clone()).unwrap())
                        .collect(),
                )
            })
            .collect();
        let host = FakeHost {
            views,
            running: s["running"].as_i64().unwrap(),
            calls: calls.clone(),
        };
        let nc = calls.clone();
        let mut ports = RealQuotaPorts::new(state, Box::new(host))
            .with_path_env(&path)
            .with_env(vec![("PATH".to_string(), path.clone())])
            .with_notifier(Box::new(move |t| {
                nc.borrow_mut().push(serde_json::json!(["notify", t]));
                true
            }))
            .with_clock(std::sync::Arc::new(move || now));
        guard.poll(state, &mut ports, now);
        assert_eq!(
            Value::Array(calls.borrow().clone()),
            s["calls"],
            "{name}: çağrılar"
        );
        assert_eq!(
            ports.take_errors(),
            Vec::<String>::new(),
            "{name}: hata kuyruğu"
        );
        let got = collect(state);
        let want: std::collections::BTreeMap<String, String> = s["files"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect();
        assert_eq!(
            got.keys().collect::<Vec<_>>(),
            want.keys().collect::<Vec<_>>(),
            "{name}: dosya kümesi"
        );
        for (k, v) in &want {
            assert_eq!(&got[k], v, "{name}: {k}");
        }
        let settings: Value =
            serde_json::from_str(&std::fs::read_to_string(state.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(settings, s["settings"], "{name}: settings.json");
        let q = &s["q"];
        assert_eq!(guard.level, q["level"].as_i64().unwrap(), "{name}: level");
        assert_eq!(
            guard.ok_polls,
            q["ok_polls"].as_i64().unwrap(),
            "{name}: ok_polls"
        );
        assert_eq!(
            guard.stopped,
            q["stopped"].as_bool().unwrap(),
            "{name}: stopped"
        );
        assert_eq!(
            serde_json::to_value(&guard.closed).unwrap(),
            q["closed"],
            "{name}: closed"
        );
        assert_eq!(
            guard.closed_at,
            q["closed_at"].as_f64().unwrap(),
            "{name}: closed_at"
        );
        assert_eq!(
            guard.idle_alarm_at,
            q["idle_alarm_at"].as_f64().unwrap(),
            "{name}: idle_alarm_at"
        );
    }
}
