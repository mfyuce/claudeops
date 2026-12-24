//! Dilim 75 (R1-04): `cops-stewardd` POST yüzünün GERÇEK kapıları. İşleyiciler `cops-ep-steward::post::handle_engine`dedir (copsd
//! kancalarıyla aynı kod, Python kehanetli parite); burada dış dünya ([`SetPorts`] + [`CtlPorts`]) ve "motor benim" denetimi var.
//!
//! Kapı ([`RealPosts::post`]) yalnız kimliğin bayrağı `rust` VE `.engine.lock` BU süreçteyse ([`RuntimeBook::holds`]) işler; öteki her
//! durum `Pass` (Python `rust` kimlikte `engine_rust` der: hiçbir şey uygulanmaz). İşleyici yazdıktan sonra vazgeçerse ya da düşerse
//! `Partial`: istek Python'a YİNELENMEZ.
//!
//! Bilinmeyen (`None` = Python'a, yazmadan önce sorulur): reviewer kimliğinin süren işleri (Python'un belleğinde), uzak host önbelleği
//! (`--wire-sess` yoksa), varsayılan model kataloğu ([`RealPosts::default_model`]) yoksa roster'da OLMAYAN projenin kaydı. Beyin
//! başlat/durdur yalnız `--wire-sess` ile ([`BrainControl`], tick ile ortak kimlik kilidi; durdurma `kill.py` kuralı). Kapatma başlatma
//! da öyle: istek yalnız durumu yazar (kimlik kilidi altında), adımları ana döngü ilerletir (`sidebind::shutdown_round`).
use crate::realports_brain::{with_tick_lock, BrainControl};
use crate::realports_get::{RemoteReads, RuntimeBook};
use crate::realports_ops::{Ops, Page};
use crate::storewrite::StoreWriter;
use crate::varaka_http::{HttpVaraka, Outgoing};
use cops_ep_steward::ctlports::{CtlPorts, JobSubmit};
use cops_ep_steward::post::{
    engine_serves, engine_sid, handle_engine, mark_applied, EngineOut, EnginePorts,
};
use cops_ep_steward::posthook::clock_now;
use cops_ep_steward::resolver::live_resolver;
use cops_ep_steward::setports::SetPorts;
use cops_ep_steward::store;
use cops_procscan::{find_sessions, CpuMode};
use cops_state::roster::Roster;
use cops_state::{Json, StateDir, StateDocs};
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// py `git init` zaman aşımı.
const GIT_INIT_TIMEOUT: Duration = Duration::from_secs(10);

/// `httpface::Ctx::post`: `/api/steward/*` POST'u işler.
pub trait PostFace: Send + Sync {
    fn post(&self, path: &str, raw_query: &str, body: &Json) -> EngineOut;
    /// `POST /q/<id>` (sorunun anahtarı, `s=` kimliği, cevap).
    fn question(&self, _qid: &str, _key: &str, _sid: &str, _answer: &str) -> Page {
        Page::Pass
    }
    /// `GET /api/steward/directive/status`; `None` = Python'a.
    fn delivery_status(&self, _raw_query: &str) -> Option<Json> {
        None
    }
}

pub type DefaultModel = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// Süreç ömürlü bağlam (istekler paylaşır).
pub struct RealPosts {
    pub state_dir: PathBuf,
    pub scan: cops_procscan::Config,
    pub book: Arc<RuntimeBook>,
    /// `None` = uzak önbellek yok: uzak host'a bakan istek Python'a.
    pub remote: Option<Arc<dyn RemoteReads>>,
    /// `None` = beyin kapısı yok: `brain`/`up` Python'a.
    pub brain: Option<Arc<BrainControl>>,
    /// `default_model_for(get_provider(cli))`; `None` = roster'da olmayan projenin `register`ı Python'a.
    pub default_model: Option<DefaultModel>,
    /// Oturum/soru uçları ([`crate::realports_ops`]); `None` (`--wire-sess` yok) = Python'a.
    pub ops: Option<Ops>,
}

