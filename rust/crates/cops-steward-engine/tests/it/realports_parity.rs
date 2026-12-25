//! B3: `RealRemoteIo` (cops-hosts vekili, gerçek HTTP, 127.0.0.1) Python `web_steward._RemoteIO`/`_remote_rows`/`_remote_post`/`_RemoteTick`/
//! `_probe_stale_hosts`/`_remote_tick_done` ile aynı dönüş değerlerini ve AYNI istek günlüğünü (yöntem, yol, sorgu, gövde, içerik türü, token)
//! üretir; `orphan_summary_full` Python `periodic.orphan_summary()` ile aynı. Üretici: `parity/realports_golden.py` (oracle = main `py/`).
use cops_hosts::federation::{Federation, HostSource};
use cops_hosts::health::Breaker;
use cops_hosts::proxy::HostClient;
use cops_hosts::record::HostRecord;
use cops_hosts::status::HostStatus;
use cops_steward_engine::realports::{change_fields, RealRemoteIo};
use cops_steward_engine::realports_misc::orphan_summary_full;
use cops_steward_engine::remotesess::{remote_post, RemoteIo};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn golden() -> Value {
    serde_json::from_str(include_str!("../../fixtures/realports_golden.json")).unwrap()
}

// ── betikli sunucu (py `H` ile aynı betik) ──────────────────────────────────────────────────────────────────────────────
type Log = Arc<Mutex<Vec<Value>>>;

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let h = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(h, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn serve_one(mut s: TcpStream, routes: &Value, log: &Log) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut it = first.split(' ');
    let (method, target) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let mut clen = 0usize;
    let mut ctype = Value::Null;
    let mut bearer = Value::Null;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => clen = v.trim().parse().unwrap_or(0),
                "content-type" => ctype = json!(v.trim()),
                "authorization" => {
                    bearer = v
                        .trim()
                        .strip_prefix("Bearer ")
                        .map_or(Value::Null, |t| json!(t))
                }
                _ => {}
            }
        }
    }
    while buf.len() < head_end + clen {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body_raw = &buf[head_end..buf.len().min(head_end + clen)];
    let (path, qs) = target.split_once('?').unwrap_or((target, ""));
    let mut query = Map::new();
    for kv in qs.split('&').filter(|x| !x.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        query.entry(pct_decode(k)).or_insert(json!(pct_decode(v)));
    }
    let body = if body_raw.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(body_raw).unwrap_or(json!("<bad-json>"))
    };
    log.lock().unwrap().push(
        json!({"method": method, "path": path, "query": query, "body": body, "ctype": ctype, "bearer": bearer}),
    );
    let mut spec = routes
        .get(format!("{method} {path}"))
        .cloned()
        .unwrap_or(json!({"status": 404, "body": {"error": "no route"}}));
    if let Some(bt) = spec.get("by_token") {
        let tok = query
            .get("token")
            .and_then(Value::as_str)
            .or_else(|| bearer.as_str())
            .unwrap_or("");
        spec = bt
            .get(tok)
            .cloned()
            .unwrap_or_else(|| spec["default"].clone());
    }
    if spec.get("drop").is_some() {
        return;
    }
    if let Some(d) = spec.get("delay").and_then(Value::as_f64) {
        std::thread::sleep(Duration::from_secs_f64(d));
    }
    let data = match spec.get("raw").and_then(Value::as_str) {
        Some(r) => r.to_string(),
        None => spec["body"].to_string(),
    };
    let resp = format!(
        "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",
        spec["status"].as_u64().unwrap_or(200),
        data.len()
    );
    let _ = s.write_all(resp.as_bytes());
}

fn start_server(routes: Value) -> (u16, Log) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let log: Log = Arc::default();
    let lg = log.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (r, g) = (routes.clone(), lg.clone());
            std::thread::spawn(move || serve_one(s, &r, &g));
        }
    });
    (port, log)
}

struct Source(Vec<HostRecord>);
impl HostSource for Source {
    fn load(&self) -> Vec<HostRecord> {
        self.0.clone()
    }
    fn promote(&self, _: &str, _: &str) {}
}

