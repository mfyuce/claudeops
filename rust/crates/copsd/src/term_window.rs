//! `POST /api/term/open-window` için gerçek [`WindowOpener`] (web.py `_open_window`in dış dünyası): süreç taramasından
//! oturumun `cwd`si (Python `s.cwd`), sonra `spawn_exec::open_window` (var olan tmux oturumuna `gnome-terminal`; CLI yeniden
//! başlamaz). Anahtar `front_term_open_window`, varsayılan KAPALI; çok kullanıcıda ve oturum çekirdeği kurulamıyorsa yok.
use crate::routes::RouteCtx;
use cops_ep_term::resolve::{find_for_action, Found, Live, Probe};
use cops_ep_term::window::{self, WindowHook, WindowOpener};
use cops_ep_term::Term;
use cops_providers::real::scan::scan_config;
use cops_providers::real::tmux::CopsTmux;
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

impl ScanProbe<'_> {
    /// `_find_running_for_action(name)`: eşleşen süreçler, tarama kayıtlarıyla (`Ambiguous` = 2+ aday).
    pub fn find(&self, name: &str) -> Result<(bool, Vec<&cops_procscan::Session>), String> {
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

/// [`crate::routes`] `register_term`den (tek kullanıcı dalı) çağrılır.
pub(crate) fn register_open(table: &mut RouteTable, ctx: &RouteCtx, term: &Arc<Term>) {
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
    table.post(window::PATH, Arc::new(WindowHook(term.clone())));
    eprintln!("copsd: POST {} Rust'ta", window::PATH);
}
