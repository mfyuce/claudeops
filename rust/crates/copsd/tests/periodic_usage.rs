//! `usage_refresh`in copsd bağı. YALITIM: CLI'ların hepsi bu dosyanın yazdığı sahte betikler (koşmadan önce her argv'nin geçici dizinde
//! olduğu denetlenir), ikili araması boş `PATH`li ortamla, tmux testin kendi `TMUX_TMPDIR`ında, ağ sahte ([`FakeNet`]; `CurlNet` KOŞMAZ),
//! HOME/durum dizini geçici.
use cops_periodic::api_balance::{Fetch, Net};
use cops_periodic::exec::{run_job_hooks, Hooks};
use cops_periodic::handover::handover;
use cops_periodic::state::State;
use cops_periodic::usage_refresh::UsageHooks;
use cops_periodic::usage_tui::Timing;
use cops_providers::real::Env;
use cops_state::json::Json;
use cops_state::StateDir;
use copsd::periodic_usage::Config;
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Default)]
struct FakeNet(Arc<Mutex<Vec<String>>>);

const QUOTA: &str = r#"{"daily_limit_tokens":15000000,"daily_remaining_tokens":7500000,"daily_reset_at":"00:00","concurrency_limit":4,"concurrent_requests":1}"#;

impl Net for FakeNet {
    fn openrouter(&self, key: &str) -> Fetch {
        self.0.lock().unwrap().push(format!("openrouter {key}"));
        Fetch::Http(401)
    }
    fn evren(&self, key: &str) -> Option<Json> {
        self.0.lock().unwrap().push(format!("evren {key}"));
        Json::parse(QUOTA).ok()
    }
}

struct Sb {
    d: tempfile::TempDir,
    home: PathBuf,
    state: PathBuf,
    net: FakeNet,
}

fn script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Sb {
    fn new() -> Sb {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let state = home.join(".claude/claudeops");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(d.path().join("bin")).unwrap();
        Sb {
            home,
            state,
            net: FakeNet::default(),
            d,
        }
    }
    fn s(&self, p: &Path) -> String {
        p.to_str().unwrap().to_string()
    }
    /// Sahte claude/agy/copilot; her biri `ran-<ad>` bırakır. Dönüş: `provider_bin`.
    fn fakes(&self) -> Value {
        let bin = self.d.path().join("bin");
        let mark = |n: &str| self.s(&self.d.path().join(format!("ran-{n}")));
        let transcripts = self.s(&self.home.join(".claude/projects/-tmp"));
        std::fs::create_dir_all(&transcripts).unwrap();
        script(
            &bin.join("claude"),
            &format!(
                "#!/bin/sh\n: > '{}'\necho '<command-name>/usage</command-name>' > '{transcripts}/new.jsonl'\n\
                 echo 'Current session: 12% used · resets 5pm'\necho 'Current week (all models): 40% used'\n",
                mark("claude")
            ),
        );
        script(
            &bin.join("agy"),
            &format!(
                "#!/bin/sh\n: > '{}'\necho 'Waiting for authentication (timeout 60s)...' >&2\nexit 1\n",
                mark("agy")
            ),
        );
        script(
            &bin.join("copilot"),
            &format!(
                "#!/usr/bin/env bash\n: > '{}'\nprintf 'Do you trust the files in this folder?\\n❯ 1. Yes\\n  2. No (Esc)\\n'\n\
                 IFS= read -r -s -n1 k; [ -z \"$k\" ] || exit 1\nprintf '\\033[2J\\033[H❯ '\nread -r line\n[ \"$line\" = /usage ] || exit 1\n\
                 echo 'Plan ■■ 12% used · resets in 3 days'\nsleep 20\n",
                mark("copilot")
            ),
        );
        json!({"claude": self.s(&bin.join("claude")), "agy": self.s(&bin.join("agy")), "copilot": self.s(&bin.join("copilot"))})
    }
    fn ran(&self, n: &str) -> bool {
        self.d.path().join(format!("ran-{n}")).exists()
    }
    fn settings(&self, dir: &Path, v: &Value) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("settings.json"), v.to_string()).unwrap();
    }
    fn config(&self, state: &Path, path_env: &str) -> Config {
        let home = self.s(&self.home);
        let mut c = Config::system(state, &home);
        c.env = Env::fixed([("PATH", path_env), ("HOME", home.as_str())]);
        c.net = Box::new(self.net.clone());
        c.tui.live_dir = self.state.clone();
        c.tui.tmux_tmpdir = self.d.path().to_path_buf();
        c.tui.extra_env = vec![
            ("HOME".into(), self.home.clone().into()),
            ("SHELL".into(), "/bin/sh".into()),
            ("LANG".into(), "C.UTF-8".into()),
        ];
        c.timing = Timing {
            ready: Duration::from_secs(8),
            ready_pause: 0.2,
            trust_wait: 1.0,
            trust_step: 0.2,
            type_pause: 0.2,
            parse: Duration::from_secs(5),
            parse_step: 0.2,
            ..Timing::default()
        };
        c.fresh_timeout = Duration::from_secs(10);
        c
    }
    /// Gerçek CLI koşamayacağının kanıtı: her argv geçici dizinde.
    fn assert_only_fakes(&self, h: &UsageHooks) {
        for p in h.source.providers() {
            for a in [&p.fresh_argv, &p.tui_argv].into_iter().flatten() {
                assert!(
                    Path::new(&a[0]).starts_with(self.d.path()),
                    "gerçek ikili çözüldü: {a:?}"
                );
            }
        }
    }
    fn run(&self, state: &Path, usage: UsageHooks) -> cops_periodic::exec::JobResult {
        let dir = StateDir::at(state);
        let st = State::open(&state.join("periodic.db")).unwrap();
        handover(&dir, &st, "usage_refresh").unwrap();
        let h = Hooks {
            usage: Some(usage),
            ..Hooks::default()
        };
        run_job_hooks(&dir, &st, "usage_refresh", true, None, &h).unwrap()
    }
    fn usage_state(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.state.join("usage_state.json")).unwrap())
            .unwrap()
    }
}

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

