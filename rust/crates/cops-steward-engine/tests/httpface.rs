//! C8d dilim 10: `cops-stewardd` HTTP yüzü. Saf `route` + gerçek loopback soketi (gizli başlık, yalnız GET, loopback dışı bağlanmaz).
use cops_steward_engine::httpface::{bind, route, serve, Ctx};
use cops_steward_engine::shadowdb::{ShadowDb, ShadowRow};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;

fn ctx(d: &std::path::Path, secret: &str) -> Ctx {
    std::fs::write(d.join("settings.json"), r#"{"steward": {"enabled": true}}"#).unwrap();
    let db = ShadowDb::open(&d.join("steward_engine.db")).unwrap();
    db.mem_put("default", "last_tick", &json!({"at": 5.0}), 5.0)
        .unwrap();
    db.insert(&ShadowRow {
        sid: "default".into(),
        at: 7.0,
        mode: "act".into(),
        actions: "[{\"kind\":\"x\"}]".into(),
        dry: "[]".into(),
        logs: "[]".into(),
        gaps: "[]".into(),
        ..ShadowRow::default()
    })
    .unwrap();
    Ctx {
        state_dir: d.to_path_buf(),
        db_path: d.join("steward_engine.db"),
        secret: secret.into(),
    }
}

#[test]
fn routes_and_auth() {
    let tmp = tempfile::tempdir().unwrap();
    let c = ctx(tmp.path(), "s3cret");
    assert_eq!(route(&c, "GET", "/healthz", None).0, 200);
    assert_eq!(route(&c, "GET", "/api/steward/engine/status", None).0, 401);
    assert_eq!(
        route(&c, "GET", "/api/steward/engine/status", Some("yanlis")).0,
        401
    );
    let (code, b) = route(
        &c,
        "GET",
        "/api/steward/engine/status?steward=default",
        Some("s3cret"),
    );
    assert_eq!(code, 200);
    assert_eq!(b["stewards"][0]["engine"], "python");
    assert_eq!(b["stewards"][0]["last_tick"]["at"], 5.0);
    let (code, b) = route(
        &c,
        "GET",
        "/api/steward/shadow?steward=default&n=5",
        Some("s3cret"),
    );
    assert_eq!(
        (code, b["stewards"][0]["ticks"][0]["actions"].clone()),
        (200, json!(1))
    );
    assert_eq!(
        route(
            &c,
            "GET",
            "/api/steward/shadow?steward=bad%20id",
            Some("s3cret")
        )
        .0,
        400
    );
    // `/api/steward/*` yazımı 404 (+ "Python'a" işareti); öbür yollar 405
    assert_eq!(
        route(&c, "POST", "/api/steward/shadow", Some("s3cret")).0,
        404
    );
    assert_eq!(route(&c, "POST", "/yok", Some("s3cret")).0, 405);
    assert_eq!(route(&c, "GET", "/yok", Some("s3cret")).0, 404);
    // gizli boş: hiçbir uç açılmaz
    let c0 = Ctx {
        secret: String::new(),
        ..c
    };
    assert_eq!(route(&c0, "GET", "/api/steward/shadow", Some("")).0, 401);
}

#[test]
fn socket_serves_json_and_rejects_non_loopback() {
    let tmp = tempfile::tempdir().unwrap();
    let c = ctx(tmp.path(), "k");
    assert!(bind("0.0.0.0:0").is_err());
    let l = bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || serve(l, c));
    let get = |hdr: &str| {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "GET /api/steward/engine/status?steward=default HTTP/1.1\r\nHost: x\r\n{hdr}\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    };
    let ok = get("X-Cops-Front-Secret: k\r\n");
    assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
    let body: Value = serde_json::from_str(ok.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["ok"], true);
    assert!(get("").starts_with("HTTP/1.1 401"));
    // cops-ep-steward salt okuma ucu: gizliyle 200, gizlisiz 401
    let read = |hdr: &str| {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "GET /api/steward/questions HTTP/1.1\r\nHost: x\r\n{hdr}\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    };
    let q = read("X-Cops-Front-Secret: k\r\n");
    assert!(q.starts_with("HTTP/1.1 200"), "{q}");
    assert!(read("").starts_with("HTTP/1.1 401"));
    // sunulmayan yazım: gövde boşaltılır, copsd vekili için "Python'a" işareti
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "POST /api/steward/answer HTTP/1.1\r\nHost: x\r\nX-Cops-Front-Secret: k\r\nContent-Length: 2\r\n\r\n{{}}"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 404"), "{out}");
    assert!(out.contains("x-cops-stewardd: pass"), "{out}");
}

/// R1-12: kimliksiz bağlantılar bütün yerleri tutsa da istek yanıtsız düşmez (503 + "Python'a") ve yerler toplam süre dolunca boşalır.
#[test]
fn full_house_answers_busy_and_slow_senders_are_cut_off() {
    use std::time::{Duration, Instant};
    let tmp = tempfile::tempdir().unwrap();
    let c = ctx(tmp.path(), "k");
    let l = bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || serve(l, c));
    let start = Instant::now();
    let mut slow: Vec<TcpStream> = (0..16).map(|_| TcpStream::connect(addr).unwrap()).collect();
    let ask = || {
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "POST /api/steward/answer HTTP/1.1\r\nHost: x\r\nX-Cops-Front-Secret: k\r\nContent-Length: 2\r\n\r\n{{}}"
        )
        .unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    };
    let busy = ask();
    assert!(busy.starts_with("HTTP/1.1 503"), "{busy}");
    assert!(busy.contains("x-cops-stewardd: pass"), "{busy}");
    // yavaş gönderenler: sık sık birer bayt; okuma başına süre hiç dolmaz
    let freed = loop {
        for s in &mut slow {
            let _ = s.write_all(b"G");
        }
        std::thread::sleep(Duration::from_millis(500));
        if ask().starts_with("HTTP/1.1 404") {
            break start.elapsed();
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "yavaş bağlantılar yer tutmayı sürdürüyor"
        );
    };
    assert!(freed >= Duration::from_secs(4), "{freed:?}");
}
