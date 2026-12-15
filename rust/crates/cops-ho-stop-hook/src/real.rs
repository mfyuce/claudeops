//! B15 bağı: [`LocalFacts`], [`RemoteWorld`], [`HoRuntime`] GERÇEK gövdeleri (daha önce yalnız testlerde sahte vardı).
//! Hepsi çekirdek parçaların ince yapıştırıcısıdır, yeni mantık yok: tarama `cops_procscan::find_sessions`, ad çözümü
//! `cops_ep_term::resolve::find_for_action_with` (Python `_find_running_for_action`), konuşma okuma `Live` (`LiveFacts::with_live`),
//! meşgul sorgusu `cops_ep_v1::real_turn::BusyMatcher` (= `turns.is_busy_now`), uzak okuma/yazma `cops-hosts` vekili.
//! Tek kullanıcı kipi: `bind_principal`/`emit_event` yoktur (çok kullanıcıda ho-stop zaten Python'a gider, `copsd::ho_stop`).
use crate::compose::{HoRuntime, LocalFacts, RemoteWorld};
use cops_ep_session::ho_stop::{HoProc, Kind, PyExc, R};
use cops_ep_term::resolve::{find_for_action_with, Found, Live as TLive, Probe};
use cops_ep_v1::real_turn::BusyMatcher;
use cops_hosts::federation::Federation;
use cops_hosts::proxy::GetOpts;
use cops_hosts::sign::Caller;
use cops_providers::real::pane::TmuxPane;
use cops_providers::Cli;
use cops_state::instances::Instances;
use cops_state::{Json, StateDocs};
use cops_steward_engine::live::LiveFacts;
use cops_steward_engine::realports::RealRemoteIo;
use cops_steward_engine::remotesess::RemoteIo;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;

fn pyexc(ty: &str, msg: impl Into<String>) -> PyExc {
    PyExc { ty: ty.into(), msg: msg.into() }
}

fn wall() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `find_running` için tek taramalık [`Probe`] (kayıt `instances.json`, tmux soruları kullanılmaz).
struct ScanProbe<'a> {
    sessions: &'a [cops_procscan::Session],
    docs: &'a StateDocs,
    tmux: &'a cops_tmux::Tmux,
}

impl Probe for ScanProbe<'_> {
    fn sessions(&self) -> Result<Vec<TLive>, String> {
        Ok(self
            .sessions
            .iter()
            .map(|s| TLive { name: s.name.clone(), pid: s.pid, cli: s.cli.clone() })
            .collect())
    }
    fn registered(&self, name: &str) -> bool {
        Instances::new(self.docs).get(name).is_some()
    }
    fn tmux_backed(&self, pid: u32) -> bool {
        self.tmux.is_tmux_backed(pid)
    }
    fn has_session(&self, name: &str) -> bool {
        self.tmux.has_session(name).unwrap_or(false)
    }
}

/// Gerçek [`LocalFacts`].
pub struct RealLocalFacts {
    live: LiveFacts,
    docs: StateDocs,
    tmux: cops_tmux::Tmux,
    pane: TmuxPane,
    /// `find_running` sonucundaki hedeflerin cwd -> cli eşlemesi: `HoStopIo::snapshot_for_live_sid(cwd)` cli taşımaz (Python
    /// `provider` değişkeni çağıranda); bu çağrı yalnız hedefin `sid`i yokken ve hemen `find_running`den sonra gelir.
    cwd_cli: Mutex<HashMap<String, String>>,
}

impl RealLocalFacts {
    pub fn new(cfg: cops_procscan::Config, home: &str, state_dir: &str, tmux: cops_tmux::Tmux) -> Self {
        RealLocalFacts {
            live: LiveFacts::new(cfg, home, state_dir, tmux.clone()),
            docs: StateDocs::new(cops_state::StateDir::at(state_dir)),
            pane: TmuxPane::new(tmux.clone()),
            tmux,
            cwd_cli: Mutex::new(HashMap::new()),
        }
    }
}

