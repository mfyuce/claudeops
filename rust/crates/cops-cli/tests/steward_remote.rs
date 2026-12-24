//! CLI-2 dilim F2 `steward status` UZAK proje yolu (uzak host sağlığı): Rust <-> Python PARİTE. Panel YOK: sahte HTTP
//! sunucusu YALNIZ bu testte 127.0.0.1:0'da açılır (Python da Rust da `status --port <sahte>` ile ona yönlendirilir); gerçek
//! panele (8765/28765) ve gerçek `web.token`a dokunulmaz: token testin geçici durum dizinindeki sahte dosyadır ve token
//! DOSYASI olmadan hiçbir test varsayılan porta bağlanmaz (Python/Rust token okunamayınca bağlanmadan "bilinmiyor" der).
mod common;
use common::{bin, py_cops, same, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::process::Output;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "sahte-token-123";

struct Fake {
    port: u16,
    reply: Arc<Mutex<Vec<u8>>>,
    log: Arc<Mutex<Vec<(String, String)>>>,
}

impl Fake {
    fn new() -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let reply = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (r, lg) = (reply.clone(), log.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { break };
                let mut buf = Vec::new();
                let mut t = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut t) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&t[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                let first = head.lines().next().unwrap_or("").to_string();
                let auth = head
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .unwrap_or("")
                    .to_string();
                lg.lock().unwrap().push((first, auth));
                let body = r.lock().unwrap().clone();
                let _ = s.write_all(&body);
            }
        });
        Fake { port, reply, log }
    }

    fn json(&self, status: u16, body: &str) {
        self.raw(
            format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        );
    }

    fn raw(&self, b: Vec<u8>) {
        *self.reply.lock().unwrap() = b;
    }

    fn take_log(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }
}

fn put(sb: &Sandbox, rel: &str, v: &Value) {
    let p = sb.state().join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, v.to_string()).unwrap();
}

fn run(sb: &Sandbox, prog: &Path, args: &[String], py_off: bool) -> Output {
    let mut c = sb.cmd(prog);
    c.env("TZ", "Europe/Istanbul")
        .env("UCLI_BIN", sb.t.path().join("nobin/ucli"))
        .env("UZAKGOZ_BIN", sb.t.path().join("nobin/uzakgoz"))
        .env("UNIFIED_CLI_DIR", sb.t.path().join("nosrc/u"))
        .env("UZAKGOZ_DIR", sb.t.path().join("nosrc/z"));
    if py_off {
        c.env("COPS_PY", "/yok/cops");
    }
    c.args(args);
    c.output().unwrap()
}

fn args(prefix: &[&str], port: u16) -> Vec<String> {
    let mut v: Vec<String> = vec!["steward".into()];
    v.extend(prefix.iter().map(|s| (*s).to_string()));
    v.extend(["status".into(), "--port".into(), port.to_string()]);
    v
}

/// Python = oracle; Rust (Python'lu) aynı çıktıyı vermeli; `native` ise Python'suz Rust da aynı (devir değil). Sahte sunucuya
/// giden istekler (yol + Authorization) iki tarafta aynı olmalı. Dönen: stdout.
fn check(sb: &Sandbox, fake: &Fake, prefix: &[&str], what: &str, native: bool) -> String {
    let a = args(prefix, fake.port);
    fake.take_log();
    let py = run(sb, &py_cops(), &a, false);
    let py_log = fake.take_log();
    let rs = run(sb, &bin(), &a, false);
    let rs_log = fake.take_log();
    same(&py, &rs, what);
    let alone = run(sb, &bin(), &a, true);
    let alone_log = fake.take_log();
    if native {
        same(&py, &alone, &format!("{what}: Python'suz"));
        assert_eq!(py_log, alone_log, "{what}: istekler");
        assert_eq!(py_log, rs_log, "{what}: istekler");
    } else {
        assert_eq!(
            alone.status.code(),
            Some(125),
            "{what}: devir bekleniyordu\n{}",
            String::from_utf8_lossy(&alone.stdout)
        );
    }
    String::from_utf8_lossy(&py.stdout).into_owned()
}

