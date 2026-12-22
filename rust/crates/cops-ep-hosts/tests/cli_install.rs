//! `POST /api/cli/install` ↔ gerçek Python `cli_install.install_cli`, AĞSIZ: iki tarafta yalnız komut çalıştırıcı sahte
//! (Rust `Runner`, Python `subprocess.run`), aynı senaryoyu oynar. Sıfırlanmış ortam (`env_clear`, geçici `HOME` ve
//! `CLAUDEOPS_DIR`, kontrollü `PATH`). Karşılaştırılan: yanıt, komut dizisi + süre sınırları, `settings.json`,
//! `~/.claude/settings.json` (bayt + izin), kalan geçici dosyalar.
use cops_ep_hosts::cli_install::{install, Env, Run, Runner};
use cops_state::{StateDir, StateDocs};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

const PY: &str = r#"
import sys, json, os, subprocess
sys.path.insert(0, sys.argv[1])
from claudeops import cli_install
spec = json.loads(sys.argv[2])
root = spec["root"]
steps = spec["steps"]
calls = []
def fake(argv, capture_output=False, text=False, timeout=None):
    i = len(calls)
    calls.append([[a.replace(root, "$R") for a in argv], timeout])
    s = steps[i]
    if s.get("timeout"):
        raise subprocess.TimeoutExpired(argv, timeout)
    if "o" in s:
        with open(argv[argv.index("-o") + 1], "w") as f:
            f.write(s["o"])
    for p, body in s.get("files", {}).items():
        p = os.path.join(root, p)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(body)
    return subprocess.CompletedProcess(argv, s.get("code", 0), s.get("out", ""), s.get("err", ""))
cli_install.subprocess.run = fake
cli_install.NVM_INSTALL_SCRIPT_SHA256 = spec["sha"]
reply = cli_install.install_cli(spec["cli"], lang=spec["lang"])
print(json.dumps({"reply": reply, "calls": calls}))
"#;

/// sha256("nvm-script\n")
fn good_sha() -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b"nvm-script\n")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct Fake {
    root: PathBuf,
    steps: Vec<Value>,
    calls: Mutex<Vec<Value>>,
}

impl Runner for Fake {
    fn run(&self, argv: &[String], timeout: Duration) -> Run {
        let mut calls = self.calls.lock().unwrap();
        let root = self.root.to_str().unwrap();
        let shown: Vec<String> = argv.iter().map(|a| a.replace(root, "$R")).collect();
        let s = self.steps[calls.len()].clone();
        calls.push(json!([shown, timeout.as_secs()]));
        if s["timeout"] == true {
            return Run::TimedOut;
        }
        if let Some(body) = s["o"].as_str() {
            let i = argv.iter().position(|a| a == "-o").unwrap();
            std::fs::write(&argv[i + 1], body).unwrap();
        }
        for (p, body) in s["files"].as_object().into_iter().flatten() {
            let p = self.root.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body.as_str().unwrap()).unwrap();
        }
        Run::Done {
            code: s["code"].as_i64().unwrap_or(0) as i32,
            stdout: s["out"].as_str().unwrap_or("").into(),
            stderr: s["err"].as_str().unwrap_or("").into(),
        }
    }
}

#[derive(Default)]
struct Case {
    name: &'static str,
    cli: &'static str,
    en: bool,
    /// PATH'teki sahte çalıştırılabilirler.
    tools: &'static [&'static str],
    settings: Option<Value>,
    /// (`$HOME` altı yol, içerik, izin)
    home_files: Vec<(&'static str, String, u32)>,
    steps: Vec<Value>,
}

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn setup(c: &Case) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for d in ["state", "home", "path"] {
        std::fs::create_dir_all(t.path().join(d)).unwrap();
    }
    for tool in c.tools {
        let p = t.path().join("path").join(tool);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    if let Some(s) = &c.settings {
        std::fs::write(t.path().join("state/settings.json"), s.to_string()).unwrap();
    }
    for (rel, body, mode) in &c.home_files {
        let p = t.path().join("home").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(*mode)).unwrap();
    }
    t
}

