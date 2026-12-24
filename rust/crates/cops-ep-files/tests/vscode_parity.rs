//! `POST /api/vscode/open`: Python `web._vscode_open` (gerçek işlev; `_files_resolve` sabit, `shutil.which`/`_open_in_vscode`
//! yamalı = pencere AÇILMAZ) ile Rust kancası AYNI isteklerde aynı yanıtı ve aynı açılan yolu verir.
use cops_auth::authz::RequestView;
use cops_auth::Token;
use cops_ep_files::hooks::FilesCfg;
use cops_ep_files::vscode::{CodeLauncher, VscodeHook, PATH};
use cops_proxy::gate::{RouteHook, RouteRequest};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

struct Fake {
    available: bool,
    opened: Mutex<Vec<String>>,
}
impl CodeLauncher for Fake {
    fn available(&self) -> bool {
        self.available
    }
    fn open(&self, t: &Path) -> Result<(), String> {
        self.opened
            .lock()
            .unwrap()
            .push(t.to_string_lossy().into_owned());
        Ok(())
    }
}
struct Shared(Arc<Fake>);
impl CodeLauncher for Shared {
    fn available(&self) -> bool {
        self.0.available()
    }
    fn open(&self, t: &Path) -> Result<(), String> {
        self.0.open(t)
    }
}

const PY: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web as w
from claudeops.session import Session
cwd = sys.argv[2]
d = json.loads(sys.stdin.read())
opened = []
w._files_resolve = lambda name, lang="tr": ((Session(name=name, pid=0, cwd=cwd, cli="codex"), None) if name == "s" else (None, {"ok": False, "error": "not_running"}))
w.shutil.which = lambda x: ("/usr/bin/code" if d["available"] else None)
w._open_in_vscode = lambda target: opened.append(target)
out = []
for b in d["bodies"]:
    a = json.loads(b)
    try:
        r = w._vscode_open((a.get("name") or "").strip(), a.get("path") or None, "tr")
    except Exception as e:      # Python'da 500 (Rust'ın bırakması doğru)
        r = {"ok": False, "exc": type(e).__name__}
    out.append(json.dumps(r))
sys.stdout.write(json.dumps({"out": out, "opened": opened}))
"#;

fn view() -> RequestView {
    RequestView {
        method: "POST".into(),
        path: PATH.into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
        peer_loopback: true,
    }
}