impl PostFace for RealPosts {
    fn post(&self, path: &str, raw_query: &str, body: &Json) -> EngineOut {
        let ops = self
            .ops
            .as_ref()
            .filter(|_| crate::realports_ops::serves(path));
        if ops.is_none() && !engine_serves(path) {
            return EngineOut::Pass;
        }
        let docs = StateDocs::new(StateDir::at(&self.state_dir));
        let Some(sid) = engine_sid(&docs, raw_query, body).filter(|s| self.book.holds(s)) else {
            return EngineOut::Pass;
        };
        if let Some(ops) = ops {
            return ops.post(&sid, path, body);
        }
        let Some(clock) = clock_now() else {
            return EngineOut::Pass;
        };
        let live = Live {
            env: self,
            docs: &docs,
        };
        // `skip`: canlı oturum adları (tembel; `/proc` listelenemezse Python'a)
        let resolve = |sid: &str, name: &str| {
            let names: Vec<String> = live.sessions()?.into_iter().map(|s| s.name).collect();
            let resolver = live_resolver(&docs, &names);
            resolver(sid, name)
        };
        let handle = || {
            handle_engine(
                &docs,
                path,
                raw_query,
                body,
                &clock,
                &EnginePorts {
                    resolve: &resolve,
                    scan: Some(&self.scan),
                    set: &live,
                    ctl: &live,
                    brain: self.brain.is_some(),
                    // beyin kapısı da oturum kapıları da `--wire-sess` ile gelir (`cops-stewardd`)
                    shutdown: self.brain.is_some(),
                    owns: &|s: &str| self.book.holds(s),
                },
            )
        };
        let starts_shutdown =
            path == "/api/steward/shutdown" && !body.get("status").is_some_and(Json::truthy);
        if starts_shutdown {
            // py `with ctx.lock` (`shutdown_start`): süren `shutdown_tick` sonunda kendi kopyasını yazar, genişleyen kapsamı ezerdi
            return with_tick_lock(&sid, handle);
        }
        let target = match body.get("target") {
            Some(Json::Str(t)) if path == "/api/steward/identity/remove" => t.trim(),
            _ => "",
        };
        if target.is_empty() || !self.book.holds(target) {
            return handle();
        }
        // hedefin süren tick'i bitsin: taşınan dizine yazmasın
        let out = with_tick_lock(target, handle);
        if matches!(&out, EngineOut::Reply(v) if v.get("ok").is_some_and(Json::truthy)) {
            self.book.forget(target);
        }
        out
    }

    fn question(&self, qid: &str, key: &str, sid: &str, answer: &str) -> Page {
        self.ops
            .as_ref()
            .map_or(Page::Pass, |o| o.question_answer(qid, key, sid, answer))
    }

    fn delivery_status(&self, raw_query: &str) -> Option<Json> {
        let v = self.ops.as_ref()?.delivery_status(raw_query)?;
        Json::parse(&v.to_string()).ok()
    }
}

/// İstek başına kapılar.
struct Live<'a> {
    env: &'a RealPosts,
    docs: &'a StateDocs,
}

impl Live<'_> {
    /// `find_sessions(measure_cpu=False)`; `None` = `/proc` listelenemedi ("oturum yok" sayılmaz).
    fn sessions(&self) -> Option<Vec<cops_procscan::Session>> {
        let s = find_sessions(&self.env.scan, CpuMode::Skip);
        if s.diag.proc_root_error.is_some() || s.diag.sessions_dir_error.is_some() {
            return None;
        }
        Some(s.sessions)
    }

    fn uncomment(&self, name: &str) -> Option<bool> {
        cops_state::closed::uncomment(self.docs, name, false)
            .map_err(|why| eprintln!("cops-stewardd: models.tsv geri açma: {why}"))
            .ok()
    }
}

impl SetPorts for Live<'_> {
    fn brain_running(&self, brain_name: &str) -> Option<bool> {
        Some(self.sessions()?.iter().any(|s| s.name == brain_name))
    }

    /// Review işi yalnız reviewer kimliğinde açılır (`web_review._JOBS`, Python'un belleği): öteki rolde yok, reviewer'da bilinmiyor.
    fn running_reviews(&self, sid: &str) -> Option<Vec<String>> {
        let cfg = store::settings(self.docs)?.steward_config(sid).ok()?;
        (cfg.str_of("role") != "reviewer").then(Vec::new)
    }

    fn brain_control(&self, sid: &str, start: bool) -> Option<Json> {
        let brain = self.env.brain.as_ref()?;
        mark_applied(); // `None` dönse de oturum açılmış/kapanmış olabilir
        brain.control(sid, start)
    }

    fn host_known(&self, host: &str) -> Option<bool> {
        Some(self.env.remote.as_ref()?.seen(host)?.known)
    }

    fn remote_files_gate(&self, host: &str, sid: &str) -> Option<bool> {
        if host.is_empty() {
            return Some(false);
        }
        let h = self.env.remote.as_ref()?.seen(host)?;
        let cfg = store::settings(self.docs)?.steward_config(sid).ok()?;
        Some(h.known && cfg.bool_of("remote_actions") && h.fresh && !h.backing_off)
    }

    fn in_remote_roster(&self, name: &str, host: &str) -> Option<bool> {
        let h = self.env.remote.as_ref()?.seen(host)?;
        Some(
            h.fresh
                && h.rows.iter().any(|r| {
                    r.get("name").and_then(Value::as_str) == Some(name)
                        && r.get("registered")
                            .is_none_or(cops_steward_core::pyc::truthy)
                }),
        )
    }

    /// Klasör/git yan etkisinden ÖNCE sorulur: kayıt yapılamayacaksa (katalog yok, süreçler okunamıyor) `None`.
    fn fleet_has(&self, name: &str) -> Option<bool> {
        let fleet = Roster::new(self.docs).fleet_status().ok()?;
        let known = fleet.contains_key(name);
        if !known {
            self.env.default_model.as_ref()?;
            self.sessions()?;
        }
        Some(known)
    }

    fn register_project(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        cli: &str,
        lang: &str,
    ) -> Option<Json> {
        let default_model = self.env.default_model.as_ref()?;
        let running: Vec<(String, String)> = self
            .sessions()?
            .iter()
            .map(|s| (s.name.clone(), s.base().to_string()))
            .collect();
        let body = store::object([
            ("name", Json::from(name)),
            ("cwd", Json::from(cwd)),
            ("model", Json::from(model)),
            ("cli", Json::from(cli)),
        ]);
        let ctx = cops_ep_registry::Ctx {
            docs: self.docs,
            lang,
            running: &running,
            default_model: &**default_model,
            has_history: &|_, _| false, // yalnız `edit` sorar
        };
        Some(cops_ep_registry::register(&ctx, &body).body)
    }

    fn git_init(&self, cwd: &str) {
        git_init(cwd, GIT_INIT_TIMEOUT);
    }

    fn reopen_models(&self, name: &str) -> Option<bool> {
        self.uncomment(name)
    }

    fn remove_labels(&self, project: &str) -> Option<Vec<String>> {
        Some(cops_ep_registry::labels::auto_remove(
            self.docs,
            project,
            &cops_ep_registry::labels::AUTO_REMOVE_ON_ENTER,
        ))
    }
}

