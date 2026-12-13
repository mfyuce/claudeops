//! CLI-2 `steward service list|jobs list|jobs show`: Rust <-> Python PARİTE (stdout, stderr, çıkış kodu).
//! Sahte belgeler geçici CLAUDEOPS_DIR altında (dosya ve db kipi); gerçek `~/.claude`, panel, ağ yok. Rust hiçbir şey
//! yazmaz. Zamana bağlı çıktılar "şimdi - sabit" ile, birim sınırlarından uzak değerlerle yazılır.
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;
use std::path::Path;

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn ago(secs: f64) -> String {
    format!("{:.1}", now() - secs)
}

fn sdir(sb: &Sandbox) -> std::path::PathBuf {
    let d = sb.state().join("steward");
    fs::create_dir_all(&d).unwrap();
    d
}

fn put(sb: &Sandbox, name: &str, body: &[u8]) {
    let p = sdir(sb).join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(b) = fs::read(&p) {
                out.push((p.strip_prefix(root).unwrap().display().to_string(), b));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn check(sb: &Sandbox, args: &[&str], expect_rust: bool, what: &str) {
    let py = sb.run(&py_cops(), args);
    let after_py = snapshot(&sb.state());
    let rs = sb.run(&bin(), args);
    same(&py, &rs, &format!("{what}: {args:?}"));
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(args);
    let alone = c.output().unwrap();
    if expect_rust {
        same(&py, &alone, &format!("{what}: Python'suz {args:?}"));
    } else {
        assert_eq!(
            alone.status.code(),
            Some(125),
            "{what}: {args:?} devredilmeliydi: {}",
            String::from_utf8_lossy(&alone.stderr)
        );
    }
    assert_eq!(
        after_py,
        snapshot(&sb.state()),
        "{what}: Rust durum dizinini değiştirdi {args:?}"
    );
}

use std::os::unix::fs::PermissionsExt;

fn token(sb: &Sandbox, name: &str, mode: u32) -> String {
    let p = sb.home().join(name);
    fs::write(&p, "gizli").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
    p.display().to_string()
}

fn services_json(sb: &Sandbox) -> String {
    let ok = token(sb, "tok600", 0o600);
    let open = token(sb, "tok644", 0o644);
    let home = sb.home().join("tilde").display().to_string();
    fs::write(&home, "x").unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o600)).unwrap();
    format!(
        r#"{{
 "varaka": {{"url":"http://127.0.0.1:9/","auth":{{"kind":"bearer","token_file":"{ok}"}},"match":"prefix"}},
 "acik": {{"url":"https://x.example/y","auth":{{"token_file":"{open}"}},"match":"exact"}},
 "yok": {{"url":"http://h","auth":{{"token_file":"/yok/token"}}}},
 "tilde": {{"url":"http://t","auth":{{"token_file":"~/tilde"}},"match":""}},
 "auth_yok": {{"url":"http://a"}},
 "Gecersiz": {{"url":"x"}},
 "nesne_degil": 5
}}"#
    )
}

