//! Gerçek `LiveProbe` okumalarının süresi, aynı dosyalarda Python ile yan yana. ÖLÇÜM: süre sınırı sınanmaz, yalnız
//! sonuçların eşliği. Elle:
//! `cargo test --release -p cops-providers --test perf_readers -- --ignored --nocapture`

#[path = "g8/support.rs"]
mod support;

use cops_providers::bg_work::{Clock, Zone};
use cops_providers::real::modelio::RealModelIo;
use cops_providers::{HttpRequest, Live, ModelIo, RunRequest, Settings};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use support::{file_docs, Tmp};

/// Bir ısınma + 15 koşunun ortancası (ms) ve son sonuç.
fn measure(mut f: impl FnMut() -> Value) -> (f64, Value) {
    let mut out = f();
    let mut times: Vec<f64> = (0..15)
        .map(|_| {
            let start = Instant::now();
            out = f();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], out)
}

#[test]
#[ignore = "ölçüm: elle koşulur (~130 MiB geçici dosya, python3)"]
fn live_readers_against_python() {
    let t = Tmp::new();
    let root = t.path("");
    let pid = std::process::id();
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let start = stat[stat.rfind(')').unwrap() + 1..]
        .split_whitespace()
        .nth(19)
        .unwrap()
        .to_string();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/py/perf_readers.py");
    let python = Command::new("python3")
        .args([script, &root, &pid.to_string(), &start])
        .env("HOME", t.path("home"))
        .env("CLAUDEOPS_DIR", t.path("state"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .unwrap();
    assert!(
        python.status.success(),
        "{}",
        String::from_utf8_lossy(&python.stderr)
    );
    let python: Value = serde_json::from_slice(&python.stdout).unwrap();

    let settings = Settings::default();
    let paths = t.paths();
    let probe = t.probe();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let live = Live {
        settings: &settings,
        paths: &paths,
        probe: &probe,
        clock: Clock {
            now: now.as_secs_f64(),
            zone: Zone::Local,
        },
    };
    let (tail, back) = (t.path("kuyruk.jsonl"), t.path("geride.jsonl"));
    let rust = [
        (
            "model_son",
            measure(|| json!(live.last_assistant_model(&tail, None))),
        ),
        (
            "model_geride",
            measure(|| json!(live.last_assistant_model(&back, None))),
        ),
        (
            "istek_zamani_geride",
            measure(|| json!(live.last_real_request_epoch(&back).is_some())),
        ),
        (
            "arka_plan_kuyrugu",
            measure(|| json!(live.transcript_pending_path(Some(&tail)))),
        ),
        (
            "surec_kaydi_20",
            measure(|| json!(live.session_record_status(Some("s0")))),
        ),
    ];
    println!("| okuma | Rust ms | Python ms |\n|---|---|---|");
    for (name, (ms, result)) in rust {
        println!(
            "| {name} | {ms:.3} | {:.3} |",
            python[name][0].as_f64().unwrap()
        );
        assert_eq!(result, python[name][1], "{name}");
    }
}

/// Gerçek `ModelIo`nun çağrı başına maliyeti (yalnız loopback ve `/bin/echo`; Python karşılaştırması yok).
#[test]
#[ignore = "ölçüm: elle koşulur"]
fn model_io_call_overhead() {
    let t = Tmp::new();
    let io = RealModelIo::new(&t.paths(), t.env(&[]), file_docs(&t.paths()));
    let cache = t.write("codex.json", vec![b' '; 256 * 1024], 0o600);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/models", listener.local_addr().unwrap());
    // 16 istek (ısınma + 15), sonra iş parçacığı biter
    let server = std::thread::spawn(move || {
        for stream in listener.incoming().take(16) {
            let mut stream = stream.unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .unwrap();
        }
    });
    let run = RunRequest {
        argv: vec!["/bin/echo".into(), "m1".into()],
        timeout: Duration::from_secs(5),
        max_stdout: 1024,
    };
    let get = HttpRequest {
        url,
        headers: Vec::new(),
        timeout: Duration::from_secs(5),
        max_body: 1024,
    };
    let rows = [
        (
            "read_file_256k",
            measure(|| json!(io.read_file(&cache, 1 << 20).map(|b| b.len()))),
        ),
        (
            "run_stdout_echo",
            measure(|| json!(io.run_stdout(&run).map(|b| b.len()))),
        ),
        (
            "http_get_loopback",
            measure(|| json!(io.http_get(&get).map(|b| b.len()))),
        ),
    ];
    server.join().unwrap();
    println!("| çağrı | Rust ms |\n|---|---|");
    for (name, (ms, result)) in rows {
        println!("| {name} | {ms:.3} |");
        assert!(!result.is_null(), "{name}");
    }
}
