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

fn wall_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

pub struct LiveWireIn {
    /// `CLAUDEOPS_DIR`.
    pub state_dir: PathBuf,
    pub home: String,
    /// Depo kökü (`py/` üstü): ucli/SearXNG yolları.
    pub repo_dir: String,
    pub env: Env,
    pub tmux: cops_tmux::Tmux,
    /// Eklentinin oturum MCP fabrikası (copsd `ctx.session_mcp` karşılığı; çekirdek üretemez, ikiliyi kuran verir). `None` = motorun
    /// açtığı oturumlarda eklenti araçları YOK ([`LiveWire::session_mcp_gap`]).
    pub session_mcp: Option<cops_providers::hooks::SessionMcpFactory>,
}

/// `hosts.json` SALT OKUMA kaynağı (db kipinde DB doğruluk kaynağı, `StateDocs::read`); `promote` bilerek no-op: gölge/okuma
/// kolu host kaydını DEĞİŞTİRMEZ (adres terfisi copsd yazıcısının işi, `cops-ep-hosts` `WritingSource`).
struct ReadOnlyHosts {
    docs: Arc<StateDocs>,
    path: PathBuf,
}

impl cops_hosts::federation::HostSource for ReadOnlyHosts {
    fn load(&self) -> Vec<cops_hosts::record::HostRecord> {
        let Some(j) = self.docs.read("hosts", &self.path).into_option() else {
            return Vec::new();
        };
        serde_json::to_value(&j)
            .map(|v| cops_hosts::record::parse_value(&v).hosts)
            .unwrap_or_default()
    }
    fn promote(&self, _name: &str, _new_base_url: &str) {}
}

