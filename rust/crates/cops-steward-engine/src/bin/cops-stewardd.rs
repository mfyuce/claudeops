//! `cops-stewardd`: değnekçi motoru, GÖLGE kip (C8b). Kimliklerin belgelerini SALT OKUR, `compose_tick`i koşar, sonucu
//! yalnız kendi `steward_engine.db`sine yazar. Servis birimi YOK (canlıya alma copsdev kuyruğunda).
//!
//! Kullanım: `cops-stewardd --state-dir DIR --status-file FILE [--sid ID]... [--db PATH] [--live-facts] [--own-engine] [--once | --interval SN]`
//! `--own-engine` (C8c): bayrağı `rust` olan kimliklerin `.engine.lock` kilidini TUTAR (süreç ölünce çekirdek bırakır); Python kapısı
//! (`py/claudeops/steward_engine.py`) bayrak `rust` iken o kimlikte hiçbir şey yapmaz. Tick yine gölgedir (uygulayıcılar C8d).
//! - `--state-dir` ZORUNLU (bu dilimde canlı dizin varsayılmaz).
//! - `--status-file`: `/api/status` yükü (`{"sessions": [...]}`), her tick'te yeniden okunur; süreç olguları okunmaz
//!   (satırda `local_facts` boşluğu). Canlı kaynak dilim 3.
//! - `--sid` verilmezse ayardaki açık (reviewer olmayan) kimlikler.
//!
//! Karşılaştırma (C8b kabulü): `cops-stewardd compare --state-dir DIR [--db PATH] [--sid ID]... [--hours N] [--pay SN]`:
//! kimlik başına bir JSON rapor satırı (`compare.rs`). Python günlüğü (`log.jsonl.1` + `log.jsonl`) yalnız OKUNUR.
use cops_procscan::{find_sessions, CpuMode};
use cops_steward_engine::apply::Effects;
use cops_steward_engine::compare;
use cops_steward_engine::engine::{self, Owner};
use cops_steward_engine::httpface;
use cops_steward_engine::live::LiveFacts;
use cops_steward_engine::reader::{Doc, Reader};
use cops_steward_engine::realfx::RealEffects;
use cops_steward_engine::realports_get::{self, GetEnv, RuntimeBook};
use cops_steward_engine::realports_ops::{tick_reply, LiveProbe, Ops, OpsParts, TickAsk};
use cops_steward_engine::realports_post::{PostFace, RealPosts};
use cops_steward_engine::realports_wire::{requested_model_effort, WireData};
use cops_steward_engine::shadow::Sources;
use cops_steward_engine::shadowdb::ShadowDb;
use cops_steward_engine::sidebind;
use cops_steward_engine::statusfile;
use cops_steward_engine::tickloop::live_tick;
use cops_steward_engine::tickside::{ProcFsTree, ProcTree};
use cops_steward_engine::views::LocalFacts;
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// En kısa tur aralığı (Python `tick_seconds` alt sınırı).
const MIN_INTERVAL: u64 = 15;
/// py `JOBS_FAST_TICK_SECONDS`: iki tur arasındaki hızlı adımın aralığı.
const JOBS_FAST_TICK: Duration = Duration::from_secs(4);

struct FileStatus {
    path: PathBuf,
    /// Dökümün kabul edilen en büyük yaşı ([`statusfile::max_age`]).
    max_age: Duration,
    /// `--live-facts`: çalışan yerel oturumların olguları `/proc` + transkriptten okunur (SALT OKUMA; tmux yalnız capture-pane).
    live: Option<LiveFacts>,
}

