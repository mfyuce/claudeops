//! C8d dilim 10: `cops-stewardd` HTTP yüzü. Saf `route` + gerçek loopback soketi (gizli başlık, yalnız GET, loopback dışı bağlanmaz).
use cops_steward_core::types::World;
use cops_steward_engine::httpface::{bind, read_endpoint, route, serve, Ctx};
use cops_steward_engine::realports_get::{factory, GetEnv, RemoteReads, RuntimeBook};
use cops_steward_engine::shadowdb::{ShadowDb, ShadowRow};
use cops_steward_engine::tickloop::TickReport;
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;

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
        plus: None,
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

/// Uzak önbellek sahtesi: `yuhem`de `uzak`ın oturumu çalışıyor.
struct FakeRemote;
impl RemoteReads for FakeRemote {
    fn running(&self, world: &World) -> Vec<Map<String, Value>> {
        assert_eq!(world.hosts.get("uzak").map(String::as_str), Some("yuhem"));
        let row = json!({"name": "uzak20261223", "cwd": "/u", "cli": "claude", "model": "", "host": "yuhem"});
        vec![row.as_object().cloned().unwrap()]
    }
    fn health(&self, hosts: &[String]) -> Value {
        assert_eq!(hosts, ["yuhem".to_string()]);
        json!({"yuhem": {"state": "ok", "api": null, "age": 3}})
    }
}

/// Gerçek kapılar, tamamı geçici dizinde (`/proc` yerine boş dizin; tmux'a gidilmez).
fn with_ports(
    c: &Ctx,
    tmp: &Path,
    book: &Arc<RuntimeBook>,
    remote: Option<Arc<dyn RemoteReads>>,
) -> Ctx {
    let proc_root = tmp.join("proc");
    std::fs::create_dir_all(&proc_root).unwrap();
    let mut env = GetEnv::new(
        &tmp.join("home").to_string_lossy(),
        &c.state_dir,
        cops_tmux::Tmux::with_socket("cops-httpface-test-yok"),
        book.clone(),
        remote,
    );
    env.scan.proc_root = proc_root;
    Ctx {
        plus: Some(factory(env)),
        ..c.clone()
    }
}

fn get(c: &Ctx, target: &str) -> Option<Value> {
    let (code, _, body) = read_endpoint(c, "GET", target, Some("k"))?;
    assert_eq!(code, 200, "{target}");
    Some(serde_json::from_slice(&body).unwrap())
}

const RUST: &str = r#"{"steward": {"enabled": true, "engine": "rust"}}"#;

