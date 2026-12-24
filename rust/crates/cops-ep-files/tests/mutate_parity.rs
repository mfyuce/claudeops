//! `POST /api/files/{delete,rename,mkdir,write}`: AYNI işlem dizisi AYNI yolda kurulan iki özdeş ağaca uygulanır: önce Python
//! (`web._files_delete/_files_rename/_files_mkdir/_files_write`, yalnız `_files_resolve` sabit), sonra Rust kancası. Başarı
//! adımlarında yanıt gövdesi BAYT BAYT, her adımdan sonra ve sonunda ağacın görüntüsü (tür, izin, boyut, içerik, symlink
//! hedefi) eşit olmalı. `Pass` adımlarında Rust `None` döner, Python hata verir ve ağaç değişmez.
use cops_auth::authz::RequestView;
use cops_auth::Token;
use cops_ep_files::hooks::FilesCfg;
use cops_ep_files::mutate::{MutateHook, DELETE_PATH, MKDIR_PATH, RENAME_PATH, WRITE_PATH};
use cops_proxy::gate::{RouteHook, RouteRequest};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

fn build(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
    let p = root.join("proj");
    std::fs::create_dir_all(p.join("d/sub")).unwrap();
    std::fs::create_dir_all(p.join("empty")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(p.join("a.txt"), "bir\niki\n").unwrap();
    std::fs::write(p.join("b.txt"), "b").unwrap();
    std::fs::write(p.join("c.txt"), "c").unwrap();
    std::fs::write(p.join("exec.sh"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(p.join("exec.sh"), std::fs::Permissions::from_mode(0o750)).unwrap();
    std::fs::write(p.join("priv.txt"), "gizli").unwrap();
    std::fs::set_permissions(p.join("priv.txt"), std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(p.join("crlf.txt"), b"x\r\ny\r\n").unwrap();
    std::fs::write(p.join("mixed.txt"), b"x\r\ny\nz\r\n").unwrap();
    std::fs::write(p.join("bad.bin"), b"\xff\xfe").unwrap();
    std::fs::write(p.join("TODO.md"), "- [ ] x\n").unwrap();
    std::fs::write(p.join("d/f.txt"), "f").unwrap();
    std::fs::write(p.join("d/sub/g.txt"), "g").unwrap();
    std::fs::write(root.join("out/secret"), "s").unwrap();
    symlink(p.join("d"), p.join("lnk_dir")).unwrap();
    symlink(p.join("a.txt"), p.join("lnk_file")).unwrap();
    symlink(p.join("yok"), p.join("kirik")).unwrap();
    symlink(root.join("out/secret"), p.join("leak")).unwrap();
}

/// Ağacın görüntüsü: yol, tür, izin, boyut, içerik, symlink hedefi (mtime yok); geçici dosya kalmamış olmalı.
fn snap(root: &Path) -> String {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        let mut es: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap())
            .collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let p = e.path();
            let md = std::fs::symlink_metadata(&p).unwrap();
            let ft = md.file_type();
            let desc = if ft.is_symlink() {
                format!("L->{}", std::fs::read_link(&p).unwrap().display())
            } else if ft.is_dir() {
                "D".to_string()
            } else {
                format!("F{:o}:{:?}", md.mode() & 0o7777, std::fs::read(&p).unwrap())
            };
            out.push(format!("{} {desc}", p.display()));
            assert!(
                !p.to_string_lossy().ends_with(".tmp"),
                "geçici dosya kaldı: {}",
                p.display()
            );
            if ft.is_dir() {
                walk(&p, out);
            }
        }
    }
    let mut v = Vec::new();
    walk(root, &mut v);
    v.join("\n")
}

#[derive(Clone)]
struct Step {
    op: &'static str, // delete | rename | mkdir | write
    args: serde_json::Value,
    pass: bool,
}

fn st(op: &'static str, args: serde_json::Value) -> Step {
    Step {
        op,
        args,
        pass: false,
    }
}
fn pass(op: &'static str, args: serde_json::Value) -> Step {
    Step {
        op,
        args,
        pass: true,
    }
}

fn steps(r: &Path) -> Vec<Step> {
    use serde_json::json;
    let p = |rel: &str| r.join("proj").join(rel).to_string_lossy().into_owned();
    let out = r.join("out/secret").to_string_lossy().into_owned();
    let proj = r.join("proj").to_string_lossy().into_owned();
    vec![
        // ---- write
        st(
            "write",
            json!({"path": p("a.txt"), "content": "yeni\nicerik çğü 😀\n"}),
        ),
        st(
            "write",
            json!({"path": p("crlf.txt"), "content": "bir\niki\n"}),
        ),
        st(
            "write",
            json!({"path": p("mixed.txt"), "content": "bir\r\niki\n"}),
        ),
        st(
            "write",
            json!({"path": p("exec.sh"), "content": "#!/bin/sh\necho x\n"}),
        ),
        st("write", json!({"path": p("priv.txt"), "content": ""})),
        st(
            "write",
            json!({"path": p("lnk_file"), "content": "hedefe yazildi"}),
        ),
        st(
            "write",
            json!({"path": p("d/../b.txt"), "content": "normallesme"}),
        ),
        pass("write", json!({"path": p("bad.bin"), "content": "x"})),
        pass("write", json!({"path": p("yok.txt"), "content": "x"})),
        pass(
            "write",
            json!({"path": p("yok.txt"), "content": "x", "create": true}),
        ),
        pass("write", json!({"path": p("d"), "content": "x"})),
        pass("write", json!({"path": out, "content": "x"})),
        pass("write", json!({"path": p("leak"), "content": "x"})),
        pass(
            "write",
            json!({"path": p("a.txt"), "content": "x".repeat(5 * 1024 * 1024 + 1)}),
        ),
        pass("write", json!({"path": p("a.txt"), "content": 5})),
        // göreli yol: proje köküne göre (süreç dizinine değil)
        st("write", json!({"path": "a.txt", "content": "goreli"})),
        st("write", json!({"path": "d/f.txt", "content": "goreli alt"})),
        pass("write", json!({"path": "../out/secret", "content": "x"})),
        st(
            "write",
            json!({"path": p("NEW/../TOBEDECIDED.md").replace("NEW/../", ""), "content": "# yeni\n", "create": true}),
        ),
        // dosya artık VAR: `create` yok sayılır, normal üzerine yazma
        st(
            "write",
            json!({"path": p("TOBEDECIDED.md"), "content": "tekrar", "create": "true"}),
        ),
        // yok + `create` metin ("true", `is True` değil): not_found
        pass(
            "write",
            json!({"path": p("KALICI.md"), "content": "x", "create": "true"}),
        ),
        pass(
            "write",
            json!({"path": p("DONE2.md"), "content": "x", "create": true}),
        ),
        st(
            "write",
            json!({"path": p("DONE.md"), "content": "bitti çğü\n", "create": true}),
        ),
        st(
            "write",
            json!({"path": p("TODO.md"), "content": "- [x] x\n", "create": true}),
        ),
        // ---- mkdir
        st("mkdir", json!({"folder_name": "yeni"})),
        st("mkdir", json!({"path": p("d"), "folder_name": "ic"})),
        st(
            "mkdir",
            json!({"path": p("lnk_dir"), "folder_name": "viaLink"}),
        ),
        st("mkdir", json!({"folder_name": "a/b"})),
        st("mkdir", json!({"folder_name": " bosluklu "})),
        st(
            "mkdir",
            json!({"path": p("d/sub/.."), "folder_name": "norm"}),
        ),
        pass("mkdir", json!({"folder_name": "yeni"})),
        pass("mkdir", json!({"folder_name": ".."})),
        pass("mkdir", json!({"folder_name": "."})),
        pass("mkdir", json!({"folder_name": "x/"})),
        pass(
            "mkdir",
            json!({"path": r.join("out").to_string_lossy(), "folder_name": "z"}),
        ),
        pass("mkdir", json!({"path": p("a.txt"), "folder_name": "z"})),
        pass("mkdir", json!({"path": p("yok"), "folder_name": "z"})),
        pass("mkdir", json!({"path": "rel", "folder_name": "z"})),
        st("mkdir", json!({"path": "d", "folder_name": "goreli"})),
        pass("mkdir", json!({"path": "../out", "folder_name": "z"})),
        pass("mkdir", json!({"folder_name": "a.txt"})),
        // ---- rename
        st("rename", json!({"path": "b.txt", "new_name": "b1.txt"})),
        st("rename", json!({"path": p("b1.txt"), "new_name": "b2.txt"})),
        st(
            "rename",
            json!({"path": p("d/f.txt"), "new_name": "f2.txt"}),
        ),
        st("rename", json!({"path": p("empty"), "new_name": "bos"})),
        st("rename", json!({"path": p("d"), "new_name": "dd"})),
        st(
            "rename",
            json!({"path": p("lnk_file"), "new_name": "lnk_file2"}),
        ),
        st("rename", json!({"path": p("kirik"), "new_name": "kirik2"})),
        st(
            "rename",
            json!({"path": p("priv.txt"), "new_name": "sub/p2.txt"}),
        ),
        st(
            "rename",
            json!({"path": p("exec.sh"), "new_name": " e x.sh "}),
        ),
        st("rename", json!({"path": p("c.txt"), "new_name": "c.txt"})),
        pass("rename", json!({"path": p("c.txt"), "new_name": "a.txt"})),
        pass("rename", json!({"path": p("c.txt"), "new_name": "kirik2"})),
        pass("rename", json!({"path": p("c.txt"), "new_name": ".."})),
        pass("rename", json!({"path": p("c.txt"), "new_name": "x/"})),
        pass("rename", json!({"path": proj, "new_name": "baska"})),
        pass("rename", json!({"path": out, "new_name": "baska"})),
        pass("rename", json!({"path": p("yok"), "new_name": "baska"})),
        // symlink KENDİSİ yeniden adlandırılır (hedef kök dışında olsa da): başarı
        st("rename", json!({"path": p("leak"), "new_name": "leak2"})),
        // ---- delete
        st("delete", json!({"path": "d/sub/../../c.txt"})),
        pass("delete", json!({"path": "../out/secret"})),
        st("delete", json!({"path": p("dd")})),
        st("delete", json!({"path": p("lnk_dir")})),
        st("delete", json!({"path": p("kirik2")})),
        st("delete", json!({"path": p("leak2")})),
        st("delete", json!({"path": p("yeni/../bos")})),
        pass("delete", json!({"path": p("c.txt")})),
        pass("delete", json!({"path": proj})),
        pass("delete", json!({"path": p("")})),
        pass("delete", json!({"path": out})),
        pass("delete", json!({"path": "rel/x"})),
        pass("delete", json!({"path": p("yok/x")})),
    ]
}

const PY: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web as w
from claudeops.session import Session
cwd = sys.argv[2]
w._files_resolve = lambda name, lang="tr": (Session(name=name, pid=0, cwd=cwd, cli="codex"), None)
out = []
for op, a in json.loads(sys.stdin.read()):
    g = lambda k: (a.get(k) or "").strip()
    if op == "delete":
        r, s = w._files_delete("s", g("path"), "tr")
    elif op == "rename":
        r, s = w._files_rename("s", g("path"), g("new_name"), "tr")
    elif op == "mkdir":
        r, s = w._files_mkdir("s", g("path") or None, g("folder_name"), "tr")
    elif not isinstance(a.get("content"), str):
        r, s = {"ok": False, "error": "content_required"}, 400      # do_POST kapısı (web.py)
    else:
        r, s = w._files_write("s", g("path"), a.get("content"), "tr", create=a.get("create") is True)
    out.append([json.dumps(r), s])
sys.stdout.write(json.dumps(out))
"#;

fn run_python(root: &Path, steps: &[Step], snaps_out: &mut Vec<String>) -> Vec<(String, u64)> {
    // adım adım: her adımdan sonra görüntü için Python'u adım başına ayrı koşturmak yerine tek süreçte koşup ara görüntüyü
    // almak için her adım ayrı süreç (yavaş ama basit): 60 adım x ~0.4 sn
    let pydir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let home = root.parent().unwrap().join(format!(
        "{}-home",
        root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let cwd = root.join("proj").to_string_lossy().into_owned();
    let mut res = Vec::new();
    for s in steps {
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
            .env("PYTHONUSERBASE", &userbase)
            .current_dir(root.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        let body = serde_json::to_string(&vec![serde_json::json!([s.op, s.args])]).unwrap();
        c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
        let o = c.wait_with_output().unwrap();
        assert!(
            o.status.success(),
            "python: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let v: Vec<(String, u64)> = serde_json::from_slice(&o.stdout).unwrap();
        res.push(v[0].clone());
        snaps_out.push(snap(root));
    }
    res
}

fn view(path: &str) -> RequestView {
    RequestView {
        method: "POST".into(),
        path: path.into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
        peer_loopback: true,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mutations_match_python() {
    let base = std::env::temp_dir().join(format!("mut{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let root = base.join("t");
    let sc = steps(&root);

    build(&root);
    let mut py_snaps = Vec::new();
    let py = run_python(&root, &sc, &mut py_snaps);

    build(&root);
    let cwd = root.join("proj").to_string_lossy().into_owned();
    let cfg = Arc::new(FilesCfg {
        token: Token::new("mut-NOT-REAL"),
        projects_dir: root.join("nope"),
        state_dir: std::path::PathBuf::from("/nonexistent-state"),
        lookup: Arc::new(move |n: &str| (n == "s").then(|| (cwd.clone(), "codex".to_string()))),
    });
    for (i, s) in sc.iter().enumerate() {
        let path = match s.op {
            "delete" => DELETE_PATH,
            "rename" => RENAME_PATH,
            "mkdir" => MKDIR_PATH,
            _ => WRITE_PATH,
        };
        let mut args = s.args.clone();
        args.as_object_mut()
            .unwrap()
            .insert("name".into(), " s ".into());
        let hook = MutateHook::new(cfg.clone(), path);
        let mut v = view(path);
        assert!(hook.route(&v).is_some());
        v.method = "POST".into();
        let r = hook
            .handle_or_pass_body(RouteRequest {
                view: v,
                body: Ok(bytes::Bytes::from(args.to_string())),
                https: false,
            })
            .await;
        let label = format!(
            "#{i} {} {}",
            s.op,
            s.args.to_string().chars().take(160).collect::<String>()
        );
        if s.pass {
            assert!(r.is_none(), "Python'a bırakılmalıydı: {label}");
            assert_ne!(py[i].1, 200, "Python hata vermeliydi: {label} {}", py[i].0);
        } else {
            assert_eq!(
                py[i].1, 200,
                "Python başarı vermeliydi: {label} {}",
                py[i].0
            );
            let r = r.unwrap_or_else(|| panic!("Rust Python'a bıraktı: {label}"));
            assert_eq!(r.status, 200);
            assert_eq!(String::from_utf8(r.body).unwrap(), py[i].0, "{label}");
        }
        assert_eq!(snap(&root), py_snaps[i], "ağaç farklı: {label}");
    }
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(base.parent().unwrap().join("t-home"));
}
