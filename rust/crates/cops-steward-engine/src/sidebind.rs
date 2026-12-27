//! Dilim 76: turun tick DIŞINDAKİ adımlarının canlı bağı. Python `_tick_round_inner`in kuyruğu (`shutdown_tick`, `passive_scan`) ve ayrı
//! iş parçacığı `jobs_fast_step`. Karar ve yazım `tickside`/`jobpoll`/`persist`tedir; burası girdileri okur ve [`Effects`]e bağlar.
//! Sırayı ve aralığı `cops-stewardd` kurar: kimlikler sırayla tick, sonra bütün kimliklerde kapatma, en son kapalı kimliklerde pasif tarama.
//!
//! KOŞUL (hepsi): `--apply` (çağıran), kimliğin bayrağı `rust` ve kilidi bu süreçte ([`ours`]), o turdaki tick'i kapıdan geçmiş (çağıranın
//! `ready` kümesi: `precheck:*`, `error` ve devir sonrası zorunlu `observe` turu dışarıda). Gölge buraya hiç gelmez.
//!
//! KAPATMA oturuma dokunur: devir ve durdurma yalnız `apply` -> `RealEffects::session_kind` yolundan (tam ad, `_target` kapısı, kutuda
//! bekleme denetimi, `act_stop` kill kuralı). Bağsız kapıda ([`Effects::shutdown_bound`]) ya da kapsamda uzak host'lu proje varken HİÇ
//! başlamaz; tick kapısı (`engine::tick_gate`) aynı nedeni sahibe bildirir.
//! Python'dan fark: görünümler durum DÖKÜMÜNDEN gelir ve gecikebilir. Kimliğin çalışan oturumları canlı taramayla tutmuyorsa adım atlanır
//! ([`dump_lags`]); yoksa az önce açılan oturum listeye hiç girmez, dökümde olmayan "kapandı" sayılırdı.
//!
//! PASİF TARAMA yalnız kayıttır. Fark: uzak satırlarda son cevap metni yok (`remote.rs` farkı 3), uzak oturumun işaretleri okunmaz.
//!
//! HIZLI ADIM Python'da ayrı iş parçacığıdır; burada iki tur ARASINDA, ana döngüde koşar (uzun süren tur onu geciktirir).
//!
//! KARTLAR (`cardjob::cards_round`) BİLEREK bağlı değil: Python `cards_round(enabled)` `python_gate`ten geçmez, `rust` kimliğin kartlarını
//! da yeniler. `cards_per_tick` bütçesi, `_CARD_LOCK` ve `_REMOTE_CARD_CHECKED` o süreçte ve makine geneli; burada da koşsaydı aynı kart
//! için iki model çağrısı yapılır, bütçe ikiye katlanırdı. Python döngüsü kapanınca (ya da kapı alınca) bağlanır.
use crate::apply::{apply, ApplyCfg, Effects};
use crate::engine::{flag_of, Engine, Owner};
use crate::jobpoll;
use crate::reader::{Doc, Reader};
use crate::realports_brain::with_tick_lock;
use crate::shadow::{collect_views, Sources};
use crate::shadowdb::ShadowDb;
use crate::storewrite::StoreWriter;
use crate::tickloop::{note_stall, Stall};
use crate::tickside::{self, ShutdownIn, SideCtx, SidePorts};
use cops_steward_core::identity::LOCAL_HOST_NAME;
use cops_steward_core::pyc;
use cops_steward_core::types::{Action, Config, SessionView, World};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Kimlik için uygulayıcı (kurulamazsa `None`: adım atlanır).
pub type FxOf<'a> = &'a mut dyn FnMut(&str) -> Option<Box<dyn Effects>>;

const SHUTDOWN_STALLED: Stall = Stall {
    key: "shutdown_stalled",
    event: "engine_shutdown_stalled",
    tr: "Kontrollü kapatma ilerletilemiyor",
    en: "The controlled shutdown is not advancing",
};

/// Kimlik bu motorun mu: bayrak `rust` VE kilit bu süreçte. Bayrak iki tur arasında geri alınmış olabilir (kilit sonraki turda bırakılır).
pub fn ours(reader: &Reader, owner: &Owner, sid: &str) -> bool {
    owner.holds(sid) && flag_of(reader.state_root(), sid) == Engine::Rust
}

