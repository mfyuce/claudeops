//! C8d dilim 43 (G2): proje kartı YENİLEME işi. Python `web_steward.py`: `oneshot_cwd`, `summarize_card` (tek seferlik headless model çağrısı),
//! `refresh_card` (yerel + uzak kol; özet başarısızsa var olan karta DOKUNMAZ, yoksa ham kart), `refresh_due_cards` +
//! `_refresh_remote_cards` (hangi proje, `_REMOTE_CARD_CHECKED`), `_run_cards_job` (try-lock), `card_tick`, `cards_round`,
//! `_running_names_for` + `_name_host_in` + `_running_project_names` + `_remote_running_listing`, `http_cards`, `http_cards_refresh`.
//!
//! TASARIM: kart mantığı çekirdekte (`cops_steward_core::cards`: ham kart, prompt, ayrıştırma, yenileme kararı, `make_card`,
//! `note_card_failure`), uzak ham kart `tododoc::remote_raw_card`; burası yalnız G/Ç ve sıralama. Dış dünya portlarla: model çağrısı
//! [`CardModel`] (gerçek bağ: [`ProvidersCardModel`] = `cops-providers` `real::oneshot::OneShot` üzerine ince sarmalayıcı), yerel ham kart
//! [`CardLocal`] (gerçek: [`FsLocal`]; belge başları dosyadan, `git log` sınırlı süreçten), uzak host [`RemoteIo`], tanı olayı kapanışı.
//! Kart dosyaları `StoreWriter::save_card` / `Reader::card(s)` (`<default kök>/cards/<ad>.json`, 0600, kilitsiz: Python gibi); olay
//! günlüğü `StoreWriter::log`. Anahtar KAPALI: tick/döngüye bağ YOK.
//!
//! İŞ PARÇACIĞI: Python `_run_cards_job` kilidi çağıranın iş parçacığında alır, işi arka planda koşturur. Burada [`run_cards_job`] işi
//! SENKRON koşturur ve "kilit alındı mı"yı döndürür; arka plan iş parçacığı çağıranda (B9): [`CardLock::try_acquire`] ile kilidi önce alıp
//! `thread::spawn` içinde işi koşturmak da mümkündür (aynı kapı).
//!
//! Bilinçli farklar: Python `repr(e)` hata metinleri Rust'ta hata metnidir (`steward_card_crashed.error`, sonuç `error`; model ucundan
//! gelen [`ModelError::Other`] metni aynen taşınır); bozuk kart belgesi Python gibi `None` sayılır ama `.corrupt-<ts>` kanıt yedeği
//! YAZILMAZ (gölge motor yazmaz); `_read_doc_head` bayt sınırlı okur (ilk `1500*4+8` bayt; ilk 1500 karakter için yeter).
use crate::gate::{locate, project_for_session, GateEnv};
use crate::remotesess::RemoteIo;
use crate::storewrite::StoreWriter;
use crate::tododoc::{remote_files_gate, remote_raw_card, DocEnv, REMOTE_CARD_BUDGET_SECONDS};
use cops_state::Json;
use cops_steward_core::cards::{
    build_card_prompt, card_refresh_reason, make_card, note_card_failure, parse_card_json,
    pick_card_model, RawCard,
};
use cops_steward_core::consts_gen::{ACTIVE_PHASES, CARD_DOC_CHARS};
use cops_steward_core::hosthealth::MAX_REMOTE_CARDS_PER_TICK;
use cops_steward_core::identity::valid_name;
use cops_steward_core::pyc;
use cops_steward_core::types::{Config, Project, World};
use cops_steward_core::world::select_rows;
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, TryLockError};
use std::time::{Duration, Instant};

type Doc = Map<String, Value>;

/// py `CARD_TIMEOUT_SECONDS`: tek seferlik kart çağrısının üst süresi.
pub const CARD_TIMEOUT_SECONDS: f64 = 120.0;
/// py `providers.DEFAULT_CLI`.
pub const DEFAULT_CLI: &str = "claude";
/// py `providers.PROVIDERS` anahtarları.
pub const PROVIDER_NAMES: [&str; 6] = ["claude", "agy", "codex", "copilot", "shell", "ucli"];
/// py `_FOREIGN`: kimliğin dokunamayacağı oturum sınıfları.
const FOREIGN: [&str; 6] = [
    "other",
    "conflict",
    "service",
    "brain_other",
    "brain_own",
    "manual",
];

// ── model portu ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Model çağrısı hatası: `Oneshot` = `OneshotError` (özet başarısız sayılır, kart ham kalır); `Other` = başka istisna (çağıran zincire
/// yayılır: `refresh_due_cards` döngüsünde `steward_card_crashed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    Oneshot(String),
    Other(String),
}

