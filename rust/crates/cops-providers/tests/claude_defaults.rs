//! Python `claude_defaults.preserved()` ile parite: aynı "önce" ve "sonra" dosyalarında sonuç bayt bayt aynı.
//! Her iki taraf da YALNIZ geçici HOME'da çalışır.

use cops_providers::claude_defaults::preserved;
use cops_providers::probe::Paths;
use cops_providers::tui::{Key, Pane, PaneSendError};
use cops_providers::Diag;
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Default)]
struct Log(RefCell<Vec<&'static str>>);

impl Pane for Log {
    fn send_text(&self, _: &str, _: &str, _: f64) -> Result<(), PaneSendError> {
        unreachable!()
    }
    fn send_key(&self, _: &str, _: Key) -> Result<(), PaneSendError> {
        unreachable!()
    }
    fn capture(&self, _: &str, _: u32) -> Option<String> {
        unreachable!()
    }
    fn monotonic(&self) -> f64 {
        0.0
    }
    fn sleep(&self, _: f64) {}
    fn diag(&self, d: &Diag) {
        self.0.borrow_mut().push(d.event);
    }
}

fn settings(home: &Path) -> PathBuf {
    home.join(".claude/settings.json")
}

fn home_with(before: Option<&str>) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude/claudeops")).unwrap();
    if let Some(text) = before {
        std::fs::write(settings(home.path()), text).unwrap();
    }
    home
}

fn paths(home: &Path) -> Paths {
    let home = home.to_str().unwrap().to_string();
    Paths {
        claudeops_dir: format!("{home}/.claude/claudeops"),
        repo_dir: String::new(),
        home,
    }
}

fn rust_run(before: Option<&str>, after: &str) -> (Option<String>, Vec<&'static str>) {
    let home = home_with(before);
    let log = Log::default();
    {
        let _guard = preserved(&log, &paths(home.path()));
        std::fs::write(settings(home.path()), after).unwrap();
    }
    assert!(home
        .path()
        .join(".claude/claudeops/claude_defaults.lock")
        .is_file());
    let out = std::fs::read_to_string(settings(home.path())).ok();
    (out, log.0.take())
}

const DRIVER: &str = r#"
import sys
sys.path.insert(0, sys.argv[1])
from claudeops import claude_defaults as d
with d.preserved():
    with open(d.SETTINGS_PATH, "w", encoding="utf-8") as f:
        f.write(sys.argv[2])
"#;

fn python_run(before: Option<&str>, after: &str) -> Option<String> {
    let home = home_with(before);
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let status = Command::new("python3")
        .args(["-I", "-c", DRIVER])
        .arg(py)
        .arg(after)
        .env("HOME", home.path())
        .env_remove("CLAUDEOPS_DIR")
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::read_to_string(settings(home.path())).ok()
}

#[test]
fn matches_python_byte_for_byte() {
    let base =
        r#"{"model": "claude-opus-5-5", "effortLevel": "high", "theme": "koyu ışık", "n": 1.5}"#;
    let low = r#"{"model": "sonnet", "effortLevel": "medium", "theme": "koyu ışık", "n": 1.5}"#;
    let per_model = r#"{"modelSettings": {"a": {"effortLevel": "high", "x": 1}, "b": {}}}"#;
    let cases: &[(Option<&str>, &str)] = &[
        (Some(base), low),
        (Some(base), base),
        (
            Some(base),
            r#"{"effortLevel":"high","model":"claude-opus-5-5"}"#,
        ),
        (Some("{}"), low),
        (Some(r#"{"model": null}"#), "{}"),
        (Some(base), "{}"),
        (
            Some(per_model),
            r#"{"modelSettings": {"a": {"effortLevel": "low", "x": 2}, "b": {}, "c": {"effortLevel": "low"},
                "d": {"effortLevel": "low", "y": []}}, "k": 1}"#,
        ),
        (
            Some("{}"),
            r#"{"modelSettings": {"c": {"effortLevel": "low"}}}"#,
        ),
        (Some("{}"), r#"{"model": "sonnet", "modelSettings": {}}"#),
        (Some("{}"), r#"{"modelSettings": {}}"#),
        (Some(per_model), r#"{"model": "sonnet"}"#),
        (
            Some(base),
            r#"{"model": "sonnet", "modelSettings": {"a": 3}}"#,
        ),
        (Some(base), r#"{"model": "sonnet", "modelSettings": [1]}"#),
        (
            Some(r#"{"modelSettings": [1]}"#),
            r#"{"model": "s", "modelSettings": {"a": {}}}"#,
        ),
        (Some("bozuk"), low),
        (Some("[1]"), low),
        (Some(base), "yarım {"),
        (None, low),
    ];
    for (before, after) in cases {
        let (rust, _) = rust_run(*before, after);
        assert_eq!(
            rust,
            python_run(*before, after),
            "önce={before:?} sonra={after}"
        );
    }
}

#[test]
fn restore_is_logged_and_a_bad_shape_writes_nothing() {
    let (out, log) = rust_run(Some(r#"{"model": "opus"}"#), r#"{"model": "sonnet"}"#);
    assert_eq!(out.as_deref(), Some("{\n  \"model\": \"opus\"\n}\n"));
    assert_eq!(log, ["claude_defaults_restored"]);
    let after = r#"{"model": "sonnet", "modelSettings": {"a": 3}}"#;
    let (out, log) = rust_run(Some("{}"), after);
    assert_eq!(out.as_deref(), Some(after));
    assert_eq!(log, ["claude_defaults_restore_failed"]);
}

#[test]
fn symlinked_settings_keep_the_link_and_the_mode() {
    let home = home_with(None);
    let real = home.path().join("real.json");
    std::fs::write(&real, r#"{"model": "opus"}"#).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
    std::os::unix::fs::symlink(&real, settings(home.path())).unwrap();
    let log = Log::default();
    {
        let _guard = preserved(&log, &paths(home.path()));
        std::fs::write(&real, r#"{"model": "sonnet"}"#).unwrap();
    }
    let link = std::fs::symlink_metadata(settings(home.path())).unwrap();
    assert!(link.file_type().is_symlink());
    assert!(std::fs::read_to_string(&real).unwrap().contains("opus"));
    let mode = std::fs::metadata(&real).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}
