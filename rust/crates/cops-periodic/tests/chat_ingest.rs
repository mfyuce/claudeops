//! C7 dilim 14: `chat_ingest::ingest_remote_archives` ↔ Python `chat_dump.ingest_remote_archives`. Aynı sabit tgz'ler iki AYRI dünyada
//! (Python tek `python3 -I` süreci, Rust süreç içi); sonuç sözlüğü, açılan ağaç (yol, bayt, mod, mtime) ve ikinci koşuda `atlandı` eşit olmalı.
//! Düşmanca üyeler: `../x`, mutlak yol, `..adi`, sembolik/sert bağ, `a/../b` (normpath ile güvenli), uzun ad (pax/GNU).
use cops_periodic::chat_ingest::ingest_remote_archives;
use cops_state::json::Json;
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

const MAKE: &str = r#"
import sys, os, tarfile, io
mir = sys.argv[1]
def mk(path, members, fmt=tarfile.PAX_FORMAT):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with tarfile.open(path, "w:gz", format=fmt) as tf:
        for kind, name, data in members:
            ti = tarfile.TarInfo(name); ti.mtime = 1700000123
            if kind == "f":
                ti.size = len(data); tf.addfile(ti, io.BytesIO(data))
            elif kind == "d":
                ti.type = tarfile.DIRTYPE; tf.addfile(ti)
            elif kind == "s":
                ti.type = tarfile.SYMTYPE; ti.linkname = "/etc/passwd"; tf.addfile(ti)
            elif kind == "h":
                ti.type = tarfile.LNKTYPE; ti.linkname = "ok.txt"; tf.addfile(ti)
long = "deep/" + "d" * 120 + "/f.txt"
mk(mir + "/node_b/2026-12-01.tgz", [("f", "old.txt", b"old")])
mk(mir + "/node_b/2026-12-02.tgz", [("d", "dir", b""), ("f", "ok.txt", b"hello"), ("f", "dir/sub/n.txt", b"nested"),
    ("f", "../escape.txt", b"x"), ("f", "/abs.txt", b"x"), ("f", "..dots", b"x"), ("s", "link", b""), ("h", "hard", b""),
    ("f", "a/../norm.txt", b"norm"), ("f", "./dot.txt", b"dot"), ("f", long, b"long"), ("f", "a/../../esc2", b"x")])
mk(mir + "/acme/2026-12-02.tgz", [("f", ".gemini/x.db", b"\x00\x01"), ("f", "z", b"")], fmt=tarfile.GNU_FORMAT)
os.makedirs(mir + "/empty", exist_ok=True)
os.makedirs(mir + "/bad", exist_ok=True)
open(mir + "/bad/2026-12-02.tgz", "wb").write(b"not a gzip")
os.makedirs(mir + "/bad/extract", exist_ok=True)
open(mir + "/bad/extract/keep.txt", "w").write("keep")
open(mir + "/stray-file", "w").write("x")
"#;

const RUN: &str = r#"
import sys, os, json
sys.path.insert(0, sys.argv[1])
from claudeops import chat_dump as c
r = c.ingest_remote_archives(sys.argv[2])
r2 = c.ingest_remote_archives(sys.argv[2])
print(json.dumps([r, r2], sort_keys=True))
"#;

fn py(script: &str, args: &[&str]) -> String {
    let o = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

fn tree(root: &Path) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    fn walk(base: &Path, p: &Path, m: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            let md = std::fs::symlink_metadata(e.path()).unwrap();
            let rel = e
                .path()
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if md.is_dir() {
                m.insert(rel.clone(), "dir".into());
                walk(base, &e.path(), m);
            } else if md.file_type().is_symlink() {
                m.insert(rel, "SYMLINK".into());
            } else if rel.ends_with(".tgz") || rel.ends_with("stray-file") {
                m.insert(rel, "archive".into());
            } else {
                m.insert(
                    rel,
                    format!(
                        "file {:o} mtime={} {:?}",
                        md.mode() & 0o777,
                        md.mtime(),
                        std::fs::read(e.path()).unwrap()
                    ),
                );
            }
        }
    }
    walk(root, root, &mut m);
    m
}

#[test]
fn ingest_matches_python_including_hostile_members() {
    let td = tempfile::tempdir().unwrap();
    let (p, r) = (td.path().join("py"), td.path().join("rs"));
    py(MAKE, &[p.to_str().unwrap()]);
    // aynı baytlar: Python dünyasından kopya (mtime korunur, damga eşit)
    assert!(Command::new("cp")
        .arg("-a")
        .arg(&p)
        .arg(&r)
        .status()
        .unwrap()
        .success());
    let py_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let out = py(RUN, &[py_dir.to_str().unwrap(), p.to_str().unwrap()]);
    let first = ingest_remote_archives(r.to_str().unwrap());
    let second = ingest_remote_archives(r.to_str().unwrap());
    let js = |m: &indexmap::IndexMap<String, Json>| -> serde_json::Value {
        serde_json::Value::Object(
            m.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        match v {
                            Json::Int(n) => (*n).into(),
                            Json::Str(s) => s.clone().into(),
                            _ => panic!(),
                        },
                    )
                })
                .collect(),
        )
    };
    let pyv: serde_json::Value = serde_json::from_str(&out).unwrap();
    let (mut a, mut b) = (js(&first), js(&second));
    let mut pa = pyv[0].clone();
    // hata metni: yalnız `HATA ` öneki eşit (ayrıntı istisna metnidir)
    assert!(a["bad"].as_str().unwrap().starts_with("HATA "), "{a:?}");
    assert!(pa["bad"].as_str().unwrap().starts_with("HATA "));
    a["bad"] = "HATA".into();
    pa["bad"] = "HATA".into();
    assert_eq!(a, pa, "ilk koşu");
    let mut pb = pyv[1].clone();
    b["bad"] = "HATA".into();
    pb["bad"] = "HATA".into();
    assert_eq!(b, pb, "ikinci koşu (atlandı)");
    assert_eq!(tree(&p), tree(&r));
    // bilinçli sapma: Python `makedirs(mode=0o700)` ara dizinleri umask'ta (0775) bırakır; Rust açılan HER dizini 0700 yapar (daha sıkı)
    for d in [
        "node_b/extract",
        "node_b/extract/deep",
        "node_b/extract/dir/sub",
        "acme/extract/.gemini",
    ] {
        assert_eq!(
            std::fs::metadata(r.join(d)).unwrap().mode() & 0o777,
            0o700,
            "{d}"
        );
    }
    // sağlam extract bozuk arşivle ezilmedi
    assert_eq!(
        std::fs::read_to_string(r.join("bad/extract/keep.txt")).unwrap(),
        "keep"
    );
    assert!(!r.join("bad/extract.new").exists());
    // kaçış yok
    assert!(
        !r.join("node_b/escape.txt").exists()
            && !r.join("escape.txt").exists()
            && !r.join("node_b/extract/..dots").exists()
    );
}