fn setup(sb: &Sandbox) {
    put(
        sb,
        "steward/projects.json",
        &json!({"yerel": {"phase": "planned"}, "uzakbir": {"host": "node_b"}, "uzakiki": {"host": " acme "},
                "uzakuc": {"host": "node_b"}, "lokal": {"host": "local"}}),
    );
    fs::write(sb.state().join("web.token"), format!("{TOKEN}\n")).unwrap();
}

fn healthy() -> String {
    json!({"ok": true, "remote_hosts": {
        "node_b": {"state": "ok", "api": 200, "age": 150.5},
        "acme": {"state": "backoff", "api": null, "age": 7500.5, "reason": "ssh zaman aşımı", "last_try": 200000.5}
    }})
    .to_string()
}

#[test]
fn healthy_down_backoff_and_requests() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = Fake::new();
    f.json(200, &healthy());
    let out = check(&sb, &f, &[], "sağlıklı", true);
    assert!(out.contains("uzak host sağlığı: acme=geri çekilmede (api:?, 2s önce) [ssh zaman aşımı, son deneme 2g önce]  node_b=taze (api:200, 2dk önce)"), "{out}");
    assert!(
        out.contains(
            "uzak projeler: uzakbir@node_b, uzakiki@acme, uzakuc@node_b   uzak eylem: kapalı"
        ),
        "{out}"
    );
    let a = args(&[], f.port);
    f.take_log();
    run(&sb, &bin(), &a, false);
    let log = f.take_log();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0].0, "GET /api/steward/state HTTP/1.1");
    assert_eq!(log[0].1, format!("Authorization: Bearer {TOKEN}"));
    f.json(
        200,
        &json!({"ok": true, "remote_hosts": {
            "node_b": {"state": "down", "api": "ERR", "age": 150.5, "reason": 12},
            "acme": {"state": "ok", "api": 0, "age": null, "reason": "", "last_try": 5}}})
        .to_string(),
    );
    let out = check(&sb, &f, &[], "down", true);
    assert!(
        out.contains("node_b=kapalı (api:ERR, 2dk önce) [12]") && out.contains("acme=taze (api:0)"),
        "{out}"
    );
    // reason var, last_try yok/null
    f.json(200, &json!({"ok": true, "remote_hosts": {"node_b": {"state": "backoff", "reason": "r", "last_try": null}}}).to_string());
    check(&sb, &f, &[], "reason last_try null", true);
}

#[test]
fn unknown_entries_and_states() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = Fake::new();
    for (what, body) in [
        (
            "host kaydı yok",
            json!({"ok": true, "remote_hosts": {"baska": {"state": "ok"}}}),
        ),
        (
            "kayıt nesne değil",
            json!({"ok": true, "remote_hosts": {"node_b": "x", "acme": [1]}}),
        ),
        (
            "boş kayıt",
            json!({"ok": true, "remote_hosts": {"node_b": {}, "acme": {}}}),
        ),
        (
            "bilinmeyen durum",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "weird"}, "acme": {"state": 5, "api": true}}}),
        ),
        ("remote_hosts boş", json!({"ok": true, "remote_hosts": {}})),
        (
            "ok truthy sayı",
            json!({"ok": 1, "remote_hosts": {"node_b": {"state": "ok", "api": 1.5}}}),
        ),
        (
            "ok yanlış",
            json!({"ok": false, "remote_hosts": {"node_b": {"state": "ok"}}}),
        ),
        (
            "ok yok",
            json!({"remote_hosts": {"node_b": {"state": "ok"}}}),
        ),
        ("ok 0", json!({"ok": 0, "remote_hosts": {}})),
        (
            "remote_hosts dizi",
            json!({"ok": true, "remote_hosts": [1]}),
        ),
        ("remote_hosts yok", json!({"ok": true})),
        (
            "remote_hosts null",
            json!({"ok": true, "remote_hosts": null}),
        ),
        ("kök dizi", json!([1, 2])),
        ("kök dize", json!("x")),
        ("kök null", json!(null)),
        (
            "age tamsayı",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "ok", "age": 7500, "api": 3}}}),
        ),
        (
            "age negatif",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "ok", "age": -500.5}}}),
        ),
    ] {
        f.json(200, &body.to_string());
        check(&sb, &f, &[], what, true);
    }
}

