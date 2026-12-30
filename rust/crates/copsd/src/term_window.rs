//! Masaüstünde pencere açan iki terminal ucunun gerçek dış dünyası: `open-window` ve `mirror-window`.
//!
//! `mirror-window` ([`MirrorOps`]): host kaydı `hosts.json`, satırlar Rust yoklayıcı önbelleğinden (`front_poller_shadow`
//! yoksa kaydedilmez; önbellek taze değilse istek Python'a), pencere `cops watch <host>:<ad> --port <dış port>`.
//! Anahtar `front_term_mirror_window`, varsayılan KAPALI.
//!
//! `open-window` [`WindowOpener`] (web.py `_open_window`in dış dünyası): süreç taramasından
//! oturumun `cwd`si (Python `s.cwd`), sonra `spawn_exec::open_window` (var olan tmux oturumuna `gnome-terminal`; CLI yeniden
//! başlamaz). Anahtar `front_term_open_window`, varsayılan KAPALI; çok kullanıcıda ve oturum çekirdeği kurulamıyorsa yok.
use crate::routes::{RemotePosts, RouteCtx};
use cops_ep_hosts::{shadow::Shadow, HostsSource, StateHosts};
use cops_ep_term::mirror::{self, MirrorHook, MirrorOps, MirrorRow};
use cops_ep_term::resolve::{find_for_action, Found, Live, Probe};
use cops_ep_term::window::{self, WindowHook, WindowOpener};
use cops_ep_term::Term;
use cops_providers::real::scan::scan_config;
use cops_providers::real::tmux::CopsTmux;
use cops_providers::spawn_exec::Launcher;
use cops_proxy::gate::WakeSink;
use cops_proxy::routes::RouteTable;
use cops_session_svc::SessionSvc;
use cops_state::instances::Instances;
use cops_state::Json;
use std::sync::Arc;

/// Tek taramanın anlık görüntüsü üzerinde Python `_find_running_for_action` (yalnız `sessions` ve `registered`).
pub(crate) struct ScanProbe<'a> {
    pub sessions: &'a [cops_procscan::Session],
    pub instances: Instances<'a>,
}

impl<'a> ScanProbe<'a> {
    /// `_find_running_for_action(name)`: eşleşen süreçler, tarama kayıtlarıyla (`Ambiguous` = 2+ aday).
    pub fn find(&self, name: &str) -> Result<(bool, Vec<&'a cops_procscan::Session>), String> {
        let (ambiguous, live) = match find_for_action(self, name)? {
            Found::Exact(v) => (false, v),
            Found::UniqueBase(l) => (false, vec![l]),
            Found::Ambiguous(v) => (true, v),
            Found::None => (false, vec![]),
        };
        let procs = live
            .iter()
            .filter_map(|l| {
                self.sessions
                    .iter()
                    .find(|s| s.name == l.name && s.pid == l.pid)
            })
            .collect();
        Ok((ambiguous, procs))
    }
}

impl Probe for ScanProbe<'_> {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(self
            .sessions
            .iter()
            .map(|s| Live {
                name: s.name.clone(),
                pid: s.pid,
                cli: s.cli.clone(),
            })
            .collect())
    }
    fn registered(&self, name: &str) -> bool {
        !matches!(self.instances.get(name), None | Some(Json::Null))
    }
    fn tmux_backed(&self, _: u32) -> bool {
        false
    }
    fn has_session(&self, _: &str) -> bool {
        false
    }
}

struct Opener {
    svc: Arc<SessionSvc>,
    wake: Arc<dyn WakeSink>,
}

impl WindowOpener for Opener {
    fn open(&self, name: &str, session: &str) -> Result<bool, String> {
        let paths = self.svc.rt.paths();
        let scan = cops_procscan::find_sessions(&scan_config(paths), cops_procscan::CpuMode::Skip);
        if let Some(e) = scan.diag.proc_root_error {
            return Err(format!("süreç tablosu okunamadı: {e}"));
        }
        let probe = ScanProbe {
            sessions: &scan.sessions,
            instances: Instances::new(&self.svc.docs),
        };
        // Arada kaybolduysa pencere açılmaz (`term_session_gone`).
        let (ambiguous, procs) = probe.find(name)?;
        let Some(s) = procs.first().filter(|_| !ambiguous) else {
            return Ok(false);
        };
        let tmux = Arc::new(CopsTmux::new(
            self.svc.tmux.clone(),
            &paths.repo_dir,
            self.svc.rt.env().clone(),
        ));
        cops_providers::spawn_exec::open_window(&self.svc.rt.launcher(tmux), session, &s.cwd, None)
            .map_err(|e| format!("{e:?}"))
    }

