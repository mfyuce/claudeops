//! B3: kapatma BAŞARISIZ olduğunda (`handle_ctl` `None`) `RealQuotaPorts::shutdown_start` -> [`ShutdownOutcome`] ve `QuotaGuard` Python'un
//! `_quota_stop` davranışıyla aynıdır (`parity/quota_fail_golden.py`, oracle = main `py/`): istisna = kimlik ATLANIR (geri açma listesi,
//! `closed_at`, sert durdurma yok; sıradaki kimlik sürer; bildirim yine gider), başarı = akış sürer.
use cops_steward_core::quota::Usage;
use cops_steward_core::types::SessionView;
use cops_steward_engine::quotaguard::{Cand, QuotaGuard, QuotaPorts, ShutdownOutcome, Steward};
use cops_steward_engine::reader::Doc;
use cops_steward_engine::realports_quota::{QuotaHost, RealQuotaPorts};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

type Calls = Rc<RefCell<Vec<Value>>>;

fn golden() -> Value {
    serde_json::from_str(include_str!("../../fixtures/quota_fail_golden.json")).unwrap()
}

struct Host {
    calls: Calls,
}

impl QuotaHost for Host {
    fn views(&mut self, sid: &str) -> Option<Vec<SessionView>> {
        let v = |n: &str| SessionView {
            name: n.into(),
            running: true,
            cli: "claude".into(),
            host: "local".into(),
            ..SessionView::default()
        };
        Some(match sid {
            "beta" => vec![v("b1"), v("degnekci_beta")],
            "delta" => vec![v("d1")],
            _ => vec![],
        })
    }
    fn running_sessions(&mut self) -> i64 {
        0
    }
    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push(json!(["stop", sid, name, "quota-hard"]));
        Ok(())
    }
}

fn seed(state: &Path, g: &Value) {
    for (rel, text) in g["seed"].as_object().unwrap() {
        let p = state.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            &p,
            text.as_str()
                .unwrap()
                .replace("<STATE>", state.to_str().unwrap()),
        )
        .unwrap();
    }
}

fn beta_root(state: &Path) -> PathBuf {
    state.join("steward/stewards/beta")
}

/// `quota_fail_golden.py::inject` ile aynı bozma.
fn inject(state: &Path, spec: &Value) {
    let sid_root = beta_root(state);
    match spec["k"].as_str().unwrap() {
        "none" | "invalid_sid" => {}
        "write" => {
            std::fs::create_dir_all(&sid_root).unwrap();
            std::fs::write(
                sid_root.join(spec["file"].as_str().unwrap()),
                spec["text"].as_str().unwrap(),
            )
            .unwrap();
        }
        "root_file" => {
            std::fs::remove_dir_all(&sid_root).unwrap();
            std::fs::write(&sid_root, "x").unwrap();
        }
        "settings_dir" => {
            std::fs::remove_file(state.join("settings.json")).unwrap();
            std::fs::create_dir(state.join("settings.json")).unwrap();
        }
        "settings_corrupt" => std::fs::write(state.join("settings.json"), "{bad").unwrap(),
        "drop_steward" => {
            let p = state.join("settings.json");
            let mut d: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            d["stewards"].as_object_mut().unwrap().remove("beta");
            std::fs::write(&p, d.to_string()).unwrap();
        }
        k => panic!("{k}"),
    }
}

fn ports(state: &Path, calls: Calls, now: f64) -> RealQuotaPorts {
    let nc = calls.clone();
    RealQuotaPorts::new(state, Box::new(Host { calls }))
        .with_path_env("/usr/bin:/bin")
        .with_env(vec![("PATH".to_string(), "/usr/bin:/bin".to_string())])
        .with_notifier(Box::new(move |t| {
            nc.borrow_mut().push(json!(["notify", t]));
            true
        }))
        .with_clock(std::sync::Arc::new(move || now))
}

/// `beta` için `shutdown_start`tan hemen önce bozma uygulayan, gerisini gerçek kapılara bırakan sarmalayıcı.
struct Inject {
    inner: RealQuotaPorts,
    state: PathBuf,
    spec: Value,
}

impl QuotaPorts for Inject {
    fn read_usage(&mut self, now: f64) -> Option<Usage> {
        self.inner.read_usage(now)
    }
    fn config(&mut self) -> Doc {
        self.inner.config()
    }
    fn stewards(&mut self) -> Vec<Steward> {
        self.inner.stewards()
    }
    fn shutdown_start(&mut self, sid: &str) -> ShutdownOutcome {
        if sid == "beta" {
            inject(&self.state, &self.spec);
        }
        self.inner.shutdown_start(sid)
    }
    fn hard_candidates(&mut self, s: &Steward) -> Vec<Cand> {
        self.inner.hard_candidates(s)
    }
    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String> {
        self.inner.stop_session(sid, name)
    }
    fn is_enabled(&mut self, sid: &str) -> bool {
        self.inner.is_enabled(sid)
    }
    fn enable_steward(&mut self, sid: &str) -> Result<(), String> {
        self.inner.enable_steward(sid)
    }
    fn notify_phone(&mut self, text: &str) {
        self.inner.notify_phone(text)
    }
    fn idle_inputs(&mut self) -> Result<(i64, i64, i64), String> {
        self.inner.idle_inputs()
    }
}