fn note(book: &RuntimeBook) {
    let row = ShadowRow {
        sid: "default".into(),
        at: 1700000000.5,
        mode: "act".into(),
        actions: "[]".into(),
        dry: r#"[{"kind": "nudge"}]"#.into(),
        idle_why: Some(r#"{"p1": {"code": "busy", "text": "sürüyor", "detail": ""}}"#.into()),
        ..ShadowRow::default()
    };
    let rep = TickReport {
        sid: "default".into(),
        state: "applied".into(),
        forced_observe: false,
        results: vec![json!({"kind": "start"}), json!({"kind": "stop"})],
        error: String::new(),
        kick: false,
    };
    book.note("engine", &row, &rep);
}

/// Dilim 75: canlı kapılı uçlar gerçek `GetPorts` ile; bilinmeyen her durum Python'a (`None` = 404 + "Python'a").
#[test]
fn plus_endpoints_use_real_ports_and_pass_when_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let proj = tmp.path().join("proj/p1");
    std::fs::create_dir_all(state.join("steward")).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    let base = ctx(&state, "k");
    let w = |rel: &str, text: &str| std::fs::write(state.join(rel), text).unwrap();
    w("settings.json", RUST);
    w(
        "steward/projects.json",
        r#"{"p1": {"phase": "planned", "priority": 1}}"#,
    );
    w(
        "steward/questions.json",
        r#"[{"id": "q1", "project": "p1", "text": "soru", "created_at": 5, "status": "open", "key": "GIZLI-ANAHTAR"}]"#,
    );
    w(
        "roster.tsv",
        &format!("name\tcwd\tmodel\np1\t{}\tm\n", proj.display()),
    );
    w("models.tsv", "name\tmodel\np1\tm\n");
    std::fs::write(proj.join("TODO.md"), "- [ ] bir\n- [x] iki\n- [ ] üç\n").unwrap();
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(&proj)
        .status()
        .unwrap();
    assert!(git.success());

    let book = Arc::new(RuntimeBook::default());
    // kapı bağlı değilse hiçbiri sunulmaz
    assert!(get(&base, "/api/steward/state").is_none());
    let c = with_ports(&base, tmp.path(), &book, None);
    // süreç belleği yok (henüz tick koşmadı): `state`/`list` Python'a, belgeye dayananlar burada
    assert!(get(&c, "/api/steward/state").is_none());
    assert!(get(&c, "/api/steward/list").is_none());
    for p in ["projects", "jobs", "services", "summary"] {
        assert_eq!(
            get(&c, &format!("/api/steward/{p}")).unwrap()["ok"],
            true,
            "{p}"
        );
    }
    note(&book);
    let s = get(&c, "/api/steward/state?steward=default").unwrap();
    assert_eq!(
        s["summary"]["last_tick"],
        json!({"at": 1700000000.5, "trigger": "engine", "actions": 2, "dry": 1, "error": ""})
    );
    assert_eq!(s["projects"][0]["why"]["code"], "busy");
    assert_eq!(s["projects"][0]["why"]["at"], 1700000000.5);
    assert_eq!(s["projects"][0]["open_todo"], 2);
    assert_eq!(s["running"], json!([]));
    assert_eq!(s["questions"][0]["id"], "q1");
    let cx = get(&c, "/api/steward/context?name=p1").unwrap();
    assert!(cx["git"].as_str().unwrap().starts_with("## "), "{cx}");
    assert_eq!(cx["questions"][0]["id"], "q1");
    // `/q/<id>?k=` anahtarı hiçbir GET görünümünde yok
    for v in [&s, &cx] {
        assert!(!v.to_string().contains("GIZLI-ANAHTAR"));
    }
    assert_eq!(
        get(&c, "/api/steward/list").unwrap()["stewards"][0]["id"],
        "default"
    );
    // kart kilidi Python'da; uzak host isteği; gizlisiz istek; yazım
    assert!(get(&c, "/api/steward/cards").is_none());
    assert!(get(&c, "/api/steward/projects?host=yuhem").is_none());
    assert!(read_endpoint(&c, "GET", "/api/steward/state", None).is_none());
    assert!(read_endpoint(&c, "POST", "/api/steward/state", Some("k")).is_none());

    // uzak proje: önbellek yoksa Python'a, varsa satır + sağlık
    w(
        "steward/projects.json",
        r#"{"p1": {"phase": "planned", "priority": 1}, "uzak": {"phase": "planned", "priority": 2, "host": "yuhem"}}"#,
    );
    assert!(get(&c, "/api/steward/state").is_none());
    let r = with_ports(&base, tmp.path(), &book, Some(Arc::new(FakeRemote)));
    let s = get(&r, "/api/steward/state").unwrap();
    assert_eq!(s["remote_hosts"]["yuhem"]["state"], "ok");
    assert_eq!(s["running"][0]["host"], "yuhem");
    assert_eq!(s["projects"][1]["running"], true);
    assert!(s["projects"][1].get("open_todo").is_none());

    // kimlik Python'a dönünce süreç belleği sunulmaz
    w("settings.json", r#"{"steward": {"enabled": true}}"#);
    assert!(get(&r, "/api/steward/state").is_none());
    w("settings.json", RUST);
    book.forget("default");
    assert!(get(&r, "/api/steward/state").is_none());
}