/// `inst_mod.get_instance(ad)["blueprint"]`, hepsi bir okumada.
pub fn blueprints(reader: &Reader) -> HashMap<String, String> {
    cops_state::instances::Instances::new(&cops_state::StateDocs::new(cops_state::StateDir::at(
        reader.state_root(),
    )))
    .load()
    .into_iter()
    .filter_map(|(n, j)| Some((n, j.get("blueprint")?.as_str()?.to_string())))
    .collect()
}

fn diag(event: &str, v: Value) {
    eprintln!("cops-stewardd: {event}: {v}");
}

fn acfg_of(cfg: &Config) -> ApplyCfg {
    ApplyCfg {
        sid: cfg.sid.clone(),
        lang: cfg.lang.clone(),
        brain_name: cfg.brain_name.clone(),
    }
}

/// Durum dökümü canlı taramanın gerisinde mi: kimliğin KENDİ (ya da beyninin) çalışan yerel oturumları iki kaynakta aynı değil.
pub fn dump_lags(
    views: &[SessionView],
    pids: &HashMap<String, i64>,
    world: &World,
    brain: &str,
    blueprint_of: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let mine =
        |name: &str, bp: Option<&str>| name == brain || world.session_class(name, bp) == "own";
    let shown: HashSet<&str> = views
        .iter()
        .filter(|v| v.running && v.host == LOCAL_HOST_NAME)
        .map(|v| v.name.as_str())
        .collect();
    pids.keys()
        .any(|n| !shown.contains(n.as_str()) && mine(n, blueprint_of(n).as_deref()))
        || views.iter().any(|v| {
            shown.contains(v.name.as_str())
                && !pids.contains_key(&v.name)
                && mine(&v.name, v.blueprint.as_deref())
        })
}

/// py `shutdown_tick(sid)`: süren kapatmayı bir adım ilerlet. `Ok(None)` = kapatma yok, bitmiş ya da iptal edildi. `Err` = bu turda
/// ilerletilemedi, hiçbir şey uygulanmadı/yazılmadı ya da Python'un da istisna verdiği bozuk kayıt. Kimlik kilidi ÇAĞIRANDA.
pub fn shutdown_step(
    reader: &Reader,
    src: &mut dyn Sources,
    sid: &str,
    now: f64,
    fx_of: FxOf<'_>,
) -> Result<Option<Value>, String> {
    let state = reader.state(sid)?;
    let Some(sd) = tickside::running_shutdown(&state) else {
        return Ok(None);
    };
    let settings = reader.settings()?;
    let cfg = reader.config(&settings, sid)?;
    let store = StoreWriter::new(reader.state_root(), sid);
    let ctx = SideCtx {
        store: &store,
        cfg: &cfg,
        now,
    };
    if tickside::reopened(&cfg, sd) {
        // yalnız iptal yazımı: görünüm ve uygulayıcı gerekmez
        tickside::cancel_shutdown(&ctx, sd)?;
        return Ok(None);
    }
    if let Some(why) = tickside::shutdown_unsupported(sd, &reader.projects(sid)?) {
        return Err(why);
    }
    if !src.facts_wired() {
        return Err("yerel oturum olguları okunmuyor (--live-facts)".into());
    }
    let mut fx = fx_of(sid)
        .filter(|f| f.shutdown_bound())
        .ok_or("oturum kapıları bağlı değil (--wire-sess)")?;
    let index = reader.ownership_index(&settings)?;
    let world = reader.world(sid, &cfg, &index, &state, Some(0));
    let pids = src.local_pids()?;
    let mut tree = src.proc_tree().ok_or("süreç ağacı bağlı değil")?;
    let views = collect_views(src, &world, now)?.views;
    let bps = blueprints(reader);
    let blueprint_of = |n: &str| bps.get(n).cloned();
    if dump_lags(&views, &pids, &world, &cfg.brain_name, &blueprint_of) {
        return Err("durum dökümü canlı oturumların gerisinde".into());
    }
    let acfg = acfg_of(&cfg);
    // `apply` ve `notify` aynı uygulayıcıyı sırayla kullanır
    let cell = RefCell::new(&mut *fx);
    let done = tickside::shutdown_tick(
        &ctx,
        ShutdownIn {
            views: &views,
            jobs: reader.jobs(sid),
            pids: Ok(pids),
            blueprint_of: &blueprint_of,
        },
        &mut *tree,
        &mut SidePorts {
            apply: &mut |a: &Action| apply(a, &acfg, &mut **cell.borrow_mut()),
            notify: &mut |t: &str| cell.borrow_mut().notify(t),
            status_changed: &mut || {},
            diag: &mut diag,
        },
    )?;
    Ok(done)
}