async fn rust(cfg: &Arc<FilesCfg>, fake: &Arc<Fake>, body: &str) -> Option<String> {
    let hook = VscodeHook::new(cfg.clone(), Arc::new(Shared(fake.clone())));
    assert!(hook.route(&view()).is_some());
    let r = hook
        .handle_or_pass_body(RouteRequest {
            view: view(),
            body: Ok(bytes::Bytes::from(body.to_string())),
            https: false,
        })
        .await?;
    assert_eq!(r.status, 200);
    Some(String::from_utf8(r.body).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn vscode_open_matches_python() {
    let root = std::env::temp_dir().join(format!("vsc{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let proj = root.join("proj");
    std::fs::create_dir_all(proj.join("d")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(proj.join("a.txt"), "x").unwrap();
    std::fs::write(root.join("out/s"), "s").unwrap();
    symlink(proj.join("d"), proj.join("lnk")).unwrap();
    symlink(root.join("out/s"), proj.join("leak")).unwrap();
    symlink(proj.join("yok"), proj.join("kirik")).unwrap();
    let p = |r: &str| proj.join(r).to_string_lossy().into_owned();
    let cwd = proj.to_string_lossy().into_owned();
    let cfg = Arc::new(FilesCfg {
        token: Token::new("vsc-NOT-REAL"),
        projects_dir: root.join("nope"),
        state_dir: std::path::PathBuf::from("/nonexistent-state"),
        lookup: {
            let c = cwd.clone();
            Arc::new(move |n: &str| (n == "s").then(|| (c.clone(), "codex".to_string())))
        },
    });
    let ok = [
        serde_json::json!({"name": "s"}),
        serde_json::json!({"name": " s "}),
        serde_json::json!({"name": "s", "path": ""}),
        serde_json::json!({"name": "s", "path": null}),
        serde_json::json!({"name": "s", "path": p("a.txt")}),
        serde_json::json!({"name": "s", "path": p("d")}),
        serde_json::json!({"name": "s", "path": p("lnk")}),
        serde_json::json!({"name": "s", "path": p("d/../a.txt")}),
        serde_json::json!({"name": "s", "path": p(""), "host": "local"}),
        serde_json::json!({"name": "s", "path": "a.txt"}),
        serde_json::json!({"name": "s", "path": "d/../a.txt"}),
    ];
    let pass = [
        serde_json::json!({"name": "s", "path": p("yok")}),
        serde_json::json!({"name": "s", "path": root.join("out/s").to_string_lossy()}),
        serde_json::json!({"name": "s", "path": p("leak")}),
        serde_json::json!({"name": "s", "path": p("kirik")}),
        serde_json::json!({"name": "s", "path": " ".to_string() + &p("a.txt")}),
        serde_json::json!({"name": "s", "path": "../out/s"}),
        serde_json::json!({"name": "s", "path": "yok"}),
        serde_json::json!({"name": "yok"}),
        serde_json::json!({"name": 5}),
        serde_json::json!({"name": "s", "path": 5}),
    ];
    for available in [true, false] {
        let all: Vec<String> = ok
            .iter()
            .chain(pass.iter())
            .map(|v| v.to_string())
            .collect();
        let pydir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../py")
            .canonicalize()
            .unwrap();
        let userbase = std::env::var_os("PYTHONUSERBASE")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
            .unwrap_or_default();
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let mut c = Command::new("python3")
            .args(["-B", "-c", PY])
            .arg(&pydir)
            .arg(&cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("LANG", "C.UTF-8")
            .env("HOME", &home)
            .env("CLAUDEOPS_DIR", home.join("state"))
            .env("CLAUDEOPS_EXTENSIONS", "")
            .env("CLAUDEOPS_STORE_BACKEND", "files")
            .env("PYTHONUSERBASE", userbase)
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        c.stdin
            .take()
            .unwrap()
            .write_all(
                serde_json::json!({"available": available, "bodies": all})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        let o = c.wait_with_output().unwrap();
        assert!(
            o.status.success(),
            "python: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let py: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        let py_out: Vec<&str> = py["out"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        let py_opened: Vec<String> = py["opened"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();

        let fake = Arc::new(Fake {
            available,
            opened: Mutex::new(vec![]),
        });
        for (i, body) in all.iter().enumerate() {
            let got = rust(&cfg, &fake, body).await;
            if i < ok.len() && available {
                assert_eq!(
                    got.as_deref(),
                    Some(py_out[i]),
                    "available={available} {body}"
                );
            } else {
                assert!(
                    got.is_none(),
                    "Python'a bırakılmalıydı: available={available} {body}"
                );
                assert!(
                    py_out[i].contains("\"ok\": false"),
                    "Python hata vermeliydi: {body} {}",
                    py_out[i]
                );
            }
        }
        assert_eq!(
            *fake.opened.lock().unwrap(),
            py_opened,
            "açılan yollar, available={available}"
        );
    }
    // Python'dan ÖNCE verilen kararlar (vekil/`do_POST` kapısı): uzak host, ad yok, imzalı iletim, bozuk gövde
    let fake = Arc::new(Fake {
        available: true,
        opened: Mutex::new(vec![]),
    });
    for body in [
        r#"{"name": "s", "host": "uzak"}"#,
        "{}",
        r#"{"path": "/x"}"#,
        "[1]",
        "{bozuk",
    ] {
        assert!(
            rust(&cfg, &fake, body).await.is_none(),
            "Python'a bırakılmalıydı: {body}"
        );
    }
    assert!(fake.opened.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}