/// `provider = get_provider(cli)` + `provider.model_choices()` + `default_model_for(provider)` + `provider.oneshot(...)`.
pub trait CardModel {
    /// `cfg.card_cli if cfg.card_cli in PROVIDERS else DEFAULT_CLI`.
    fn resolve_cli(&mut self, configured: &str) -> String {
        if PROVIDER_NAMES.contains(&configured) {
            configured.to_string()
        } else {
            DEFAULT_CLI.to_string()
        }
    }
    /// `provider.model_choices()`.
    fn model_choices(&mut self, cli: &str) -> Vec<String>;
    /// `default_model_for(provider)`.
    fn default_model(&mut self, cli: &str) -> String;
    /// `provider.oneshot(prompt, model, cwd, timeout=)`: `Ok(None)` = bu CLI'da tek seferlik çağrı yok.
    fn oneshot(
        &mut self,
        cli: &str,
        prompt: &str,
        model: &str,
        cwd: &str,
        timeout: f64,
    ) -> Result<Option<String>, ModelError>;
}

/// Gerçek bağ: `cops-providers` `OneShot` (sahibi rs/prov; burada YALNIZ kullanılır, değiştirilmez). `OneShot`ı kuran (`Providers`,
/// `Env`, `ApprovalStore`, `DiagLog`) copsd tarafıdır (B9).
pub struct ProvidersCardModel<'s, 'a, 'b> {
    pub shot: &'s cops_providers::real::oneshot::OneShot<'a, 'b>,
}

impl CardModel for ProvidersCardModel<'_, '_, '_> {
    fn model_choices(&mut self, cli: &str) -> Vec<String> {
        self.shot
            .providers
            .model_choices(cops_providers::Cli::parse(cli))
    }
    fn default_model(&mut self, cli: &str) -> String {
        self.shot
            .providers
            .default_model_for(cops_providers::Cli::parse(cli))
    }
    fn oneshot(
        &mut self,
        cli: &str,
        prompt: &str,
        model: &str,
        cwd: &str,
        timeout: f64,
    ) -> Result<Option<String>, ModelError> {
        self.shot
            .oneshot(
                cops_providers::Cli::parse(cli),
                prompt,
                Some(model),
                cwd,
                timeout,
            )
            .map_err(|e| ModelError::Oneshot(e.0))
    }
}

// ── yerel ham kart ──────────────────────────────────────────────────────────────────────────────────────────────────────

/// py `_read_doc_head(cwd, rel)`: metin kipi (UTF-8, `errors="replace"`, evrensel satır sonu), ilk `CARD_DOC_CHARS` karakter, kırpılmış;
/// açılamayan/okunamayan = "".
pub fn read_doc_head(cwd: &str, rel: &str) -> String {
    let max = CARD_DOC_CHARS as usize;
    let Ok(f) = std::fs::File::open(pyc::path_join(cwd, rel)) else {
        return String::new();
    };
    let mut buf = Vec::new();
    if f.take(((max + 1) * 4 + 8) as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return String::new();
    }
    let text = pyc::universal_newlines(&String::from_utf8_lossy(&buf));
    pyc::strip(&text.chars().take(max).collect::<String>()).to_string()
}

/// `git log` çağrısı (py `subprocess.run(argv, capture_output=True, text=True, timeout=5)`): `Some((çıkış kodu, stdout))`; zaman aşımı,
/// çalıştırılamadı, UTF-8 olmayan çıktı = `None`. Çocuk kendi başlattığımız olduğundan zaman aşımında sonlandırılır.
#[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı git çocuğu (zaman aşımı)
fn run_git_capture(argv: &[String]) -> Option<(i32, String)> {
    let (prog, args) = argv.split_first()?;
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let t0 = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if t0.elapsed() >= Duration::from_secs(5) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    };
    let buf = reader.join().ok()?;
    let text = String::from_utf8(buf).ok()?;
    Some((status.code()?, pyc::universal_newlines(&text)))
}

/// py `_git_recent(cwd)` gerçek kapısı: `.git` yoksa hiç çalıştırılmaz.
pub fn git_recent_real(cwd: &str) -> (Vec<String>, f64) {
    cops_steward_core::cards::git_recent(cwd, 5, &|p| Path::new(p).exists(), &run_git_capture)
}

/// Yerel proje için ham kart ve klasör denetimi.
pub trait CardLocal {
    /// `sw.build_raw_card(cwd)`.
    fn raw_card(&mut self, cwd: &str) -> RawCard;
    /// `os.path.isdir(path)`.
    fn is_dir(&mut self, path: &str) -> bool {
        Path::new(path).is_dir()
    }
}