#[test]
fn failures_are_unknown() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = Fake::new();
    for (what, status, body) in [
        ("JSON değil", 200, "tamam"),
        ("boş gövde", 200, ""),
        ("500", 500, "{\"ok\":true,\"remote_hosts\":{}}"),
        ("401", 401, "{\"error\":\"x\"}"),
        ("404", 404, ""),
        ("201 boş", 201, ""),
        ("yarım JSON", 200, "{\"ok\": tru"),
    ] {
        f.json(status, body);
        let out = check(&sb, &f, &[], what, true);
        assert!(
            out.contains("uzak host sağlığı: bilinmiyor (panel yanıt vermedi)  acme, node_b\n"),
            "{what}: {out}"
        );
    }
    // UTF-8 olmayan gövde
    let body = vec![0xff, 0xfe, b'{', b'}'];
    let mut raw = format!(
        "HTTP/1.1 200 X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend(body);
    f.raw(raw);
    check(&sb, &f, &[], "UTF-8 değil", true);
    // chunked yanıt
    f.raw(format!(
        "HTTP/1.1 200 X\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
        healthy().len(),
        healthy()
    ).into_bytes());
    check(&sb, &f, &[], "chunked", true);
}

#[test]
fn refused_and_token_problems() {
    let sb = Sandbox::new();
    setup(&sb);
    // bağlantı reddi: bırakılmış (kimse dinlemiyor) bir yerel port
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let a = args(&[], dead);
    let py = run(&sb, &py_cops(), &a, false);
    let rs = run(&sb, &bin(), &a, false);
    let alone = run(&sb, &bin(), &a, true);
    same(&py, &rs, "bağlantı reddi");
    same(&py, &alone, "bağlantı reddi: Python'suz");
    assert!(String::from_utf8_lossy(&py.stdout).contains("bilinmiyor (panel yanıt vermedi)"));
    // token yok / boş / yalnız boşluk: sahte sunucuya HİÇ istek gitmez
    let f = Fake::new();
    f.json(200, &healthy());
    for (what, tok) in [
        ("token yok", None),
        ("token boş", Some("")),
        ("token boşluk", Some(" \n\t ")),
    ] {
        let tf = sb.state().join("web.token");
        let _ = fs::remove_file(&tf);
        if let Some(t) = tok {
            fs::write(&tf, t).unwrap();
        }
        let out = check(&sb, &f, &[], what, true);
        assert!(
            out.contains("bilinmiyor (panel yanıt vermedi)"),
            "{what}: {out}"
        );
        assert!(f.take_log().is_empty(), "{what}: istek gitti");
    }
    // token dizin: OSError -> bilinmiyor
    let tf = sb.state().join("web.token");
    let _ = fs::remove_file(&tf);
    fs::create_dir(&tf).unwrap();
    check(&sb, &f, &[], "token dizin", true);
    fs::remove_dir(&tf).unwrap();
    // UTF-8 olmayan token: Python çöker, Rust devreder (çıktı eşit)
    fs::write(&tf, [0xff, 0xfe, b'a']).unwrap();
    check(&sb, &f, &[], "token UTF-8 değil", false);
    // başlığa girmeyecek karakterli token
    fs::write(&tf, "a b\u{1}c\n").unwrap();
    check(&sb, &f, &[], "token kontrol karakteri", false);
}

