//! B1 bağı (dilim 70, rs/stew): `cops-stewardd --apply` için yerel oturum kapılarının TEK kurucusu. `realports_*` kütüphaneleri
//! hazırdı ama ikili hiçbirini bağlamıyordu (`with_sess`/`with_directive` boştu: başlatma/durdurma/devir güvenli tarafa düşerdi).
//! [`LiveWire::build`] kendi `SessionSvc`ini (copsd `session_hook::build_session_svc` ile aynı bileşenler; copsd'den AYRI süreç
//! olduğu için paylaşım yok, tek süreç B1 ayrı iş) ve `BrainControl`ü kurar; [`LiveWire::wire`] bir `RealEffects`e kimlik başına
//! `RealDirectivePorts` + `RealSessOps` takar (devir = `act_handover_fn`, beyin = `brain_start_fresh_via`). Durdurma YALNIZ
//! `SessionSvc` kill kuralı + `kill_path_stop`; yeni öldürme kodu, `pkill` ve süreç ağacı YOK. Anahtar KAPALI: çağıran
//! `cops-stewardd --apply --wire-sess` (varsayılan kapalı).
use crate::realfx::RealEffects;
use crate::realports_brainwire::{shared_brain_control_process, BrainWireIn};
use crate::realports_handover::{act_handover_fn, HandoverEnv};
use crate::realports_wire::{
    act_handover_hook, brain_start_fresh_via, real_extra, sess_hooks, sess_ports, wire_sess,
    RealExtraParts,
};
use crate::realports_wiredata::RealWireData;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::env::Env;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::Paths;
use cops_session_svc::SessionSvc;
use cops_state::{StateDir, StateDocs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct LiveWireIn {
    /// `CLAUDEOPS_DIR`.
    pub state_dir: PathBuf,
    pub home: String,
    /// Depo kökü (`py/` üstü): ucli/SearXNG yolları.
    pub repo_dir: String,
    pub env: Env,
    pub tmux: cops_tmux::Tmux,
}

pub struct LiveWire {
    svc: Arc<SessionSvc>,
    brain: Arc<crate::realports_brain::BrainControl>,
    scan: cops_procscan::Config,
    dir: PathBuf,
    home: String,
    tmux: cops_tmux::Tmux,
}

fn runtime(paths: &Paths, env: &Env, docs: &Arc<StateDocs>) -> SpawnRuntime {
    let store = StateDocStore::new(docs.clone());
    SpawnRuntime::build(RuntimeParts::new(
        paths.clone(),
        env.clone(),
        "python3",
        Arc::new(store),
    ))
}

impl LiveWire {
    pub fn build(i: LiveWireIn) -> Result<LiveWire, String> {
        let state = i
            .state_dir
            .to_str()
            .ok_or("durum dizini UTF-8 değil")?
            .to_string();
        if i.home.is_empty() {
            return Err("HOME yok".into());
        }
        let paths = Paths {
            claudeops_dir: state,
            home: i.home.clone(),
            repo_dir: i.repo_dir,
        };
        let docs = Arc::new(StateDocs::new(StateDir::at(&i.state_dir)));
        let svc = Arc::new(SessionSvc {
            rt: runtime(&paths, &i.env, &docs),
            docs: docs.clone(),
            tmux: i.tmux.clone(),
            state_dir: i.state_dir.clone(),
            new_chat: Mutex::new(()),
            session_mcp: None,
        });
        let scan = cops_procscan::Config::for_dirs(std::path::Path::new(&i.home), &i.state_dir);
        // `SessionSvc::rt` sahipli; beyin yaşam döngüsü `Arc<SpawnRuntime>` ister: ikinci örnek (yalnız bellek içi maliyet defteri
        // ve model önbellekleri ayrışır; durum belgeleri ortak `StateDocs`).
        let brain = shared_brain_control_process(BrainWireIn {
            rt: Arc::new(runtime(&paths, &i.env, &docs)),
            paths,
            env: i.env,
            tmux: i.tmux.clone(),
            scan_cfg: scan.clone(),
            docs,
            terminal: None,
            locks: Arc::new(crate::realports_brain::BrainLocks::default()),
            notifier: None,
            guard_path: None,
        });
        Ok(LiveWire {
            svc,
            brain,
            scan,
            dir: i.state_dir,
            home: i.home,
            tmux: i.tmux,
        })
    }

    pub fn svc(&self) -> Arc<SessionSvc> {
        self.svc.clone()
    }

    pub fn brain(&self) -> Arc<crate::realports_brain::BrainControl> {
        self.brain.clone()
    }

    /// `RealEffects::with_tour` için kancalar (dilim 71): `brain_start` = `BrainControl::start_plain` (fresh=False), `stop_brain` =
    /// `_act("stop", brain)` (`RealSessOps::act_stop`, kill kuralı yolu), `waiting_refusal` = beyin bir kutuda bekliyorsa
    /// `waiting_error` (KAPALI yön: bekleyeni yeniden açma). `enrich`/`attach_backlog`/`notools_recover` HENÜZ bağsız (kimlik
    /// madde, müdahale yok): sonraki dilim.
    pub fn tour(
        &self,
        effects: RealEffects,
        sid: &str,
        brain_name: &str,
        lang: &str,
    ) -> RealEffects {
        use crate::realfx::SessOps;
        let data = Arc::new(RealWireData::new(
            self.svc.clone(),
            self.scan.clone(),
            &self.home,
            self.dir.clone(),
            sid,
        ));
        let runner: Arc<dyn crate::realports_sess::SessRunner> = self.svc.clone();
        let hooks = |this: &LiveWire| {
            let h = act_handover_hook(
                act_handover_fn(HandoverEnv::new(
                    this.scan.clone(),
                    &this.home,
                    &this.dir.to_string_lossy(),
                    this.tmux.clone(),
                    lang,
                )),
                Box::new(|| {}),
            );
            sess_hooks(
                data.clone(),
                real_extra(RealExtraParts {
                    dir: this.dir.clone(),
                    sid: sid.to_string(),
                    clock: Arc::new(|| 0.0),
                    act_handover: h,
                    brain_start_fresh: brain_start_fresh_via(this.brain.clone(), sid.to_string()),
                    sleeper: Box::new(|_| {}),
                }),
            )
        };
        let ops = Arc::new(Mutex::new(crate::realports_sess::RealSessOps::with_runner(
            runner,
            crate::realports_sess::real_scan(self.scan.clone()),
            self.scan.clone(),
            self.tmux.clone(),
            hooks(self),
        )));
        let (b, sid1, name1) = (self.brain.clone(), sid.to_string(), brain_name.to_string());
        let (o1, o2, name2) = (ops.clone(), ops, brain_name.to_string());
        effects.with_tour(Box::new(crate::realports_sess::HookTour(
            crate::realports_sess::TourHooks {
                brain_start: Box::new(move || {
                    b.start_plain(&sid1)
                        .and_then(|j| serde_json::from_str(&j.to_compact()).ok())
                        .unwrap_or_else(
                            || serde_json::json!({"ok": false, "error": "brain_start unavailable"}),
                        )
                }),
                notools_recover: Box::new(|| None),
                enrich: Box::new(|it| it.clone()),
                attach_backlog: Box::new(|_| {}),
                waiting_refusal: Box::new(move || {
                    let mut o = o1.lock().unwrap_or_else(|e| e.into_inner());
                    let s = o.running(&name2)?;
                    let w = o.session_waiting(&s);
                    (!w.is_empty()).then(|| crate::directive_in::waiting_error(&name2, &w, ""))
                }),
                stop_brain: Box::new(move || {
                    o2.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .act_stop(&name1, false)
                }),
            },
        )))
    }

    /// `effects`e kimlik için yerel oturum kapılarını takar (`lang`: devir mesajı dili).
    pub fn wire(&self, effects: RealEffects, sid: &str, lang: &str) -> RealEffects {
        let data = Arc::new(RealWireData::new(
            self.svc.clone(),
            self.scan.clone(),
            &self.home,
            self.dir.clone(),
            sid,
        ));
        let mk = || {
            let handover = act_handover_hook(
                act_handover_fn(HandoverEnv::new(
                    self.scan.clone(),
                    &self.home,
                    &self.dir.to_string_lossy(),
                    self.tmux.clone(),
                    lang,
                )),
                Box::new(|| {}),
            );
            let x = real_extra(RealExtraParts {
                dir: self.dir.clone(),
                sid: sid.to_string(),
                clock: Arc::new(|| {
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0.0, |d| d.as_secs_f64())
                }),
                act_handover: handover,
                brain_start_fresh: brain_start_fresh_via(self.brain.clone(), sid.to_string()),
                sleeper: Box::new(|s| {
                    std::thread::sleep(std::time::Duration::from_secs_f64(s.max(0.0)))
                }),
            });
            sess_hooks(data.clone(), x)
        };
        let runner: Arc<dyn crate::realports_sess::SessRunner> = self.svc.clone();
        wire_sess(
            effects,
            sess_ports(runner, self.scan.clone(), self.tmux.clone(), mk),
        )
    }
}