/// Gerçek yerel kapı: belge başları dosyadan, `git` çağrısı enjekte (üretimde [`git_recent_real`]).
pub struct FsLocal<'a> {
    pub git: &'a dyn Fn(&str) -> (Vec<String>, f64),
}

impl CardLocal for FsLocal<'_> {
    fn raw_card(&mut self, cwd: &str) -> RawCard {
        cops_steward_core::cards::build_raw_card(cwd, &|d| read_doc_head(cwd, d), &|| {
            (self.git)(cwd)
        })
    }
}

// ── bağlam ──────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Kimlik/tick anlık görüntüsü.
pub struct CardCtx<'a> {
    /// `cfg.sid` kimliğinin deposu (log + `projects` + kartlar).
    pub store: &'a StoreWriter,
    /// `steward_config(sid)`.
    pub cfg: &'a Config,
    /// uzak kapı girdileri (`remote_actions`, kayıtlı host adları, kimliğin dünyası)
    pub env: &'a DocEnv<'a>,
    /// `sw.load_projects(cfg.sid)` (TÜM kayıt: çakışmalılar dahil)
    pub projects: &'a IndexMap<String, Project>,
    /// `_cwd_resolver()` (proje -> yerel klasör, "" = yok / uzak)
    pub cwd_of: &'a dyn Fn(&str) -> String,
    /// `_project_cwd(ad)`
    pub project_cwd: &'a dyn Fn(&str) -> String,
    /// `_name_host(ad)`: ad uzak host'lu bir projeye çözülüyorsa host, değilse ""
    pub name_host: &'a dyn Fn(&str) -> String,
    /// `_running_project_names(sid)` (bkz. [`running_project_names`]); yalnız `limit > 0` iken çağrılır
    pub running_names: &'a dyn Fn() -> BTreeSet<String>,
    /// `time.time()`
    pub clock: &'a dyn Fn() -> f64,
    /// `time.monotonic()`
    pub mono: &'a dyn Fn() -> f64,
}

/// Dış kapılar.
pub struct CardPorts<'a> {
    pub model: &'a mut dyn CardModel,
    pub io: &'a mut dyn RemoteIo,
    pub local: &'a mut dyn CardLocal,
    /// `diag_log(ad, **alanlar)`
    pub diag: &'a mut dyn FnMut(&str, Value),
    /// py `_REMOTE_CARD_CHECKED` (süreç içi): proje -> son denetim zamanı. Süreç ömrünce çağıranda tutulur.
    pub remote_checked: &'a mut HashMap<String, f64>,
}

/// py `oneshot_cwd()`: `paths_for().oneshot` (kimlikler arasında ortak, proje klasörü DEĞİL).
pub fn oneshot_cwd(store: &StoreWriter) -> String {
    store
        .reader()
        .root("default")
        .join("oneshot")
        .to_string_lossy()
        .into_owned()
}

// ── özet ────────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `summarize_card`ın `meta` sözlüğü: `cli`, `model`, (`error`), `secs`.
#[derive(Debug, Clone, PartialEq)]
pub struct CardMeta {
    pub cli: String,
    pub model: String,
    pub error: Option<String>,
    pub secs: Option<f64>,
}

impl CardMeta {
    /// Python sözlüğü (anahtar sırası: cli, model, error, secs).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("cli".into(), Value::from(self.cli.clone()));
        m.insert("model".into(), Value::from(self.model.clone()));
        if let Some(e) = &self.error {
            m.insert("error".into(), Value::from(e.clone()));
        }
        if let Some(s) = self.secs {
            m.insert("secs".into(), Value::from(s));
        }
        Value::Object(m)
    }
    fn error_or_empty(&self) -> &str {
        self.error.as_deref().unwrap_or("")
    }
}

/// py `summarize_card(raw, name, project, cfg)`: `(alanlar | None, meta)`. `None` = çağrı başarısız ya da yanıt JSON değil (`meta.error`);
/// `Err` = `OneshotError` dışı istisna (Python'da yayılır).
pub fn summarize_card(
    c: &CardCtx<'_>,
    p: &mut CardPorts<'_>,
    raw: &RawCard,
    name: &str,
    project: Option<&Project>,
) -> Result<(Option<Doc>, CardMeta), String> {
    let cfg = c.cfg;
    let cli = p.model.resolve_cli(&cfg.card_cli);
    let choices = p.model.model_choices(&cli);
    let fallback = p.model.default_model(&cli);
    let model = pick_card_model(&cfg.card_model, &choices, &fallback);
    let mut meta = CardMeta {
        cli: cli.clone(),
        model: model.clone(),
        error: None,
        secs: None,
    };
    let prompt = build_card_prompt(name, raw, project, &cfg.lang);
    let t0 = (c.clock)();
    let called = p.model.oneshot(
        &cli,
        &prompt,
        &model,
        &oneshot_cwd(c.store),
        CARD_TIMEOUT_SECONDS,
    );
    // `finally: meta["secs"] = round(time.time() - t0, 1)` (başka istisnada da çalışır)
    meta.secs = Some(pyc::round_to((c.clock)() - t0, 1));
    let text = match called {
        Err(ModelError::Other(e)) => return Err(e),
        Err(ModelError::Oneshot(e)) => {
            meta.error = Some(e);
            return Ok((None, meta));
        }
        Ok(None) => {
            meta.error = Some(format!("{cli}: tek seferlik çağrı desteklenmiyor"));
            return Ok((None, meta));
        }
        Ok(Some(t)) => t,
    };
    let parsed = parse_card_json(&text).and_then(|f| match serde_json::to_value(f) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    });
    if parsed.is_none() {
        meta.error = Some("yanıt JSON olarak ayrıştırılamadı".into());
    }
    Ok((parsed, meta))
}