impl Sources for FileStatus {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        let v = statusfile::read(&self.path, self.max_age, SystemTime::now())?;
        Ok(v.get("sessions")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|r| r.as_object().cloned()).collect())
            .unwrap_or_default())
    }
    fn local_facts(&mut self, rows: &[Doc]) -> IndexMap<String, LocalFacts> {
        self.live
            .as_ref()
            .map(|l| l.facts(rows, now()))
            .unwrap_or_default()
    }
    fn facts_wired(&self) -> bool {
        self.live.is_some()
    }
    fn local_pids(&mut self) -> Result<HashMap<String, i64>, String> {
        let live = self.live.as_ref().ok_or("--live-facts yok")?;
        let s = find_sessions(live.scan_config(), CpuMode::Skip);
        if s.diag.proc_root_error.is_some() || s.diag.sessions_dir_error.is_some() {
            return Err("yerel oturumlar taranamadı".into());
        }
        Ok(s.sessions
            .into_iter()
            .map(|x| (x.name, i64::from(x.pid)))
            .collect())
    }
    fn proc_tree(&mut self) -> Option<Box<dyn ProcTree>> {
        let live = self.live.as_ref()?;
        Some(Box::new(ProcFsTree::from_procscan(live.scan_config())))
    }
    fn idle_confirmed(&self, name: &str, now: f64) -> bool {
        self.live
            .as_ref()
            .is_some_and(|l| l.idle_confirmed(name, now))
    }
    fn host_status(&mut self) -> Option<Vec<Doc>> {
        let v = statusfile::read(&self.path, self.max_age, SystemTime::now()).ok()?;
        v.get("hosts")?
            .as_array()
            .map(|a| a.iter().filter_map(|r| r.as_object().cloned()).collect())
    }
}

struct Args {
    state_dir: PathBuf,
    status_file: PathBuf,
    sids: Vec<String>,
    db: Option<PathBuf>,
    interval: Option<u64>,
    live_facts: bool,
    /// C8c: bayrağı `rust` olan kimliklerin `.engine.lock` kilidini tut (devir; tick yine gölge)
    own_engine: bool,
    /// C8d: kilidi tutulan, kip `act` kimlikte eylemleri GERÇEKTEN uygula (`--own-engine` + `--live-facts` ister; varsayılan KAPALI = gölge)
    apply: bool,
    /// C8d: HTTP yüzü (yalnız loopback, `--secret-file` ister); POST uçları yalnız `--apply` ile
    listen: Option<String>,
    secret_file: Option<PathBuf>,
    /// B1 (dilim 70): yerel oturum kapılarını (`with_sess`/`with_directive`) `live_wire` ile bağla; `--apply` + `--repo-dir` ister.
    wire_sess: bool,
    repo_dir: Option<String>,
}

/// `--wire-sess` kurucusu (süreç başına bir kez; `effects_for` her turda kimlik başına bunu kullanır).
static WIRE: std::sync::OnceLock<cops_steward_engine::live_wire::LiveWire> =
    std::sync::OnceLock::new();

