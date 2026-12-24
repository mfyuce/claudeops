//! C8c: motor devri (TBD#488 K1/K4, tasarım `docs/rs-c8-steward-engine-design.md` 3.1-3.5). İki parça:
//! niyet bayrağı `settings.steward.engine` / `settings.stewards.<sid>.engine` = `python|rust` ve canlılık kilidi
//! `<kimlik kökü>/.engine.lock` (flock). Rust motoru sahip olduğu kimliğin kilidini `LOCK_EX` TUTAR (süreç ölünce çekirdek
//! bırakır); Python (`py/claudeops/steward_engine.py`) her motor girişinde bayrağa bakar: `rust` ise hiçbir şey yapmaz
//! (Rust çökse de devralmaz, K4 a), `python` ise `LOCK_SH|LOCK_NB` alır, alamazsa atlar.
//!
//! Bu modül: bayrak okuma/yazma, kilit, devir ön denetimi, [`Owner`] (kilidi tutan döngü adımı, saat dışarıdan) ve CLI
//! metni ([`cli`]). Hiçbir oturuma dokunmaz; `steward_engine_mem`e yalnız devir olaylarını yazar.
use crate::reader::Reader;
use crate::shadowdb::ShadowDb;
use cops_state::{Json, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub const LOCK_FILE: &str = ".engine.lock";
/// Devirde Python'un süren tick'ini bekleme üst sınırı (tasarım 3.3 adım 3).
pub const HANDOVER_TIMEOUT_SECS: f64 = 600.0;
const EVENTS_KEPT: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Python,
    Rust,
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Engine::Python => "python",
            Engine::Rust => "rust",
        }
    }
}

fn block<'a>(settings: &'a Value, sid: &str) -> Option<&'a Value> {
    if sid == "default" {
        settings.get("steward")
    } else {
        settings.get("stewards")?.get(sid)
    }
}

/// Bozuk/eksik ayar = `python` (Python `engine_of` ile aynı kural).
pub fn flag_of(dir: &Path, sid: &str) -> Engine {
    let Ok(text) = std::fs::read_to_string(dir.join("settings.json")) else {
        return Engine::Python;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Engine::Python;
    };
    match block(&v, sid)
        .and_then(|b| b.get("engine"))
        .and_then(Value::as_str)
    {
        Some("rust") => Engine::Rust,
        _ => Engine::Python,
    }
}