#[test]
fn service_list() {
    let sb = Sandbox::new();
    let a = &["steward", "service", "list"];
    check(&sb, a, true, "belge yok");
    check(&sb, &["steward", "service"], true, "alt komutsuz");
    put(&sb, "services.json", b"{}");
    check(&sb, a, true, "boş");
    put(&sb, "services.json", b"[1]");
    check(&sb, a, true, "kök liste");
    let j = services_json(&sb);
    put(&sb, "services.json", j.as_bytes());
    check(&sb, a, true, "çok servis");
    check(
        &sb,
        &["steward", "-s", "default", "service", "list"],
        true,
        "-s ile",
    );
    put(&sb, "services.json", br#"{"a":{"url":5}}"#);
    check(&sb, a, false, "url dize değil");
    put(&sb, "services.json", b"{bozuk");
    check(&sb, a, false, "bozuk belge");
}

fn jobs_json() -> String {
    format!(
        r#"[
 {{"id":"j1","service":"varaka","state":"running","project":"cops","kind":"embed","created_at":{a}}},
 {{"id":2,"service":"varaka","state":"done","project":"kitap","kind":"sql_readonly","created_at":{b}}},
 {{"id":3,"service":"varaka","state":"done","project":"kitap","kind":"embed","delivered":true,"created_at":{c}}},
 {{"id":4,"service":"varaka","state":"awaiting_approval","project":"şç","kind":"import_registry","created_at":{d}}},
 {{"id":5,"service":"varaka","state":"awaiting_approval","notified":["awaiting_approval"],"project":"cops","kind":"embed","created_at":{e}}},
 {{"id":6,"service":"baska","state":"retrying","created_at":{f}}},
 {{"id":7,"state":"failed","attempts":5,"project":"x","kind":"y"}},
 {{"id":"uzun-kimlik-uzun","service":"varaka-uzun-ad","state":"cancelled","project":"cok-uzun-proje-adi","kind":"cok-uzun-is-turu-adi-x","created_at":{a}}},
 "nesne degil",
 {{"id":"j1","service":"baska","state":"queued","created_at":{g}}}
]"#,
        a = ago(150.0),
        b = ago(7500.0),
        c = ago(3.0 * 86400.0 + 5000.0),
        d = ago(420.0),
        e = ago(420.0),
        f = ago(150.0),
        g = ago(150.0)
    )
}

#[test]
fn jobs_list_and_show() {
    let sb = Sandbox::new();
    check(&sb, &["steward", "jobs"], true, "belge yok");
    put(&sb, "jobs.json", b"[]");
    check(&sb, &["steward", "jobs"], true, "boş");
    put(&sb, "jobs.json", b"{}");
    check(
        &sb,
        &["steward", "jobs", "list", "--all"],
        true,
        "kök nesne",
    );
    put(&sb, "jobs.json", jobs_json().as_bytes());
    for a in [
        &["steward", "jobs"][..],
        &["steward", "jobs", "list"],
        &["steward", "jobs", "list", "--all"],
        &["steward", "jobs", "list", "--state", "done"],
        &["steward", "jobs", "list", "--state", "yok_durum"],
        &["steward", "jobs", "list", "--all", "--state", "running"],
        &["steward", "jobs", "list", "--state", "retrying", "--all"],
        &["steward", "jobs", "show", "j1"],
        &["steward", "jobs", "show", "j1", "--service", "baska"],
        &["steward", "jobs", "show", "--service", "varaka", "j1"],
        &["steward", "jobs", "show", "2"],
        &["steward", "jobs", "show", "7"],
        &["steward", "jobs", "show", "yok"],
        &["steward", "jobs", "show", "j1", "--service", "yok"],
    ] {
        check(&sb, a, true, "iş listesi");
    }
    put(
        &sb,
        "jobs.json",
        br#"[{"id":1,"state":"done","created_at":"5"}]"#,
    );
    check(
        &sb,
        &["steward", "jobs", "list", "--all"],
        false,
        "created_at dize",
    );
    put(&sb, "jobs.json", br#"[{"id":1.5,"state":"done"}]"#);
    check(
        &sb,
        &["steward", "jobs", "list", "--all"],
        false,
        "ondalıklı kimlik",
    );
    put(&sb, "jobs.json", b"{bozuk");
    check(&sb, &["steward", "jobs", "list"], false, "bozuk belge");
}

#[test]
fn delegated_forms() {
    let sb = Sandbox::new();
    for a in [
        &["steward", "jobs", "kinds"][..],
        &["steward", "jobs", "poll"],
        &["steward", "jobs", "list", "--al"],
        &["steward", "jobs", "list", "--all", "--all"],
        &["steward", "jobs", "show"],
        &["steward", "service", "rm", "yok"],
        &["steward", "-s", "yok", "jobs"],
    ] {
        check(&sb, a, false, "devir");
    }
}
