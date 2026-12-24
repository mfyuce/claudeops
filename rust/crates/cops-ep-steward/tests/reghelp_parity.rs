//! G9 saf yardımcılar: Python `web_steward` işlevleriyle PARİTE (`_resource_blocked`, `_normalize_review_slots`,
//! `_normalize_model_list`, `_prefix_warning`). Gerçek Python işlevleri çağrılır (yalıtılmış HOME).
use cops_ep_steward::reghelp::*;
use std::io::Write;
use std::process::{Command, Stdio};

fn repo() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

const PY: &str = "import json, sys, os
from claudeops.commands import web_steward as ws
d = json.loads(sys.stdin.read())
out = {'blocked': [ws._resource_blocked(s) for s in d['paths']],
       'slots': [ws._normalize_review_slots(s) for s in d['slots']],
       'models': [ws._normalize_model_list(s) for s in d['models']],
       'prefix': [ws._prefix_warning(n, sid, {'owners': dict(o)}) for n, sid, o in d['prefix']]}
print(json.dumps(out))";

type PrefixCase<'a> = (&'a str, &'a str, Vec<(&'a str, &'a str)>);

#[test]
fn parity() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path().canonicalize().unwrap();
    let hs = h.to_str().unwrap();
    std::fs::create_dir_all(h.join(".ssh")).unwrap();
    std::fs::create_dir_all(h.join("proj")).unwrap();
    std::os::unix::fs::symlink(h.join(".ssh"), h.join("proj/link")).unwrap();
    let paths: Vec<String> = [
        "~/x.txt",
        "~/.claude.json",
        "~/.npmrc",
        "~/.config/rclone/rclone.conf",
        "~/.bash_history",
        "~/proj/.npmrc",
        "~/proj/.gizli/not.md",
        "/proc/self/environ",
        "/dev/shm/x",
        "/sys/x",
        "/devx/a",
        "/tmp/proc/a",
        "~/.ssh/id_x",
        "~/.ssh",
        "~/proj/link/a",
        "~/proj/link",
        "~/.claude/a",
        "~/.claudex",
        "~/.config/gh/hosts",
        "~/.config/ghx",
        "~/.env",
        "~/.env.local",
        "~/a/.envx",
        "~/k.PEM",
        "~/api-key.txt",
        "~/apikey",
        "~/Credentials.md",
        "~/id_rsa.pub",
        "~/sub/id_ed25519",
        "~/n/token.txt",
        "/tmp/passwd",
        "/etc/x",
        "~/proj/../.ssh/z",
        "rel/secret.txt",
        "rel/ok.txt",
        "~/a.jks",
        "~/.gnupg/x",
        "~/.local/share/keyrings/k",
        "~/.local/share/other",
        "~/.credentials.json",
        "~/ab.credentials.json",
        "~/f.kdbx",
        "/",
    ]
    .iter()
    .map(|p| p.replacen('~', hs, 1))
    .collect();
    let slots = [
        "",
        "off",
        " OFF ",
        "agy=1",
        "agy=1,claude=2",
        "AGY = 3 , evren=10",
        "agy=11",
        "agy=",
        "agy=x",
        "x=1",
        "agy",
        "a=1=2",
        "agy=01",
        "agy=1,",
        "\u{b}agy=2\u{b}",
        "agy=99999999999999999999",
        "ş",
    ];
    let models = [
        "",
        "a",
        "a,b",
        " a , b ,a,, c",
        "a b",
        "x/y:z@1[2]",
        "ü",
        &"m,".repeat(41),
        &format!("{},b", "x".repeat(121)),
        &"y".repeat(120),
        "a,\u{b}b",
        ",,",
    ];
    let prefix: Vec<PrefixCase> = vec![
        ("ncs", "default", vec![("ncs2", "iso"), ("zz", "default")]),
        ("ncs2", "default", vec![("ncs", "iso")]),
        ("ncs", "iso", vec![("ncs2", "iso")]),
        ("ncs", "default", vec![("ncs", "iso")]),
        (
            "a",
            "x",
            vec![("b2", "y"), ("a1", "y"), ("A", "z"), ("ab", "w")],
        ),
        ("ş", "x", vec![("şş", "y")]),
    ];
    let js =
        serde_json::json!({"paths": paths, "slots": slots, "models": models, "prefix": prefix});
    let mut c = Command::new("python3")
        .args(["-c", PY])
        .current_dir(repo().join("py"))
        .env_clear()
        .env("HOME", &h)
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONPATH", repo().join("py"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env(
            "PYTHONUSERBASE",
            String::from_utf8(
                Command::new("/usr/bin/python3")
                    .args(["-c", "import site; print(site.getuserbase())"])
                    .output()
                    .unwrap()
                    .stdout,
            )
            .unwrap()
            .trim(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(js.to_string().as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let py: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    for (i, p) in paths.iter().enumerate() {
        let r = resource_blocked(p, hs, &h);
        assert_eq!(r, py["blocked"][i].as_bool(), "resource_blocked {p}");
    }
    for (i, s) in slots.iter().enumerate() {
        let want = &py["slots"][i];
        match normalize_review_slots(s) {
            Some(r) => assert_eq!(
                r.map(serde_json::Value::from)
                    .unwrap_or(serde_json::Value::Null),
                *want,
                "slots {s:?}"
            ),
            None => assert!(!s.is_ascii(), "devir yalnız ASCII dışı {s:?}"),
        }
    }
    for (i, s) in models.iter().enumerate() {
        let want = &py["models"][i];
        match normalize_model_list(s) {
            Some(r) => assert_eq!(
                r.map(serde_json::Value::from)
                    .unwrap_or(serde_json::Value::Null),
                *want,
                "models {s:?}"
            ),
            None => assert!(!s.is_ascii(), "devir yalnız ASCII dışı {s:?}"),
        }
    }
    for (i, (n, sid, o)) in prefix.iter().enumerate() {
        let owners: Vec<(String, String)> =
            o.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect();
        assert_eq!(
            prefix_warning(n, sid, &owners),
            py["prefix"][i].as_str().unwrap(),
            "prefix {n}"
        );
    }
}