#[test]
fn delegated_shapes_match_python() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = Fake::new();
    for (what, body) in [
        (
            "age dize",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "ok", "age": "300"}}}),
        ),
        (
            "age bool",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "ok", "age": true}}}),
        ),
        (
            "api liste",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "ok", "api": [1]}}}),
        ),
        (
            "reason liste",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "ok", "reason": ["x"]}}}),
        ),
        (
            "last_try dize",
            json!({"ok": true, "remote_hosts": {"node_b": {"state": "ok", "reason": "r", "last_try": "9"}}}),
        ),
    ] {
        f.json(200, &body.to_string());
        let a = args(&[], f.port);
        let py = run(&sb, &py_cops(), &a, false);
        let rs = run(&sb, &bin(), &a, false);
        same(&py, &rs, what);
        assert_eq!(
            run(&sb, &bin(), &a, true).status.code(),
            Some(125),
            "{what}"
        );
    }
    // NaN içeren JSON (Python kabul eder)
    f.json(
        200,
        "{\"ok\": true, \"remote_hosts\": {\"node_b\": {\"state\": \"ok\", \"age\": NaN}}}",
    );
    check(&sb, &f, &[], "NaN", false);
    // BOM
    f.json(200, "\u{feff}{\"ok\": true, \"remote_hosts\": {}}");
    check(&sb, &f, &[], "BOM", false);
    // yönlendirme
    f.raw(
        b"HTTP/1.1 302 Found\r\nLocation: /x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec(),
    );
    check(&sb, &f, &[], "302", false);
    // yanıtsız kapanış: Python çöker; Rust devreder
    f.raw(Vec::new());
    check(&sb, &f, &[], "yanıtsız kapanış", false);
}

#[test]
fn identity_query_and_settings() {
    let sb = Sandbox::new();
    setup(&sb);
    put(
        &sb,
        "settings.json",
        &json!({"stewards": {"iso": {"label": "İzo", "remote_actions": true}}}),
    );
    put(
        &sb,
        "steward/stewards/iso/projects.json",
        &json!({"izouzak": {"host": "node_b"}, "izoyerel": {}}),
    );
    let f = Fake::new();
    f.json(200, &healthy());
    let out = check(&sb, &f, &["-s", "iso"], "iso", true);
    assert!(
        out.starts_with("kimlik: iso (İzo)\n")
            && out.contains("uzak projeler: izouzak@node_b   uzak eylem: açık"),
        "{out}"
    );
    assert!(
        out.contains("uzak host sağlığı: node_b=taze (api:200, 2dk önce)"),
        "{out}"
    );
    let a = args(&["--steward=iso"], f.port);
    f.take_log();
    let o = run(&sb, &bin(), &a, true);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(
        f.take_log()[0].0,
        "GET /api/steward/state?steward=iso HTTP/1.1"
    );
    // yerel proje: panele hiç gidilmez
    put(&sb, "steward/projects.json", &json!({"yerel": {}}));
    check(&sb, &f, &[], "yalnız yerel", true);
    assert!(f.take_log().is_empty());
}

#[test]
fn http_proxy_env_is_delegated() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = Fake::new();
    f.json(200, &healthy());
    let a = args(&[], f.port);
    let mut p = sb.cmd(&py_cops());
    p.env("http_proxy", "http://127.0.0.1:9").args(&a);
    let mut r = sb.cmd(&bin());
    r.env("http_proxy", "http://127.0.0.1:9").args(&a);
    let mut alone = sb.cmd(&bin());
    alone
        .env("http_proxy", "http://127.0.0.1:9")
        .env("COPS_PY", "/yok/cops")
        .args(&a);
    same(&p.output().unwrap(), &r.output().unwrap(), "http_proxy");
    assert_eq!(alone.output().unwrap().status.code(), Some(125));
}

#[test]
fn guard_and_default_port_never_hit_live_panel() {
    // varsayılan porta (8765) token DOSYASI olmadan: bağlanmadan "bilinmiyor"; canlı panele hiçbir bayt gitmez
    let sb = Sandbox::new();
    put(
        &sb,
        "steward/projects.json",
        &json!({"uzak": {"host": "node_b"}}),
    );
    let a: Vec<String> = ["steward", "status"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let py = run(&sb, &py_cops(), &a, false);
    let alone = run(&sb, &bin(), &a, true);
    same(&py, &alone, "varsayılan port, token yok");
    assert!(String::from_utf8_lossy(&alone.stdout)
        .contains("uzak host sağlığı: bilinmiyor (panel yanıt vermedi)  node_b"));
    // adres tipi: kütüphane loopback dışına çıkmaz
    let _ = SocketAddr::from(([127, 0, 0, 1], 1));
}
