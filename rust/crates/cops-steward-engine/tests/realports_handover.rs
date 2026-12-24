//! `realports_handover` (B2 `SessHooks::act_handover`): Python kehaneti `web._handover` ile. Sahte `/proc` + geçici HOME/durum dizini;
//! canlı tmux'a hiçbir şey gönderilmez (hedef yok, hata yolu), gerçek `~/.claude`a dokunulmaz.
use cops_steward_engine::realports_handover::{act_handover_fn, handover_message, HandoverEnv};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn oracle_py() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap()
}

fn python(state: &Path, home: &Path, code: &str) -> Value {
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let out = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys, json\nsys.path.insert(0, sys.argv[1])\n{code}"),
        ])
        .arg(oracle_py())
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("HOME", home)
        .env("CLAUDEOPS_DIR", state)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("PYTHONUSERBASE", userbase)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("python3");
    assert!(
        out.status.success(),
        "python: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn handover_message_matches_python_constants() {
    let d = tempfile::tempdir().unwrap();
    let py = python(
        d.path(),
        d.path(),
        "from claudeops.handover import HANDOVER_MSG_DEFAULT as t, HANDOVER_MSG_DEFAULT_EN as e\nprint(json.dumps({'tr': t, 'en': e}))",
    );
    assert_eq!(handover_message("tr"), py["tr"].as_str().unwrap());
    assert_eq!(handover_message("en"), py["en"].as_str().unwrap());
    assert_eq!(handover_message("xx"), py["tr"].as_str().unwrap());
}

fn env(d: &Path, lang: &str) -> HandoverEnv {
    std::fs::create_dir_all(d.join("proc")).unwrap();
    std::fs::create_dir_all(d.join(".claude/sessions")).unwrap();
    let mut cfg = cops_procscan::Config::for_dirs(d, d);
    cfg.proc_root = d.join("proc");
    HandoverEnv::new(
        cfg,
        d.to_str().unwrap(),
        d.to_str().unwrap(),
        cops_tmux::Tmux::with_socket("cops-test-handover-none"),
        lang,
    )
}

#[test]
fn unknown_session_reply_matches_python_not_running() {
    for lang in ["tr", "en"] {
        let d = tempfile::tempdir().unwrap();
        let py = python(
            d.path(),
            d.path(),
            &format!(
                "from claudeops.commands import web\nprint(json.dumps(web._handover('zz-no-such-session-x', '{lang}')))"
            ),
        );
        let mut f = act_handover_fn(env(d.path(), lang));
        let rs = f("zz-no-such-session-x", "");
        assert_eq!(rs, py, "lang {lang}");
        assert_eq!(rs["ok"], json!(false));
    }
}

/// `claude_defaults.preserved()` tutamacı canlı geçişleri sarar: tutamaç yokken `Unsupported` (hiçbir tuş gitmez), varken geçiş
/// denenir (özel tmux soketinde oturum yok: ekran okunamaz, hiçbir şey gönderilmez), tutamaç düşünce yuva yine boşalır.
#[test]
fn preserved_handle_wraps_live_switches_and_releases_on_drop() {
    use cops_ep_session::handover_apply::HandoverIo;
    use cops_providers::real::pane::TmuxPane;
    use cops_providers::SwitchOutcome;
    use cops_steward_engine::live::LiveFacts;
    use cops_steward_engine::realports_handover::RealHandoverIo;
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("proc")).unwrap();
    std::fs::create_dir_all(d.path().join(".claude")).unwrap();
    let mut cfg = cops_procscan::Config::for_dirs(d.path(), d.path());
    cfg.proc_root = d.path().join("proc");
    let tmux = cops_tmux::Tmux::with_socket("cops-test-handover-none");
    let live = LiveFacts::new(
        cfg,
        d.path().to_str().unwrap(),
        d.path().to_str().unwrap(),
        tmux.clone(),
    );
    let pane = TmuxPane::new(tmux);
    let io = RealHandoverIo::new(
        live.refs(),
        &pane,
        cops_providers::real::diaglog::DiagLog::from_env(
            live.paths(),
            &cops_providers::real::Env::process(),
        ),
        vec![],
    );
    assert_eq!(
        io.apply_model_switch("zz", "sonnet").unwrap(),
        SwitchOutcome::Unsupported
    );
    {
        let _g = io.preserve_defaults();
        assert_ne!(
            io.apply_model_switch("zz", "sonnet").unwrap(),
            SwitchOutcome::Unsupported
        );
        assert_ne!(
            io.apply_effort_switch("zz", "high").unwrap(),
            SwitchOutcome::Unsupported
        );
    }
    assert_eq!(
        io.apply_effort_switch("zz", "high").unwrap(),
        SwitchOutcome::Unsupported
    );
}
