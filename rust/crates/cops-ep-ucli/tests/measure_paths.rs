//! Genel ölçüm uçları (`MEASURE_PATHS`, yalnız Rust; Python eşi YOK, parite dışı): `/api/status/{metrics,metrics/sessions,compare}`
//! gövdesi `ucli/*` karşılıklarıyla aynı olmalı; ucli yolları bozulmamalı; yanlış yol düşmeli.
use cops_ep_ucli::compare::FileRow;
use cops_ep_ucli::metrics::Row;
use cops_ep_ucli::{dispatch_get, Ctx, Raised, RunOut, UcliEnv, Viewer, MEASURE_PATHS};
use cops_providers::pyjson::Py;
use cops_providers::settings::Settings;
use cops_providers::ucli::InstructionsCheck;
use cops_providers::ChatTurn;
use cops_state::Json;

/// Yalnız ölçüm okuyucuları dolu; geri kalanı çağrılırsa test düşer (genel uçlar başka şeye dokunmamalı).
struct Fake;

fn row(s: &str, ts: f64, rss: i64, cpu: f64) -> Row {
    [
        Json::from(s),
        Json::Float(ts),
        Json::Int(rss),
        Json::Float(cpu),
        Json::Int(10),
        Json::Int(20),
        Json::Int(3),
        Json::Null,
    ]
}