impl LocalFacts for RealLocalFacts {
    fn find_running(&self, name: &str) -> R<(Kind, Vec<HoProc>)> {
        let scanned = cops_procscan::find_sessions(self.live.scan_config(), cops_procscan::CpuMode::Skip).sessions;
        let probe = ScanProbe { sessions: &scanned, docs: &self.docs, tmux: &self.tmux };
        let found = find_for_action_with(&probe, name, true).map_err(|e| pyexc("OSError", e))?;
        let to_proc = |l: &TLive| {
            let s = scanned.iter().find(|s| s.name == l.name && s.pid == l.pid);
            HoProc {
                name: l.name.clone(),
                pid: l.pid,
                cli: l.cli.clone(),
                cwd: s.map(|s| s.cwd.clone()).unwrap_or_default(),
                sid: s.and_then(|s| s.sid.clone()),
            }
        };
        let (kind, procs) = match &found {
            Found::Exact(v) => (Kind::Exact, v.iter().map(to_proc).collect::<Vec<_>>()),
            Found::UniqueBase(l) => (Kind::UniqueBase, vec![to_proc(l)]),
            Found::Ambiguous(v) => (Kind::Ambiguous, v.iter().map(to_proc).collect()),
            Found::None => (Kind::None, vec![]),
        };
        if let Ok(mut m) = self.cwd_cli.lock() {
            m.clear();
            for p in &procs {
                m.insert(p.cwd.clone(), p.cli.clone());
            }
        }
        Ok((kind, procs))
    }
    fn has_conversation(&self, cli: &str) -> R<bool> {
        Ok(Cli::parse(cli).has_conversation())
    }
    fn is_tmux_backed(&self, pid: u32) -> R<bool> {
        Ok(self.tmux.is_tmux_backed(pid))
    }
    fn last_exchange(&self, p: &HoProc, sid: Option<&str>) -> R<Option<Json>> {
        Ok(self.live.with_live(wall(), |l| {
            l.last_exchange(Cli::parse(&p.cli), &p.cwd, sid).map(|ex| {
                let mut m = cops_state::Map::new();
                m.insert("user".into(), py_to_json(&ex.user));
                m.insert("assistant".into(), py_to_json(&ex.assistant));
                Json::Object(m)
            })
        }))
    }
    fn snapshot_for_live_sid(&self, cwd: &str) -> R<bool> {
        let cli = self.cwd_cli.lock().ok().and_then(|m| m.get(cwd).cloned()).unwrap_or_default();
        Ok(self.live.with_live(wall(), |l| l.snapshot_for_live_sid(Cli::parse(&cli)).is_some()))
    }
    fn busy_pattern(&self, cli: &str) -> R<Option<String>> {
        Ok(Cli::parse(cli).busy_status_pattern().map(str::to_string))
    }
    fn discover_live_sid(&self, p: &HoProc) -> R<Option<String>> {
        // Python: `provider.discover_live_sid(cwd, live_snapshot)`; anlık görüntü `wait_local` içinde ayrıca alınır, burada yok.
        Ok(self.live.with_live(wall(), |l| l.discover_live_sid(Cli::parse(&p.cli), None)))
    }
    fn busy_now(&self, name: &str, pattern: &str) -> R<bool> {
        // `BusyMatcher` Sync değil (desen önbelleği RefCell): çağrı başına taze (önbellek yalnız aynı çağrı içinde işe yarar)
        Ok(BusyMatcher::default().busy_now(&self.pane, name, pattern))
    }
}

fn py_to_json(v: &cops_providers::pyjson::Py) -> Json {
    Json::parse(&v.to_value().to_string()).unwrap_or(Json::Null)
}

/// Gerçek [`RemoteWorld`]: satırlar motorun `RealRemoteIo::rows` (taze değilse `None`), vekil `cops-hosts` istemcisi
/// (`Caller::Unbound`: tek kullanıcı kipi; çok kullanıcıda kimlik bağlı `Caller` gerekir, ho-stop o kipte Python'a gider).
pub struct RealRemoteWorld {
    io: Mutex<RealRemoteIo>,
    fed: Arc<Federation>,
    rt: Handle,
}

impl RealRemoteWorld {
    pub fn new(io: RealRemoteIo, fed: Arc<Federation>, rt: Handle) -> Self {
        RealRemoteWorld { io: Mutex::new(io), fed, rt }
    }
    fn block<F: std::future::Future>(&self, f: F) -> F::Output {
        if Handle::try_current().is_ok() {
            tokio::task::block_in_place(|| self.rt.block_on(f))
        } else {
            self.rt.block_on(f)
        }
    }
}

fn reply_json(body: serde_json::Value, status: u16) -> (Json, u16) {
    (Json::parse(&body.to_string()).unwrap_or(Json::Null), status)
}

impl RemoteWorld for RealRemoteWorld {
    fn rows(&self, host: &str) -> Option<Vec<Json>> {
        let rows = self.io.lock().ok()?.rows(host);
        crate::compose::rows_to_json(rows)
    }
    fn proxy_get(&self, path: &str, host: &str, params: &[(&str, &str)]) -> (Json, u16) {
        let hosts = self.fed.source.load();
        let opts = GetOpts { dedup: true, timeout: None };
        let r = self.block(self.fed.client.proxy_get(&hosts, host, path, params, opts, Caller::Unbound));
        reply_json(r.0, r.1)
    }
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> (Json, u16) {
        let hosts = self.fed.source.load();
        let map = match serde_json::from_str::<serde_json::Value>(&body.to_compact()) {
            Ok(serde_json::Value::Object(m)) => m,
            _ => {
                return reply_json(
                    serde_json::json!({"ok": false, "error": format!("{host} unreachable: request body must be an object")}),
                    0,
                )
            }
        };
        let r = self.block(self.fed.client.proxy_action(&hosts, host, path, map, None, Caller::Unbound));
        reply_json(r.0, r.1)
    }
}