// ── tek kartı yenile ───────────────────────────────────────────────────────────────────────────────────────────────────

/// `refresh_card` anahtar sözcüklü argümanları.
#[derive(Debug, Clone, Default)]
pub struct RefreshOpts {
    pub cwd: String,
    pub raw: Option<RawCard>,
    pub reason: String,
}

fn jstr(s: &str) -> Json {
    Json::from(s)
}

/// py `refresh_card(name, cfg, cwd=, raw=, reason=)`: sonuç `{"ok", "name", "error", "model"}` (ya da `host` taşıyan ret). Özet
/// başarısızsa kart varsa DOKUNULMAZ (yalnız deneme kaydı), yoksa ham kart yazılır; her çağrı `card` olayı düşer. `Err` = Python'da
/// fırlayan istisna (model `Other`, kart yazımı).
pub fn refresh_card(
    c: &CardCtx<'_>,
    p: &mut CardPorts<'_>,
    name: &str,
    opts: RefreshOpts,
) -> Result<Value, String> {
    let project = c.projects.get(name);
    let host = {
        let h = project.map(|pr| pr.host.clone()).unwrap_or_default();
        if h.is_empty() {
            (c.name_host)(name)
        } else {
            h
        }
    };
    let raw: RawCard;
    if !host.is_empty() {
        // Uzak proje (A6): ham kart uzak belge başlarından; YEREL klasör/git ASLA.
        match opts.raw {
            Some(r) => raw = r,
            None => {
                if !remote_files_gate(c.env, &mut *p.io, &host) {
                    return Ok(json!({"ok": false, "name": name,
                        "error": "remote host unavailable or remote actions off", "host": host}));
                }
                let mut mono = || (c.mono)();
                match remote_raw_card(
                    c.env,
                    &mut *p.io,
                    &host,
                    name,
                    REMOTE_CARD_BUDGET_SECONDS,
                    &mut mono,
                ) {
                    Some(r) => raw = r,
                    None => {
                        return Ok(json!({"ok": false, "name": name,
                            "error": "remote project documents unreadable", "host": host}));
                    }
                }
            }
        }
    } else {
        let cwd = if opts.cwd.is_empty() {
            (c.project_cwd)(name)
        } else {
            opts.cwd.clone()
        };
        if cwd.is_empty() || !p.local.is_dir(&cwd) {
            return Ok(json!({"ok": false, "name": name, "error": "project folder unknown"}));
        }
        raw = match opts.raw {
            Some(r) => r,
            None => p.local.raw_card(&cwd),
        };
    }
    let (parsed, meta) = summarize_card(c, p, &raw, name, project)?;
    let reader = c.store.reader();
    let old = reader.card(name).ok().flatten();
    let now = (c.clock)();
    if parsed.is_none() && old.is_some() {
        // `note_card_failure`: kartı yeniden yükler, deneme alanlarını yazar
        let mut card = reader.card(name).ok().flatten();
        if note_card_failure(card.as_mut(), &raw.source_hash, meta.error_or_empty(), now) {
            if let Some(card) = card {
                c.store.save_card(name, &card)?;
            }
        }
    } else {
        let mut m = Map::new();
        m.insert("cli".into(), Value::from(meta.cli.clone()));
        m.insert("model".into(), Value::from(meta.model.clone()));
        if parsed.is_none() && !meta.error_or_empty().is_empty() {
            m.insert("last_error".into(), Value::from(meta.error_or_empty()));
        }
        let card = make_card(&raw, parsed.as_ref(), project, now, Some(&m));
        c.store.save_card(name, &card)?;
    }
    let ok = parsed.is_some();
    c.store.log(
        "card",
        vec![
            ("name", jstr(name)),
            ("ok", Json::from(ok)),
            ("reason", jstr(&opts.reason)),
            ("model", jstr(&meta.model)),
            ("cli", jstr(&meta.cli)),
            ("secs", Json::from(meta.secs.unwrap_or(0.0))),
            ("error", jstr(meta.error_or_empty())),
        ],
        now,
    );
    Ok(json!({"ok": ok, "name": name, "error": meta.error_or_empty(), "model": meta.model}))
}