#[allow(unused_variables)]
impl UcliEnv for Fake {
    fn metrics_samples(&self, name: &str, since: f64, limit: i64) -> Vec<Row> {
        if name != "s1" {
            return vec![];
        }
        vec![row("s1", 100.0, 500, 10.0), row("s1", 160.0, 900, 30.0)]
            .into_iter()
            .filter(|r| matches!(r[1], Json::Float(t) if t >= since))
            .take(limit as usize)
            .collect()
    }
    fn metrics_sessions(&self) -> Vec<(Json, Json, Json)> {
        vec![(Json::from("s1"), Json::Float(160.0), Json::Int(2))]
    }
    fn compare_files(&self, _since: f64) -> Result<Vec<FileRow>, Raised> {
        Ok(vec![FileRow {
            session: "s1".into(),
            source: "other",
            model: "m".into(),
            tasks: 1,
            requests: 2,
            wait_s: 1.0,
            span_s: 120.0,
            tokens: [1, 2, 3, 4],
            usd: None,
        }])
    }
    fn settings(&self) -> Settings {
        unimplemented!()
    }
    fn now(&self) -> f64 {
        unimplemented!()
    }
    fn service_models(&self, _: &Settings, _: &str, _: &str) -> Vec<String> {
        unimplemented!()
    }
    fn instructions_check(&self, _: &str) -> InstructionsCheck {
        unimplemented!()
    }
    fn approval_index(&self) -> Vec<(String, Py)> {
        unimplemented!()
    }
    fn approval_pending(&self, _: &str, _: f64) -> Vec<Py> {
        unimplemented!()
    }
    fn load_checks(&self) -> Result<Py, String> {
        unimplemented!()
    }
    fn instance(&self, _: &str) -> Option<Py> {
        unimplemented!()
    }
    fn state_dir_for(&self, _: &str) -> String {
        unimplemented!()
    }
    fn read_mode_file(&self, _: &str) -> Option<Vec<u8>> {
        unimplemented!()
    }
    fn is_dir(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn list_chat_sessions(&self, _: &str) -> Result<Vec<String>, Raised> {
        unimplemented!()
    }
    fn chat_history(&self, _: &str, _: &str) -> Option<Vec<ChatTurn>> {
        unimplemented!()
    }
    fn env_var(&self, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn ask_root(&self) -> String {
        unimplemented!()
    }
    fn write_json(&self, _: &str, _: &Json, _: u32) -> Result<(), Raised> {
        unimplemented!()
    }
    fn write_text(&self, _: &str, _: &str, _: u32) -> Result<(), Raised> {
        unimplemented!()
    }
    fn make_dir(&self, _: &str, _: u32) -> Result<(), Raised> {
        unimplemented!()
    }
    fn lock(&self, _: &str) -> Result<Box<dyn std::any::Any>, Raised> {
        unimplemented!()
    }
    fn audit_append(&self, _: &str) -> Result<(), Raised> {
        unimplemented!()
    }
    fn approval_answer(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: Option<&Py>,
        _: &str,
    ) -> Result<Result<(), String>, Raised> {
        unimplemented!()
    }
    fn start_resume(&self, _: &str, _: &str) {
        unimplemented!()
    }
    fn live_session_exists(&self, _: &str, _: &str) -> Result<bool, Raised> {
        unimplemented!()
    }
    fn io_chat_once(&self, _: &cops_ep_ucli::IoAsk) -> Result<cops_providers::pyjson::Py, String> {
        unimplemented!()
    }
    fn local_stamp(&self) -> String {
        unimplemented!()
    }
    fn checks_root(&self) -> String {
        unimplemented!()
    }
    fn ucli_binary(&self) -> String {
        unimplemented!()
    }
    fn run_ucli(&self, _: &[String], _: f64, _: bool) -> Result<RunOut, String> {
        unimplemented!()
    }
    fn remove_file(&self, _: &str) {
        unimplemented!()
    }
    fn chmod(&self, _: &str, _: u32) -> Result<(), Raised> {
        unimplemented!()
    }
}

fn get(p: &str, q: &str) -> Option<(u16, String)> {
    let env = Fake;
    dispatch_get(&Ctx { env: &env }, p, q, &Viewer::all())
        .map(|r| (r.status, format!("{:?}", r.body)))
}

#[test]
fn generic_paths_equal_ucli_paths() {
    for (g, u, q) in [
        (
            "/api/status/metrics",
            "/api/ucli/metrics",
            "name=s1&since=0&limit=10",
        ),
        (
            "/api/status/metrics",
            "/api/ucli/metrics",
            "name=s1&since=150",
        ),
        ("/api/status/metrics", "/api/ucli/metrics", "name=yok"),
        ("/api/status/metrics", "/api/ucli/metrics", ""),
        (
            "/api/status/metrics",
            "/api/ucli/metrics",
            "name=s1&since=x",
        ),
        (
            "/api/status/metrics/sessions",
            "/api/ucli/metrics/sessions",
            "",
        ),
        ("/api/status/compare", "/api/ucli/compare", "since=0"),
        ("/api/status/compare", "/api/ucli/compare", "since=abc"),
    ] {
        let (a, b) = (get(g, q), get(u, q));
        assert!(a.is_some(), "{g}?{q}");
        assert_eq!(a, b, "{g}?{q}");
    }
}

#[test]
fn generic_bodies_have_expected_shape() {
    let (st, body) = get("/api/status/metrics", "name=s1").unwrap();
    assert_eq!(st, 200);
    assert!(
        body.contains("samples") && body.contains("rss_max_kib"),
        "{body}"
    );
    let (_, body) = get("/api/status/metrics", "").unwrap();
    assert!(body.contains("name gerekli"), "{body}");
    let (_, body) = get("/api/status/compare", "since=0").unwrap();
    assert!(body.contains("by_model") && body.contains("rows"), "{body}");
    let (_, body) = get("/api/status/metrics/sessions", "").unwrap();
    assert!(body.contains("last_ts"), "{body}");
}

#[test]
fn measure_paths_listed_and_dispatched() {
    for p in MEASURE_PATHS {
        assert!(get(p, "name=s1").is_some(), "{p}");
        assert!(
            !cops_ep_ucli::GET_PATHS.contains(&p),
            "{p} parite listesinde olmamalı"
        );
    }
    for p in [
        "/api/status/metrics/x",
        "/api/status/compare/x",
        "/api/status",
        "/api/metrics/names",
    ] {
        assert!(get(p, "").is_none(), "{p}");
    }
}
