//! `GET /api/files/download` (yerel): AYNI istekler Python `web._Handler._handle_files_download` (gerçek işlev; yalnız
//! `_files_resolve` sabit oturum, yazma/başlık yöntemleri yakalayıcı) ve Rust kancasına verilir; başarı yolunda durum,
//! `Content-Type`, `Content-Disposition` ve gövde BAYT BAYT eşit olmalı. Rust'ın Python'a bıraktığı durumlar ayrıca doğrulanır.
use cops_auth::authz::RequestView;
use cops_auth::Token;
use cops_ep_files::download::{DownloadHook, DOWNLOAD_PATH};
use cops_ep_files::hooks::{quote, FilesCfg};
use cops_proxy::gate::RouteHook;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

struct Tree {
    root: PathBuf,
    cwd: String,
}

fn tree() -> Tree {
    let root = std::env::temp_dir().join(format!("dlp{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let proj = root.join("proj");
    std::fs::create_dir_all(proj.join("sub")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    for (n, b) in [
        ("a.txt", &b"bir\niki\n"[..]),
        ("B.PDF", b"%PDF-1.4"),
        ("p.png", b"\x89PNG\r\n"),
        ("d.html", b"<script>x</script>"),
        ("noext", b"x"),
        (".hidden", b"h"),
        ("Türkçe şğı.txt", b"tr"),
        ("q\"uo\\te.txt", b"q"),
        ("sub/n.json", b"{}"),
        ("zero.csv", b""),
        ("w.zip", b"PK"),
        ("m.py", b"print(1)"),
        ("x.unknownext", b"u"),
        ("a.tar.gz", b"gz"),
    ] {
        std::fs::write(proj.join(n), b).unwrap();
    }
    std::fs::write(proj.join("big.bin"), vec![b'a'; 17 * 1024 * 1024]).unwrap();
    std::fs::write(root.join("out/secret"), "s").unwrap();
    symlink(proj.join("a.txt"), proj.join("lnk")).unwrap();
    symlink(root.join("out/secret"), proj.join("leak")).unwrap();
    let cwd = proj.to_string_lossy().into_owned();
    Tree { root, cwd }
}

fn cfg(t: &Tree) -> Arc<FilesCfg> {
    let cwd = t.cwd.clone();
    Arc::new(FilesCfg {
        token: Token::new("dl-NOT-REAL"),
        projects_dir: t.root.join("nope"),
        lookup: Arc::new(move |n: &str| (n == "s").then(|| (cwd.clone(), "codex".to_string()))),
    })
}

const PY: &str = r#"
import sys, json, io
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web as w
from claudeops.session import Session
cwd = sys.argv[2]
w._files_resolve = lambda name, lang="tr": (Session(name=name, pid=0, cwd=cwd, cli="codex"), None)
class H(w._Handler):
    def __init__(self, path):
        self.path = path
        self.wfile = io.BytesIO()
        self.status = None
        self.hdrs = []
    def send_response(self, code, message=None):
        self.status = code
    def send_header(self, k, v):
        self.hdrs.append([k, v])
    def end_headers(self):
        pass
    def _json(self, obj, status=200):
        self.status = status
        self.hdrs.append(["json", json.dumps(obj)])
out = []
for qs in json.loads(sys.stdin.read()):
    h = H("/api/files/download?" + qs)
    h._handle_files_download()
    out.append({"status": h.status, "hdrs": h.hdrs, "body": h.wfile.getvalue().hex()})
sys.stdout.write(json.dumps(out))
"#;

fn py(t: &Tree, qss: &[String]) -> Vec<serde_json::Value> {
    let pydir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let home = t.root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut c = Command::new("python3")
        .args(["-B", "-c", PY])
        .arg(&pydir)
        .arg(&t.cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("HOME", &home)
        .env("CLAUDEOPS_DIR", t.root.join("state"))
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_STORE_BACKEND", "files")
        .env("PYTHONUSERBASE", userbase)
        .current_dir(&t.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    c.stdin
        .take()
        .unwrap()
        .write_all(serde_json::to_string(qss).unwrap().as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn view(qs: &str) -> RequestView {
    RequestView {
        method: "GET".into(),
        path: DOWNLOAD_PATH.into(),
        raw_query: qs.into(),
        headers: vec![],
        client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
        peer_loopback: true,
    }
}

fn hdr(py: &serde_json::Value, k: &str) -> Option<String> {
    py["hdrs"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|h| (h[0] == k).then(|| h[1].as_str().unwrap().to_string()))
}

#[tokio::test(flavor = "multi_thread")]
async fn download_matches_python() {
    let t = tree();
    let p = |rel: &str| t.root.join("proj").join(rel).to_string_lossy().into_owned();
    let qs = |rel: &str| format!("name=s&path={}", quote(&p(rel)));
    let ok = [
        "a.txt",
        "B.PDF",
        "p.png",
        "d.html",
        "noext",
        ".hidden",
        "Türkçe şğı.txt",
        "q\"uo\\te.txt",
        "sub/n.json",
        "zero.csv",
        "w.zip",
        "m.py",
        "lnk",
        "sub/../a.txt",
    ];
    let mut reqs: Vec<String> = ok.iter().map(|r| qs(r)).collect();
    reqs.push(format!("{}&lang=en&host=local", qs("a.txt")));
    let want = py(&t, &reqs);
    let hook = DownloadHook(cfg(&t));
    for (i, q) in reqs.iter().enumerate() {
        assert_eq!(hook.route(&view(q)), Some(0));
        let r = hook
            .handle_or_pass(view(q))
            .await
            .unwrap_or_else(|| panic!("Rust Python'a bıraktı: {q}"));
        let w = &want[i];
        assert_eq!(w["status"], 200, "#{i} {q}");
        assert_eq!(r.status, 200);
        let get = |k: &str| {
            r.headers
                .iter()
                .find(|(a, _)| a == k)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(get("Content-Type"), hdr(w, "Content-Type"), "#{i} {q} tür");
        assert_eq!(
            get("Content-Disposition"),
            hdr(w, "Content-Disposition"),
            "#{i} {q} disposition"
        );
        let b: String = r.body.iter().map(|x| format!("{x:02x}")).collect();
        assert_eq!(w["body"].as_str().unwrap(), b, "#{i} {q} gövde");
    }
    // Python'a bırakılanlar
    let pass = [
        qs("big.bin"),
        qs("leak"),
        qs("yok.txt"),
        qs("sub"),
        qs("x.unknownext"),
        qs("a.tar.gz"),
        format!(
            "name=s&path={}",
            quote(&t.root.join("out/secret").to_string_lossy())
        ),
        "name=s".into(),
        "path=x".into(),
        format!("name=yok&path={}", quote(&p("a.txt"))),
        format!("name=s&host=uzak&path={}", quote(&p("a.txt"))),
    ];
    for q in &pass {
        assert!(
            hook.handle_or_pass(view(q)).await.is_none(),
            "Rust cevapladı: {q}"
        );
    }
    // imzalı iletim Python'a
    let mut v = view(&qs("a.txt"));
    v.headers.push(("X-Cops-Fwd-Sig".into(), "x".into()));
    assert!(hook.handle_or_pass(v).await.is_none());
    let _ = std::fs::remove_dir_all(&t.root);
}
