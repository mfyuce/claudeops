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
use cops_providers::{Cli, LiveSnapshot};
use cops_state::instances::Instances;
use cops_state::{Json, StateDocs};
use cops_steward_engine::live::LiveFacts;
use cops_steward_engine::realports::RealRemoteIo;
use cops_steward_engine::remotesess::RemoteIo;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;

fn pyexc(ty: &str, msg: impl Into<String>) -> PyExc {
    PyExc {
        ty: ty.into(),
        msg: msg.into(),
    }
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
            .map(|s| TLive {
                name: s.name.clone(),
                pid: s.pid,
                cli: s.cli.clone(),
            })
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
}

impl RealLocalFacts {
    pub fn new(
        cfg: cops_procscan::Config,
        home: &str,
        state_dir: &str,
        tmux: cops_tmux::Tmux,
    ) -> Self {
        RealLocalFacts {
            live: LiveFacts::new(cfg, home, state_dir, tmux.clone()),
            docs: StateDocs::new(cops_state::StateDir::at(state_dir)),
            pane: TmuxPane::new(tmux.clone()),
            tmux,
        }
    }

    /// `find_sessions(measure_cpu=False)`; süreç tablosu okunamadıysa `None`.
    fn scan(&self) -> Option<Vec<cops_procscan::Session>> {
        let scan =
            cops_procscan::find_sessions(self.live.scan_config(), cops_procscan::CpuMode::Skip);
        scan.diag.proc_root_error.is_none().then_some(scan.sessions)
    }
}