/// Turun kapatma geçişi: `ready` kimliklerde sırayla (kapalı kimlikte de). İlerletilemeyen kapatma günlüğe bir kez, art arda sürerse
/// sahibe bir kez düşer. Dönen: ilerletilenler (kimlik, sonuç).
pub fn shutdown_round(
    reader: &Reader,
    db: &ShadowDb,
    src: &mut dyn Sources,
    owner: &Owner,
    ready: &[String],
    clock: &dyn Fn() -> f64,
    fx_of: FxOf<'_>,
) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for sid in ready {
        if !ours(reader, owner, sid) {
            continue;
        }
        let now = clock();
        let res = with_tick_lock(sid, || shutdown_step(reader, src, sid, now, &mut *fx_of));
        match res {
            Ok(r) => {
                note_stall(reader, db, sid, &SHUTDOWN_STALLED, "", now, None);
                out.extend(r.map(|v| (sid.clone(), v)));
            }
            Err(e) => {
                let mut fx = fx_of(sid);
                let fx = fx.as_mut().map(|f| &mut **f as &mut dyn Effects);
                note_stall(reader, db, sid, &SHUTDOWN_STALLED, &e, now, fx);
            }
        }
    }
    out
}

/// Paylaşılan görünüm: satır seçimi ve proje (`blueprint`) kimliğe bağlıdır (`owned`, tarihli ad), o yüzden her kapalı kimliğin
/// dünyasıyla toplanıp birleştirilir: herhangi birinin gördüğü oturum kalır, projesiz görünüm projeyi bilen kimlikten alır.
fn merge_views(into: &mut Vec<SessionView>, more: Vec<SessionView>) {
    for v in more {
        match into
            .iter_mut()
            .find(|x| x.name == v.name && x.host == v.host)
        {
            Some(x) if x.blueprint.is_none() => x.blueprint = v.blueprint,
            Some(_) => {}
            None => into.push(v),
        }
    }
}

/// Turun pasif taraması. `disabled`: turdaki BÜTÜN kapalı kimlikler (Python motorundakiler dahil), sırasıyla; görünümler hepsinin
/// dünyasıyla toplanır (py `_collect_views(..., peers=)`). Yalnız `ready` ve [`ours`] olanlar taranır. Dönen: (kimlik, sonuç).
pub fn passive_round(
    reader: &Reader,
    src: &mut dyn Sources,
    owner: &Owner,
    disabled: &[String],
    ready: &[String],
    clock: &dyn Fn() -> f64,
    fx_of: FxOf<'_>,
) -> Vec<(String, Value)> {
    let mine: Vec<&String> = disabled
        .iter()
        .filter(|s| ready.contains(s) && ours(reader, owner, s))
        .collect();
    if mine.is_empty() || !src.facts_wired() {
        return Vec::new();
    }
    let mut views_of = |sid: &str| -> Result<Vec<SessionView>, String> {
        let settings = reader.settings()?;
        let cfg = reader.config(&settings, sid)?;
        let index = reader.ownership_index(&settings)?;
        let world = reader.world(sid, &cfg, &index, &reader.state(sid)?, None);
        Ok(collect_views(src, &world, clock())?.views)
    };
    let mut views = Vec::new();
    for sid in disabled {
        match views_of(sid) {
            Ok(v) => merge_views(&mut views, v),
            Err(e) => {
                diag("steward_passive_scan_crashed", Value::from(e));
                return Vec::new();
            }
        }
    }
    let mut out = Vec::new();
    for sid in mine {
        let Some(mut fx) = fx_of(sid) else {
            continue;
        };
        let Ok(cfg) = reader.settings().and_then(|s| reader.config(&s, sid)) else {
            continue;
        };
        let store = StoreWriter::new(reader.state_root(), sid);
        let acfg = acfg_of(&cfg);
        let cell = RefCell::new(&mut *fx);
        let res = with_tick_lock(sid, || {
            tickside::passive_scan(
                &SideCtx {
                    store: &store,
                    cfg: &cfg,
                    now: clock(),
                },
                &views,
                &mut SidePorts {
                    apply: &mut |a: &Action| apply(a, &acfg, &mut **cell.borrow_mut()),
                    notify: &mut |t: &str| cell.borrow_mut().notify(t),
                    status_changed: &mut || {},
                    diag: &mut diag,
                },
            )
        });
        out.push((sid.clone(), res));
    }
    out
}