/// `<durum>/steward` altındaki `state.json`/`log.jsonl`/`quota.json` (göreli yol -> metin).
fn collect(state: &Path) -> BTreeMap<String, String> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, String>) {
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
                out.insert(
                    rel,
                    std::fs::read_to_string(&p)
                        .unwrap()
                        .replace(root.parent().unwrap().to_str().unwrap(), "<STATE>"),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&state.join("steward"), &state.join("steward"), &mut out);
    out
}

/// Hata kuyruğundan Python `diag_log("steward_quota_*")` eşi: `(olay, kimlik)`; yalnız Python'un da yazdığı `steward_quota_stop_failed`.
fn diag_of(errors: &[String]) -> Vec<Value> {
    errors
        .iter()
        .filter(|e| e.starts_with("steward_quota_stop_failed "))
        .map(|e| {
            let sid = e
                .split("sid=")
                .nth(1)
                .and_then(|r| r.split(':').next())
                .unwrap_or("");
            json!(["steward_quota_stop_failed", sid])
        })
        .collect()
}

#[test]
fn direct_outcome_matches_python_class() {
    std::env::set_var("TZ", "UTC");
    let g = golden();
    let now = g["now"].as_f64().unwrap();
    let mut raised = 0;
    let mut unanswered = 0;
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        seed(state, &g);
        inject(state, &c["inj"]);
        let mut p = ports(state, Calls::default(), now);
        let sid = if c["inj"]["k"] == "invalid_sid" {
            "Bad Sid!"
        } else {
            "beta"
        };
        let out = p.shutdown_start(sid);
        let py_raised = c["direct"]["cls"] == "raised";
        match (&out, py_raised) {
            (ShutdownOutcome::Raised(_), true) => raised += 1,
            (ShutdownOutcome::Done, false) => {}
            (ShutdownOutcome::Unanswered(_), false) => {
                assert!(
                    !c["strict"].as_bool().unwrap(),
                    "{name}: Rust cevaplamalıydı (Python ok): {out:?}"
                );
                unanswered += 1;
            }
            _ => panic!(
                "{name}: Python {} ({}), Rust {out:?}",
                c["direct"]["cls"], c["direct"]["exc"]
            ),
        }
        if c["strict"].as_bool().unwrap() {
            assert_eq!(out, ShutdownOutcome::Done, "{name}");
        }
        let errs = p.take_errors();
        let kinds: Vec<&str> = errs.iter().map(|e| e.split(' ').next().unwrap()).collect();
        match out {
            ShutdownOutcome::Done => assert!(kinds.is_empty(), "{name}: {errs:?}"),
            ShutdownOutcome::Raised(_) => {
                assert_eq!(kinds, ["steward_quota_stop_failed"], "{name}")
            }
            ShutdownOutcome::Unanswered(_) => {
                assert_eq!(kinds, ["steward_quota_stop_unanswered"], "{name}")
            }
        }
    }
    assert!(raised >= 6, "istisna kolları az: {raised}");
    assert!(unanswered >= 3, "cevapsız kollar az: {unanswered}");
}

