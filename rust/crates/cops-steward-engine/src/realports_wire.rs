//! B2 bağı: [`crate::realports_sess::SessHooks`] kancalarının GERÇEK dolduruluşu. Kancalar motor durumuna (projeler, instances.json,
//! ayarlar, dosya sistemi) bağlıdır; bu modül karar kurallarını Python'dan bire bir taşır, durum okumasını [`WireData`] arkasına koyar
//! (gerçek: copsd-ent, `instances`/`projects`/`config` okuyucuları; testte sahte). `same_project` (`_live_sessions`), `jsonl_of`
//! (`resolve_resume_id` + `jsonl_path_for`), `main_model_effort` (`_main_model_effort`), `resume_policy` (`_resume_lacks_ho` /
//! `_resume_ho_done` / `_oversized_resume`), `start_body` (`_launch_kwargs`). Açma/kapatma YENİ KOPYA DEĞİL (`SessionSvc`).
//! Anahtar KAPALI, canlıya dokunmaz.
use crate::facts::context_tokens;
use crate::localsess::LocalSess;
use crate::realports_sess::{ResumePolicy, SessHooks};
use crate::worldx::base_name;
use cops_steward_core::launch::{launch_kwargs, launch_needs_project_cli};
use cops_steward_core::prompts::{main_session_model_effort, phase_model_effort};
use cops_steward_core::types::{Config, Project};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::Arc;

type Doc = Map<String, Value>;

/// Kancaların ihtiyaç duyduğu motor durumu okumaları (hepsi okuma; yazma yok). Python karşılıkları parantezde.
pub trait WireData: Send + Sync {
    /// `_project_for_session(name, projects, world).name` (kayıtsız = `None`).
    fn project_of(&self, name: &str) -> Option<String>;
    /// `inst_mod.get_instance(name)["blueprint"]`.
    fn blueprint_of(&self, name: &str) -> Option<String>;
    /// `_cwd_resolver()(name)` (bilinmiyor = "").
    fn cwd_of(&self, name: &str) -> String;
    /// `_project_cli(name)`.
    fn project_cli(&self, name: &str) -> String;
    /// `_last_launch(name)`.
    fn last_launch(&self, name: &str) -> Option<Doc>;
    /// `get_provider("claude").resolve_resume_id(cwd, session_name=name)`.
    fn resume_id(&self, cwd: &str, name: &str) -> Option<String>;
    /// `jsonl_path_for(cwd, sid)`.
    fn jsonl_path(&self, cwd: &str, sid: Option<&str>) -> Option<PathBuf>;
    /// Kayıtlı proje (`sw.load_projects(sid)[name]`).
    fn project(&self, name: &str) -> Option<Project>;
    /// `steward_config(sid)`.
    fn config(&self) -> Config;
    /// `_main_default_model()`.
    fn default_model(&self) -> String;
    /// `sw.log_event(kind, ...)` (hata yutulur).
    fn log(&self, kind: &str, fields: Value);
    /// py `time.time()` (jsonl yaş denetimi; testte sabit).
    fn now(&self) -> f64;
}

/// py `_live_ho_done`/`_resume_ho_done` ortak boşta eşiği (5 dk).
pub const RESUME_IDLE_SECONDS: f64 = 300.0;

fn mtime(path: &std::path::Path) -> Option<f64> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

/// Kapalı claude oturumunun `--resume` edilecek konuşma dosyası: yalnız claude (`project_cli` claude). `check_launch`: kayıtlı başlatma
/// cli'si de claude/yok olmalı (`_resume_lacks_ho`/`_resume_ho_done` uygular; `resume_context_tokens` UYGULAMAZ, Python kehanetinde bulundu).
fn resume_jsonl(d: &dyn WireData, name: &str, check_launch: bool) -> Option<PathBuf> {
    let cwd = d.cwd_of(name);
    if cwd.is_empty() || d.project_cli(name) != "claude" {
        return None;
    }
    if check_launch
        && !matches!(
            launch_doc(d, name).get("cli").and_then(Value::as_str),
            None | Some("claude")
        )
    {
        return None;
    }
    let rid = d.resume_id(&cwd, name)?;
    d.jsonl_path(&cwd, Some(&rid)).filter(|p| p.is_file())
}

/// py `_launch_kwargs(name, "", "")` (roster cli'si yalnız gerektiğinde okunur).
fn launch_doc(d: &dyn WireData, name: &str) -> Doc {
    let rec = d.last_launch(name);
    let cli = if launch_needs_project_cli(rec.as_ref()) {
        d.project_cli(name)
    } else {
        String::new()
    };
    launch_kwargs(rec.as_ref(), &cli)
}