// ── çalışan proje adları ───────────────────────────────────────────────────────────────────────────────────────────────

/// `find_sessions(measure_cpu=False)` satırından gereken: `Session.name` ve `Session.base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveName {
    pub name: String,
    /// `Session.base` (`cops_procscan::session::base_name`)
    pub base: String,
}

impl LiveName {
    pub fn new(name: &str) -> LiveName {
        LiveName {
            name: name.to_string(),
            base: cops_procscan::session::base_name(name).to_string(),
        }
    }
}

/// py `_remote_running_listing(world)`: taze host'lardaki ÇALIŞAN uzak proje oturumları (yalnız poller önbelleği, ağa gitmez; satır seçimi
/// `select_rows`). Her öğede `name`, `cwd`, `cli`, `model`, `host`.
pub fn remote_running_listing(world: &World, io: &mut dyn RemoteIo) -> Vec<Doc> {
    if world.hosts.is_empty() {
        return Vec::new();
    }
    let hosts: BTreeSet<String> = world.hosts.values().cloned().collect();
    let mut fresh: BTreeSet<String> = BTreeSet::new();
    let mut rows: Vec<Doc> = Vec::new();
    for h in &hosts {
        let Some(st) = io.status_fresh(h) else {
            continue;
        };
        fresh.insert(h.clone());
        if let Some(sessions) = st
            .get("sessions")
            .filter(|v| pyc::truthy(v))
            .and_then(Value::as_array)
        {
            for r in sessions.iter().filter_map(Value::as_object) {
                if r.get("running").is_some_and(pyc::truthy) {
                    let mut r = r.clone();
                    r.insert("host".into(), Value::from(h.clone()));
                    rows.push(r);
                }
            }
        }
    }
    let or_empty = |r: &Doc, k: &str| match r.get(k) {
        Some(v) if pyc::truthy(v) => v.clone(),
        _ => Value::from(""),
    };
    select_rows(&rows, world, &fresh)
        .into_iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("name".into(), r.get("name").cloned().unwrap_or(Value::Null));
            m.insert("cwd".into(), or_empty(&r, "cwd"));
            m.insert("cli".into(), or_empty(&r, "cli"));
            m.insert("model".into(), or_empty(&r, "model"));
            m.insert("host".into(), r.get("host").cloned().unwrap_or(Value::Null));
            m
        })
        .collect()
}

/// py `_running_names_for(live, projects, world, remote)` (`world` verilmiş kol): çalışan oturumların proje adları = tam ad, `Session.base`
/// ve değnekçi projesine eşleme. Uzak host'lu projenin YEREL adaşı o projenin çalıştığını göstermez; başka kimliğe çözülen oturumun tabanı
/// "çalışıyor" sayılmaz. `remote` = `_remote_running_listing` adları. (`world=None` kolu kart işinde kullanılmaz: kapsam dışı.)
pub fn running_names_for(
    env: &GateEnv<'_>,
    live: &[LiveName],
    remote: &[String],
) -> BTreeSet<String> {
    let world = env.world;
    let live: Vec<&LiveName> = if world.hosts.is_empty() {
        live.iter().collect()
    } else {
        live.iter()
            .filter(|s| locate(&s.name, env.projects, world).is_empty())
            .collect()
    };
    let mut out: BTreeSet<String> = live.iter().map(|s| s.name.clone()).collect();
    let known: BTreeSet<&str> = world
        .owners
        .keys()
        .map(String::as_str)
        .chain(world.conflicts.iter().map(String::as_str))
        .collect();
    for s in &live {
        if !known.contains(s.base.as_str())
            || !FOREIGN.contains(&world.session_class(&s.name, None))
        {
            out.insert(s.base.clone());
        }
        if let Some(pr) = project_for_session(env, &s.name) {
            out.insert(pr.name.clone());
        }
    }
    for name in remote {
        out.insert(name.clone());
        if let Some(pr) = project_for_session(env, name) {
            out.insert(pr.name.clone());
        }
    }
    out
}

/// py `_running_project_names(sid)`: yerel canlı oturumlar + taze host'lardaki çalışan uzak proje oturumları.
pub fn running_project_names(
    env: &GateEnv<'_>,
    live: &[LiveName],
    io: &mut dyn RemoteIo,
) -> BTreeSet<String> {
    let remote: Vec<String> = remote_running_listing(env.world, io)
        .iter()
        .map(|r| {
            r.get("name")
                .filter(|v| pyc::truthy(v))
                .map(pyc::str_of)
                .unwrap_or_default()
        })
        .collect();
    running_names_for(env, live, &remote)
}

