//! Kehanet: gerçek `web_orch._build_*_dispatch` + `_write_private` (>4000 karakterde dosya yazar).

use cops_ep_orch::dispatch::*;
use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::StateDir;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const PROBE: &str = r#"
import json, sys, os
from claudeops.commands import web_orch as w
sc = json.loads(sys.argv[2])
out = []
for c in sc:
    kind, rid, task, hint, bundle = c
    more = None
    try:
        if kind == "w": r = w._build_dispatch_prompt(rid, task, hint)
        elif kind == "b": r = w._build_brief_dispatch(rid, task)
        elif kind == "h": r = w._inline_or_file(rid, task, task, "", "handoff.md")
        else: r = w._build_decider_dispatch(rid, task, hint, bundle)
        more = [w._deliverable(h, cli, r) for h, cli in (("local", "codex"), ("h2", "claude"), ("h2", "codex"))]
    except Exception as e:
        r = "raised:" + type(e).__name__
    files = {}
    d = os.path.join(os.environ["CLAUDEOPS_DIR"], "orchestration", "runs", rid) if rid and "/" not in rid and ".." not in rid else ""
    if d and os.path.isdir(d):
        for f in sorted(os.listdir(d)):
            p = os.path.join(d, f)
            files[f] = [open(p).read(), oct(os.stat(p).st_mode & 0o777)]
    out.append([r, files, more])
print(json.dumps(out))
"#;

#[test]
fn dispatch_matches_python() {
    let big = "ş".repeat(4500);
    let mid = format!("  {}  ", "x".repeat(3990));
    let cases = vec![
        json!(["w", "r1", "kısa görev", "ipucu", ""]),
        json!(["w", "r2", big, "", ""]),
        json!(["w", "r3", mid, "h", ""]),
        json!(["w", "r4", "t".repeat(3950), "", ""]),
        json!(["b", "r5", "kısa", "", ""]),
        json!(["b", "r6", big, "", ""]),
        json!(["d", "r7", "g", "", "B"]),
        json!(["d", "r8", "g", "  ipucu ", "y".repeat(5000)]),
        json!(["d", "r9", "ğ".repeat(10), "", "ç".repeat(4100)]),
        json!(["w", "../x", big, "", ""]),
        json!(["w", "", big, "", ""]),
        json!(["d", "a/b", "g", "", "z".repeat(5000)]),
        // görevin kendisi uzun: `decider_prompt.md` yedeği
        json!(["d", "r10", big, " ipucu ", "cevaplar"]),
        json!(["d", "r11", "t".repeat(3900), "", "B"]),
        json!(["h", "r12", "kısa devir", "", ""]),
        json!(["h", "r13", big, "", ""]),
    ];
    let t = std::env::temp_dir().join(format!("orch-dispatch-parity-{}", std::process::id()));
    let pyroot = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let dpy = t.join("py");
    std::fs::create_dir_all(dpy.join("orchestration/runs")).unwrap();
    let o = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(&pyroot)
        .arg(json!(cases).to_string())
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_DIR", &dpy)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let want: Vec<Value> = serde_json::from_slice(&o.stdout).unwrap();

    let drs = t.join("rs");
    std::fs::create_dir_all(drs.join("orchestration/runs")).unwrap();
    let dir = StateDir::at(&drs);
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    for (i, c) in cases.iter().enumerate() {
        let a = |k: usize| c[k].as_str().unwrap();
        let r = match a(0) {
            "w" => build_dispatch_prompt(&store, a(1), a(2), a(3)),
            "b" => build_brief_dispatch(&store, a(1), a(2)),
            "h" => inline_or_file(&store, a(1), a(2), a(2), "", "handoff.md"),
            _ => build_decider_dispatch(&store, a(1), a(2), a(3), a(4)),
        };
        let w0 = want[i][0].as_str().unwrap();
        match r {
            Err(_) => assert!(
                w0.starts_with("raised:"),
                "case {i}: Rust hata, Python {w0:.80}"
            ),
            Ok(s) => {
                // yol öneki farklı (geçici dizin): kendi köküne göre normalle
                let norm = |x: &str, root: &Path| x.replace(root.to_str().unwrap(), "<ROOT>");
                assert_eq!(norm(&s.text, &drs), norm(w0, &dpy), "case {i}");
                for (k, (host, cli)) in [("local", "codex"), ("h2", "claude"), ("h2", "codex")]
                    .into_iter()
                    .enumerate()
                {
                    assert_eq!(
                        deliverable(host, cli, &s).map(|x| norm(x, &drs)),
                        want[i][2][k].as_str().map(|x| norm(x, &dpy)),
                        "case {i}: {host}/{cli}"
                    );
                }
            }
        }
        let mut files = serde_json::Map::new();
        let d = drs.join("orchestration/runs").join(a(1));
        if !a(1).is_empty() && !a(1).contains('/') && !a(1).contains("..") && d.is_dir() {
            let mut names: Vec<_> = std::fs::read_dir(&d)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            for f in names {
                let p = d.join(&f);
                let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
                files.insert(
                    f,
                    json!([std::fs::read_to_string(&p).unwrap(), format!("0o{mode:o}")]),
                );
            }
        }
        assert_eq!(Value::Object(files), want[i][1], "dosyalar case {i}");
    }
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn remote_participant_never_gets_a_local_path() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    let long = "soru ".repeat(2000);
    let root = t.path().to_str().unwrap();
    for d in [
        build_dispatch_prompt(&store, "r1", &long, "").unwrap(),
        build_brief_dispatch(&store, "r1", &long).unwrap(),
        build_decider_dispatch(&store, "r1", &long, "", "cevap").unwrap(),
        build_decider_dispatch(&store, "r1", "g", "", &long).unwrap(),
        inline_or_file(&store, "r1", &long, &long, "", "handoff.md").unwrap(),
    ] {
        let local = deliverable("local", "codex", &d).unwrap();
        assert!(local.contains(root) && local.chars().count() <= INLINE_LIMIT_CHARS);
        let remote = deliverable("h2", "claude", &d).unwrap();
        assert!(!remote.contains(root) && remote.chars().count() > INLINE_LIMIT_CHARS);
        assert_eq!(deliverable("h2", "codex", &d), None);
    }
    let short = build_dispatch_prompt(&store, "r2", "kısa", "").unwrap();
    assert_eq!(
        deliverable("h2", "codex", &short),
        Some(short.text.as_str())
    );
}