/// py `_resume_lacks_ho`: devirsiz kapanmış gerçek iş konuşması ise jsonl yolu.
pub fn resume_lacks_ho(d: &dyn WireData, name: &str) -> Option<PathBuf> {
    let cfg = d.config();
    let mode = if cfg.ho_on_open.is_empty() {
        "act"
    } else {
        cfg.ho_on_open.as_str()
    };
    if mode != "act" {
        return None;
    }
    let path = resume_jsonl(d, name, true)?;
    let real = cops_procscan::needs_ho::has_real_user_turn(&path).value;
    (real && !cops_procscan::needs_ho::handover_done(&path).value).then_some(path)
}

/// py `_resume_ho_done`: RFH ile bitmiş (ve son 5 dk yazılmamış) kapalı konuşma.
pub fn resume_ho_done(d: &dyn WireData, name: &str) -> bool {
    let Some(path) = resume_jsonl(d, name, true) else {
        return false;
    };
    if mtime(&path).is_none_or(|m| d.now() - m < RESUME_IDLE_SECONDS) {
        return false;
    }
    cops_procscan::needs_ho::has_real_user_turn(&path).value
        && cops_procscan::needs_ho::handover_done(&path).value
}

/// py `_oversized_resume`: eşik üstü bağlam token'ı, yoksa 0.
pub fn oversized_resume(d: &dyn WireData, name: &str) -> u64 {
    let limit = d.config().resume_max_context_tokens;
    if limit <= 0 {
        return 0;
    }
    let Some(path) = resume_jsonl(d, name, false) else {
        return 0;
    };
    match context_tokens(&path) {
        Some(t) if t > limit => t as u64,
        _ => 0,
    }
}

/// py `_ensure_running` başındaki `--resume`/devir/aşırı bağlam kararı. `fresh` = istenen değer.
pub fn resume_policy(d: &dyn WireData, name: &str, mut fresh: bool) -> ResumePolicy {
    let ho = if fresh {
        None
    } else {
        resume_lacks_ho(d, name)
    };
    let mut big = 0;
    let mut ho_on_open = false;
    if let Some(p) = ho {
        ho_on_open = true;
        d.log(
            "ho_on_open",
            json!({"name": name, "step": "resume", "jsonl": p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()}),
        );
    } else if !fresh && resume_ho_done(d, name) {
        fresh = true;
        d.log("start_ho_done_fresh", json!({"name": name}));
    } else if !fresh {
        big = oversized_resume(d, name);
        if big > 0 {
            fresh = true;
            d.log(
                "start_fresh_big_context",
                json!({"name": name, "tokens": big}),
            );
        }
    }
    ResumePolicy {
        fresh,
        ho_on_open,
        big_context: big,
    }
}

/// py `/api/start` gövdesi: `{name, model, effort, fresh, lang}` + `_launch_kwargs`.
pub fn start_body(d: &dyn WireData, name: &str, model: &str, effort: &str, fresh: bool) -> Value {
    let mut b = Map::new();
    b.insert("name".into(), json!(name));
    b.insert("model".into(), json!(model));
    b.insert("effort".into(), json!(effort));
    b.insert("fresh".into(), json!(fresh));
    b.insert("lang".into(), json!("tr"));
    for (k, v) in launch_doc(d, name) {
        b.insert(k, v);
    }
    Value::Object(b)
}

/// py `_main_model_effort(project, cfg, name, "", "", "")` (yerel).
pub fn main_model_effort(d: &dyn WireData, project: &str, name: &str) -> (String, String) {
    let proj = d.project(project).unwrap_or_else(|| Project {
        name: project.to_string(),
        ..Project::default()
    });
    let (model, effort) = phase_model_effort(&proj, &d.config());
    let cli = d.project_cli(if name.is_empty() { project } else { name });
    let (m, e) = main_session_model_effort(&model, &effort, &cli, &d.default_model());
    if (m.as_str(), e.as_str()) != (model.as_str(), effort.as_str())
        && (!model.is_empty() || !effort.is_empty())
    {
        d.log(
            "steward_main_model",
            json!({"name": if name.is_empty() { project } else { name }, "registered": format!("{model}/{effort}"), "used": format!("{m}/{e}")}),
        );
    }
    (m, e)
}