// ── hangi kartlar yenilenir ────────────────────────────────────────────────────────────────────────────────────────────

/// `refresh_due_cards` argümanları (varsayılanlar Python'daki gibi).
#[derive(Debug, Clone)]
pub struct DueOpts {
    /// `None` = `cfg.cards_per_tick`
    pub limit: Option<i64>,
    /// `None` = `time.time()`
    pub now: Option<f64>,
    pub remote_limit: i64,
    pub remote_budget: f64,
}

impl Default for DueOpts {
    fn default() -> Self {
        DueOpts {
            limit: None,
            now: None,
            remote_limit: MAX_REMOTE_CARDS_PER_TICK,
            remote_budget: REMOTE_CARD_BUDGET_SECONDS,
        }
    }
}

fn float_field(card: Option<&Doc>, key: &str) -> Result<f64, String> {
    match card.and_then(|c| c.get(key)).filter(|v| pyc::truthy(v)) {
        None => Ok(0.0),
        Some(v) => pyc::to_float(v).ok_or_else(|| format!("float() argument: {v}")),
    }
}

/// py `refresh_due_cards(cfg, limit, now, remote_limit, remote_budget)`: kartı olmayan / bayat / kaynağı değişmiş / eskimiş, ÇALIŞMAYAN,
/// aktif fazdaki projeleri yenile (en çok `limit`; önce kartı hiç olmayanlar, sonra en eski kart). Default dışı kimlikte çakışmalı
/// projeler atlanır. Uzak proje: `remote_actions` açık + host taze iken belge başları okunur (tick başına en çok `remote_limit` proje,
/// TOPLAM `remote_budget` sn; en eski denetlenen önce).
pub fn refresh_due_cards(
    c: &CardCtx<'_>,
    p: &mut CardPorts<'_>,
    o: &DueOpts,
) -> Result<Vec<Value>, String> {
    let cfg = c.cfg;
    let limit = o.limit.unwrap_or(cfg.cards_per_tick);
    if limit <= 0 {
        return Ok(Vec::new());
    }
    let now = o.now.unwrap_or_else(|| (c.clock)());
    let own;
    let projects: &IndexMap<String, Project> = if cfg.sid == "default" {
        c.projects
    } else {
        own = c.env.world.own_projects(c.projects);
        &own
    };
    let running = (c.running_names)();
    let cards = c.store.reader().cards();
    struct Due {
        key: (bool, f64, i64, String),
        name: String,
        cwd: String,
        raw: RawCard,
        reason: String,
    }
    let mut due: Vec<Due> = Vec::new();
    let mut remote_projects: Vec<&Project> = Vec::new();
    for pr in projects.values() {
        if !ACTIVE_PHASES.contains(&pr.phase.as_str()) || running.contains(&pr.name) {
            continue;
        }
        if !pr.host.is_empty() {
            remote_projects.push(pr);
            continue;
        }
        let cwd = (c.cwd_of)(&pr.name);
        if cwd.is_empty() || !p.local.is_dir(&cwd) {
            continue;
        }
        let raw = p.local.raw_card(&cwd);
        let old = cards.get(&pr.name);
        let reason = card_refresh_reason(old, &raw.source_hash, now, cfg.card_max_age_hours)
            .map_err(|e| e.to_string())?;
        if !reason.is_empty() {
            due.push(Due {
                key: (
                    old.is_some(),
                    float_field(old, "updated_at")?,
                    pr.priority,
                    pr.name.clone(),
                ),
                name: pr.name.clone(),
                cwd,
                raw,
                reason: reason.to_string(),
            });
        }
    }
    // py anahtarı: (kartı VAR mı, updated_at, priority, ad)
    due.sort_by(|a, b| {
        a.key
            .0
            .cmp(&b.key.0)
            .then(
                a.key
                    .1
                    .partial_cmp(&b.key.1)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(a.key.2.cmp(&b.key.2))
            .then(a.key.3.cmp(&b.key.3))
    });
    let mut results: Vec<Value> = Vec::new();
    for d in due.into_iter().take(limit.max(0) as usize) {
        let opts = RefreshOpts {
            cwd: d.cwd,
            raw: Some(d.raw),
            reason: d.reason,
        };
        match refresh_card(c, p, &d.name, opts) {
            Ok(v) => results.push(v),
            Err(e) => {
                (p.diag)("steward_card_crashed", json!({"name": d.name, "error": e}));
                results.push(json!({"ok": false, "name": d.name, "error": e}));
            }
        }
    }
    if !remote_projects.is_empty() && o.remote_limit > 0 && (results.len() as i64) < limit {
        let take = o.remote_limit.min(limit - results.len() as i64);
        let more =
            refresh_remote_cards(c, p, &remote_projects, &cards, now, take, o.remote_budget)?;
        results.extend(more);
    }
    Ok(results)
}

/// py `_refresh_remote_cards`: kapı geçen projelerden en eski denetlenen `limit` tanesinin belgelerini okur, yenilemesi gerekiyorsa kartı
/// üretir. Okunamayan proje sessizce atlanır (kart/deneme kaydı DEĞİŞMEZ).
fn refresh_remote_cards(
    c: &CardCtx<'_>,
    p: &mut CardPorts<'_>,
    projects: &[&Project],
    cards: &IndexMap<String, Doc>,
    now: f64,
    limit: i64,
    budget: f64,
) -> Result<Vec<Value>, String> {
    let cfg = c.cfg;
    let deadline = (c.mono)() + budget;
    let mut results = Vec::new();
    let mut gated: Vec<&Project> = Vec::new();
    for pr in projects {
        if remote_files_gate(c.env, &mut *p.io, &pr.host) {
            gated.push(pr);
        }
    }
    gated.sort_by(|a, b| {
        let ka = p.remote_checked.get(&a.name).copied().unwrap_or(0.0);
        let kb = p.remote_checked.get(&b.name).copied().unwrap_or(0.0);
        ka.partial_cmp(&kb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.priority.cmp(&b.priority))
            .then(a.name.cmp(&b.name))
    });
    for pr in gated.into_iter().take(limit.max(0) as usize) {
        p.remote_checked.insert(pr.name.clone(), now);
        let left = deadline - (c.mono)();
        let mut mono = || (c.mono)();
        let Some(raw) = remote_raw_card(c.env, &mut *p.io, &pr.host, &pr.name, left, &mut mono)
        else {
            continue;
        };
        let reason = card_refresh_reason(
            cards.get(&pr.name),
            &raw.source_hash,
            now,
            cfg.card_max_age_hours,
        )
        .map_err(|e| e.to_string())?;
        if !reason.is_empty() {
            let opts = RefreshOpts {
                cwd: String::new(),
                raw: Some(raw),
                reason: reason.to_string(),
            };
            match refresh_card(c, p, &pr.name, opts) {
                Ok(v) => results.push(v),
                Err(e) => {
                    (p.diag)(
                        "steward_card_crashed",
                        json!({"name": pr.name, "error": e, "host": pr.host}),
                    );
                    results.push(json!({"ok": false, "name": pr.name, "error": e}));
                }
            }
        }
    }
    Ok(results)
}

// ── iş kilidi, card_tick, cards_round ──────────────────────────────────────────────────────────────────────────────────

/// py `_CARD_LOCK`: aynı anda tek kart yenileme işi, TÜM kimlikler için ortak (K7).
#[derive(Default)]
pub struct CardLock(Mutex<()>);

impl CardLock {
    pub fn new() -> CardLock {
        CardLock(Mutex::new(()))
    }
    /// `_CARD_LOCK.locked()` (`http_cards.busy`).
    pub fn is_locked(&self) -> bool {
        matches!(self.0.try_lock(), Err(TryLockError::WouldBlock))
    }
    /// `_CARD_LOCK.acquire(blocking=False)`: alınamazsa `None`.
    pub fn try_acquire(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
        match self.0.try_lock() {
            Ok(g) => Some(g),
            Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

/// Tanı kapanışı.
pub type Diag<'a> = &'a mut dyn FnMut(&str, Value);

/// py `_run_cards_job(job)` (işi SENKRON koşturur): zaten bir iş sürüyorsa `false`; iş hatası `steward_card_job_crashed` olarak
/// kaydolur, kilit her durumda bırakılır. Arka plan iş parçacığı çağıranda ([`CardLock::try_acquire`] ile aynı kapı).
pub fn run_cards_job(
    lock: &CardLock,
    diag: Diag<'_>,
    job: &mut dyn FnMut(Diag<'_>) -> Result<(), String>,
) -> bool {
    let Some(_guard) = lock.try_acquire() else {
        return false;
    };
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&mut *diag)));
    let err = match r {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e),
        Err(panic) => Some(
            panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".into()),
        ),
    };
    if let Some(e) = err {
        diag("steward_card_job_crashed", json!({"error": e}));
    }
    true
}

/// `refresh_due_cards(cfg, limit)` çağrısı (çağıran, kimlik başına bağlamı kurar): sonuç listesi.
pub type RefreshFn<'a> =
    &'a mut dyn FnMut(&Config, Option<i64>, Diag<'_>) -> Result<Vec<Value>, String>;