// ── normalleştirme (py `norm_*`) ────────────────────────────────────────────────────────────────────────────────────────
fn norm_err(v: Value) -> Value {
    let mut v = v;
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        if let Some((head, _)) = e.split_once(" unreachable:") {
            v["error"] = json!(format!("{head} unreachable: <x>"));
        }
    }
    v
}

fn names(v: Option<&Value>) -> Value {
    Value::Array(
        v.and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|r| match r {
                        Value::Object(o) => o.get("name").cloned().unwrap_or(Value::Null),
                        _ => json!("<?>"),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    )
}

fn norm_status(st: Option<Map<String, Value>>, seed_values: &[f64]) -> Value {
    let Some(st) = st else { return Value::Null };
    let lo = st.get("last_ok_at").and_then(Value::as_f64).unwrap_or(0.0);
    let err = match st.get("error") {
        Some(Value::String(e)) if e.starts_with("http ") || e == "unexpected response shape" => {
            json!("<fetch-error>") // bilinen ileti farkı: cops-hosts durum kodunu önce denetler, Python gövde biçimini
        }
        other => other.cloned().unwrap_or(Value::Null),
    };
    json!({
        "ok": st.get("ok").and_then(Value::as_bool).unwrap_or(false),
        "error": err,
        "sessions": names(st.get("sessions")),
        "closed": names(st.get("closed")),
        "last_ok_at": if seed_values.contains(&lo) { json!(lo) } else { json!("recent") },
    })
}

fn norm_rows(r: Option<Vec<Map<String, Value>>>) -> Value {
    match r {
        None => Value::Null,
        Some(rows) => Value::Array(
            rows.iter()
                .map(|r| r.get("name").cloned().unwrap_or(Value::Null))
                .collect(),
        ),
    }
}

fn hs(seed: &Value) -> HostStatus {
    let arr = |k: &str| {
        seed.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    HostStatus {
        ok: true,
        sessions: arr("sessions"),
        closed: arr("closed"),
        ..HostStatus::default()
    }
}

#[test]
fn remote_io_matches_python() {
    let g = golden();
    let (port, log) = start_server(g["routes"].clone());
    let hosts: Vec<HostRecord> = g["hosts"]
        .as_object()
        .unwrap()
        .values()
        .map(|h| {
            HostRecord::from_value(&json!({
                "name": h["name"], "base_url": format!("http://127.0.0.1:{port}"), "token": h["token"]
            }))
            .unwrap()
        })
        .collect();
    let fed = Federation::new(Arc::new(HostClient::default()), Arc::new(Source(hosts)));
    // tohum (py `_record_poll_result` ile aynı çağrı dizisi)
    for (h, s) in g["seeds"].as_object().unwrap() {
        let at = s["at"].as_f64().unwrap_or(0.0);
        match s["kind"].as_str().unwrap() {
            "ok" => fed.book.record(h, hs(s), at),
            "stale_error" => {
                fed.book.record(h, hs(s), at);
                for i in 0..5 {
                    fed.book.record(
                        h,
                        HostStatus::failed(s["error"].as_str().unwrap()),
                        at + 1.0 + f64::from(i),
                    );
                }
            }
            "fail_first" => {
                fed.book
                    .record(h, HostStatus::failed(s["error"].as_str().unwrap()), at)
            }
            _ => {}
        }
    }
    let seed_values: Vec<f64> = g["seed_values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .unwrap();
    let now = Arc::new(Mutex::new(0.0f64));
    let nowc = now.clone();
    let mut io = RealRemoteIo::new(fed, rt.handle().clone(), Arc::new(Breaker::default()))
        .with_clock(Arc::new(move || *nowc.lock().unwrap()));
    let all: Vec<&str> = vec!["hA", "hB", "hC", "hD", "hE", "hF", "hG", "hH", "hI", "hX"];
    let strs = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect()
    };
    let mut diffs = Vec::new();
    for (i, (o, want)) in g["ops"]
        .as_array()
        .unwrap()
        .iter()
        .zip(g["results"].as_array().unwrap())
        .enumerate()
    {
        if o["op"] == "mark" {
            continue;
        }
        let t = o["now"].as_f64().unwrap();
        *now.lock().unwrap() = t;
        let n0 = log.lock().unwrap().len();
        let res: Value = match o["op"].as_str().unwrap() {
            "status_any" => Value::Object(
                all.iter()
                    .map(|h| (h.to_string(), norm_status(io.status_any(h), &seed_values)))
                    .collect(),
            ),
            "status_fresh" => Value::Object(
                all.iter()
                    .map(|h| (h.to_string(), norm_status(io.status_fresh(h), &seed_values)))
                    .collect(),
            ),
            "rows" => Value::Object(
                all.iter()
                    .map(|h| (h.to_string(), norm_rows(io.rows(h))))
                    .collect(),
            ),
            "begin_tick" => {
                io.begin_tick(&strs(&o["hosts"]), t);
                json!({"fresh": io.fresh_hosts().into_iter().collect::<Vec<_>>()})
            }
            "end_tick" => Value::Array(
                io.end_tick()
                    .iter()
                    .map(|c| json!(["remote_unreachable", Value::Object(change_fields(c))]))
                    .collect(),
            ),
            "get" => {
                let (b, s) = io.get_raw(
                    o["host"].as_str().unwrap(),
                    o["path"].as_str().unwrap(),
                    &o["params"],
                    o["timeout"].as_f64().unwrap(),
                );
                json!([norm_err(b), s])
            }
            "post" => {
                let (b, s) = io.post_raw(
                    o["host"].as_str().unwrap(),
                    o["path"].as_str().unwrap(),
                    &o["body"],
                    o["timeout"].as_f64().unwrap(),
                );
                json!([norm_err(b), s])
            }
            "remote_post" => norm_err(remote_post(
                &mut io,
                o["host"].as_str().unwrap(),
                o["path"].as_str().unwrap(),
                &o["body"],
                o["timeout"].as_f64().unwrap(),
            )),
            "probe" => {
                let _ = io.take_recovered_down();
                let rec = io.probe_stale_hosts();
                json!({"recovered": rec, "recovered_down": io.take_recovered_down(),
                       "fresh": io.fresh_hosts().into_iter().collect::<Vec<_>>()})
            }
            "refresh" => {
                io.refresh(o["host"].as_str().unwrap());
                json!({"fresh": io.fresh_hosts().into_iter().collect::<Vec<_>>()})
            }
            "host_rows" => Value::Array(
                io.host_rows(&strs(&o["hosts"]), t)
                    .into_iter()
                    .map(|r| {
                        json!({"name": r["name"], "ok": r["ok"], "polled_ok": r["polled_ok"], "backoff": r["backoff"]})
                    })
                    .collect(),
            ),
            other => panic!("bilinmeyen adım {other}"),
        };
        let reqs = Value::Array(log.lock().unwrap()[n0..].to_vec());
        let w = &want["res"];
        if &res != w {
            diffs.push(format!(
                "#{i} {} {}: sonuç\n  Rust:   {res}\n  Python: {w}",
                o["op"],
                o.get("path").unwrap_or(&Value::Null)
            ));
        }
        if reqs != want["log"] {
            diffs.push(format!(
                "#{i} {}: istek günlüğü\n  Rust:   {reqs}\n  Python: {}",
                o["op"], want["log"]
            ));
        }
    }
    assert!(
        diffs.is_empty(),
        "{} fark\n{}",
        diffs.len(),
        diffs.join("\n")
    );
}

#[test]
fn orphan_summary_matches_python() {
    let g = golden();
    for c in g["orphans"].as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        if let Some(t) = c["state"].as_str() {
            std::fs::write(dir.path().join("periodic_state.json"), t).unwrap();
        }
        assert_eq!(
            orphan_summary_full(dir.path()),
            c["summary"],
            "{}",
            c["name"]
        );
    }
}