/// Yalıtık Python (`PATH`te gerçek CLI yok).
fn python(script: &str, home: &Path, state: &Path, path_env: &str) -> Value {
    let mut ch = Command::new("/usr/bin/python3")
        .args(["-c", script])
        .arg(py_dir())
        .env_clear()
        .env("HOME", home)
        .env("CLAUDEOPS_DIR", state)
        .env("PATH", path_env)
        .env("LANG", "C.UTF-8")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin.take().unwrap().write_all(b"{}").unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

const PY_PROVIDERS: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops.providers import PROVIDERS
json.dump([{"name": n, "usage": p.usage_command() is not None, "fresh": p.usage_fresh_argv(), "tui": p.usage_fresh_tui_argv()}
           for n, p in PROVIDERS.items()], sys.stdout)
"#;

fn providers_json(h: &UsageHooks) -> Value {
    h.source
        .providers()
        .iter()
        .map(|p| json!({"name": p.name, "usage": p.has_usage, "fresh": p.fresh_argv, "tui": p.tui_argv}))
        .collect()
}

#[test]
fn provider_paths_match_python() {
    let sb = Sb::new();
    let bins = sb.fakes();
    let path_bin = sb.s(&sb.d.path().join("bin"));
    // ayardaki override
    sb.settings(&sb.state, &json!({"provider_bin": bins}));
    let h = sb.config(&sb.state, "/nonexistent").hooks().unwrap();
    assert_eq!(
        providers_json(&h),
        python(PY_PROVIDERS, &sb.home, &sb.state, "/nonexistent")
    );
    // override yok: PATH
    sb.settings(&sb.state, &json!({}));
    let h = sb.config(&sb.state, &path_bin).hooks().unwrap();
    assert_eq!(
        providers_json(&h),
        python(PY_PROVIDERS, &sb.home, &sb.state, &path_bin)
    );
}

#[test]
fn full_run_with_fake_clis_and_fake_network() {
    let sb = Sb::new();
    let bins = sb.fakes();
    sb.settings(
        &sb.state,
        &json!({"provider_bin": bins, "byok": {"ucli": {
            "UCLI_API_KEY": "sir-evren", "ANTHROPIC_API_KEY": "sir-anthropic", "OPENROUTER_API_KEY": "sir-or", "GROQ_API_KEY": "sir-groq"}},
            "ucli_cost": {"daily_cap_usd": 5, "credit_total_usd": 100, "credit_until": "2099-01-01"}}),
    );
    let h = sb.config(&sb.state, "/usr/bin:/bin").hooks().unwrap();
    sb.assert_only_fakes(&h);
    let r = sb.run(&sb.state, h);
    assert!(r.ok && r.applied, "{r:?}");
    assert_eq!(r.msg, "4 okundu, okunamayan: agy, api:Groq, api:OpenRouter");
    let v = sb.usage_state();
    let p = &v["providers"];
    assert_eq!(v["source"], "periodic");
    assert_eq!(p["claude"]["checked_via"], "fresh");
    assert_eq!(
        p["claude"]["entries"][0],
        json!({"label": "Current session", "percent": "12", "detail": "Resets 5pm"})
    );
    assert_eq!(p["agy"]["reason"], "auth_required");
    assert_eq!(p["copilot"]["checked_via"], "fresh_tui", "{v}");
    assert_eq!(p["copilot"]["entries"][0]["percent"], "12");
    let log = std::fs::read_to_string(sb.state.join("diag.log")).unwrap_or_default();
    assert!(log.contains("trust_dialog_accepted"), "{log}");
    assert_eq!(p["codex"]["reason"], "no_account_usage");
    assert_eq!(p["shell"]["supported"], false);
    assert!(
        !sb.home.join(".claude/projects/-tmp/new.jsonl").exists(),
        "claude transkripti silinir"
    );
    // API satırları Python `api_balance.collect` + `ucli_cost.state()` ile aynı
    let py = python(
        &format!(
            r#"
import sys, json, urllib.error
sys.path.insert(0, sys.argv[1])
from claudeops import api_balance, evren_scale, settings, ucli_cost
evren_scale.fetch_quota = lambda key: json.loads({QUOTA:?})
def opener(req, timeout=0):
    raise urllib.error.HTTPError(req.full_url, 401, "x", None, None)
json.dump(api_balance.collect((settings.load_settings().get("byok") or {{}}).get("ucli") or {{}}, ucli_cost.state(), opener), sys.stdout)
"#
        ),
        &sb.home,
        &sb.state,
        "/nonexistent",
    );
    for (name, row) in py.as_object().unwrap() {
        let mut got = p[name].as_object().unwrap().clone();
        for k in ["at", "ok_at", "stale_data"] {
            got.remove(k);
        }
        assert_eq!(Value::Object(got), *row, "{name}");
    }
    assert_eq!(py.as_object().unwrap().len(), 4);
    let mut calls = sb.net.0.lock().unwrap().clone();
    calls.sort();
    assert_eq!(calls, ["evren sir-evren", "openrouter sir-or"]);
    // anahtarlar durum dosyalarına ve günlüğe girmez
    for f in ["usage_state.json", "periodic_state.json", "diag.log"] {
        let t = std::fs::read_to_string(sb.state.join(f)).unwrap_or_default();
        assert!(!t.contains("sir-"), "{f}");
    }
    let left = std::fs::read_dir(h_sock_dir(&sb)).map_or(0, |r| {
        r.flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("cops-usage-"))
            .count()
    });
    assert_eq!(left, 0, "geçici tmux soketi kalmaz");
}

