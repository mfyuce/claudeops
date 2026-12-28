//! Shell oturumunun içinde ELLE açılan claude (28 Ara): satır adı claude'un başlığıdır, o adda tmux oturumu yoktur. GERÇEK
//! tmux (yalıtılmış soket) + sahte CLI (`exec -a claude cat`); Python eşi `py/tests/test_shell_inner_cli.py`.
mod common;
use common::*;
use cops_ep_term::resolve::{Live, Probe};
use cops_ep_term::{write, Term};
use cops_state::Json;
use cops_tmux::{HostPane, Tmux};
use std::sync::Arc;

struct Fake {
    name: String,
    pid: u32,
    tmux: Tmux,
}

impl Probe for Fake {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(vec![Live {
            name: self.name.clone(),
            pid: self.pid,
            cli: "claude".into(),
        }])
    }
    fn registered(&self, _: &str) -> bool {
        false
    }
    fn tmux_backed(&self, _: u32) -> bool {
        true
    }
    fn has_session(&self, name: &str) -> bool {
        self.tmux.has_session(name).unwrap_or(false)
    }
    fn host_pane(&self, pid: u32, name: &str) -> Option<HostPane> {
        self.tmux.host_pane(pid, name)
    }
}

fn argv0(pid: u32) -> String {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    String::from_utf8_lossy(raw.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
}

fn child_named(parent: u32, name: &str) -> Option<u32> {
    let raw = std::fs::read_to_string(format!("/proc/{parent}/task/{parent}/children")).ok()?;
    raw.split_whitespace()
        .filter_map(|p| p.parse().ok())
        .find(|p| argv0(*p) == name)
}

/// `shell_t` oturumu (panelin düz shell'i) + içinde elle yazılıp ön planda koşan sahte claude.
fn setup(s: &Server) -> (u32, u32) {
    s.spawn(
        "shell_t",
        "bash -c 'exec -a claudeops-shell bash --norc --noprofile -i'",
    );
    let shell: u32 = s
        .raw(&["list-panes", "-t", "=shell_t:", "-F", "#{pane_pid}"])
        .trim()
        .parse()
        .unwrap();
    wait_until(|| argv0(shell) == "claudeops-shell", "kabuk");
    s.raw(&["send-keys", "-t", "=shell_t:", "-l", "(exec -a claude cat)"]);
    s.raw(&["send-keys", "-t", "=shell_t:", "Enter"]);
    wait_until(|| child_named(shell, "claude").is_some(), "sahte claude");
    (shell, child_named(shell, "claude").unwrap())
}

fn term(s: &Server, name: &str, pid: u32) -> Arc<Term> {
    Term::new(
        Box::new(Fake {
            name: name.into(),
            pid,
            tmux: s.tmux.clone(),
        }),
        s.tmux.clone(),
    )
}

fn code(v: &Json) -> &str {
    v.get("code").and_then(Json::as_str).unwrap_or("")
}

fn is_ok(v: &Json) -> bool {
    v.get("ok").and_then(Json::as_bool) == Some(true)
}

#[test]
fn girdi_saran_pane_e_gider() {
    let s = Server::new();
    let (shell, pid) = setup(&s);
    let name = "Team-review: of #1";
    let host = s.tmux.host_pane(pid, name).expect("içeride");
    assert_eq!((host.session.as_str(), host.foreground), ("shell_t", true));
    assert_eq!(s.tmux.host_pane(shell, "shell_t"), None, "kabuğun kendisi");
    assert!(s.tmux.host_pane(pid, "shell_t").is_some(), "adaş claude");
    let t = term(&s, name, pid);
    assert!(is_ok(&write::do_input(&t, name, "merhaba dunya", false)));
    wait_until(
        || s.screen("shell_t").matches("merhaba dunya").count() >= 2,
        "cat çıktısı",
    );
    // motor metni elle açılana gitmez
    let v = write::do_input_auto(&t, name, "motor", false);
    assert_eq!(code(&v), "nested_unsupported", "{v:?}");
}

#[test]
fn askidaki_cli_ye_yazilmaz() {
    let s = Server::new();
    let (_, pid) = setup(&s);
    s.raw(&["send-keys", "-t", "=shell_t:", "C-z"]);
    wait_until(|| s.screen("shell_t").contains("Stopped"), "askı");
    let t = term(&s, "askida", pid);
    for v in [
        write::do_input(&t, "askida", "true", false),
        write::do_raw(&t, "askida", "true\r", false),
        write::do_key(&t, "askida", "C-c", false),
    ] {
        assert_eq!(code(&v), "nested_not_foreground", "{v:?}");
    }
    // yalnız bu testin kendi sahte süreci kapanır
    s.raw(&["kill-session", "-t", "=shell_t"]);
}

#[test]
fn pane_hedefi_oturum_kapatamaz_ve_boyutu_dogru_pane_den_okur() {
    let s = Server::new();
    s.spawn("shell_t", "cat");
    s.raw(&["split-window", "-t", "=shell_t:", "-l", "5", "cat"]);
    let panes = s.tmux.host_panes();
    assert_eq!(panes.len(), 2);
    for p in &panes {
        let target = cops_tmux::pane_target(&p.pane_id);
        assert!(s.tmux.kill_session(&target).is_err(), "oturum kapandı");
        let rows = s.tmux.pane_size(&target).unwrap().rows;
        let want = s.raw(&["display-message", "-p", "-t", &p.pane_id, "#{pane_height}"]);
        assert_eq!(rows.to_string(), want.trim());
    }
    assert!(s.tmux.has_session("shell_t").unwrap());
}
