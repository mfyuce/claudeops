//! C7 kalanı: `metrics_push` Python'la aynı (`parity/metrics_push_golden.py` -> `fixtures/metrics_push.json`): `build_points` (12 sınır, bool/NaN/inf atlanır,
//! key 60 karakter, `round(ms, 1)`), `push_job` -> `_post` (gizli: ortam/dosya izni/`strip`, adres ayrıştırma, istek gövdesi BAYT BAYT, hata yutma).
mod common;
use common::{dec, enc};
use cops_periodic::metrics_push::{
    build_points, push_job, read_secret, round1, PostRequest, PushConfig,
};
use cops_periodic::usage_poll::Spawn;
use cops_state::json::Json;
use cops_state::StateDir;
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

fn fx() -> Value {
    serde_json::from_str(include_str!("../fixtures/metrics_push.json")).unwrap()
}

#[test]
fn build_points_matches_python() {
    let g = fx();
    for c in g["build"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let Json::Object(res) = dec(&c["res"]) else {
            panic!("res nesne")
        };
        let got = build_points(name, &dec(&c["ms"]), &res, &dec(&c["ts"]));
        let want = &c["want"];
        match got {
            Ok(pts) => {
                let v = Value::Array(pts.iter().map(enc).collect());
                assert_eq!(v, want["points"], "{c}");
                // bayt bayt: aynı sıra ve aynı sayı türleri (serde_json eşitliği sırayı denetlemez)
                assert_eq!(
                    serde_json::to_string(&v).unwrap(),
                    serde_json::to_string(&want["points"]).unwrap(),
                    "{c}"
                );
            }
            Err(_) => assert!(want.get("exc").is_some(), "Python hata vermedi: {c}"),
        }
    }
}

#[test]
fn round1_ties_and_extremes_like_python() {
    // Python `round(x, 1)`: eşitlikte çifte (0.25 -> 0.2), ikili değere göre (0.35 -> 0.3, 2.675 -> 2.7)
    for (x, w) in [
        (0.25, 0.2),
        (0.75, 0.8),
        (1.25, 1.2),
        (1.75, 1.8),
        (0.35, 0.3),
        (0.05, 0.1),
        (0.15, 0.1),
        (-0.25, -0.2),
        (2.5, 2.5),
        (1e22, 1e22),
    ] {
        assert_eq!(round1(x), w, "{x}");
    }
    assert!(round1(-0.04).is_sign_negative());
    assert!(round1(f64::NAN).is_nan());
}

struct Rec(Mutex<Vec<PostRequest>>);
impl cops_periodic::metrics_push::Post for Rec {
    fn post(&self, req: &PostRequest) {
        self.0.lock().unwrap().push(req.clone());
    }
}

/// Eşzamanlı çalıştıran Spawn (Python testindeki sahte `Thread`).
struct Sync;
impl Spawn for Sync {
    fn spawn(&self, job: Box<dyn FnOnce() + Send + 'static>) -> Result<(), String> {
        job();
        Ok(())
    }
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn push_job_matches_python() {
    let g = fx();
    for c in g["push"].as_array().unwrap() {
        let label = c["label"].as_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        if let Some(f) = c.get("file").filter(|f| !f.is_null()) {
            let p = tmp.path().join("front.secret");
            let bytes = match f.get("hex") {
                Some(h) => hex(h.as_str().unwrap()),
                None => f["text"].as_str().unwrap().as_bytes().to_vec(),
            };
            std::fs::write(&p, bytes).unwrap();
            std::fs::set_permissions(
                &p,
                std::fs::Permissions::from_mode(f["mode"].as_u64().unwrap() as u32),
            )
            .unwrap();
        }
        let cfg = PushConfig {
            addr: c
                .get("addr")
                .and_then(Value::as_str)
                .unwrap_or("127.0.0.1:8765")
                .to_string(),
            secret_env: c
                .get("env_secret")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            dir: StateDir::at(tmp.path()),
        };
        let rec = Arc::new(Rec(Mutex::new(Vec::new())));
        push_job(
            &cfg,
            rec.clone(),
            &Sync,
            c["name"].as_str().unwrap(),
            &dec(&c["ms"]),
            &dec(&c["res"]),
            &dec(&c["ts"]),
        );
        let got = rec.0.lock().unwrap();
        let want = c["want"]["calls"].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "{label}: istek sayısı");
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.host, w["host"].as_str().unwrap(), "{label}: host");
            assert_eq!(g.port, w["port"].as_i64().unwrap(), "{label}: port");
            assert_eq!(g.timeout_secs, w["timeout"].as_f64().unwrap(), "{label}");
            assert_eq!(g.method, w["method"].as_str().unwrap(), "{label}");
            assert_eq!(g.path, w["url"].as_str().unwrap(), "{label}");
            assert_eq!(g.body, w["body"].as_str().unwrap(), "{label}: gövde");
            let order: Vec<&str> = g.headers.iter().map(|(k, _)| k.as_str()).collect();
            let want_order: Vec<&str> = w["header_order"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert_eq!(order, want_order, "{label}: başlık sırası");
            for (k, v) in &g.headers {
                assert_eq!(v, w["headers"][k].as_str().unwrap(), "{label}: {k}");
            }
        }
    }
}

#[test]
fn read_secret_env_wins_and_file_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = StateDir::at(tmp.path());
    assert_eq!(read_secret(&dir, ""), "");
    let p = tmp.path().join("front.secret");
    std::fs::write(&p, " abc \n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(read_secret(&dir, ""), "abc");
    assert_eq!(read_secret(&dir, "env"), "env");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o660)).unwrap();
    assert_eq!(read_secret(&dir, ""), "");
}