/// Kurulum sonrası gözlenebilir durum (kök yolu `$R`).
fn observe(root: &Path) -> Value {
    let norm = |s: String| s.replace(root.to_str().unwrap(), "$R");
    let settings: Value = std::fs::read_to_string(root.join("state/settings.json"))
        .ok()
        .map(|t| serde_json::from_str(&norm(t)).unwrap())
        .unwrap_or(Value::Null);
    let claude = root.join("home/.claude/settings.json");
    let claude = std::fs::read_to_string(&claude).ok().map(|t| {
        let mode = std::fs::metadata(&claude).unwrap().permissions().mode() & 0o777;
        json!([t, mode])
    });
    let leftovers = std::fs::read_dir(root.join("state/bin"))
        .map(|d| {
            d.filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".install-")
            })
            .count()
        })
        .unwrap_or(0);
    json!({"settings": settings, "claude": claude, "leftovers": leftovers,
           "bin_dir": root.join("state/bin").is_dir()})
}

/// Geçici betik adları rastgele: `.install-<ad>-XXXX.sh` -> `.install-<ad>-*.sh`.
fn mask(calls: &Value) -> Value {
    let mut out = calls.clone();
    for call in out.as_array_mut().unwrap() {
        for a in call[0].as_array_mut().unwrap() {
            let s = a.as_str().unwrap();
            if let Some(i) = s.find("/.install-") {
                let name = s[i + 10..].split('-').next().unwrap();
                *a = json!(format!("{}/.install-{name}-*.sh", &s[..i]));
            }
        }
        call[1] = json!(call[1].as_f64().unwrap() as u64);
    }
    out
}

fn python(c: &Case, root: &Path) -> Value {
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let spec = json!({"root": root, "steps": c.steps, "sha": good_sha(), "cli": c.cli,
                      "lang": if c.en { "en" } else { "tr" }});
    let o = Command::new("/usr/bin/python3")
        .args(["-c", PY])
        .arg(py)
        .arg(spec.to_string())
        .env_clear()
        .env("HOME", root.join("home"))
        .env("CLAUDEOPS_DIR", root.join("state"))
        .env("PATH", root.join("path"))
        .env("PYTHONUSERBASE", user_base())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{}: {}",
        c.name,
        String::from_utf8_lossy(&o.stderr)
    );
    let text = String::from_utf8(o.stdout)
        .unwrap()
        .replace(root.to_str().unwrap(), "$R");
    serde_json::from_str(&text).unwrap()
}

fn rust(c: &Case, root: &Path) -> Option<(u16, Value, Value)> {
    let env = Env {
        state_dir: root.join("state"),
        home: root.join("home").to_str().unwrap().into(),
        path: Some(root.join("path").to_str().unwrap().into()),
        nvm_sha256: good_sha(),
    };
    let docs = StateDocs::new(StateDir::at(root.join("state")));
    let fake = Fake {
        root: root.to_path_buf(),
        steps: c.steps.clone(),
        calls: Mutex::new(Vec::new()),
    };
    let lang = if c.en { "en" } else { "tr" };
    let out = install(&env, &docs, &fake, c.cli, lang);
    let calls = Value::Array(fake.calls.into_inner().unwrap());
    let Some((status, body)) = out else {
        assert_eq!(calls, json!([]), "{}: bırakma komuttan önce olmalı", c.name);
        return None;
    };
    let body = body.to_compact().replace(root.to_str().unwrap(), "$R");
    Some((status, serde_json::from_str(&body).unwrap(), calls))
}

fn npm_ok(bin: &str) -> Value {
    json!({"files": {format!("state/bin/bin/{bin}"): "x"}})
}

