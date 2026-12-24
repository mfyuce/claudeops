//! `GET /api/files/list|read`: AYNI istekler Python `web._files_list/_files_read` (gerçek işlevler; yalnız `_files_resolve`
//! sabit oturum döndürür) ve Rust kancasına verilir; başarı yolunda gövde BAYT BAYT eşit olmalı. Rust'ın Python'a bıraktığı
//! (None) durumlar ayrıca doğrulanır (hata kodlarını Python üretir).
use cops_auth::authz::RequestView;
use cops_auth::Token;
use cops_ep_files::browse::BrowseHook;
use cops_ep_files::hooks::FilesCfg;
use cops_proxy::gate::RouteHook;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

fn touch(p: &Path, stamp: &str) {
    let st = Command::new("touch")
        .args(["-h", "-d", stamp])
        .arg(p)
        .status()
        .unwrap();
    assert!(st.success());
}

struct Tree {
    root: PathBuf,
    cwd: String,
}

fn tree() -> Tree {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("brw{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let proj = root.join("proj");
    std::fs::create_dir_all(proj.join("Zdir/inner")).unwrap();
    std::fs::create_dir_all(proj.join("adir")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(proj.join("a.txt"), "bir\niki\n").unwrap();
    std::fs::write(proj.join("B.md"), "# b\n").unwrap();
    std::fs::write(proj.join("crlf.txt"), b"x\r\ny\rz\n\r\nson").unwrap();
    std::fs::write(
        proj.join("bad.bin"),
        b"ok \xff\xfe bozuk \xe2\x82 son \xf0\x9f\x98\x80",
    )
    .unwrap();
    std::fs::write(proj.join("uni.txt"), "İstanbul çğıöşü \u{1F600}\n").unwrap();
    std::fs::write(proj.join("İz.txt"), "x").unwrap();
    std::fs::write(proj.join("zeta.txt"), "").unwrap();
    std::fs::write(proj.join("big.txt"), vec![b'a'; 5 * 1024 * 1024 + 1]).unwrap();
    std::fs::write(proj.join("Zdir/inner/n.txt"), "n").unwrap();
    std::fs::write(root.join("out/secret"), "s").unwrap();
    symlink(proj.join("adir"), proj.join("lnk_dir")).unwrap();
    symlink(proj.join("a.txt"), proj.join("lnk_file")).unwrap();
    symlink(root.join("out/secret"), proj.join("leak")).unwrap();
    symlink(proj.join("yok-hedef"), proj.join("kirik")).unwrap();
    for (i, f) in [
        "a.txt", "B.md", "crlf.txt", "bad.bin", "uni.txt", "İz.txt", "zeta.txt", "big.txt", "Zdir",
        "adir",
    ]
    .iter()
    .enumerate()
    {
        touch(
            &proj.join(f),
            &format!("@{}.{:09}", 1_700_000_000 + i * 7, 123_456_789 + i * 1111),
        );
    }
    let cwd = proj.to_string_lossy().into_owned();
    Tree { root, cwd }
}

fn cfg(t: &Tree) -> Arc<FilesCfg> {
    let cwd = t.cwd.clone();
    Arc::new(FilesCfg {
        token: Token::new("browse-NOT-REAL"),
        projects_dir: t.root.join("nope"),
        state_dir: std::path::PathBuf::from("/nonexistent-state"),
        lookup: Arc::new(move |n: &str| (n == "s").then(|| (cwd.clone(), "codex".to_string()))),
    })
}

const PY: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web as w
from claudeops.session import Session
cwd = sys.argv[2]
w._files_resolve = lambda name, lang="tr": (Session(name=name, pid=0, cwd=cwd, cli="codex"), None)
out = []
for kind, path in json.loads(sys.stdin.read()):
    if kind == "validate":
        r = w._files_validate("s", path or [], "tr")
    elif kind == "list":
        r = w._files_list("s", path or None, "tr")
    else:
        r = w._files_read("s", path, "tr")
    out.append(json.dumps(r))
sys.stdout.write(json.dumps(out))
"#;

fn py(t: &Tree, reqs: &[(&str, serde_json::Value)]) -> Vec<String> {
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
    let body = serde_json::to_string(
        &reqs
            .iter()
            .map(|(k, p)| serde_json::json!([k, p]))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    use std::io::Write;
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn view(path: &str, qs: &str) -> RequestView {
    RequestView {
        method: "GET".into(),
        path: path.into(),
        raw_query: qs.into(),
        headers: vec![],
        client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
        peer_loopback: true,
    }
}

fn enc(s: &str) -> String {
    cops_ep_files::hooks::quote(s)
}

async fn rust(t: &Tree, kind: &str, qs: &str) -> Option<String> {
    let cfg = cfg(t);
    let (hook, p) = if kind == "list" {
        (BrowseHook::list(cfg), cops_ep_files::browse::LIST_PATH)
    } else {
        (BrowseHook::read(cfg), cops_ep_files::browse::READ_PATH)
    };
    // uzak `host` hiç sahiplenilmez (uzak vekil sorulur); öteki her istek bu kancanın
    let remote = qs.contains("host=uzak");
    assert_eq!(hook.route(&view(p, qs)), (!remote).then_some(0), "{qs}");
    let r = hook.handle_or_pass(view(p, qs)).await?;
    assert_eq!(r.status, 200);
    Some(String::from_utf8(r.body).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn browse_matches_python() {
    let t = tree();
    let p = |rel: &str| t.root.join("proj").join(rel).to_string_lossy().into_owned();
    // başarı yolları: Python ile bayt bayt aynı gövde
    let ok: Vec<(&str, String)> = vec![
        ("list", String::new()),
        ("list", p("")),
        ("list", p("Zdir")),
        ("list", p("Zdir/inner")),
        ("list", p("lnk_dir")),
        ("list", p("adir/../Zdir")),
        ("read", p("a.txt")),
        ("read", p("crlf.txt")),
        ("read", p("bad.bin")),
        ("read", p("uni.txt")),
        ("read", p("zeta.txt")),
        ("read", p("lnk_file")),
        ("read", p("Zdir/inner/n.txt")),
        ("list", "Zdir".to_string()),
        ("read", "a.txt".to_string()),
    ];
    let want = py(
        &t,
        &ok.iter()
            .map(|(k, p)| (*k, serde_json::Value::String(p.clone())))
            .collect::<Vec<_>>(),
    );
    for (i, (kind, path)) in ok.iter().enumerate() {
        let qs = if path.is_empty() {
            "name=s".to_string()
        } else {
            format!("name=s&path={}", enc(path))
        };
        let got = rust(&t, kind, &qs)
            .await
            .unwrap_or_else(|| panic!("Rust Python'a bıraktı: {kind} {path}"));
        assert_eq!(got, want[i], "#{i} {kind} {path}");
    }
    // `lang=en`, fazladan sorgu ve `host=local` aynı gövde
    let a = rust(
        &t,
        "list",
        &format!("name=s&lang=en&host=local&path={}", enc(&p("Zdir"))),
    )
    .await;
    assert_eq!(a.unwrap(), want[2]);
    // Python'a bırakılanlar: hata/uç durumlar (Python hata gövdesini ve durumunu üretir)
    let pass: Vec<(&str, String)> = vec![
        (
            "list",
            "name=s&path=".to_string() + &enc(&t.root.join("out").to_string_lossy()),
        ),
        ("list", "name=s&path=".to_string() + &enc(&p("yok"))),
        ("list", "name=s&path=".to_string() + &enc(&p("a.txt"))),
        ("list", "name=yok".into()),
        ("list", "path=x".into()),
        ("list", "name=s&host=uzak".into()),
        ("read", "name=s".into()),
        ("read", "name=s&path=".to_string() + &enc(&p("big.txt"))),
        ("read", "name=s&path=".to_string() + &enc(&p("leak"))),
        ("read", "name=s&path=".to_string() + &enc(&p("kirik"))),
        ("read", "name=s&path=".to_string() + &enc(&p("Zdir"))),
        ("read", "name=s&path=".to_string() + &enc(&p("yok.txt"))),
        ("read", "name=s&path=a.txt&host=uzak".into()),
        ("list", "name=s&path=..%2Fout".into()),
        ("read", "name=s&path=..%2Fout%2Fsecret".into()),
    ];
    for (kind, qs) in &pass {
        assert!(
            rust(&t, kind, qs).await.is_none(),
            "Python'a bırakılmalıydı: {kind} {qs}"
        );
    }
    let _ = std::fs::remove_dir_all(&t.root);
}

async fn validate_rust(t: &Tree, body: &str) -> Option<String> {
    use cops_ep_files::browse::{ValidateHook, VALIDATE_PATH};
    let hook = ValidateHook(cfg(t));
    let mut v = view(VALIDATE_PATH, "");
    v.method = "POST".into();
    assert!(hook.route(&v).is_some());
    let r = hook
        .handle_or_pass_body(cops_proxy::gate::RouteRequest {
            view: v,
            body: Ok(bytes::Bytes::from(body.to_string())),
            https: false,
        })
        .await?;
    assert_eq!(r.status, 200);
    Some(String::from_utf8(r.body).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn validate_matches_python() {
    let t = tree();
    let p = |rel: &str| t.root.join("proj").join(rel).to_string_lossy().into_owned();
    let out = t.root.join("out/secret").to_string_lossy().into_owned();
    let many: Vec<String> = (0..30)
        .map(|i| p(if i % 2 == 0 { "a.txt" } else { "B.md" }))
        .collect();
    let cases: Vec<serde_json::Value> = vec![
        serde_json::json!([
            p("a.txt"),
            p("B.md"),
            p("a.txt"),
            p("Zdir"),
            p("yok"),
            out,
            p("leak"),
            p("lnk_file"),
            p("adir/../a.txt")
        ]),
        serde_json::json!([]),
        serde_json::json!([1, null, {"a": 1}, p("a.txt"), ["x"], true]),
        serde_json::json!("metin"),
        serde_json::json!({"a": 1}),
        serde_json::json!(5),
        serde_json::json!(many),
        serde_json::json!([p("uni.txt"), p("İz.txt"), p("zeta.txt"), p("kirik")]),
        serde_json::json!(null),
        serde_json::json!(false),
        serde_json::json!(["a.txt", "./a.txt", "Zdir/../a.txt", "", "../out/secret"]),
    ];
    let want = py(
        &t,
        &cases
            .iter()
            .map(|c| ("validate", c.clone()))
            .collect::<Vec<_>>(),
    );
    for (i, c) in cases.iter().enumerate() {
        let body = serde_json::json!({"name": " s ", "paths": c}).to_string();
        let got = validate_rust(&t, &body)
            .await
            .unwrap_or_else(|| panic!("Rust Python'a bıraktı: {body}"));
        assert_eq!(got, want[i], "#{i} {body}");
    }
    // `paths` yok: Python `[]`
    let none = validate_rust(&t, r#"{"name": "s"}"#).await.unwrap();
    assert_eq!(none, want[1]);
    // Python'a bırakılanlar
    for body in [
        r#"{"paths": []}"#,
        r#"{"name": "yok", "paths": []}"#,
        r#"{"name": "s", "host": "uzak", "paths": []}"#,
        r#"{"name": 5, "paths": []}"#,
        r#"{"name": "s", "paths": ["a\u0000b"]}"#,
        r#"[1]"#,
        "{bozuk",
    ] {
        assert!(
            validate_rust(&t, body).await.is_none(),
            "Python'a bırakılmalıydı: {body}"
        );
    }
    let _ = std::fs::remove_dir_all(&t.root);
}