/// py `jobs_tick(cfg)`: kimliğin açık varaka işlerini yokla + onay bildirimi.
pub(crate) fn poll_identity_jobs(
    reader: &Reader,
    store: &StoreWriter,
    sid: &str,
    now: f64,
    notify: &mut dyn FnMut(&str) -> bool,
) {
    let services =
        jobpoll::service_names(&reader.state_root().join("steward").join("services.json"));
    let projects = reader.projects(sid).unwrap_or_default();
    let host_of = |p: &str| projects.get(p).map(|x| x.host.clone()).unwrap_or_default();
    let mut http = crate::varaka_http::HttpVaraka::new(reader.state_root());
    let mut bo = jobpoll::process_backoff()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    jobpoll::jobs_tick(
        store, sid, &services, &mut http, &mut bo, now, false, &host_of, notify,
    );
}

/// `state.persist_retry`de vadesi gelmiş kayıt var mı (bozuk `next` = var: adım kendi hatasını yazar).
fn persist_due(state: &Doc, now: f64) -> bool {
    state
        .get("persist_retry")
        .and_then(Value::as_object)
        .is_some_and(|q| {
            q.values().any(|e| match e.get("next") {
                Some(v) if pyc::truthy(v) => pyc::to_float(v).is_none_or(|t| t <= now),
                _ => true,
            })
        })
}

/// py `jobs_fast_step`in tek kimlik adımı: sahip cevabının uzak yazımı (değnekçi kapalı olsa da), sonra açık kimlikte iş yoklaması.
/// `true` = iletilecek iş var, çağıran `starts_left=0` ile bir ara tick koşturur (`_kick_delivery`). Uygulayıcı yalnız gerekince kurulur:
/// iş yokken adım yalnız belge okur. Kimlik kilidi ALINMAZ (Python gibi; yazımlar dosya kilidiyle).
pub fn jobs_fast_step(
    reader: &Reader,
    owner: &Owner,
    sid: &str,
    now: f64,
    fx_of: FxOf<'_>,
) -> bool {
    if !ours(reader, owner, sid) {
        return false;
    }
    let mut fx: Option<Box<dyn Effects>> = None;
    if reader.state(sid).is_ok_and(|st| persist_due(&st, now)) {
        fx = fx_of(sid);
        if let Some(f) = fx.as_mut() {
            f.persist_retry_step();
        }
    }
    let Ok(cfg) = reader.settings().and_then(|s| reader.config(&s, sid)) else {
        return false;
    };
    if !cfg.enabled {
        return false;
    }
    let store = StoreWriter::new(reader.state_root(), sid);
    if reader.jobs(sid).is_ok_and(|j| !j.is_empty()) {
        poll_identity_jobs(reader, &store, sid, now, &mut |t| {
            if fx.is_none() {
                fx = fx_of(sid);
            }
            fx.as_mut().is_some_and(|f| f.notify(t))
        });
    }
    // PANIC'te teslim gönderilmez: ara tick hakkı (iş başına sınırlı) boşa harcanmasın
    let mode = if reader.panic_active() {
        "observe"
    } else {
        cfg.mode.as_str()
    };
    let mut kicks = jobpoll::process_kicks()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    jobpoll::kick_delivery(&store, sid, mode, cfg.enabled, &mut kicks, now)
}