/// py `_live_sessions` ad çözümü: `target` bir projeye çözülüyorsa oturum aynı projedendir; çözülmüyorsa (kayıtsız) oturumun
/// blueprint'i ya da taban adı `target`tir.
pub fn same_project(d: &dyn WireData, target: &str, session: &str) -> bool {
    match d.project_of(target) {
        Some(p) => d.project_of(session).is_some_and(|q| q == p),
        None => d.blueprint_of(session).as_deref() == Some(target) || base_name(session) == target,
    }
}

/// Konuşma jsonl yolu (py `_live_ho_done`): claude olmayan = `None`.
pub fn jsonl_of(d: &dyn WireData, s: &LocalSess) -> Option<PathBuf> {
    if s.cli != "claude" {
        return None;
    }
    let rid = d.resume_id(&s.cwd, &s.name)?;
    d.jsonl_path(&s.cwd, Some(&rid))
}

/// Bağımsız kancalar (kart/etiket/beyin/ho_pending) [`Extra`] ile gelir; kalan beş karar bu modülden.
pub struct Extra {
    pub act_handover: crate::realports_handover::HandoverHook,
    pub mark_card_stale: Box<dyn FnMut(&str) + Send>,
    pub has_periodic_label: Box<dyn FnMut(&str) -> bool + Send>,
    pub brain_start_fresh: Box<dyn FnMut() -> Value + Send>,
    pub note_ho_pending: Box<dyn FnMut(&str) + Send>,
    pub sleeper: Box<dyn FnMut(f64) + Send>,
}

/// [`SessHooks`]u gerçek durumla kurar.
pub fn sess_hooks(d: Arc<dyn WireData>, x: Extra) -> SessHooks {
    let (a, b, c, e, f) = (d.clone(), d.clone(), d.clone(), d.clone(), d);
    SessHooks {
        same_project: Box::new(move |t, s| same_project(&*a, t, s)),
        jsonl_of: Box::new(move |s| jsonl_of(&*b, s)),
        main_model_effort: Box::new(move |p, n| main_model_effort(&*c, p, n)),
        resume_policy: Box::new(move |n, fr| resume_policy(&*e, n, fr)),
        start_body: Box::new(move |n, m, ef, fr| start_body(&*f, n, m, ef, fr)),
        act_handover: x.act_handover,
        mark_card_stale: x.mark_card_stale,
        has_periodic_label: x.has_periodic_label,
        brain_start_fresh: x.brain_start_fresh,
        note_ho_pending: x.note_ho_pending,
        sleeper: x.sleeper,
    }
}

/// `SessHooks::act_handover` kapanışının motora uygun sarmalı (docs/rs-tmux.md "16 Ara"): (1) kapanış `claude_defaults.lock` bekleyebilir
/// (tavan 300 sn), bu yüzden tokio çalışma zamanı içindeyse `block_in_place` ile çalıştırılır (çalışma zamanı iş parçacığını tıkamaz;
/// çok iş parçacıklı çalışma zamanı ister, tek iş parçacıklı ya da çalışma zamanı dışı çağrıda doğrudan çalışır); (2) Python `_act`
/// devir sonrası tick içi tarama önbelleğini düşürür (`_scan_invalidate`): `invalidate` her çağrıdan SONRA (hata dönse de) çağrılır.
pub fn act_handover_hook(
    mut inner: crate::realports_handover::HandoverHook,
    invalidate: Box<dyn Fn() + Send>,
) -> crate::realports_handover::HandoverHook {
    Box::new(move |name, extra| {
        let multi = tokio::runtime::Handle::try_current()
            .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
        let out = if multi {
            tokio::task::block_in_place(|| inner(name, extra))
        } else {
            inner(name, extra)
        };
        invalidate();
        out
    })
}

/// Yerel oturum portlarının çifti ([`RealDirectivePorts`] + [`RealSessOps`]): ikisi de AYNI çalıştırıcıyı (`SessionSvc`, copsd
/// `session_hook` ile aynı süreçte paylaşılan `Arc`) kullanır; kancalar her port için ayrı kurulur (`mk_hooks` iki kez çağrılır,
/// kancalar `FnMut` olduğundan paylaşılmaz).
pub fn sess_ports(
    runner: Arc<dyn crate::realports_sess::SessRunner>,
    scan: cops_procscan::Config,
    tmux: cops_tmux::Tmux,
    mut mk_hooks: impl FnMut() -> SessHooks,
) -> (
    crate::realports_sess::RealDirectivePorts,
    crate::realports_sess::RealSessOps,
) {
    use crate::realports_sess::{real_scan, RealDirectivePorts, RealSessOps};
    (
        RealDirectivePorts::with_runner(
            runner.clone(),
            real_scan(scan.clone()),
            scan.clone(),
            tmux.clone(),
            mk_hooks(),
        ),
        RealSessOps::with_runner(runner, real_scan(scan.clone()), scan, tmux, mk_hooks()),
    )
}