fn cases() -> Vec<Case> {
    let d = Case::default;
    let nvm_ok = || json!({"files": {"home/.nvm/nvm.sh": "x"}});
    let dl = || json!({"o": "nvm-script\n"});
    let agy_ok = || json!({"files": {"state/bin/agy": "x"}});
    let long = "e".repeat(2500) + "\n\n";
    vec![
        Case {
            name: "codex npm",
            cli: "codex",
            tools: &["npm"],
            steps: vec![npm_ok("codex")],
            ..d()
        },
        Case {
            name: "claude yeni tui",
            cli: "claude",
            tools: &["npm"],
            steps: vec![npm_ok("claude")],
            ..d()
        },
        Case {
            name: "claude tui var",
            cli: "claude",
            tools: &["npm"],
            home_files: vec![(
                ".claude/settings.json",
                r#"{"tui":"fullscreen"}"#.into(),
                0o600,
            )],
            steps: vec![npm_ok("claude")],
            ..d()
        },
        Case {
            name: "claude tui eklenir, izin korunur",
            cli: "claude",
            tools: &["npm"],
            home_files: vec![(
                ".claude/settings.json",
                r#"{"z":1,"ş":[true,null,{}],"a":"b"}"#.into(),
                0o640,
            )],
            steps: vec![npm_ok("claude")],
            ..d()
        },
        Case {
            name: "claude bozuk ayar dokunulmaz",
            cli: "claude",
            tools: &["npm"],
            home_files: vec![(".claude/settings.json", "{bozuk".into(), 0o600)],
            steps: vec![npm_ok("claude")],
            ..d()
        },
        Case {
            name: "npm stderr kuyrugu",
            cli: "codex",
            tools: &["npm"],
            steps: vec![json!({"code": 1, "err": long, "out": "o"})],
            ..d()
        },
        Case {
            name: "npm yalniz stdout",
            cli: "codex",
            tools: &["npm"],
            steps: vec![json!({"code": 1, "out": " çıktı \n"})],
            ..d()
        },
        Case {
            name: "npm sessiz",
            cli: "copilot",
            tools: &["npm"],
            steps: vec![json!({"code": 1})],
            ..d()
        },
        Case {
            name: "npm zaman asimi en",
            cli: "codex",
            en: true,
            tools: &["npm"],
            steps: vec![json!({"timeout": true})],
            ..d()
        },
        Case {
            name: "npm ikili yok",
            cli: "codex",
            tools: &["npm"],
            steps: vec![json!({})],
            ..d()
        },
        Case {
            name: "npm ikili yok en",
            cli: "codex",
            en: true,
            tools: &["npm"],
            steps: vec![json!({})],
            ..d()
        },
        Case {
            name: "baskasinin kurulumu",
            cli: "codex",
            tools: &["npm", "codex"],
            ..d()
        },
        Case {
            name: "baskasinin kurulumu en",
            cli: "codex",
            en: true,
            tools: &["codex"],
            ..d()
        },
        Case {
            name: "kendi kurulumu guncellenir, diger alanlar korunur",
            cli: "codex",
            tools: &["npm", "codex"],
            settings: Some(
                json!({"theme": "dark", "cli_managed": {"codex": "1", "agy": "1"},
                                  "provider_bin": {"claude": "/x/claude", "agy": ""}}),
            ),
            steps: vec![npm_ok("codex")],
            ..d()
        },
        Case {
            name: "curl yok nvm",
            cli: "codex",
            ..d()
        },
        Case {
            name: "curl yok nvm en",
            cli: "codex",
            en: true,
            ..d()
        },
        Case {
            name: "nvm indirme hatasi",
            cli: "codex",
            tools: &["curl"],
            steps: vec![json!({"code": 22, "err": "curl: 404\n"})],
            ..d()
        },
        Case {
            name: "nvm indirme sessiz hata",
            cli: "codex",
            tools: &["curl"],
            steps: vec![json!({"code": 22})],
            ..d()
        },
        Case {
            name: "nvm indirme zaman asimi",
            cli: "codex",
            tools: &["curl"],
            steps: vec![json!({"timeout": true})],
            ..d()
        },
        Case {
            name: "nvm sha uyusmuyor",
            cli: "codex",
            tools: &["curl"],
            steps: vec![json!({"o": "kurcalanmis"})],
            ..d()
        },
        Case {
            name: "nvm sha uyusmuyor en",
            cli: "codex",
            en: true,
            tools: &["curl"],
            steps: vec![json!({"o": "kurcalanmis"})],
            ..d()
        },
        Case {
            name: "nvm betigi hata",
            cli: "codex",
            tools: &["curl"],
            steps: vec![dl(), json!({"code": 1, "err": "x"})],
            ..d()
        },
        Case {
            name: "nvm betigi nvm.sh birakmadi",
            cli: "codex",
            tools: &["curl"],
            steps: vec![dl(), json!({})],
            ..d()
        },
        Case {
            name: "nvm uctan uca",
            cli: "codex",
            tools: &["curl"],
            steps: vec![dl(), nvm_ok(), json!({}), npm_ok("codex")],
            ..d()
        },
        Case {
            name: "nvm var, node hatasi",
            cli: "codex",
            home_files: vec![(".nvm/nvm.sh", "x".into(), 0o600)],
            steps: vec![json!({"code": 3})],
            ..d()
        },
        Case {
            name: "nvm var, node zaman asimi",
            cli: "codex",
            home_files: vec![(".nvm/nvm.sh", "x".into(), 0o600)],
            steps: vec![json!({"timeout": true})],
            ..d()
        },
        Case {
            name: "agy curl yok",
            cli: "agy",
            ..d()
        },
        Case {
            name: "agy indirme hatasi",
            cli: "agy",
            tools: &["curl"],
            steps: vec![json!({"code": 6})],
            ..d()
        },
        Case {
            name: "agy betik hatasi",
            cli: "agy",
            tools: &["curl"],
            steps: vec![json!({"o": "s"}), json!({"code": 1, "out": "o"})],
            ..d()
        },
        Case {
            name: "agy zaman asimi",
            cli: "agy",
            tools: &["curl"],
            steps: vec![json!({"o": "s"}), json!({"timeout": true})],
            ..d()
        },
        Case {
            name: "agy basarili",
            cli: "agy",
            tools: &["curl"],
            steps: vec![json!({"o": "s"}), agy_ok()],
            ..d()
        },
        Case {
            name: "bilinmeyen cli",
            cli: "shell",
            ..d()
        },
        Case {
            name: "bos cli en",
            cli: "",
            en: true,
            ..d()
        },
    ]
}