/// Gerçek [`HoRuntime`]: saat varsayılanları (gerçek), günlük `DiagLog`, durum bildirimi enjekte edilir (`web_ws.notify_status_changed`).
/// Kimlik bağı ve K5 olayı YOK (tek kullanıcı; çok kullanıcıda enterprise `authz` bağlar).
pub struct RealHoRuntime {
    diag: cops_providers::real::diaglog::DiagLog,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl RealHoRuntime {
    pub fn new(diag: cops_providers::real::diaglog::DiagLog, notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        RealHoRuntime { diag, notify }
    }
}

impl HoRuntime for RealHoRuntime {
    fn diag(&self, event: &str, fields: Vec<(&'static str, String)>) {
        let f: Vec<(&str, serde_json::Value)> =
            fields.iter().map(|(k, v)| (*k, serde_json::Value::String(v.clone()))).collect();
        self.diag.log(event, &f);
    }
    fn bind_principal(&self, _principal: Option<&str>) {}
    fn emit_event(&self, _path: &str, _host: &str, _name: &str, _principal: Option<&str>) {}
    fn notify_status_changed(&self) {
        (self.notify)();
    }
}

/// Gerçek [`SessionBinder`]: `SessionSvc::with_ctx` (TAZE tarama + `Ctx` + `RealHost`) + `RealHandoverIo` (tmux paneli, canlı okuma,
/// `claude_defaults` tutamacı). Kilidi DIŞARIDA tutmaz: `Host::lock` yalnız `apply_stop` içinde alınır (B15 tuzak c).
pub struct RealSessionBinder {
    svc: Arc<cops_session_svc::SessionSvc>,
    live: LiveFacts,
    pane: TmuxPane,
}

impl RealSessionBinder {
    pub fn new(svc: Arc<cops_session_svc::SessionSvc>, cfg: cops_procscan::Config, home: &str, state_dir: &str) -> Self {
        let tmux = svc.tmux.clone();
        RealSessionBinder { live: LiveFacts::new(cfg, home, state_dir, tmux.clone()), pane: TmuxPane::new(tmux), svc }
    }
}

impl crate::compose::SessionBinder for RealSessionBinder {
    fn with_session(&self, lang: &str, f: &mut dyn FnMut(&crate::compose::SessionWorld<'_>)) {
        let sessions = cops_procscan::find_sessions(self.live.scan_config(), cops_procscan::CpuMode::Skip).sessions;
        let io = cops_steward_engine::realports_handover::RealHandoverIo::new(&self.live, &self.pane, sessions);
        self.svc.with_ctx(lang, &mut |ctx, host| {
            f(&crate::compose::SessionWorld { ctx, host, handover: &io });
        });
    }
}

/// Gerçek [`EngineBinder`]: `default` kimliği için ÇAĞRI BAŞINA taze `DirCtx` (`with_engine_ctx`) + gerçek `DirPorts`. Portların
/// bağımlı olduğu motor durumu (`WireData` kancaları, uzak G/Ç, host listesi, blueprint'ler) fabrikalardan gelir (copsd-ent).
pub struct RealEngineBinder {
    pub dir: std::path::PathBuf,
    pub sid: String,
    pub clock: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// `(RealDirectivePorts, RealSessOps)` (`realports_wire::sess_ports`): her çağrıda taze kancalarla.
    pub sess_ports: Box<
        dyn Fn() -> (cops_steward_engine::realports_sess::RealDirectivePorts, cops_steward_engine::realports_sess::RealSessOps)
            + Send
            + Sync,
    >,
    pub remote_io: Box<dyn Fn() -> Box<dyn RemoteIo + Send> + Send + Sync>,
    /// `hosts.json` kayıtlı host adları.
    pub known_hosts: Box<dyn Fn() -> std::collections::HashSet<String> + Send + Sync>,
    /// `instances.json` blueprint'leri (oturum adı -> blueprint).
    pub blueprints: Box<dyn Fn() -> HashMap<String, String> + Send + Sync>,
}

impl crate::compose::EngineBinder for RealEngineBinder {
    fn with_engine(&self, f: &mut dyn FnMut(&cops_steward_engine::directive_in::DirCtx<'_>, &mut dyn cops_steward_engine::directive_in::DirPorts)) {
        let (dirp, sess) = (self.sess_ports)();
        let remote = (self.remote_io)();
        cops_steward_engine::realports_dir::with_engine_ctx(
            &self.dir,
            &self.sid,
            (self.clock)(),
            (self.known_hosts)(),
            (self.blueprints)(),
            move |projects, world| cops_steward_engine::realports_dir::RealDirPorts::new(sess, dirp, projects, world, remote),
            f,
        );
    }
}