    fn wake(&self) {
        self.wake.wake();
    }
}

struct Mirror {
    svc: Arc<SessionSvc>,
    hosts: StateHosts,
    shadow: Arc<Shadow>,
    port: u16,
}

impl Mirror {
    fn launcher(&self) -> Launcher {
        let tmux = Arc::new(CopsTmux::new(
            self.svc.tmux.clone(),
            &self.svc.rt.paths().repo_dir,
            self.svc.rt.env().clone(),
        ));
        self.svc.rt.launcher(tmux)
    }
}

/// Önbellek satırı: yalnız sözlükler (Python `isinstance(r, dict)`), alanlar Python doğruluk değeriyle.
fn mirror_row(v: &serde_json::Value) -> Option<MirrorRow> {
    let m = v.as_object()?;
    let truthy = |k: &str| {
        m.get(k)
            .and_then(|v| Json::parse(&v.to_string()).ok())
            .is_some_and(|j| j.truthy())
    };
    Some(MirrorRow {
        name: m.get("name")?.as_str()?.to_string(),
        running: truthy("running"),
        tmux: truthy("tmux"),
    })
}

impl MirrorOps for Mirror {
    fn ready(&self, host: &str) -> bool {
        !self.host_registered(host) || self.shadow.cached_sessions(host).is_some()
    }
    fn host_registered(&self, host: &str) -> bool {
        self.hosts
            .hosts()
            .is_ok_and(|l| l.iter().any(|h| h.name == host))
    }
    fn cached_rows(&self, host: &str) -> Vec<MirrorRow> {
        let rows = self.shadow.cached_sessions(host).unwrap_or_default();
        rows.iter().filter_map(mirror_row).collect()
    }
    fn detect_display(&self) -> String {
        self.launcher().detect_display()
    }
    fn mirror_running(&self, spec: &str) -> bool {
        let cfg = scan_config(self.svc.rt.paths());
        cops_procscan::mirrors::running_mirrors(&cfg)
            .get(spec)
            .is_some_and(|p| !p.is_empty())
    }
    fn focus(&self, spec: &str, display: &str) -> bool {
        cops_procscan::mirrors::focus_window(spec, display)
    }
    fn launch(&self, host: &str, name: &str, port: u16, display: &str) -> bool {
        cops_providers::spawn_exec::open_mirror_window(
            &self.launcher(),
            self.svc.rt.paths(),
            host,
            name,
            port,
            Some(display),
        )
        .unwrap_or_else(|e| {
            eprintln!("copsd: {}: pencere açılamadı: {e:?}", mirror::PATH);
            false
        })
    }
    fn port(&self) -> u16 {
        self.port
    }
}

pub(crate) fn register_mirror(table: &mut RouteTable, ctx: &RouteCtx, term: &Arc<Term>) {
    if !ctx.state_dir.join(mirror::ACTIVATION_FILE).is_file() {
        return;
    }
    let refuse = |why: &str| eprintln!("copsd: POST {} Python'da: {why}", mirror::PATH);
    let svc = match ctx.shared_session_svc() {
        Ok(s) => s,
        Err(why) => return refuse(why),
    };
    let Some(port) = ctx.listen_port else {
        return refuse("dinlenen port bilinmiyor");
    };
    let Some(shadow) = crate::routes::shadow_of(ctx) else {
        return refuse("poller önbelleği yok (front_poller_shadow)");
    };
    term.set_mirror_ops(Arc::new(Mirror {
        svc,
        hosts: StateHosts {
            docs: ctx.state.clone(),
            path: ctx.state_dir.join("hosts.json"),
        },
        shadow,
        port,
    }));
    table.post(mirror::PATH, Arc::new(MirrorHook(term.clone())));
    eprintln!("copsd: POST {} Rust'ta", mirror::PATH);
}

/// [`crate::routes`] `register_term`den (tek kullanıcı dalı) çağrılır.
pub(crate) fn register_open(
    table: &mut RouteTable,
    ctx: &RouteCtx,
    term: &Arc<Term>,
    remote: &RemotePosts,
) {
    if !ctx.state_dir.join(window::ACTIVATION_FILE).is_file() {
        return;
    }
    let svc = match ctx.shared_session_svc() {
        Ok(s) => s,
        Err(why) => {
            eprintln!("copsd: POST {} Python'da: {why}", window::PATH);
            return;
        }
    };
    term.set_window_opener(Arc::new(Opener {
        svc,
        wake: ctx.wake.clone(),
    }));
    table.post(
        window::PATH,
        remote.wrap(window::PATH, Arc::new(WindowHook(term.clone()))),
    );
    eprintln!("copsd: POST {} Rust'ta", window::PATH);
}