/// Bayrağı yazar: `settings.json` kilit altında okunur, YALNIZ `engine` anahtarı değişir (öteki ayarlara ve varsayılanlara
/// dokunulmaz). Bozuk dosyada yazmaz.
pub fn set_flag(dir: &Path, sid: &str, to: Engine) -> Result<(), String> {
    let docs = StateDocs::new(StateDir::at(dir));
    let path = dir.join("settings.json");
    let _lock =
        cops_state::fsutil::FileLock::acquire(&path).map_err(|e| format!("settings lock: {e}"))?;
    let mut root = match std::fs::read_to_string(&path) {
        Ok(t) if t.trim().is_empty() => Json::Object(Default::default()),
        Ok(t) => match Json::parse_lossy(&t) {
            Ok((j @ Json::Object(_), false)) => j,
            _ => return Err("settings.json bozuk: bayrak yazılmadı".into()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Json::Object(Default::default()),
        Err(e) => return Err(format!("settings.json: {e}")),
    };
    let Json::Object(top) = &mut root else {
        unreachable!()
    };
    let slot = |m: &mut cops_state::Map, k: &str| -> Result<(), String> {
        match m.get(k) {
            Some(Json::Object(_)) | None => Ok(()),
            _ => Err(format!("settings.{k} nesne değil: bayrak yazılmadı")),
        }
    };
    let set = |m: &mut cops_state::Map| {
        m.insert("engine".into(), Json::Str(to.name().into()));
    };
    if sid == "default" {
        slot(top, "steward")?;
        match top
            .entry("steward".into())
            .or_insert_with(|| Json::Object(Default::default()))
        {
            Json::Object(m) => set(m),
            _ => unreachable!(),
        }
    } else {
        slot(top, "stewards")?;
        let Json::Object(all) = top
            .entry("stewards".into())
            .or_insert_with(|| Json::Object(Default::default()))
        else {
            unreachable!()
        };
        slot(all, sid)?;
        match all
            .entry(sid.into())
            .or_insert_with(|| Json::Object(Default::default()))
        {
            Json::Object(m) => set(m),
            _ => unreachable!(),
        }
    }
    docs.write("settings", &path, &root, Some(0o600))
        .map(|_| ())
        .map_err(|e| format!("settings yazılamadı: {e:?}"))
}

/// Süreç ömrü boyunca tutulan özel kilit. `drop` = bırakma.
#[derive(Debug)]
pub struct EngineLock {
    file: File,
}

fn open_lock(root: &Path) -> Result<File, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(root.join(LOCK_FILE))
        .map_err(|e| format!("{LOCK_FILE}: {e}"))
}

fn flock(file: &File, op: i32) -> bool {
    // SAFETY: geçerli bir açık tanıtıcı üzerinde flock
    unsafe { libc::flock(file.as_raw_fd(), op | libc::LOCK_NB) == 0 }
}

impl EngineLock {
    /// `Ok(None)`: başkası (Python paylaşımlı ya da başka motor) tutuyor.
    pub fn try_acquire(root: &Path) -> Result<Option<EngineLock>, String> {
        let file = open_lock(root)?;
        Ok(flock(&file, libc::LOCK_EX).then_some(EngineLock { file }))
    }

    /// Tutulan dosya hâlâ kimliğin kilit dosyası mı (silinen kimliğin dizini taşınır; aynı adla yaratılan yenisinin kilidi AYRI dosyadır).
    fn is_current(&self, root: &Path) -> bool {
        let id = |m: std::fs::Metadata| (m.dev(), m.ino());
        match (
            self.file.metadata(),
            std::fs::metadata(root.join(LOCK_FILE)),
        ) {
            (Ok(a), Ok(b)) => id(a) == id(b),
            _ => false,
        }
    }
}

impl Drop for EngineLock {
    fn drop(&mut self) {
        // SAFETY: flock(LOCK_UN); kapanış zaten bırakır
        unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// Kilit başkasının elinde mi (paylaşımlı denenir ve hemen bırakılır; kendi tutamağımız yoksa doğru sonuç).
pub fn lock_held_by_other(root: &Path) -> bool {
    match open_lock(root) {
        Ok(f) => {
            let got = flock(&f, libc::LOCK_SH);
            if got {
                // SAFETY: bırakma
                unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_UN) };
            }
            !got
        }
        Err(_) => false,
    }
}

/// Devir ön denetimi (tasarım 3.3 adım 1), salt okuma. `Err` = neden. YALNIZ devirde (CLI): Python'un başladığı işi Python bitirsin.
/// Devirden sonra Python hiçbir şey yapmaz; açık günlüğü ve `persist_retry` kuyruğunu canlı tick kendisi boşaltır, tick kapısı
/// [`tick_gate`]tir (R1-02: aynı denetim her tick'te uygulanınca motor kalıcı olarak duruyordu).
pub fn precheck(reader: &Reader, sid: &str) -> Result<(), String> {
    let state = reader.state(sid)?;
    if crate::tickside::running_shutdown(&state).is_some() {
        return Err("süren kontrollü kapatma var (state.shutdown)".into());
    }
    tick_gate(reader, sid, false)?;
    // yalnız devirde: Python'da eklentinin kapısından geçen cevaplar burada hep reddedilirdi (`answer_gate` kancası yok)
    let gate = reader.config(&reader.settings()?, sid)?.ask_gate;
    if gate != "off" && !gate.is_empty() {
        return Err(format!(
            "ask_gate {gate}: cevap kapısı eklentisi Rust motorunda yok, beynin cevapları hep reddedilirdi (önce off)"
        ));
    }
    let nonempty = |k: &str| match state.get(k) {
        Some(Value::Object(m)) => !m.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        _ => false,
    };
    if nonempty("persist_retry") {
        return Err("bekleyen uzak cevap yazımı var (persist_retry)".into());
    }
    if nonempty("act_journal") {
        return Err("tamamlanmamış eylem günlüğü var (act_journal)".into());
    }
    Ok(())
}

/// `engine=rust` kimlikte panelin ve beynin BÜTÜN yazımlarını yapan var mı. Bugün YOK (R1-04): Python kapısı `engine_rust` ile reddeder,
/// `cops-stewardd` yalnız bir kısmını sunar; devir sahibin cevabını, kapatmayı ve beynin araçlarını kilitlerdi.
fn writes_served() -> Result<(), String> {
    if crate::httpface::SERVES_WRITES {
        Ok(())
    } else {
        Err("cops-stewardd yazma uçlarının (POST /api/steward/*) hepsini henüz sunmuyor: panel cevabı, açma/kapatma ve beyin araçları çalışmazdı".into())
    }
}

/// Motorun her tick'inde geçerli kapı: ilerletilemeyen kapatma sürerken eylem uygulanmaz. `ask_gate` açıkken
/// koşar: eklentisiz Python gibi beynin sahip sorusuna cevabı kapalı düşer (`no_gate`).
/// `shutdown_bound`: bu süreç kapatmayı ilerletebiliyor (`Effects::shutdown_bound`). Yeniden açılmış kimlikte (`steward up`) kapatma
/// yalnız iptal edileceği için kapı gerekmez.
pub fn tick_gate(reader: &Reader, sid: &str, shutdown_bound: bool) -> Result<(), String> {
    let settings = reader.settings()?;
    if !reader.sids(&settings).iter().any(|s| s == sid) {
        return Err(format!(
            "{sid}: ayarda tanımlı değil ya da reviewer (devredilmez)"
        ));
    }
    let state = reader.state(sid)?;
    let cfg = reader.config(&settings, sid)?;
    if let Some(sd) =
        crate::tickside::running_shutdown(&state).filter(|sd| !crate::tickside::reopened(&cfg, sd))
    {
        if !shutdown_bound {
            return Err(
                "süren kontrollü kapatma var (state.shutdown), oturum kapıları bağlı değil (--wire-sess)"
                    .into(),
            );
        }
        if let Some(why) = crate::tickside::shutdown_unsupported(sd, &reader.projects(sid)?) {
            return Err(why);
        }
    }
    Ok(())
}

/// Kimlik başına kilidi tutan döngü adımı. Saat dışarıdan verilir (sahte saatle test).
pub struct Owner {
    held: HashMap<String, EngineLock>,
    want_since: HashMap<String, f64>,
    timeout: f64,
}

impl Owner {
    pub fn new(timeout: f64) -> Owner {
        Owner {
            held: HashMap::new(),
            want_since: HashMap::new(),
            timeout,
        }
    }

    pub fn holds(&self, sid: &str) -> bool {
        self.held.contains_key(sid)
    }

    /// Bir adım: bayrağı `rust` olan kimliğin kilidini al (alamazsa `timeout`a dek her adımda dene, dolunca bayrağı
    /// `python`a geri yaz), bayrağı `python` olanın kilidini bırak. Olaylar `steward_engine_mem` `events` anahtarına.
    pub fn sync(
        &mut self,
        reader: &Reader,
        db: &ShadowDb,
        sids: &[String],
        now: f64,
    ) -> Vec<Value> {
        let dir = reader.state_root().to_path_buf();
        let mut out = Vec::new();
        // silinen kimlik: kilidi bırak; günlük YAZMA (taşınan dizini yeniden yaratırdı)
        self.held.retain(|sid, l| {
            let keep = l.is_current(&reader.root(sid));
            if !keep {
                out.push(json!({"kind": "engine_lock_gone", "sid": sid, "at": now}));
            }
            keep
        });
        for sid in sids {
            let flag = flag_of(&dir, sid);
            let held = self.held.contains_key(sid);
            let ev = match (flag, held) {
                (Engine::Rust, false) => {
                    let since = *self.want_since.entry(sid.clone()).or_insert(now);
                    match EngineLock::try_acquire(&reader.root(sid)) {
                        Ok(Some(l)) => {
                            self.held.insert(sid.clone(), l);
                            self.want_since.remove(sid);
                            // tasarım 3.3 adım 4: ilk tick `observe` (uygulayıcılar C8d; bayrak orada okunur)
                            let _ = db.mem_put(sid, "first_tick_observe", &json!(true), now);
                            Some(json!({"kind": "engine_takeover", "sid": sid, "at": now,
                                        "version": env!("CARGO_PKG_VERSION")}))
                        }
                        Ok(None) if now - since >= self.timeout => {
                            self.want_since.remove(sid);
                            let back = set_flag(&dir, sid, Engine::Python);
                            Some(json!({"kind": "handover_timeout", "sid": sid, "at": now,
                                        "waited": now - since, "flag_back": back.is_ok()}))
                        }
                        Ok(None) => None,
                        Err(e) => {
                            Some(json!({"kind": "lock_error", "sid": sid, "at": now, "error": e}))
                        }
                    }
                }
                (Engine::Python, true) => {
                    self.held.remove(sid);
                    Some(json!({"kind": "engine_released", "sid": sid, "at": now}))
                }
                (Engine::Python, false) => {
                    self.want_since.remove(sid);
                    None
                }
                (Engine::Rust, true) => None,
            };
            if let Some(e) = ev {
                // olay kimliğin `log.jsonl`ine de (C8c açık izi): Python günlüğünde de görünür
                let kind = e["kind"].as_str().unwrap_or("");
                let logged = match kind {
                    "engine_takeover" => Some((
                        "engine_takeover",
                        vec![
                            ("engine", Json::from("rust")),
                            ("version", Json::from(env!("CARGO_PKG_VERSION"))),
                        ],
                    )),
                    "engine_released" => {
                        Some(("engine_released", vec![("engine", Json::from("rust"))]))
                    }
                    "handover_timeout" => Some((
                        "engine_handover_timeout",
                        vec![("waited", Json::from(e["waited"].as_f64().unwrap_or(0.0)))],
                    )),
                    _ => None,
                };
                if let Some((name, fields)) = logged {
                    reader.append_log(sid, name, fields, now);
                }
                let mut list = db
                    .mem_get(sid, "events")
                    .ok()
                    .flatten()
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default();
                list.push(e.clone());
                let skip = list.len().saturating_sub(EVENTS_KEPT);
                let _ = db.mem_put(sid, "events", &Value::Array(list.split_off(skip)), now);
                out.push(e);
            }
        }
        out
    }
}

/// Devir sonrası ilk gerçek tick'te çağrılır: `first_tick_observe` bayrağı kuruluysa TÜKETİR (false yazar) ve
/// `true` döner; çağıran o tick'i `observe` kipinde koşturur (eylem uygulanmaz). Sonraki çağrılar `false`.
pub fn take_first_tick_observe(db: &ShadowDb, sid: &str, now: f64) -> bool {
    let set = db
        .mem_get(sid, "first_tick_observe")
        .ok()
        .flatten()
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if set {
        let _ = db.mem_put(sid, "first_tick_observe", &json!(false), now);
    }
    set
}

/// `cops steward engine [status | <sid> [rust|python]]`. `Err` = kullanım hatası metni (çıkış kodu 2).
pub fn cli(dir: &Path, args: &[&str]) -> (String, i32) {
    let reader = Reader::new(dir);
    let settings = match reader.settings() {
        Ok(s) => s,
        Err(e) => return (format!("cops steward engine: {e}\n"), 1),
    };
    let all = reader.sids(&settings);
    let line = |sid: &str| {
        let flag = flag_of(dir, sid);
        let lock = if lock_held_by_other(&reader.root(sid)) {
            "tutuluyor"
        } else {
            "serbest"
        };
        format!("{sid:<12} {:<7} kilit {lock}\n", flag.name())
    };
    match args {
        [] | ["status"] => (all.iter().map(|s| line(s)).collect(), 0),
        [sid] if all.iter().any(|s| s == sid) => (line(sid), 0),
        [sid, to @ ("rust" | "python")] => {
            if !all.iter().any(|s| s == sid) {
                return (
                    format!("cops steward engine: bilinmeyen ya da devredilemez kimlik: {sid}\n"),
                    2,
                );
            }
            let to = if *to == "rust" {
                Engine::Rust
            } else {
                Engine::Python
            };
            if flag_of(dir, sid) == to {
                return (format!("{sid}: motor zaten {}\n", to.name()), 0);
            }
            if to == Engine::Rust {
                if let Err(why) = precheck(&reader, sid).and_then(|()| writes_served()) {
                    return (format!("{sid}: devir yapılmadı: {why}\n"), 1);
                }
            }
            match set_flag(dir, sid, to) {
                Ok(()) => (
                    format!(
                        "{sid}: motor {} olarak işaretlendi{}\n",
                        to.name(),
                        if to == Engine::Rust {
                            "; cops-stewardd kilidi alınca (en çok 10 dk) devralır, alamazsa bayrak geri yazılır"
                        } else {
                            "; Rust kilidi bırakınca Python devralır"
                        }
                    ),
                    0,
                ),
                Err(e) => (format!("{sid}: {e}\n"), 1),
            }
        }
        _ => (
            "kullanım: cops steward engine [status | <kimlik> [rust|python]]\n".into(),
            2,
        ),
    }
}

/// Test kolaylığı: kimlik kökü.
pub fn root_of(dir: &Path, sid: &str) -> PathBuf {
    Reader::new(dir).root(sid)
}