fn parse(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let (
        mut state_dir,
        mut status_file,
        mut db,
        mut interval,
        mut once,
        mut live_facts,
        mut own_engine,
    ) = (None, None, None, None, false, false, false);
    let (mut apply, mut listen, mut secret_file) = (false, None, None);
    let (mut wire_sess, mut repo_dir) = (false, None);
    let mut sids = Vec::new();
    while let Some(a) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{a}: value required"));
        match a.as_str() {
            "--state-dir" => state_dir = Some(PathBuf::from(val()?)),
            "--status-file" => status_file = Some(PathBuf::from(val()?)),
            "--db" => db = Some(PathBuf::from(val()?)),
            "--sid" => sids.push(val()?),
            "--interval" => {
                let n: u64 = val()?
                    .parse()
                    .map_err(|_| "--interval: integer seconds".to_string())?;
                interval = Some(n.max(MIN_INTERVAL));
            }
            "--once" => once = true,
            "--live-facts" => live_facts = true,
            "--own-engine" => own_engine = true,
            "--apply" => apply = true,
            "--wire-sess" => wire_sess = true,
            "--repo-dir" => repo_dir = Some(val()?),
            "--listen" => listen = Some(val()?),
            "--secret-file" => secret_file = Some(PathBuf::from(val()?)),
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if apply && !own_engine {
        return Err("--apply needs --own-engine".into());
    }
    if apply && !live_facts {
        // olgusuz görünümde token/alt ajan/başlama anı bilinmez: motor oturumlara kör eylem uygulardı (R1-06)
        return Err("--apply needs --live-facts".into());
    }
    if wire_sess && (!apply || repo_dir.is_none()) {
        return Err("--wire-sess needs --apply and --repo-dir".into());
    }
    if listen.is_some() != secret_file.is_some() {
        return Err("--listen and --secret-file go together".into());
    }
    if once && apply {
        // her `--once` kilidi yeni alır, ilk tick eylemsizdir (`observe`): hiçbir zaman uygulamazdı (R1-14)
        return Err("--once and --apply are exclusive (use --interval)".into());
    }
    if once && interval.is_some() {
        return Err("--once and --interval are exclusive".into());
    }
    if !once && interval.is_none() {
        return Err("one of --once / --interval required".into());
    }
    Ok(Args {
        state_dir: state_dir.ok_or("--state-dir required")?,
        status_file: status_file.ok_or("--status-file required")?,
        sids,
        db,
        interval,
        live_facts,
        own_engine,
        apply,
        listen,
        secret_file,
        wire_sess,
        repo_dir,
    })
}

/// `--apply`: kimlik için gerçek uygulayıcı (tmux/başlatma/uzak yöntemleri `realfx::UNBOUND`: güvenli tarafa düşer).
fn effects_for(
    reader: &Reader,
    state_dir: &std::path::Path,
    sid: &str,
    live: bool,
    status_file: &std::path::Path,
    max_age: Duration,
) -> Option<RealEffects> {
    let settings = reader.settings().ok()?;
    let mut cfg = reader.config(&settings, sid).ok()?;
    if reader.panic_active() && cfg.mode != "observe" {
        // py `_tick_once_inner`: ACİL DURDURMA uygulayıcıların gördüğü ayarı da değiştirir (ör. iş hızlı yolu gönderim yapmaz)
        cfg.mode = "observe".into();
        cfg.drain = true;
    }
    let projects = reader.projects(sid).ok()?;
    let cwds: std::collections::HashMap<String, String> = reader
        .instance_index()
        .into_iter()
        .map(|(n, v)| (n, v.0))
        .collect();
    // py `_owns_project`: kayıtlı VE çakışmasız (sahiplik indeksi) proje.
    let owned: std::collections::HashSet<String> = reader
        .ownership_index(&settings)
        .map(|i| {
            i.owners
                .into_iter()
                .filter(|(n, o)| o == sid && projects.contains_key(n))
                .map(|(n, _)| n)
                .collect()
        })
        .unwrap_or_default();
    let cwds2 = cwds.clone();
    // `--live-facts` açıksa yerel oturum/tmux OKUMA bağı (dilim 24): gönderim/başlatma hâlâ bağlı değil
    let local = live.then(|| make_live(state_dir)).flatten();
    let fx = Some(
        RealEffects::new(
            state_dir,
            sid,
            &cfg.ntfy_topic,
            projects,
            Box::new(now),
            Box::new(cops_steward_engine::storewrite::urandom_hex),
        )
        .with_process_memory()
        .with_lang(&cfg.lang)
        .with_act(cfg.mode == "act")
        .with_varaka(Box::new(
            cops_steward_engine::varaka_http::HttpVaraka::new(state_dir).with_submit(
                cops_steward_engine::varaka_http::SubmitCtx {
                    sid: sid.to_string(),
                    store: cops_steward_engine::storewrite::StoreWriter::new(state_dir, sid),
                    project_cwd: Box::new(move |n| {
                        owned
                            .contains(n)
                            .then(|| cwds2.get(n).cloned().unwrap_or_default())
                    }),
                    clock: Box::new(now),
                    host: "local".into(),
                },
            ),
        ))
        .with_cwd_resolver(Box::new(move |n| cwds.get(n).cloned().unwrap_or_default())),
    );
    let fx = match (fx, local) {
        (Some(f), Some(l)) => Some(f.with_local(Box::new(l))),
        (f, _) => f,
    };
    let fx = match (fx, WIRE.get()) {
        (Some(f), Some(w)) => {
            let brain = if cfg.brain_name.is_empty() {
                "degnekci"
            } else {
                cfg.brain_name.as_str()
            };
            Some(w.remote(w.tour(w.wire(f, sid, &cfg.lang), sid, brain, &cfg.lang)))
        }
        (f, _) => f,
    };
    // kimlik/uzak kapılar (dilim 26): host tazeliği durum dosyasının `hosts[]`ından (poller/geri çekilme bilgisi yok: yaklaşık)
    let gate = gate_for(reader, &settings, &cfg, sid, status_file, max_age);
    match (fx, gate) {
        (Some(f), Some(g)) => Some(f.with_gate(g)),
        (f, _) => f,
    }
}

/// HTTP yüzünün oturum/soru uçları için kapılar (`--wire-sess`): uygulayıcı tick'inkiyle aynı kurucudan ([`effects_for`]).
fn ops_parts(
    state_dir: &std::path::Path,
    status_file: &std::path::Path,
    max_age: Duration,
    sid: &str,
) -> Option<OpsParts> {
    let wire = WIRE.get()?;
    let reader = Reader::new(state_dir);
    let settings = reader.settings().ok()?;
    let mut cfg = reader.config(&settings, sid).ok()?;
    if cfg.brain_name.is_empty() {
        cfg.brain_name = "degnekci".into();
    }
    let (dir, sess) = wire.ports(sid, &cfg.lang);
    let (rule, cli) = (wire.data(sid), wire.data(sid));
    Some(OpsParts {
        gate: gate_for(&reader, &settings, &cfg, sid, status_file, max_age)?,
        fx: effects_for(&reader, state_dir, sid, true, status_file, max_age)?,
        dir: Box::new(dir),
        sess: Box::new(sess),
        probe: Box::new(LiveProbe(wire.live())),
        io: Box::new(wire.remote_io()),
        asked_model: Arc::new(move |n: &str, m: &str, e: &str| {
            requested_model_effort(&*rule, n, m, e)
        }),
        cli_of: Box::new(move |n: &str| cli.project_cli(n)),
    })
}

/// `RealEffects` kimlik/uzak kapı bağı: dünya + host tazeliği (`hosts[]` `ok`).
fn gate_for(
    reader: &Reader,
    settings: &cops_state::settings::Settings,
    cfg: &cops_steward_core::types::Config,
    sid: &str,
    status_file: &std::path::Path,
    max_age: Duration,
) -> Option<cops_steward_engine::gate::GateOwned> {
    let index = reader.ownership_index(settings).ok()?;
    let state = reader.state(sid).ok()?;
    let world = reader.world(sid, cfg, &index, &state, None);
    let hosts: Vec<serde_json::Map<String, Value>> =
        statusfile::read(status_file, max_age, SystemTime::now())
            .ok()
            .and_then(|v| v.get("hosts").cloned())
            .and_then(|h| h.as_array().cloned())
            .map(|a| {
                a.into_iter()
                    .filter_map(|r| r.as_object().cloned())
                    .collect()
            })
            .unwrap_or_default();
    let known: std::collections::BTreeSet<String> = hosts
        .iter()
        .filter_map(|h| h.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let fresh: std::collections::HashSet<String> =
        cops_steward_engine::remote::fresh_hosts(&hosts, &known)
            .into_iter()
            .collect();
    let blueprints = sidebind::blueprints(reader);
    Some(cops_steward_engine::gate::GateOwned {
        sid: sid.to_string(),
        cfg: cfg.clone(),
        role: cfg.role.clone(),
        world,
        known_hosts: known.into_iter().collect(),
        fresh_auto: fresh.clone(),
        fresh_human: fresh,
        blueprints,
    })
}

/// `--live-facts` kaynağı: `LiveFacts` (HOME yoksa `None`).
fn make_live(state_dir: &std::path::Path) -> Option<LiveFacts> {
    let home = cops_state::paths::home_env().filter(|h| !h.is_empty())?;
    let cfg = cops_procscan::Config::for_dirs(std::path::Path::new(&home), state_dir);
    Some(LiveFacts::new(
        cfg,
        &home.to_string_lossy(),
        &state_dir.to_string_lossy(),
        cops_tmux::Tmux::cops(),
    ))
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `--apply` ise kimliğin uygulayıcısı.
fn fx_for(args: &Args, reader: &Reader, sid: &str) -> Option<RealEffects> {
    if !args.apply {
        return None;
    }
    effects_for(
        reader,
        &args.state_dir,
        sid,
        args.live_facts,
        &args.status_file,
        statusfile::max_age(args.interval),
    )
}

fn round_sids(args: &Args, reader: &Reader) -> Result<Vec<String>, String> {
    if args.sids.is_empty() {
        reader.settings().map(|s| reader.sids(&s))
    } else {
        Ok(args.sids.clone())
    }
}

/// Tur dışı tek tick. py `_kick_delivery`in ara tick'i (`trigger` = `jobs`, `starts_left=0`: amaç yalnız teslim, makine geneli
/// başlatma bütçesi zamanlı turundur) ya da elle tick (`manual`, sınırsız: Python `starts_left=None`). Yinelemeli ara tick yok.
#[allow(clippy::too_many_arguments)]
fn extra_tick(
    args: &Args,
    reader: &Reader,
    db: &ShadowDb,
    src: &mut FileStatus,
    owner: &Owner,
    book: &RuntimeBook,
    sid: &str,
    trigger: &str,
    starts_left: Option<i64>,
) -> Value {
    let mut fx = fx_for(args, reader, sid);
    let (row, rep) = cops_steward_engine::realports_brain::with_tick_lock(sid, || {
        live_tick(
            reader,
            db,
            src,
            owner,
            sid,
            now(),
            starts_left,
            args.apply,
            fx.as_mut().map(|f| f as &mut dyn Effects),
        )
    });
    book.note(trigger, &row, &rep);
    println!(
        "{}",
        serde_json::json!({"sid": rep.sid, "tick": rep.state, "trigger": trigger, "results": rep.results})
    );
    tick_reply(&row, &rep)
}

/// `POST /api/steward/tour`: tick'in uygulayıcısı ve kilidiyle.
fn tour_now(args: &Args, reader: &Reader, src: &mut FileStatus, sid: &str) -> Value {
    let Some(mut fx) = fx_for(args, reader, sid) else {
        return serde_json::json!({"ok": false, "error": "steward state unreadable"});
    };
    cops_steward_engine::realports_brain::with_tick_lock(sid, || {
        cops_steward_engine::manualtour::manual_tour(reader, src, &mut fx, sid, &now)
    })
}

/// `POST /api/steward/{tick,tour}`: istemci hâlâ bekliyorsa ve kimlik hâlâ bu motorunsa bir tick ya da tur.
fn manual_tick(
    args: &Args,
    reader: &Reader,
    db: &ShadowDb,
    src: &mut FileStatus,
    owner: Option<&Owner>,
    book: &RuntimeBook,
    ask: &TickAsk,
) {
    if !ask.claim() {
        return;
    }
    let owner = owner.filter(|o| args.apply && sidebind::ours(reader, o, &ask.sid));
    ask.answer(match owner {
        Some(_) if ask.tour => tour_now(args, reader, src, &ask.sid),
        Some(o) => extra_tick(args, reader, db, src, o, book, &ask.sid, "manual", None),
        None => serde_json::json!({"ok": false, "error": "the steward engine no longer runs this identity"}),
    });
}

/// İki tur arasındaki hızlı adım (`--apply`): kilidi tutulan kimliklerde uzak cevap yazımı, iş yoklaması, gerekirse ara tick.
fn fast_round(
    args: &Args,
    reader: &Reader,
    db: &ShadowDb,
    src: &mut FileStatus,
    owner: &Owner,
    book: &RuntimeBook,
) {
    for sid in round_sids(args, reader).unwrap_or_default() {
        let kick = sidebind::jobs_fast_step(reader, owner, &sid, now(), &mut |s| {
            fx_for(args, reader, s).map(|f| Box::new(f) as Box<dyn Effects>)
        });
        if kick {
            extra_tick(args, reader, db, src, owner, book, &sid, "jobs", Some(0));
        }
    }
}

/// Bir tur: kimlikler SIRAYLA (Python `tick_round` gibi), sonra süren kapatmalar ve pasif tarama (`sidebind`). Her satırın özeti stdout'a bir JSON satırı.
fn round(
    args: &Args,
    reader: &Reader,
    db: &ShadowDb,
    src: &mut FileStatus,
    owner: &mut Option<Owner>,
    book: &RuntimeBook,
) -> bool {
    let sids = match round_sids(args, reader) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cops-stewardd: {e}");
            return false;
        }
    };
    let mut ok = true;
    // tick kapısından geçen kimlikler (`sidebind` koşulu) ve kapalı kimlikler
    let (mut ready, mut disabled): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    if let Some(o) = owner.as_mut() {
        for e in o.sync(reader, db, &sids, now()) {
            println!("{e}");
        }
        book.set_held(sids.iter().filter(|s| o.holds(s)).cloned().collect());
    }
    // py: `starts_left = max(0, base.max_starts_total)`; her kimlikten sonra o kimliğin BAŞLATTIĞI kadar düşer (gölgede: uygulanacak
    // `start` eylemi sayısı).
    let mut left = reader
        .settings()
        .and_then(|s| reader.config(&s, "default"))
        .ok()
        .map(|c| c.max_starts_total.max(0));
    for sid in sids {
        let enabled = reader
            .settings()
            .and_then(|s| reader.config(&s, &sid))
            .map(|c| c.enabled);
        if enabled == Ok(false) {
            disabled.push(sid.clone());
        }
        let mut fx = fx_for(args, reader, &sid);
        let (row, rep) = match owner.as_ref() {
            Some(o) => cops_steward_engine::realports_brain::with_tick_lock(&sid, || {
                live_tick(
                    reader,
                    db,
                    src,
                    o,
                    &sid,
                    now(),
                    left,
                    args.apply,
                    fx.as_mut().map(|f| f as &mut dyn Effects),
                )
            }),
            None => {
                let row =
                    cops_steward_engine::shadow::shadow_tick_with(reader, src, &sid, now(), left);
                let rep = cops_steward_engine::tickloop::TickReport {
                    sid: sid.clone(),
                    state: "shadow".into(),
                    forced_observe: false,
                    results: vec![],
                    error: String::new(),
                    kick: false,
                };
                (row, rep)
            }
        };
        // HTTP yüzünün `last_tick`/`idle_why`si: yalnız kilidi bizde olan kimlik
        if owner.as_ref().is_some_and(|o| o.holds(&sid)) {
            book.note("engine", &row, &rep);
        } else {
            book.forget(&sid);
        }
        if rep.state != "shadow" {
            println!(
                "{}",
                serde_json::json!({"sid": rep.sid, "tick": rep.state, "forced_observe": rep.forced_observe, "results": rep.results})
            );
        }
        if matches!(rep.state.as_str(), "applied" | "shadow") {
            ready.push(sid.clone());
        }
        if rep.kick {
            if let Some(o) = owner.as_ref() {
                extra_tick(args, reader, db, src, o, book, &sid, "jobs", Some(0));
            }
        }
        if let Some(l) = left.as_mut() {
            let started = serde_json::from_str::<Vec<Value>>(&row.actions)
                .map(|v| {
                    v.iter()
                        .filter(|a| {
                            // `iş yok` yeniden açması da bir başlatmadır
                            let kind = a.get("kind").and_then(Value::as_str);
                            matches!(kind, Some("start" | "no_work_reopen"))
                        })
                        .count()
                })
                .unwrap_or(0);
            *l = (*l - started as i64).max(0);
        }
        let n_actions = serde_json::from_str::<Vec<Value>>(&row.actions)
            .map(|v| v.len())
            .unwrap_or(0);
        let n_dry = serde_json::from_str::<Vec<Value>>(&row.dry)
            .map(|v| v.len())
            .unwrap_or(0);
        println!(
            "{}",
            serde_json::json!({"sid": row.sid, "mode": row.mode, "skipped": row.skipped, "actions": n_actions,
                               "dry": n_dry, "error": row.error})
        );
        let _ = db.mem_put(
            &sid,
            "last_tick",
            &serde_json::json!({"at": row.at, "mode": row.mode, "actions": n_actions, "dry": n_dry,
                                "error": row.error, "engine": engine::flag_of(&args.state_dir, &sid).name()}),
            row.at,
        );
        if let Err(e) = db.insert(&row) {
            eprintln!("cops-stewardd: shadow db: {e}");
            ok = false;
        }
    }
    if let Some(o) = owner.as_ref().filter(|_| args.apply) {
        let mut fx_of = |s: &str| fx_for(args, reader, s).map(|f| Box::new(f) as Box<dyn Effects>);
        for (sid, r) in sidebind::shutdown_round(reader, db, src, o, &ready, &now, &mut fx_of) {
            println!("{}", serde_json::json!({"sid": sid, "shutdown": r}));
        }
        for (sid, r) in sidebind::passive_round(reader, src, o, &disabled, &ready, &now, &mut fx_of)
        {
            println!("{}", serde_json::json!({"sid": sid, "passive": r}));
        }
    }
    ok
}

struct CompareArgs {
    state_dir: PathBuf,
    db: Option<PathBuf>,
    sids: Vec<String>,
    hours: f64,
    pay: f64,
}

fn parse_compare(mut it: impl Iterator<Item = String>) -> Result<CompareArgs, String> {
    let (mut state_dir, mut db, mut sids, mut hours, mut pay) =
        (None, None, Vec::new(), 24.0, 120.0);
    while let Some(a) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{a}: value required"));
        let num = |v: String| v.parse::<f64>().ok().filter(|x| x.is_finite() && *x > 0.0);
        match a.as_str() {
            "--state-dir" => state_dir = Some(PathBuf::from(val()?)),
            "--db" => db = Some(PathBuf::from(val()?)),
            "--sid" => sids.push(val()?),
            "--hours" => hours = num(val()?).ok_or("--hours: positive number")?,
            "--pay" => pay = num(val()?).ok_or("--pay: positive number")?,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(CompareArgs {
        state_dir: state_dir.ok_or("--state-dir required")?,
        db,
        sids,
        hours,
        pay,
    })
}

fn compare_main(args: CompareArgs) -> ExitCode {
    let reader = Reader::read_only(&args.state_dir);
    let db_path = args
        .db
        .clone()
        .unwrap_or_else(|| args.state_dir.join("steward_engine.db"));
    if !db_path.exists() {
        eprintln!("cops-stewardd: no shadow db: {}", db_path.display());
        return ExitCode::FAILURE;
    }
    let db = match ShadowDb::open(&db_path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("cops-stewardd: {e}");
            return ExitCode::FAILURE;
        }
    };
    let sids = if args.sids.is_empty() {
        match reader.settings() {
            Ok(s) => reader.sids(&s),
            Err(e) => {
                eprintln!("cops-stewardd: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        args.sids.clone()
    };
    let since = now() - args.hours * 3600.0;
    for sid in sids {
        let rows = match db.since(&sid, since) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("cops-stewardd: {e}");
                return ExitCode::FAILURE;
            }
        };
        let root = reader.root(&sid);
        let mut text = String::new();
        for f in ["log.jsonl.1", "log.jsonl"] {
            if let Ok(t) = std::fs::read_to_string(root.join(f)) {
                text.push_str(&t);
                text.push('\n');
            }
        }
        let events = compare::parse_log(&text);
        println!("{}", compare::compare(&sid, &rows, &events, args.pay));
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let mut argv = std::env::args().skip(1).peekable();
    if argv.peek().map(String::as_str) == Some("compare") {
        argv.next();
        return match parse_compare(argv) {
            Ok(a) => compare_main(a),
            Err(e) => {
                eprintln!("cops-stewardd compare: {e}");
                ExitCode::from(2)
            }
        };
    }
    let args = match parse(argv) {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("cops-stewardd: {e}");
            }
            eprintln!("usage: cops-stewardd --state-dir DIR --status-file FILE [--sid ID]... [--db PATH] [--live-facts] [--own-engine [--apply (needs --live-facts)]] [--wire-sess --repo-dir DIR] [--listen ADDR --secret-file FILE] (--once | --interval SECONDS)");
            return ExitCode::from(2);
        }
    };
    let secret = match args
        .secret_file
        .as_deref()
        .map(httpface::read_secret)
        .transpose()
    {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cops-stewardd: {e}");
            return ExitCode::FAILURE;
        }
    };
    // yalnız `--own-engine` durum dizinine yazar (olay günlüğü, uygulama); gölge hiçbir belgeye dokunmaz
    let reader = if args.own_engine {
        Reader::new(&args.state_dir)
    } else {
        Reader::read_only(&args.state_dir)
    };
    let db_path = args
        .db
        .clone()
        .unwrap_or_else(|| args.state_dir.join("steward_engine.db"));
    let db = match ShadowDb::open(&db_path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("cops-stewardd: {e}");
            return ExitCode::FAILURE;
        }
    };
    if args.wire_sess {
        let Some(home) = cops_state::paths::home_env().filter(|h| !h.is_empty()) else {
            eprintln!("cops-stewardd: --wire-sess needs HOME");
            return ExitCode::FAILURE;
        };
        match cops_steward_engine::live_wire::LiveWire::build(
            cops_steward_engine::live_wire::LiveWireIn {
                state_dir: args.state_dir.clone(),
                home: home.to_string_lossy().into_owned(),
                repo_dir: args.repo_dir.clone().unwrap_or_default(),
                env: cops_providers::real::env::Env::process(),
                tmux: cops_tmux::Tmux::cops(),
                session_mcp: None, // çekirdek ikili enterprise'ı tanımaz
            },
        ) {
            Ok(w) => {
                if let Some(gap) = w.session_mcp_gap() {
                    eprintln!("cops-stewardd: UYARI: {gap}");
                }
                let _ = WIRE.set(w);
            }
            Err(e) => {
                eprintln!("cops-stewardd: --wire-sess: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    let live = if args.live_facts {
        let Some(home) = cops_state::paths::home_env().filter(|h| !h.is_empty()) else {
            eprintln!("cops-stewardd: --live-facts needs HOME");
            return ExitCode::FAILURE;
        };
        let cfg = cops_procscan::Config::for_dirs(std::path::Path::new(&home), &args.state_dir);
        Some(LiveFacts::new(
            cfg,
            &home.to_string_lossy(),
            &args.state_dir.to_string_lossy(),
            cops_tmux::Tmux::cops(),
        ))
    } else {
        None
    };
    let mut src = FileStatus {
        path: args.status_file.clone(),
        max_age: statusfile::max_age(args.interval),
        live,
    };
    let book = Arc::new(RuntimeBook::default());
    // elle tick istekleri; gönderen burada da durur ki HTTP yüzü yokken kanal kapanmış sayılmasın
    let (tick_tx, tick_rx) = std::sync::mpsc::channel::<TickAsk>();
    if let (Some(addr), Some(secret)) = (args.listen.as_deref(), secret) {
        let l = match httpface::bind(addr) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("cops-stewardd: {e}");
                return ExitCode::FAILURE;
            }
        };
        // yazımlar yalnız uygulayan motorda (`--apply` = `--own-engine` + `--live-facts`); gölge hiçbir belgeye dokunmaz
        let post = cops_state::paths::home_env()
            .filter(|h| args.apply && !h.is_empty())
            .map(|home| {
                Arc::new(RealPosts {
                    state_dir: args.state_dir.clone(),
                    scan: cops_procscan::Config::for_dirs(
                        std::path::Path::new(&home),
                        &args.state_dir,
                    ),
                    book: book.clone(),
                    remote: WIRE.get().map(|w| w.remote_reads()),
                    brain: WIRE.get().map(|w| w.brain()),
                    default_model: WIRE.get().map(|w| w.default_model()),
                    ops: WIRE.get().map(|_| {
                        let (dir, status) = (args.state_dir.clone(), args.status_file.clone());
                        let max_age = statusfile::max_age(args.interval);
                        Ops::new(
                            args.state_dir.clone(),
                            book.clone(),
                            Arc::new(move |sid: &str| ops_parts(&dir, &status, max_age, sid)),
                            Some(tick_tx.clone()),
                        )
                    }),
                }) as Arc<dyn PostFace>
            });
        let ctx = httpface::Ctx {
            state_dir: args.state_dir.clone(),
            db_path: db_path.clone(),
            secret,
            // HOME yoksa oturum taraması yapılamaz: bu uçlar Python'a
            plus: cops_state::paths::home_env()
                .filter(|h| !h.is_empty())
                .map(|home| {
                    realports_get::factory(GetEnv::new(
                        &home.to_string_lossy(),
                        &args.state_dir,
                        cops_tmux::Tmux::cops(),
                        book.clone(),
                        WIRE.get().map(|w| w.remote_reads()),
                    ))
                }),
            post,
        };
        std::thread::spawn(move || httpface::serve(l, ctx));
    }
    let mut owner = args
        .own_engine
        .then(|| Owner::new(engine::HANDOVER_TIMEOUT_SECS));
    match args.interval {
        None => {
            if round(&args, &reader, &db, &mut src, &mut owner, &book) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some(secs) => loop {
            round(&args, &reader, &db, &mut src, &mut owner, &book);
            let until = Instant::now() + Duration::from_secs(secs);
            loop {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match tick_rx.recv_timeout(left.min(JOBS_FAST_TICK)) {
                    Ok(ask) => {
                        manual_tick(&args, &reader, &db, &mut src, owner.as_ref(), &book, &ask);
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        std::thread::sleep(left.min(JOBS_FAST_TICK))
                    }
                }
                if let Some(o) = owner
                    .as_ref()
                    .filter(|_| args.apply && left > JOBS_FAST_TICK)
                {
                    fast_round(&args, &reader, &db, &mut src, o, &book);
                }
            }
        },
    }
}