impl CtlPorts for Live<'_> {
    fn tick_manual(&self, _: &str) -> Option<Json> {
        None
    }

    fn tour_forced(&self, _: &str) -> Option<Json> {
        None
    }

    fn brain_start(&self, sid: &str) -> Option<Json> {
        let brain = self.env.brain.as_ref()?;
        mark_applied();
        brain.start(sid)
    }

    fn reopen_models(&self, name: &str) -> Option<bool> {
        self.uncomment(name)
    }

    fn project_cwd(&self, name: &str) -> Option<String> {
        crate::callers::project_cwd_real(self.docs, name, &self.env.scan)
    }

    fn note_dry(&self, sid: &str, entry: &Json) {
        if let Ok(v) = serde_json::to_value(entry) {
            crate::tickpost::remember_entry(&StoreWriter::new(&self.env.state_dir, sid), v);
        }
    }

    fn submit_job(&self, req: &JobSubmit) -> Option<Json> {
        // `serde_json` dev tam sayıyı kayan noktaya çevirir: iş parametresi ve tekilleştirme anahtarı değişirdi
        if store::unsafe_number(&req.params) {
            return None;
        }
        let params = serde_json::to_value(&req.params).ok()?;
        mark_applied();
        let out = HttpVaraka::new(&self.env.state_dir).send_job(
            &StoreWriter::new(&self.env.state_dir, &req.sid),
            crate::callers::real_now(),
            &Outgoing {
                sid: &req.sid,
                project: &req.project,
                kind: &req.kind,
                params: &params,
                spec_text: &req.spec_text,
                files: &req.files,
                service: &req.service,
                priority: req.priority,
                approval_ref: &req.approval_ref,
                host: &req.host,
            },
        );
        Json::parse(&out.to_string()).ok()
    }

    fn notify_approvals(&self, sid: &str) {
        let store = StoreWriter::new(&self.env.state_dir, sid);
        let reader = store.reader();
        let Ok(cfg) = reader.settings().and_then(|s| reader.config(&s, sid)) else {
            return; // Python istisnayı yutar; tick'in `jobs_tick`i yeniden dener
        };
        let projects = reader.projects(sid).unwrap_or_default();
        let host_of = |p: &str| projects.get(p).map(|x| x.host.clone()).unwrap_or_default();
        let mut notify = |t: &str| {
            crate::ntfy::plan(&self.env.state_dir, sid, &cfg.ntfy_topic, t, "")
                .is_some_and(|p| crate::ntfy::send(&p))
        };
        crate::jobpoll::notify_approvals(&store, sid, &host_of, &mut notify);
    }
}

/// py `subprocess.run(["git", "init", "-q"], cwd=cwd, timeout=10)`; her hata yutulur.
fn git_init(cwd: &str, timeout: Duration) {
    let Ok(mut child) = Command::new("git")
        .args(["init", "-q"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let until = Instant::now() + timeout;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= until {
            #[allow(clippy::disallowed_methods)]
            // yalnız burada başlatılan git çocuğu (zaman aşımı)
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.wait();
}
