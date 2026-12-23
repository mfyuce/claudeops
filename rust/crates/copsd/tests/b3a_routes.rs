//! B3a-1 (`docs/rs-ep-hosts.md`): uzak host vekilinin copsd kaydı.
//!
//! - Etkinleştirme dosyası YOKKEN rota tablosu, bu iz hiç yokmuş gibi BİREBİR aynı (canlı davranış sıfır değişim).
//! - Dosya varken 15 uç eklenir (yerel dalı olanlarda ikinci aday, yerel önce); çok kullanıcıda hiçbiri.
//! - Her B3a rotası `cops-parity/requests/b3a-remote.json`da `expect: local` ile kapsanır.
//! - İkili: sahte uzak panel (loopback) + kapalı Python portu; `front_force_proxy` + SIGHUP uç bazında Python'a verir ve geri
//!   alır, etkinleştirme dosyasını silmek restart'sız Python'a verir, `/api/front/stats` iki yönü sayar.
use cops_proxy::routes::RouteTable;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{spawn_listening, CLOSED_PORT};

const TOKEN: &str = "b3a-tok-NOT-REAL";

fn ctx(env: &cops_state::TestEnv, multi_user: bool) -> copsd::routes::RouteCtx {
    let root = env.dir().root().to_path_buf();
    let mut ctx = copsd::routes::RouteCtx::new(root, env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    ctx.tmux =
        cops_tmux::Tmux::with_socket(format!("cxb3a-{}", std::process::id())).tmpdir(env.root());
    ctx.multi_user = multi_user;
    ctx
}

fn routes(env: &cops_state::TestEnv, multi_user: bool) -> Vec<(&'static str, &'static str)> {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &ctx(env, multi_user));
    t.routes().collect()
}

fn activation(env: &cops_state::TestEnv) -> PathBuf {
    env.dir().root().join(cops_ep_hosts::ACTIVATION_FILE)
}

#[test]
fn no_activation_file_means_identical_table() {
    let env = cops_state::TestEnv::new().unwrap();
    let off = routes(&env, false);
    for ep in cops_ep_hosts::Endpoint::ALL {
        let n = off
            .iter()
            .filter(|(m, p)| *m == "GET" && *p == ep.path())
            .count();
        assert_eq!(n, usize::from(ep.has_local_hook()), "{ep:?}: {off:?}");
    }
    std::fs::write(activation(&env), "").unwrap();
    let on = routes(&env, false);
    // eklenenler çıkarılınca sıra dahil aynı tablo
    let mut rest = on.clone();
    for ep in cops_ep_hosts::Endpoint::ALL {
        let last = rest
            .iter()
            .rposition(|(m, p)| *m == "GET" && *p == ep.path())
            .unwrap_or_else(|| panic!("{ep:?} kaydedilmedi: {on:?}"));
        rest.remove(last);
    }
    assert_eq!(rest, off);
    assert_eq!(on.len(), off.len() + cops_ep_hosts::Endpoint::ALL.len());
    // çok kullanıcı: dosya olsa da kayıt yok
    let mu_on = routes(&env, true);
    std::fs::remove_file(activation(&env)).unwrap();
    assert_eq!(mu_on, routes(&env, true));
    // dizin olan "dosya" etkinleştirmez
    std::fs::create_dir(activation(&env)).unwrap();
    assert_eq!(routes(&env, false), off);
}

/// Yerel kanca (B2a) önce: yerel istek yerel dalda, uzak istek B3a'da cevaplanır (ikinci aday sırası).
#[test]
fn local_hooks_stay_first() {
    let env = cops_state::TestEnv::new().unwrap();
    std::fs::write(activation(&env), "").unwrap();
    let on = routes(&env, false);
    let idx: Vec<usize> = on
        .iter()
        .enumerate()
        .filter(|(_, (m, p))| *m == "GET" && *p == "/api/term/output")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(idx.len(), 2, "{on:?}");
}

const REMOTE_CASES: &str = include_str!("../../cops-parity/requests/b3a-remote.json");

#[test]
fn every_b3a_route_has_a_remote_parity_case() {
    let cases = cops_parity::config::parse(REMOTE_CASES).unwrap();
    for ep in cops_ep_hosts::Endpoint::ALL {
        assert!(
            cases.iter().any(|c| c.expect_local
                && c.method == "GET"
                && c.path.split('?').next() == Some(ep.path())
                && !cops_ep_state::local_host(c.path.split_once('?').map_or("", |x| x.1))),
            "{ep:?}: uzak host'lu `expect: local` parite isteği yok"
        );
    }
    for c in &cases {
        assert!(c.expect_local, "{}", c.name);
        assert!(
            cops_ep_hosts::Endpoint::ALL
                .iter()
                .any(|e| c.path.split('?').next() == Some(e.path())),
            "{}: B3a ucu değil",
            c.name
        );
    }
}

// ---- ikili --------------------------------------------------------------------------------------------------------