/// py `card_tick(cfg)`: `card_refresh` açıksa ve `cards_per_tick` > 0 ise bir tur (kilit meşgulse `false`).
pub fn card_tick(lock: &CardLock, cfg: &Config, diag: Diag<'_>, refresh: RefreshFn<'_>) -> bool {
    if !cfg.card_refresh || cfg.cards_per_tick <= 0 {
        return false;
    }
    run_cards_job(lock, diag, &mut |d| refresh(cfg, None, d).map(|_| ()))
}

/// py `cards_round(cfgs)`: döngü turunun TEK kart işi; kimlikler sırayla, `cards_per_tick` (makine geneli) bütçesi TÜM kimliklerde ortak.
/// Tek kimlikte `card_tick(cfgs[0])` ile aynı. İş zaten sürüyorsa `false`.
pub fn cards_round(
    lock: &CardLock,
    cfgs: &[&Config],
    diag: Diag<'_>,
    refresh: RefreshFn<'_>,
) -> bool {
    let Some(first) = cfgs.first() else {
        return false;
    };
    if !first.card_refresh || first.cards_per_tick <= 0 {
        return false;
    }
    if cfgs.len() == 1 {
        return card_tick(lock, first, diag, refresh);
    }
    run_cards_job(lock, diag, &mut |d| {
        let mut left = first.cards_per_tick;
        for cfg in cfgs {
            if left <= 0 {
                break;
            }
            match refresh(cfg, Some(left), &mut *d) {
                Ok(r) => left -= r.len() as i64,
                Err(e) => d(
                    "steward_card_round_crashed",
                    json!({"sid": cfg.sid, "error": e}),
                ),
            }
        }
        Ok(())
    })
}