pub struct LiveWire {
    /// Uzak okuma/vekil için tokio çalışma zamanı (`RealRemoteIo` `Handle::block_on`); `fed` poller'ı bunda koşar.
    rt: tokio::runtime::Runtime,
    fed: Arc<cops_hosts::Federation>,
    breaker: Arc<cops_hosts::health::Breaker>,
    _running: cops_hosts::federation::Running,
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
            session_mcp: i.session_mcp.clone(),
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
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("tokio: {e}"))?;
        let src = ReadOnlyHosts {
            docs: Arc::new(StateDocs::new(StateDir::at(&i.state_dir))),
            path: i.state_dir.join("hosts.json"),
        };
        let fed = cops_hosts::Federation::new(
            Arc::new(cops_hosts::proxy::HostClient::default()),
            Arc::new(src),
        );
        let _running = {
            let _g = rt.enter();
            fed.start()
        };
        Ok(LiveWire {
            rt,
            fed,
            breaker: Arc::new(cops_hosts::health::Breaker::default()),
            _running,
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

    /// `default_model_for(get_provider(cli))` (`register`: model verilmeyen yeni proje).
    pub fn default_model(&self) -> crate::realports_post::DefaultModel {
        let svc = self.svc.clone();
        Arc::new(move |cli: &str| {
            let cli = cops_providers::Cli::parse(cli);
            let (settings, probe, paths) = (svc.settings(), svc.rt.probe(), svc.rt.paths());
            let catalog = svc.rt.models.catalog(cli, &settings, paths, &probe);
            cops_providers::Providers {
                settings: &settings,
                catalog: &catalog,
                paths,
                probe: &probe,
            }
            .default_model_for(cli)
        })
    }

    /// Eklenti oturum MCP'si bağlı değilse açılış uyarısı (R1-09): panelden açılan oturumda olan araçlar motorun açtığında olmaz.
    pub fn session_mcp_gap(&self) -> Option<&'static str> {
        self.svc.session_mcp.is_none().then_some(
            "eklenti oturum MCP'si bağlı değil: motorun açtığı oturumlarda eklenti araçları (ör. notes) olmaz",
        )
    }

    pub fn brain(&self) -> Arc<crate::realports_brain::BrainControl> {
        self.brain.clone()
    }

    /// `RealEffects::with_remote` (dilim 72): `RealRemoteIo` (önbellek = `Federation` poller'ı, vekil `HostClient`, devre kesici
    /// süreç ortak). Host kaydı SALT OKUNUR. Uzak yaşam döngüsü (`_ensure_running_remote` vb.) Rust'ta hâlâ BİLİNÇLİ RED (G6).
    pub fn remote(&self, effects: RealEffects) -> RealEffects {
        effects.with_remote(Box::new(self.remote_io()))
    }

    /// HTTP yüzünün uzak host okumaları (`realports_get`): aynı poller önbelleği ve devre kesici, ağa gitmez.
    pub fn remote_reads(&self) -> Arc<dyn crate::realports_get::RemoteReads> {
        Arc::new(crate::realports_get::FedReads {
            fed: self.fed.clone(),
            rt: self.rt.handle().clone(),
            breaker: self.breaker.clone(),
        })
    }

    /// `RealEffects::with_tour` için kancalar (dilim 71): `brain_start` = `BrainControl::start_in_tick` (fresh=False; tick kimlik kilidini zaten tutar), `stop_brain` =
    /// `_act("stop", brain, exact=True)` (`RealSessOps::act_stop`, kill kuralı yolu), `waiting_refusal` = beyin bir kutuda bekliyorsa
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
        let tctx = Arc::new(crate::realports_tourctx::TourCtx {
            data: data.clone(),
            live: crate::live::LiveFacts::new(
                self.scan.clone(),
                &self.home,
                &self.dir.to_string_lossy(),
                self.tmux.clone(),
            ),
            dir: self.dir.clone(),
            sid: sid.to_string(),
        });
        let (b, b2, sid1, sid2, name1) = (
            self.brain.clone(),
            self.brain.clone(),
            sid.to_string(),
            sid.to_string(),
            brain_name.to_string(),
        );
        let (o1, o2, o3, name2, name3) = (
            ops.clone(),
            ops.clone(),
            ops,
            brain_name.to_string(),
            brain_name.to_string(),
        );
        let (t1, t2, t3) = (tctx.clone(), tctx.clone(), tctx);
        let dir = self.dir.clone();
        let start =
            move |b: &crate::realports_brain::BrainControl, sid: &str| -> serde_json::Value {
                b.start_in_tick(sid, false)
                    .and_then(|j| serde_json::from_str(&j.to_compact()).ok())
                    .unwrap_or_else(
                        || serde_json::json!({"ok": false, "error": "brain_start unavailable"}),
                    )
            };
        let waiting = move |o: &Arc<Mutex<crate::realports_sess::RealSessOps>>,
                            name: &str|
              -> Option<serde_json::Value> {
            let mut o = o.lock().unwrap_or_else(|e| e.into_inner());
            let s = o.running(name)?;
            let w = o.session_waiting(&s);
            (!w.is_empty()).then(|| crate::directive_in::waiting_error(name, &w, ""))
        };
        let waiting2 = waiting;
        effects.with_tour(Box::new(crate::realports_sess::HookTour(
            crate::realports_sess::TourHooks {
                brain_start: Box::new(move || start(&b, &sid1)),
                // py `_brain_notools_recover`: karar `TourCtx::notools_why`, yeniden açma = `brain_restart_for_stuck_input`
                // (bekleyen beyne dokunma, durdur, 3 sn, `brain_start`), ntfy bildirimi.
                notools_recover: Box::new(move || {
                    let r = crate::reader::Reader::new(&dir);
                    let cfg = r.settings().ok().and_then(|s| r.config(&s, &sid2).ok())?;
                    let is_waiting = waiting2(&o3, &name3).is_some();
                    let last = t3
                        .live
                        .with_live(wall_now(), |l| {
                            cops_procscan::find_sessions(
                                t3.live.scan_config(),
                                cops_procscan::CpuMode::Skip,
                            )
                            .sessions
                            .into_iter()
                            .find(|s| s.name == name3)
                            .and_then(|s| {
                                l.last_exchange(
                                    cops_providers::Cli::parse(&s.cli),
                                    &s.cwd,
                                    s.sid.as_deref(),
                                )
                            })
                            .and_then(|e| e.assistant.as_str().map(str::to_string))
                        })
                        .unwrap_or_default();
                    let sp = cops_steward_core::identity::paths_for(
                        &dir.join("steward").to_string_lossy(),
                        Some(&sid2),
                    )
                    .ok()?;
                    let (c, k) = crate::brainws::read_brain_mcp(std::path::Path::new(
                        &cops_steward_core::gates::brain_mcp_path(&sp),
                    ));
                    let mcp: indexmap::IndexMap<String, f64> =
                        [("connected_at".to_string(), c), ("call_at".to_string(), k)]
                            .into_iter()
                            .collect();
                    let why = t3.notools_why(&cfg, is_waiting, &last, &mcp)?;
                    let text =
                        format!("[{sid2}] Beyin araçsız kaldı ({why}); bir kez yeniden açılıyor.");
                    if let Some(p) = crate::ntfy::plan(&dir, &sid2, &cfg.ntfy_topic, &text, "") {
                        crate::ntfy::send(&p);
                    }
                    if let Some(refused) = waiting2(&o1, &name2) {
                        return Some(refused);
                    }
                    let stop = o1
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .act_stop(&name2, true);
                    let stop = crate::brainlife::brain_stop_result(stop);
                    if !stop.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
                        return Some(stop);
                    }
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    let mut rb = start(&b2, &sid2);
                    if let Some(m) = rb.as_object_mut() {
                        m.insert("notools_restart".into(), serde_json::json!(true));
                    }
                    Some(rb)
                }),
                enrich: Box::new(move |it| t1.enrich(it)),
                attach_backlog: Box::new(move |it| t2.attach_backlog(it)),
                waiting_refusal: Box::new({
                    let (w3, n3) = (waiting, brain_name.to_string());
                    let o4 = o2.clone();
                    move || w3(&o4, &n3)
                }),
                stop_brain: Box::new(move || {
                    let mut ops = o2.lock().unwrap_or_else(|e| e.into_inner());
                    crate::brainlife::brain_stop_result(ops.act_stop(&name1, true))
                }),
            },
        )))
    }

    /// `effects`e kimlik için yerel oturum kapılarını takar (`lang`: devir mesajı dili).
    pub fn wire(&self, effects: RealEffects, sid: &str, lang: &str) -> RealEffects {
        wire_sess(effects, self.ports(sid, lang))
    }

    /// Kimliğin motor durumu okumaları.
    pub fn data(&self, sid: &str) -> Arc<RealWireData> {
        Arc::new(RealWireData::new(
            self.svc.clone(),
            self.scan.clone(),
            &self.home,
            self.dir.clone(),
            sid,
        ))
    }

    /// Yerel oturum/pane okuması ([`crate::live::LiveFacts`]).
    pub fn live(&self) -> crate::live::LiveFacts {
        crate::live::LiveFacts::new(
            self.scan.clone(),
            &self.home,
            &self.dir.to_string_lossy(),
            self.tmux.clone(),
        )
    }

    /// Uzak host G/Ç'si ([`Self::remote`] ile aynı poller, vekil ve devre kesici).
    pub fn remote_io(&self) -> crate::realports::RealRemoteIo {
        crate::realports::RealRemoteIo::new(
            self.fed.clone(),
            self.rt.handle().clone(),
            self.breaker.clone(),
        )
    }

    /// Yerel oturum kapıları (tick'in [`Self::wire`]i ve HTTP yüzü aynı kurucu).
    pub fn ports(
        &self,
        sid: &str,
        lang: &str,
    ) -> (
        crate::realports_sess::RealDirectivePorts,
        crate::realports_sess::RealSessOps,
    ) {
        let data = self.data(sid);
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
        sess_ports(runner, self.scan.clone(), self.tmux.clone(), mk)
    }
}