#[test]
fn install_matches_python() {
    for c in cases() {
        let (py_dir, rs_dir) = (setup(&c), setup(&c));
        let want = python(&c, py_dir.path());
        let (status, reply, calls) = rust(&c, rs_dir.path()).expect(c.name);
        assert_eq!(status, 200, "{}", c.name);
        assert_eq!(reply, want["reply"], "{}: yanıt", c.name);
        assert_eq!(mask(&calls), mask(&want["calls"]), "{}: komutlar", c.name);
        assert_eq!(
            calls.as_array().unwrap().len(),
            c.steps.len(),
            "{}: senaryo tükenmeli",
            c.name
        );
        assert_eq!(
            observe(rs_dir.path()),
            observe(py_dir.path()),
            "{}: durum",
            c.name
        );
    }
}

/// Rust'ın birleştiremeyeceği ayar: hiçbir komut çalışmadan, hiçbir şey yazmadan Python'a.
#[test]
fn unsure_settings_pass_before_any_command() {
    for body in [
        "{bozuk",
        "[1]",
        r#"{"cli_managed": [1]}"#,
        r#"{"provider_bin": {"agy": 5}}"#,
        r#"{"cli_managed": {"agy": true}}"#,
    ] {
        let c = Case {
            name: "pass",
            cli: "codex",
            tools: &["npm"],
            ..Case::default()
        };
        let t = setup(&c);
        std::fs::write(t.path().join("state/settings.json"), body).unwrap();
        assert!(rust(&c, t.path()).is_none(), "{body}");
        assert_eq!(
            std::fs::read_to_string(t.path().join("state/settings.json")).unwrap(),
            body
        );
        assert!(!t.path().join("state/bin").exists(), "{body}");
    }
}