/// `RealEffects::with_directive` + `with_sess` tek adımda (B2 bağı).
pub fn wire_sess(
    effects: crate::realfx::RealEffects,
    ports: (
        crate::realports_sess::RealDirectivePorts,
        crate::realports_sess::RealSessOps,
    ),
) -> crate::realfx::RealEffects {
    effects
        .with_directive(Box::new(ports.0))
        .with_sess(Box::new(ports.1))
}

/// [`Extra`]nın durum dosyalarına bağlı gerçek parçaları (kart/etiket/`ho_pending`); kalan ikisi (devir, beyin) dışarıdan gelir.
pub struct RealExtraParts {
    /// claudeops durum dizini (`CLAUDEOPS_DIR`); kartlar/etiketler/kimlik kökü buradan.
    pub dir: PathBuf,
    /// Kimlik (`default`): `ho_pending` bu kimliğin `state.json`ına yazılır.
    pub sid: String,
    /// py `time.time()`.
    pub clock: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// `act_handover_hook(act_handover_fn(..), invalidate)`.
    pub act_handover: crate::realports_handover::HandoverHook,
    /// `brain_start(cfg, fresh=True)` (bkz. [`brain_start_fresh_via`]).
    pub brain_start_fresh: Box<dyn FnMut() -> Value + Send>,
    pub sleeper: Box<dyn FnMut(f64) + Send>,
}

/// py `steward.mark_card_stale(name)`: kart yoksa ya da zaten `stale` ise no-op.
pub fn mark_card_stale(dir: &std::path::Path, name: &str) -> bool {
    let w = crate::storewrite::StoreWriter::new(dir, "default");
    let Some(mut card) = crate::reader::Reader::new(dir).card(name).ok().flatten() else {
        return false;
    };
    if card
        .get("stale")
        .is_some_and(cops_steward_core::pyc::truthy)
    {
        return false;
    }
    card.insert("stale".into(), Value::Bool(true));
    w.save_card(name, &card).is_ok()
}

/// py `"periodic" in labels.labels_of(project)` (`labels.json` `assign`; okunamayan/bozuk = yok).
pub fn has_label(dir: &std::path::Path, project: &str, label: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join("labels.json")) else {
        return false;
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|d| d.get("assign")?.get(project)?.as_array().cloned())
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(label)))
}

/// py `state["ho_pending"][real] = time.time()` (`steward_lock` altında).
pub fn note_ho_pending(dir: &std::path::Path, sid: &str, real: &str, now: f64) -> bool {
    crate::storewrite::StoreWriter::new(dir, sid)
        .edit_state(|st| {
            let slot = st.entry("ho_pending").or_insert_with(|| json!({}));
            if !slot.is_object() {
                *slot = json!({});
            }
            slot[real] = json!(now);
        })
        .is_ok()
}

/// `brain_start(cfg, fresh=True)` kancası (yalnız motor tick'i içinden, kilit tutulurken): `BrainControl::start_in_tick(sid, true)`; açılamadı = hata belgesi (Python her zaman sözlük döner).
pub fn brain_start_fresh_via(
    ctl: Arc<crate::realports_brain::BrainControl>,
    sid: String,
) -> Box<dyn FnMut() -> Value + Send> {
    Box::new(move || match ctl.start_in_tick(&sid, true) {
        Some(j) => serde_json::from_str(&j.to_compact()).unwrap_or(Value::Null),
        None => json!({"ok": false, "error": "brain_start unavailable"}),
    })
}

/// Gerçek [`Extra`]: kart/etiket/`ho_pending` durum dosyalarından, devir ve beyin kapanışları parçalardan.
pub fn real_extra(p: RealExtraParts) -> Extra {
    let (d1, d2, d3, sid, clock) = (p.dir.clone(), p.dir.clone(), p.dir, p.sid, p.clock);
    Extra {
        act_handover: p.act_handover,
        mark_card_stale: Box::new(move |n| {
            mark_card_stale(&d1, n);
        }),
        has_periodic_label: Box::new(move |n| has_label(&d2, n, "periodic")),
        brain_start_fresh: p.brain_start_fresh,
        note_ho_pending: Box::new(move |real| {
            note_ho_pending(&d3, &sid, real, clock());
        }),
        sleeper: p.sleeper,
    }
}