impl LocalFacts for RealLocalFacts {
    fn find_running(&self, name: &str) -> R<(Kind, Vec<HoProc>)> {
        let scanned =
            cops_procscan::find_sessions(self.live.scan_config(), cops_procscan::CpuMode::Skip)
                .sessions;
        let probe = ScanProbe {
            sessions: &scanned,
            docs: &self.docs,
            tmux: &self.tmux,
        };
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
    fn reply_marker(&self, p: &HoProc, sid: Option<&str>) -> R<Option<String>> {
        Ok(self.live.with_live(wall(), |l| {
            l.reply_marker_text(Cli::parse(&p.cli), &p.cwd, sid)
        }))
    }
    fn snapshot_for_live_sid(&self, cwd: &str, cli: &str) -> R<Option<LiveSnapshot>> {
        let scan = || self.scan();
        Ok(self.live.with_live(wall(), |l| {
            l.snapshot_for_live_sid(Cli::parse(cli), cwd, &scan)
        }))
    }
    fn busy_pattern(&self, cli: &str) -> R<Option<String>> {
        Ok(Cli::parse(cli).busy_status_pattern().map(str::to_string))
    }
    fn discover_live_sid(&self, p: &HoProc, snapshot: &LiveSnapshot) -> R<Option<String>> {
        let scan = || self.scan();
        Ok(self
            .live
            .with_live(wall(), |l| l.discover_live_sid(&p.cwd, snapshot, &scan)))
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
        RealRemoteWorld {
            io: Mutex::new(io),
            fed,
            rt,
        }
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
        let opts = GetOpts {
            dedup: true,
            timeout: None,
        };
        let r = self.block(self.fed.client.proxy_get(
            &hosts,
            host,
            path,
            params,
            opts,
            Caller::Unbound,
        ));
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
        let r = self.block(self.fed.client.proxy_action(
            &hosts,
            host,
            path,
            map,
            None,
            Caller::Unbound,
        ));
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
    pub fn new(
        diag: cops_providers::real::diaglog::DiagLog,
        notify: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        RealHoRuntime { diag, notify }
    }
}

impl HoRuntime for RealHoRuntime {
    fn diag(&self, event: &str, fields: Vec<(&'static str, String)>) {
        let f: Vec<(&str, serde_json::Value)> = fields
            .iter()
            .map(|(k, v)| (*k, serde_json::Value::String(v.clone())))
            .collect();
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
    pub fn new(
        svc: Arc<cops_session_svc::SessionSvc>,
        cfg: cops_procscan::Config,
        home: &str,
        state_dir: &str,
    ) -> Self {
        let tmux = svc.tmux.clone();
        RealSessionBinder {
            live: LiveFacts::new(cfg, home, state_dir, tmux.clone()),
            pane: TmuxPane::new(tmux),
            svc,
        }
    }
}

impl crate::compose::SessionBinder for RealSessionBinder {
    fn with_session(&self, lang: &str, f: &mut dyn FnMut(&crate::compose::SessionWorld<'_>)) {
        let sessions =
            cops_procscan::find_sessions(self.live.scan_config(), cops_procscan::CpuMode::Skip)
                .sessions;
        let diag = cops_providers::real::diaglog::DiagLog::from_env(
            self.live.paths(),
            &cops_providers::real::Env::process(),
        );
        let io = cops_steward_engine::realports_handover::RealHandoverIo::new(
            self.live.refs(),
            &self.pane,
            diag,
            sessions,
        );
        self.svc.with_ctx(lang, &mut |ctx, host| {
            f(&crate::compose::SessionWorld {
                ctx,
                host,
                handover: &io,
            });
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
        dyn Fn() -> (
                cops_steward_engine::realports_sess::RealDirectivePorts,
                cops_steward_engine::realports_sess::RealSessOps,
            ) + Send
            + Sync,
    >,
    pub remote_io: Box<dyn Fn() -> Box<dyn RemoteIo + Send> + Send + Sync>,
    /// `hosts.json` kayıtlı host adları.
    pub known_hosts: Box<dyn Fn() -> std::collections::HashSet<String> + Send + Sync>,
    /// `instances.json` blueprint'leri (oturum adı -> blueprint).
    pub blueprints: Box<dyn Fn() -> HashMap<String, String> + Send + Sync>,
}

impl crate::compose::EngineBinder for RealEngineBinder {
    fn with_engine(
        &self,
        f: &mut dyn FnMut(
            &cops_steward_engine::directive_in::DirCtx<'_>,
            &mut dyn cops_steward_engine::directive_in::DirPorts,
        ),
    ) {
        let (dirp, sess) = (self.sess_ports)();
        let remote = (self.remote_io)();
        cops_steward_engine::realports_dir::with_engine_ctx(
            &self.dir,
            &self.sid,
            (self.clock)(),
            (self.known_hosts)(),
            (self.blueprints)(),
            move |projects, world| {
                cops_steward_engine::realports_dir::RealDirPorts::new(
                    sess, dirp, projects, world, remote,
                )
            },
            f,
        );
    }
}

/// Gerçek [`crate::HoStopGate`]: YEREL hedef ucli üst oturumu/çocuk ajanıysa (`cops_session_svc::agent_related`: çocuk adı, token dosyası,
/// `ucli_agents.json`; belge okunamazsa/bozuksa `true`) Python'a düşer. Uzak host adı yerel kayıtlarla karar verilemez: ertelenmez
/// (uzak yolda `parent_closed` yok).
pub struct RealHoStopGate {
    pub state_dir: std::path::PathBuf,
}

impl crate::HoStopGate for RealHoStopGate {
    fn defer_to_python(&self, host: &str, name: &str, _exact: bool) -> bool {
        (host.is_empty() || host == "local")
            && cops_session_svc::agent_related(&self.state_dir, name)
    }
}

/// [`ho_stop_hook`] girdisi: copsd-ent'in sağladığı süreç içi nesneler. Hepsi `Arc`/kapanış; hiçbiri yeni durum açmaz.
pub struct Wiring {
    /// copsd `session_hook` ile AYNI süreçte paylaşılan oturum çekirdeği (tek süreç B1).
    pub svc: Arc<cops_session_svc::SessionSvc>,
    pub scan: cops_procscan::Config,
    pub home: String,
    /// claudeops durum dizini (`front_ho_stop_local`, `steward/`, `ucli_agents.json` burada).
    pub state_dir: std::path::PathBuf,
    /// Motor durumu okumaları (`realports_wire::WireData`; gerçek uygulaması copsd-ent).
    pub data: Arc<dyn cops_steward_engine::realports_wire::WireData>,
    pub fed: Arc<Federation>,
    pub rt: Handle,
    pub breaker: Arc<cops_hosts::health::Breaker>,
    pub diag: cops_providers::real::diaglog::DiagLog,
    /// `web_ws.notify_status_changed()`.
    pub notify: Arc<dyn Fn() + Send + Sync>,
    /// Devir sonrası motor tarama önbelleğini düşür (`_scan_invalidate`).
    pub invalidate: Arc<dyn Fn() + Send + Sync>,
    pub known_hosts: Arc<dyn Fn() -> std::collections::HashSet<String> + Send + Sync>,
    pub blueprints: Arc<dyn Fn() -> HashMap<String, String> + Send + Sync>,
}

/// `POST /api/stop` `ho:true` + `GET /api/stop/status` kancası, gerçek bileşenlerle ([`ComposedHoStopIo`] + [`RealHoStopGate`]).
/// Yan etkisiz kurulur; etkinleştirme `front_ho_stop_local` dosyası ve `copsd::Hooks::ho_stop` (copsd-ent) işidir.
pub fn ho_stop_hook(w: Wiring) -> crate::HoStopHook {
    use cops_steward_engine::realports_handover::{act_handover_fn, HandoverEnv};
    use cops_steward_engine::realports_wire::{
        act_handover_hook, real_extra, sess_hooks, sess_ports, RealExtraParts,
    };
    let clock: Arc<dyn Fn() -> f64 + Send + Sync> = Arc::new(wall);
    let tmux = w.svc.tmux.clone();
    let state_str = w.state_dir.to_string_lossy().to_string();
    let mk_hooks = {
        let (data, scan, home, state, tmux, inval, clock, dir) = (
            w.data.clone(),
            w.scan.clone(),
            w.home.clone(),
            state_str.clone(),
            tmux.clone(),
            w.invalidate.clone(),
            clock.clone(),
            w.state_dir.clone(),
        );
        move || {
            let env = HandoverEnv::new(scan.clone(), &home, &state, tmux.clone(), "tr");
            let inv = inval.clone();
            sess_hooks(
                data.clone(),
                real_extra(RealExtraParts {
                    dir: dir.clone(),
                    sid: "default".into(),
                    clock: clock.clone(),
                    act_handover: act_handover_hook(act_handover_fn(env), Box::new(move || inv())),
                    // beyin açma bu yoldan ULAŞILMAZ (ho-stop yalnız devir/durdurma): kapalı yön
                    brain_start_fresh: Box::new(
                        || serde_json::json!({"ok": false, "error": "brain_start ho-stop yolunda bağlı değil"}),
                    ),
                    sleeper: Box::new(|s| {
                        std::thread::sleep(std::time::Duration::from_secs_f64(s))
                    }),
                }),
            )
        }
    };
    let runner: Arc<dyn cops_steward_engine::realports_sess::SessRunner> = w.svc.clone();
    let (scan2, tmux2) = (w.scan.clone(), tmux.clone());
    let (fed, rt, br) = (w.fed.clone(), w.rt.clone(), w.breaker.clone());
    let engine = RealEngineBinder {
        dir: w.state_dir.clone(),
        sid: "default".into(),
        clock: clock.clone(),
        sess_ports: Box::new(move || {
            sess_ports(runner.clone(), scan2.clone(), tmux2.clone(), &mk_hooks)
        }),
        remote_io: {
            let (fed, rt, br) = (fed.clone(), rt.clone(), br.clone());
            Box::new(move || Box::new(RealRemoteIo::new(fed.clone(), rt.clone(), br.clone())))
        },
        known_hosts: {
            let k = w.known_hosts.clone();
            Box::new(move || k())
        },
        blueprints: {
            let b = w.blueprints.clone();
            Box::new(move || b())
        },
    };
    let io = crate::compose::ComposedHoStopIo {
        runtime: Arc::new(RealHoRuntime::new(w.diag, w.notify)),
        facts: Arc::new(RealLocalFacts::new(
            w.scan.clone(),
            &w.home,
            &state_str,
            tmux,
        )),
        session: Arc::new(RealSessionBinder::new(
            w.svc.clone(),
            w.scan,
            &w.home,
            &state_str,
        )),
        engine: Arc::new(engine),
        remote: Arc::new(RealRemoteWorld::new(
            RealRemoteIo::new(fed.clone(), rt.clone(), br),
            fed,
            rt,
        )),
    };
    crate::HoStopHook::threaded(
        Arc::new(io),
        Arc::new(RealHoStopGate {
            state_dir: w.state_dir,
        }),
    )
}