struct TmpDir(PathBuf);

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Sahte uzak panel: her isteğe `{"ok": true, "echo": "<istek hedefi>"}` (token gizlenir).
fn fake_remote() -> u16 {
    let ln = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = ln.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut c in ln.incoming().flatten() {
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match c.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                }
            }
            let head = String::from_utf8_lossy(&buf).to_string();
            let target = head
                .split(' ')
                .nth(1)
                .unwrap_or("")
                .replace("rtok-NOT-REAL", "R");
            let body = format!(r#"{{"ok": true, "echo": "{target}"}}"#);
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

fn req(port: u16, path: &str, extra: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: x\r\nX-Cops-Parity: 1\r\nAuthorization: Bearer {TOKEN}\r\n{extra}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn binary_remote_proxy_force_proxy_sighup_and_switch() {
    let dir = TmpDir(std::env::temp_dir().join(format!("copsd-b3a-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("home")).unwrap();
    let tok = dir.0.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    let rp = fake_remote();
    let hosts = dir.0.join("hosts.json");
    std::fs::write(
        &hosts,
        format!(
            r#"[{{"name": "far", "base_url": "http://127.0.0.1:{rp}", "token": "rtok-NOT-REAL"}}]"#
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hosts, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(dir.0.join(cops_ep_hosts::ACTIVATION_FILE), "").unwrap();
    // yerel dosya gezgini de açık: uzak `host` istekleri yine uzak vekile (ikinci aday) gitmeli
    std::fs::write(dir.0.join(cops_ep_files::browse::ACTIVATION_FILE), "").unwrap();
    let (mut p, port) = spawn_listening(|port| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
        c.args([
            "--listen",
            &format!("127.0.0.1:{port}"),
            "--upstream",
            &format!("127.0.0.1:{CLOSED_PORT}"),
            "--tmux-socket",
            &format!("cxb3a-{}", std::process::id()),
        ])
        .arg("--state-dir")
        .arg(&dir.0)
        .env("HOME", dir.0.join("home"))
        .env("TMUX_TMPDIR", &dir.0)
        .env_remove("TMUX")
        .env_remove("CLAUDEOPS_DIR")
        .env_remove("CLAUDEOPS_DB_URL")
        .env_remove("CLAUDEOPS_FRONT_SECRET")
        .stderr(Stdio::piped());
        c
    });
    let hup = || {
        assert!(Command::new("kill")
            .args(["-HUP", &p.0.id().to_string()])
            .status()
            .unwrap()
            .success());
    };
    let path = "/api/cli/status?host=far&lang=en&token=x";
    let r = req(port, path, "");
    assert!(
        r.starts_with("HTTP/1.1 200") && r.contains("x-cops-served: local"),
        "{r}"
    );
    assert!(
        r.contains(r#""echo": "/api/cli/status?lang=en&token=R""#),
        "uzağa açık sorgu + kayıtlı token: {r}"
    );
    // yerel host: bugünkü gibi Python (kapalı upstream: 502)
    let r = req(port, "/api/cli/status?host=local", "");
    assert!(
        r.starts_with("HTTP/1.1 502") && r.contains("x-cops-served: python"),
        "{r}"
    );
    // kayıtsız host: Python ile aynı 200 unknown_host
    let r = req(port, "/api/files/list?host=zz&name=s", "");
    assert!(
        r.contains(r#""code": "unknown_host""#) && r.contains("x-cops-served: local"),
        "{r}"
    );

    // force_proxy + SIGHUP: uç Python'a, süreç yaşar; liste silinip sinyal: yerel geri gelir
    let list = dir.0.join("front_force_proxy");
    std::fs::write(&list, "/api/cli/status\n").unwrap();
    hup();
    until("force_proxy uygulanmadı", || {
        req(port, path, "").contains("x-cops-served: python")
    });
    std::fs::remove_file(&list).unwrap();
    hup();
    until("force_proxy geri alınmadı", || {
        req(port, path, "").contains("x-cops-served: local")
    });
    // etkinleştirme dosyası silinince restart'sız Python
    std::fs::remove_file(dir.0.join(cops_ep_hosts::ACTIVATION_FILE)).unwrap();
    assert!(req(port, path, "").contains("x-cops-served: python"));
    std::fs::write(dir.0.join(cops_ep_hosts::ACTIVATION_FILE), "").unwrap();
    assert!(req(port, path, "").contains("x-cops-served: local"));
    assert!(
        p.0.try_wait().is_ok_and(|s| s.is_none()),
        "SIGHUP süreci öldürmemeli"
    );

    let r = req(port, "/api/front/stats", "");
    let v: serde_json::Value = serde_json::from_str(r.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let row = v["endpoints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["method"] == "GET" && e["path"] == "/api/cli/status")
        .cloned()
        .unwrap();
    assert!(row["local"].as_u64().unwrap() >= 3, "{row}");
    // Python'a giden uzak istekler (force + dosya yok) `remote`; yerel host olan `remote` değil
    assert!(row["remote"].as_u64().unwrap() >= 2, "{row}");
    assert!(row["forced"].as_u64().unwrap() >= 1, "{row}");
}

/// Yerel dosya gezgini anahtarı uzak vekille birlikte: açılış düşmez, yerel kanca önce, uzak ikinci aday.
#[test]
fn files_browse_and_remote_hosts_register_together() {
    let env = cops_state::TestEnv::new().unwrap();
    std::fs::write(env.dir().root().join("web.token"), TOKEN).unwrap();
    let count = |t: &[(&str, &str)], path: &str| {
        t.iter().filter(|(m, p)| *m == "GET" && *p == path).count()
    };
    let browse = env
        .dir()
        .root()
        .join(cops_ep_files::browse::ACTIVATION_FILE);
    std::fs::write(&browse, "").unwrap();
    let only_browse = routes(&env, false);
    std::fs::write(activation(&env), "").unwrap();
    let both = routes(&env, false);
    for path in ["/api/files/list", "/api/files/read"] {
        assert_eq!(count(&only_browse, path), 1, "{only_browse:?}");
        assert_eq!(count(&both, path), 2, "{both:?}");
    }
    assert_eq!(count(&both, "/api/files/download"), 1);
    // çok kullanıcı: yerel dal kaydedilmez
    let mu = routes(&env, true);
    assert_eq!(count(&mu, "/api/files/list"), 0, "{mu:?}");
}

/// Yazan dosya uçları: anahtar yokken kayıtsız, varken dört POST yolu, çok kullanıcıda yine kayıtsız.
#[test]
fn files_mutate_registers_only_with_switch_and_single_user() {
    let env = cops_state::TestEnv::new().unwrap();
    std::fs::write(env.dir().root().join("web.token"), TOKEN).unwrap();
    let count = |t: &[(&str, &str)], path: &str| {
        t.iter().filter(|(m, p)| *m == "POST" && *p == path).count()
    };
    let off = routes(&env, false);
    for path in cops_ep_files::mutate::PATHS {
        assert_eq!(count(&off, path), 0, "{off:?}");
    }
    std::fs::write(
        env.dir()
            .root()
            .join(cops_ep_files::mutate::ACTIVATION_FILE),
        "",
    )
    .unwrap();
    let on = routes(&env, false);
    for path in cops_ep_files::mutate::PATHS {
        assert_eq!(count(&on, path), 1, "{on:?}");
    }
    let mu = routes(&env, true);
    for path in cops_ep_files::mutate::PATHS {
        assert_eq!(count(&mu, path), 0, "{mu:?}");
    }
}

/// validate / vscode/open / download: her biri kendi anahtarıyla, çok kullanıcıda kayıtsız; download uzak vekille birlikte
/// iki aday (yerel önce).
#[test]
fn files_rest_keys_register_independently() {
    let env = cops_state::TestEnv::new().unwrap();
    std::fs::write(env.dir().root().join("web.token"), TOKEN).unwrap();
    let count = |t: &[(&str, &str)], m: &str, path: &str| {
        t.iter().filter(|(mm, p)| *mm == m && *p == path).count()
    };
    let root = env.dir().root().to_path_buf();
    let off = routes(&env, false);
    assert_eq!(count(&off, "POST", "/api/files/validate"), 0);
    assert_eq!(count(&off, "POST", "/api/vscode/open"), 0);
    assert_eq!(count(&off, "GET", "/api/files/download"), 0);
    std::fs::write(
        root.join(cops_ep_files::browse::VALIDATE_ACTIVATION_FILE),
        "",
    )
    .unwrap();
    let v = routes(&env, false);
    assert_eq!(count(&v, "POST", "/api/files/validate"), 1, "{v:?}");
    assert_eq!(count(&v, "POST", "/api/vscode/open"), 0);
    std::fs::write(root.join(cops_ep_files::vscode::ACTIVATION_FILE), "").unwrap();
    std::fs::write(root.join(cops_ep_files::DOWNLOAD_ACTIVATION_FILE), "").unwrap();
    let all = routes(&env, false);
    assert_eq!(count(&all, "POST", "/api/vscode/open"), 1, "{all:?}");
    assert_eq!(count(&all, "GET", "/api/files/download"), 1, "{all:?}");
    std::fs::write(activation(&env), "").unwrap();
    let with_hosts = routes(&env, false);
    assert_eq!(
        count(&with_hosts, "GET", "/api/files/download"),
        2,
        "{with_hosts:?}"
    );
    let mu = routes(&env, true);
    assert_eq!(count(&mu, "POST", "/api/files/validate"), 0, "{mu:?}");
    assert_eq!(count(&mu, "POST", "/api/vscode/open"), 0);
    assert_eq!(count(&mu, "GET", "/api/files/download"), 0);
}