fn h_sock_dir(sb: &Sb) -> PathBuf {
    sb.config(&sb.state, "/nonexistent").tui.sock_dir()
}

#[test]
fn isolated_state_dir_runs_nothing() {
    let sb = Sb::new();
    let bins = sb.fakes();
    let other = sb.d.path().join("other-state");
    sb.settings(
        &other,
        &json!({"provider_bin": bins, "byok": {"ucli": {"UCLI_API_KEY": "k"}}}),
    );
    let h = sb.config(&other, "/usr/bin:/bin").hooks().unwrap();
    assert_eq!(h.live_dir, sb.state, "canlı dizin HOME'dan");
    sb.assert_only_fakes(&h);
    let r = sb.run(&other, h);
    assert!(r.ok && !r.applied, "{r:?}");
    for n in ["claude", "agy", "copilot"] {
        assert!(!sb.ran(n), "{n} koştu");
    }
    assert!(sb.net.0.lock().unwrap().is_empty());
    assert!(!other.join("usage_state.json").exists());
}

#[test]
fn unresolvable_bare_names_are_not_executed() {
    assert!(
        !Path::new("/usr/local/bin/claude").exists(),
        "bu test yalnız ikili çözülemezken güvenli"
    );
    let sb = Sb::new();
    let h = sb.config(&sb.state, "/nonexistent").hooks().unwrap();
    let argv0: Vec<String> = h
        .source
        .providers()
        .into_iter()
        .filter_map(|p| p.fresh_argv.or(p.tui_argv))
        .map(|a| a[0].clone())
        .collect();
    assert_eq!(argv0, ["claude", "agy", "copilot"]);
    let r = sb.run(&sb.state, h);
    assert_eq!(r.msg, "0 okundu, okunamayan: agy, claude, copilot");
    let v = sb.usage_state();
    for n in ["claude", "agy", "copilot"] {
        assert_eq!(v["providers"][n]["reason"], "not_installed", "{n}");
    }
}

#[test]
fn system_config_is_python_values() {
    let c = Config::system(Path::new("/x/state"), "/h");
    assert_eq!(c.fresh_timeout, Duration::from_secs(45));
    assert_eq!(c.timing.ready, Duration::from_secs(25));
    assert_eq!(c.tui.tmux_tmpdir, Path::new("/tmp"));
    let h = c.hooks().unwrap();
    assert_eq!(h.live_dir, Path::new("/h/.claude/claudeops"));
    assert_eq!(h.api_wait, Duration::from_secs(60));
}