// ── HTTP görünümleri ───────────────────────────────────────────────────────────────────────────────────────────────────

/// py `http_cards(sid)`: `{"ok", "cards": [kart + name], "missing": [kartsız aktif projeler], "busy"}`.
pub fn http_cards(c: &CardCtx<'_>, lock: &CardLock) -> Value {
    let cards = c.store.reader().cards();
    let mut names: Vec<&String> = cards.keys().collect();
    names.sort();
    let list: Vec<Value> = names
        .iter()
        .map(|n| {
            let mut m = cards[*n].clone();
            m.insert("name".into(), Value::from((*n).clone()));
            Value::Object(m)
        })
        .collect();
    let mut missing: Vec<&String> = c
        .projects
        .iter()
        .filter(|(n, pr)| ACTIVE_PHASES.contains(&pr.phase.as_str()) && !cards.contains_key(*n))
        .map(|(n, _)| n)
        .collect();
    missing.sort();
    json!({"ok": true, "cards": list, "missing": missing, "busy": lock.is_locked()})
}

/// py `http_cards_refresh(data, sid)`: kartları şimdi yenile. `name` verilirse O proje (çalışıyor olsa da, kaynak değişmemiş olsa da);
/// verilmezse yenilemesi GEREKEN tüm çalışmayan aktif projeler (tick başına sınırı yok). İş SENKRON koşar (Python arka planda); yanıt
/// işin kabul edildiğini söyler.
pub fn http_cards_refresh(
    c: &CardCtx<'_>,
    p: &mut CardPorts<'_>,
    lock: &CardLock,
    data: &Value,
) -> Value {
    let name = data
        .get("name")
        .filter(|v| pyc::truthy(v))
        .map(pyc::str_of)
        .unwrap_or_default();
    let name = pyc::strip(&name).to_string();
    if !name.is_empty() {
        if !valid_name(&name) {
            return json!({"ok": false, "error": "invalid name"});
        }
        if !c.projects.contains_key(&name) {
            return json!({"ok": false, "error": "not a steward project"});
        }
    }
    let CardPorts {
        model,
        io,
        local,
        diag,
        remote_checked,
    } = p;
    let mut job = |d: Diag<'_>| -> Result<(), String> {
        let mut inner = CardPorts {
            model: &mut **model,
            io: &mut **io,
            local: &mut **local,
            diag: d,
            remote_checked,
        };
        if name.is_empty() {
            let o = DueOpts {
                limit: Some(1_000_000),
                now: None,
                remote_limit: 1_000_000,
                remote_budget: 600.0,
            };
            refresh_due_cards(c, &mut inner, &o).map(|_| ())
        } else {
            let opts = RefreshOpts {
                reason: "manual".into(),
                ..Default::default()
            };
            refresh_card(c, &mut inner, &name, opts).map(|_| ())
        }
    };
    if !run_cards_job(lock, &mut **diag, &mut job) {
        return json!({"ok": false, "error": "a card refresh is already running"});
    }
    json!({"ok": true, "queued": if name.is_empty() { "due" } else { name.as_str() }})
}