#[test]
fn poll_chain_matches_python_on_failures() {
    std::env::set_var("TZ", "UTC");
    let g = golden();
    let now = g["now"].as_f64().unwrap();
    let mut polled = 0;
    for c in g["cases"].as_array().unwrap() {
        let Some(want) = c.get("poll") else { continue };
        polled += 1;
        let name = c["name"].as_str().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        seed(state, &g);
        let calls = Calls::default();
        let mut p = Inject {
            inner: ports(state, calls.clone(), now),
            state: state.to_path_buf(),
            spec: c["inj"].clone(),
        };
        let mut guard = QuotaGuard::default();
        guard.poll(state, &mut p, now);
        assert_eq!(
            Value::Array(calls.borrow().clone()),
            want["calls"],
            "{name}: çağrılar"
        );
        assert_eq!(
            Value::Array(diag_of(&p.inner.take_errors())),
            want["diag"],
            "{name}: tanı olayları"
        );
        assert_eq!(
            json!(guard.closed),
            want["q"]["closed"],
            "{name}: geri açma listesi"
        );
        assert_eq!(
            guard.closed_at,
            want["q"]["closed_at"].as_f64().unwrap(),
            "{name}: closed_at"
        );
        assert_eq!(
            guard.level,
            want["q"]["level"].as_i64().unwrap(),
            "{name}: seviye"
        );
        assert_eq!(
            guard.stopped,
            want["q"]["stopped"].as_bool().unwrap(),
            "{name}: stopped"
        );
        let got = collect(state);
        let strict = c["strict"].as_bool().unwrap();
        // günlükler yalnız kontrol senaryosunda (Python günlük tekilleştirmesi süreç belleğinde, senaryolar arası sızar);
        // `beta` belgeleri yalnız Rust'ın da yazdığı (strict) senaryolarda
        let keep = |k: &str| {
            (strict || !k.starts_with("stewards/beta/"))
                && (k.ends_with("quota.json")
                    || k.ends_with("state.json")
                    || name == "control_none")
        };
        let want_files: BTreeMap<String, String> = want["files"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| keep(k))
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect();
        let got_files: BTreeMap<String, String> =
            got.into_iter().filter(|(k, _)| keep(k)).collect();
        for (k, w) in &want_files {
            let g = got_files.get(k);
            // Rust ve Python günlüğü aynı biçimde yazar; sayılar `1.0` / `1` farkı olmasın diye JSON olarak karşılaştır
            let same = match (g, serde_json::from_str::<Value>(w).ok()) {
                (Some(t), Some(wv)) if k.ends_with(".json") => {
                    serde_json::from_str::<Value>(t).ok().as_ref() == Some(&wv)
                }
                (Some(t), _) => t == w,
                _ => false,
            };
            assert!(same, "{name}: {k}\n  Rust:   {g:?}\n  Python: {w}");
        }
        assert_eq!(
            got_files.keys().collect::<Vec<_>>(),
            want_files.keys().collect::<Vec<_>>(),
            "{name}: dosya kümesi"
        );
        if strict {
            let rs: Value = serde_json::from_str(
                &std::fs::read_to_string(state.join("settings.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(&rs, &want["settings"], "{name}: settings.json");
        }
    }
    assert!(polled >= 15, "az senaryo: {polled}");
}

/// Gerçek kapılar olmadan: `Raised` kimliği geri açma listesine yazılmaz ve sert durdurulmaz, sıradaki kimlik sürer; `Unanswered` ise
/// Python'daki başarı gibi sürer.
struct Scripted {
    out: BTreeMap<String, ShutdownOutcome>,
    calls: Vec<Value>,
}

impl QuotaPorts for Scripted {
    fn read_usage(&mut self, _now: f64) -> Option<Usage> {
        None
    }
    fn config(&mut self) -> Doc {
        Doc::new()
    }
    fn stewards(&mut self) -> Vec<Steward> {
        ["a", "b", "c"]
            .iter()
            .map(|s| Steward {
                sid: s.to_string(),
                enabled: true,
                reviewer: false,
                scoped: false,
            })
            .collect()
    }
    fn shutdown_start(&mut self, sid: &str) -> ShutdownOutcome {
        self.calls.push(json!(["shutdown_start", sid]));
        self.out.get(sid).cloned().unwrap_or(ShutdownOutcome::Done)
    }
    fn hard_candidates(&mut self, s: &Steward) -> Vec<Cand> {
        vec![Cand {
            name: format!("{}1", s.sid),
            waiting_for: String::new(),
            host: String::new(),
        }]
    }
    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String> {
        self.calls.push(json!(["stop", sid, name]));
        Ok(())
    }
    fn is_enabled(&mut self, _sid: &str) -> bool {
        true
    }
    fn enable_steward(&mut self, _sid: &str) -> Result<(), String> {
        Ok(())
    }
    fn notify_phone(&mut self, _text: &str) {
        self.calls.push(json!(["notify"]));
    }
    fn idle_inputs(&mut self) -> Result<(i64, i64, i64), String> {
        Ok((0, 0, 0))
    }
}

#[test]
fn guard_skips_raised_sid_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut out = BTreeMap::new();
    out.insert("a".to_string(), ShutdownOutcome::Raised("OSError".into()));
    out.insert("b".to_string(), ShutdownOutcome::Unanswered("x".into()));
    let mut ports = Scripted { out, calls: vec![] };
    let mut guard = QuotaGuard::default();
    guard.stop(dir.path(), &mut ports, "neden", true, 1000.0);
    assert_eq!(
        guard.closed,
        ["b", "c"],
        "a atlanır, Unanswered ve Done geri açma listesine girer"
    );
    assert_eq!(guard.closed_at, 1000.0);
    let names: Vec<String> = ports.calls.iter().map(|c| c.to_string()).collect();
    assert_eq!(
        names,
        [
            r#"["shutdown_start","a"]"#,
            r#"["shutdown_start","b"]"#,
            r#"["stop","b","b1"]"#,
            r#"["shutdown_start","c"]"#,
            r#"["stop","c","c1"]"#,
            r#"["notify"]"#
        ]
    );
}

/// Python `shutdown_start` durum klasörü yazılamıyorsa `PermissionError` verir (elle doğrulandı: klasör 0555 + `settings.json` 0444);
/// kök kullanıcıda izinler uygulanmadığı için o durumda atlanır.
#[test]
fn readonly_state_dir_is_raised() {
    use std::os::unix::fs::PermissionsExt;
    let g = golden();
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path();
    seed(state, &g);
    std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o555)).unwrap();
    let writable = std::fs::File::create(state.join("probe")).is_ok();
    if !writable {
        let mut p = ports(state, Calls::default(), g["now"].as_f64().unwrap());
        let out = p.shutdown_start("beta");
        assert!(matches!(out, ShutdownOutcome::Raised(_)), "{out:?}");
    }
    std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o755)).unwrap();
}
