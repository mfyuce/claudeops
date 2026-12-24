//! C4 (dalga 3): `/api/steward/*` POST uçlarından BELGE sınıfı (D) Rust işleyicisi. UYGULANDI ama `copsd`e BAĞLI DEĞİL
//! (bağlama C0 `RouteTable::post` + C3 sonrası). Parite: `tests/post_d.rs` (gerçek `web_steward.http_post` ile bayt bayt).
//! Sınıflama: `docs/rs-ep-steward.md` bölüm 12-14. Çalışma zamanı ilkeleri (Y1-Y6, `docs/rust-wave3-plan.md`): Python
//! `steward_lock` ile AYNI `flock` dosyası (`<kök>/.lock`, 10 sn), yazım `StateDocs` (files|dual|db) üzerinden, `log_event`
//! satırı Python biçiminde ([`crate::logwrite`]). Emin olunamayan her durum `None` (= Python'a, hiçbir şey yazılmadan ya da
//! tekrarlanabilir yazımla): bilinmeyen kimlik, bozuk/eşlenmemiş depo, `i64` dışı sayı, kilit zaman aşımı, yazım hatası,
//! Python'un `TypeError` vereceği kayıt.

/// Belge sınıfı POST yolları (bölüm 12 D sınıfı; `service/add` D+ olarak ayrıldı: sahiplik indeksi ister).
pub const D_PATHS: [&str; 8] = [
    "/api/steward/loop-reset",
    "/api/steward/idea",
    "/api/steward/job/ack",
    "/api/steward/service/rm",
    "/api/steward/review/finding",
    "/api/steward/review/bulk",
    "/api/steward/review/lesson",
    "/api/steward/panic",
];

/// D+ (saf kısım): belge yazar ama dış dünyaya (canlı oturum taraması) bağımlı yollar. [`handle_plus`] çağıranın verdiği
/// çözücüyü (`web_steward._resolved_local_name`) kullanır. `service/add` sonraki adım.
pub const D_PLUS_PATHS: [&str; 8] = [
    "/api/steward/skip",
    "/api/steward/service/add",
    "/api/steward/review/pool",
    "/api/steward/review/where",
    "/api/steward/review/export",
    "/api/steward/note",
    "/api/steward/project/remove",
    "/api/steward/identity/transfer",
];

/// G7 dilim 46: AYAR/KAYIT uçları ([`handle_set`]): belge/ayar yazar ama dış dünyaya ([`crate::setports::SetPorts`]) da bakar.
pub const SET_PATHS: [&str; 8] = [
    "/api/steward/register",
    "/api/steward/project",
    "/api/steward/identity/create",
    "/api/steward/identity/remove",
    "/api/steward/config",
    "/api/steward/quota",
    "/api/steward/enable",
    "/api/steward/brain",
];

/// G7 dilim 47: DENETİM uçları ([`handle_ctl`]): belge/ayar yazar, motor/beyin/varaka tarafı [`crate::ctlports::CtlPorts`] arkasında.
pub const CTL_PATHS: [&str; 6] = [
    "/api/steward/shutdown",
    "/api/steward/tick",
    "/api/steward/tour",
    "/api/steward/up",
    "/api/steward/job/submit",
    "/api/steward/review/exclude",
];

/// Belirlenimli saat/kimlik kaynağı: Python tarafında `time.time`, `time.strftime`, `steward._new_id` aynı değerlere sabitlenir.
#[derive(Debug, Clone)]
pub struct Clock {
    /// `time.time()`.
    pub now: f64,
    /// `time.strftime("%Y-%m-%dT%H:%M:%S")` (günlük satırı `ts`, PANIC dosyası).
    pub stamp: String,
    /// `_new_id(prefix)` = `prefix + id_suffix`.
    pub id_suffix: String,
}

/// İsteği işleyen süreç (K1, `web_steward.http_post`): bayrağı `rust` olan kimlik yalnız motorun, öteki yalnız ön kapının/Python'un.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    /// `copsd` kancaları (Python'un yerine).
    Front,
    /// `cops-stewardd` ([`handle_engine`]): "motor benim".
    Engine,
}

thread_local! {
    /// Bu iş parçacığındaki istek bir şey yazdı mı ([`handle_engine`] sıfırlar): yazdıktan sonra `None` "Python'a" SAYILMAZ.
    static APPLIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Yan etki işareti: belge/ayar/günlük yazımı ve gerçek kapıların (beyin gibi) kendi yan etkileri.
pub fn mark_applied() {
    APPLIED.with(|a| a.set(true));
}

mod control;
mod engine;
mod export;
mod project;
mod setting;
pub use engine::{engine_serves, engine_sid, handle_engine, EngineOut, EnginePorts};
pub use export::{export_findings_local, AutoRules};
mod transfer;

use crate::lists::{records, IDEA};
use crate::logwrite::log_event;
use crate::store;
use cops_ep_state::badge::{valid_custom_id, valid_name, BRAIN_PREFIX};
use cops_state::fsutil::FileLock;
use cops_state::{pycompat, Json, Map, StateDocs};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Python `steward.NUDGE_SKIP_HOLD_SECONDS` (`cops-steward-core`a bağlanılamaz: Cargo.toml notu).
const SKIP_HOLD_SECONDS: f64 = 3600.0;

/// `steward.LOCK_TIMEOUT`.
const LOCK_WAIT: Duration = Duration::from_secs(10);
const MAX_IDEA_CHARS: usize = 2000;

/// `Some(yanıt)` = Rust cevapladı ve yazdı; `None` = Python'a bırak.
pub fn handle(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
) -> Option<Json> {
    handle_as(docs, path, raw_query, body, clock, Side::Front)
}

fn handle_as(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    side: Side,
) -> Option<Json> {
    if !D_PATHS.contains(&path) {
        return None;
    }
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    let cx = if path == "/api/steward/panic" {
        // ACİL DURDURMA makine geneli: K1 kapısı yok (Python `http_post` istisnası)
        let sid = resolve_sid(docs, data, raw_query)?;
        Cx {
            docs,
            clock,
            root: store::root(docs, &sid),
            sid,
            scan: None,
        }
    } else {
        cx_for(docs, raw_query, body, clock, side)?
    };
    match path {
        "/api/steward/loop-reset" => cx.loop_reset(data),
        "/api/steward/idea" => cx.idea(data),
        "/api/steward/job/ack" => cx.job_ack(data),
        "/api/steward/service/rm" => cx.service_rm(data),
        "/api/steward/review/finding" => cx.review_finding(data),
        "/api/steward/review/bulk" => cx.review_bulk(data),
        "/api/steward/review/lesson" => cx.review_lesson(data),
        "/api/steward/panic" => cx.panic(data),
        _ => None,
    }
}

/// D+ yolları. `resolve(sid, ad)` = `_resolved_local_name(ad, sid)` (tek canlı yerel oturum adı, yoksa `ad`). Süreç taraması
/// YOK: yalnız canlı taramanın bulabildiği proje klasörü gereken uçlar (`review/export`) Python'a bırakılır; bkz. [`handle_plus_scan`].
pub fn handle_plus(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    resolve: &dyn Fn(&str, &str) -> Option<String>,
) -> Option<Json> {
    handle_plus_scan(docs, path, raw_query, body, clock, resolve, None)
}

/// [`handle_plus`] + canlı süreç taraması yapılandırması (`scan`): `Some` ise `project_cwd`un dördüncü kaynağı
/// (`find_sessions(measure_cpu=False)`, [`crate::projdir::live_scan`]) gerçek taramadır; `None` ise eski davranış (bilinmiyor =
/// Python'a).
pub fn handle_plus_scan(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    resolve: &dyn Fn(&str, &str) -> Option<String>,
    scan: Option<&cops_procscan::Config>,
) -> Option<Json> {
    handle_plus_as(
        docs,
        path,
        raw_query,
        body,
        clock,
        resolve,
        scan,
        Side::Front,
    )
}

#[allow(clippy::too_many_arguments)]
fn handle_plus_as(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    resolve: &dyn Fn(&str, &str) -> Option<String>,
    scan: Option<&cops_procscan::Config>,
    side: Side,
) -> Option<Json> {
    if !D_PLUS_PATHS.contains(&path) {
        return None;
    }
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    let cx = Cx {
        scan,
        ..cx_for(docs, raw_query, body, clock, side)?
    };
    match path {
        "/api/steward/skip" => cx.skip(data, resolve),
        "/api/steward/service/add" => cx.service_add(data),
        "/api/steward/review/pool" => cx.review_pool(data),
        "/api/steward/review/where" => cx.review_where(data),
        "/api/steward/review/export" => cx.review_export(data),
        "/api/steward/note" => cx.note(data),
        "/api/steward/project/remove" => cx.project_remove(data),
        "/api/steward/identity/transfer" => cx.identity_transfer(data),
        _ => None,
    }
}

/// Kimliğin motor bayrağı `rust` mı (`steward_engine.engine_of`). `None` = ayar okunamadı.
fn engine_is_rust(docs: &StateDocs, sid: &str) -> Option<bool> {
    let settings = store::settings(docs)?;
    let blk = if sid == "default" {
        settings.get("steward")
    } else {
        settings.get("stewards").and_then(|m| m.get(sid))
    };
    Some(blk.and_then(|b| b.get("engine")).and_then(Json::as_str) == Some("rust"))
}

/// `http_post` önsözü: kimlik çözümü + K1 (`engine: rust` kimlik yalnız [`Side::Engine`]in, öteki yalnız [`Side::Front`]un) +
/// bağlam. `None` = Python'a.
fn cx_for<'a>(
    docs: &'a StateDocs,
    raw_query: &str,
    body: &Json,
    clock: &'a Clock,
    side: Side,
) -> Option<Cx<'a>> {
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    let sid = resolve_sid(docs, data, raw_query)?;
    // K1: ön kapıda bu kimliği Rust motoru işliyorsa Python `engine_rust` yanıtı verir
    if engine_is_rust(docs, &sid)? != (side == Side::Engine) {
        return None;
    }
    Some(Cx {
        docs,
        clock,
        root: store::root(docs, &sid),
        sid,
        scan: None,
    })
}

/// G7 dilim 46: ayar/kayıt uçları. `ports` dış dünya kapıları (süreç/uzak host/roster/git/etiket). `None` = Python'a (hiçbir şey
/// yazılmadan; yan etkili kapılar yalnız Python'un da çağıracağı noktada çağrılır).
pub fn handle_set(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    ports: &dyn crate::setports::SetPorts,
) -> Option<Json> {
    handle_set_as(docs, path, raw_query, body, clock, ports, Side::Front)
}

fn handle_set_as(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    ports: &dyn crate::setports::SetPorts,
    side: Side,
) -> Option<Json> {
    if !SET_PATHS.contains(&path) {
        return None;
    }
    let cx = cx_for(docs, raw_query, body, clock, side)?;
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    match path {
        "/api/steward/register" => cx.register(data, ports),
        "/api/steward/project" => cx.project_upsert(data, ports),
        "/api/steward/identity/create" => cx.identity_create(data),
        "/api/steward/identity/remove" => cx.identity_remove(data, ports),
        "/api/steward/config" => cx.config(data),
        "/api/steward/quota" => cx.quota_set(data),
        "/api/steward/enable" => cx.enable(data),
        "/api/steward/brain" => cx.brain_op(data, ports),
        _ => None,
    }
}

/// G7 dilim 47: denetim uçları (`shutdown`, `tick`, `tour`, `up`, `job/submit`, `review/exclude`). `ports` motor/beyin/varaka
/// kapıları ([`crate::ctlports::CtlPorts`]). `None` = Python'a (mümkün olduğunca hiçbir şey yazılmadan).
pub fn handle_ctl(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    ports: &dyn crate::ctlports::CtlPorts,
) -> Option<Json> {
    handle_ctl_as(docs, path, raw_query, body, clock, ports, Side::Front)
}

fn handle_ctl_as(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    ports: &dyn crate::ctlports::CtlPorts,
    side: Side,
) -> Option<Json> {
    if !CTL_PATHS.contains(&path) {
        return None;
    }
    let cx = cx_for(docs, raw_query, body, clock, side)?;
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    match path {
        "/api/steward/shutdown" => cx.shutdown(data),
        "/api/steward/tick" => ports.tick_manual(&cx.sid),
        "/api/steward/tour" => ports.tour_forced(&cx.sid),
        "/api/steward/up" => cx.up(data, ports),
        "/api/steward/job/submit" => cx.job_submit(data, ports),
        "/api/steward/review/exclude" => cx.review_exclude(data),
        _ => None,
    }
}

/// `_ctx_for(data if data.get("steward") not in (None, "") else qs).sid`. Bilinmeyen/geçersiz kimlik `None`.
fn resolve_sid(docs: &StateDocs, data: &Map, raw_query: &str) -> Option<String> {
    match data.get("steward") {
        None | Some(Json::Null) => store::sid(docs, raw_query),
        Some(Json::Str(s)) if s.is_empty() => store::sid(docs, raw_query),
        Some(Json::Str(s)) => {
            let sid = pycompat::strip(s);
            if sid != "default"
                && !store::settings(docs)?
                    .steward_ids()
                    .iter()
                    .any(|i| i == sid)
            {
                return None;
            }
            Some(sid.to_string())
        }
        Some(_) => None, // liste/sayı: Python `unknown steward` ya da ilk öğe
    }
}

fn s(v: &str) -> Json {
    Json::from(v)
}

fn brain(data: &Map, what: &str) -> Option<Json> {
    (data.get("actor").and_then(Json::as_str) == Some("brain"))
        .then(|| store::error(&format!("brain cannot {what}")))
}

/// `str(data.get(k) or "")`.
fn text(data: &Map, k: &str) -> String {
    pycompat::str_or_empty(data.get(k))
}

fn rows_json(rows: Vec<Map>) -> Json {
    Json::Array(rows.into_iter().map(Json::Object).collect())
}

/// Python'un farklı okuyacağı/yazacağı sayı içeren belge.
fn unsafe_doc(v: &Option<Json>) -> bool {
    v.as_ref().is_some_and(store::unsafe_number)
}

/// CLI (`steward service add`): `steward_jobs.add_service` ile aynı karar ve yazım (panel ucunun günlük olayı YOK).
/// `Some(yanıt)`: `ok`/`error`/`warning`; `None` = Python'a (hiçbir belge yazılmadı).
pub fn cli_service_add(docs: &StateDocs, clock: &Clock, data: &Map) -> Option<Json> {
    let cx = Cx {
        docs,
        clock,
        sid: "default".into(),
        root: store::root(docs, "default"),
        scan: None,
    };
    cx.service_add_inner(data, false)
}

/// `steward._retire_identity_dir`: silinen kimliğin dizinini `.removed/`a taşır (çağıran `.ownership.lock` altında). Belgelerin DB
/// satırları da silinir: yoksa aynı adla yaratılan kimlik eski soru/durum/fikirlerle açılırdı. Satırlar silinmeden ÖNCE dosyaya
/// yazılır. `stamp` = `%Y%m%d_%H%M%S`. `Some("")` = dizin yoktu; `None` = Python'a (dizin yerinde; satır silinmişse dosyası güncel).
pub fn retire_identity_dir(docs: &StateDocs, root: &Path, stamp: &str) -> Option<String> {
    use cops_state::statedocs::Read;
    use cops_state::Backend;
    let prefix = format!("{}/", docs.name_for(root));
    let store = match docs.backend() {
        Backend::Files => None,
        _ => Some(docs.store().ok()?),
    };
    let names = match &store {
        Some(st) => st.list_docs(&prefix).ok()?,
        None => Vec::new(),
    };
    if names.is_empty() && !root.is_dir() {
        return Some(String::new());
    }
    let base = root.file_name()?.to_str()?;
    let removed = root.parent()?.join(".removed");
    let dest = removed.join(format!("{base}-{stamp}"));
    if dest.exists() {
        return None; // `shutil.move` var olan dizinin İÇİNE taşır
    }
    let _l = FileLock::exclusive_within(&root.join(".lock"), LOCK_WAIT).ok()?;
    mark_applied();
    if let Some(st) = &store {
        for n in &names {
            let path = root.join(format!("{}.json", n.strip_prefix(&prefix)?));
            if path.exists() && docs.effective_backend(n) != Backend::Db {
                continue;
            }
            let Read::Value(v) = docs.read(n, &path) else {
                return None;
            };
            cops_state::fsutil::atomic_write_json(&path, &v, Some(0o600)).ok()?;
        }
        for n in &names {
            st.delete_doc(n).ok()?;
        }
    }
    std::fs::create_dir_all(&removed).ok()?;
    std::fs::rename(root, &dest).ok()?;
    Some(dest.to_string_lossy().into_owned())
}

/// CLI (`steward transfer`): proje uzak host'lu mu (oturumunun durumu CLI'dan bilinmez). `None` = okunamadı.
pub fn cli_transfer_is_remote(docs: &StateDocs, clock: &Clock, name: &str) -> Option<bool> {
    let cx = Cx {
        docs,
        clock,
        sid: "default".into(),
        root: store::root(docs, "default"),
        scan: None,
    };
    cx.transfer_is_remote(name)
}

/// CLI (`steward transfer`): `steward.transfer_project` (kilitler, taşıma, iki günlük olayı). Canlı oturum denetimi
/// ÇAĞIRANIN işi. `ids` = `steward_ids()`, `reviewers` = reviewer kimlikleri. `None` = Python'a (yazım yok ya da geri alındı).
pub fn cli_transfer_project(
    docs: &StateDocs,
    clock: &Clock,
    name: &str,
    to: &str,
    ids: &[String],
    reviewers: &std::collections::BTreeSet<String>,
) -> Option<Json> {
    let cx = Cx {
        docs,
        clock,
        sid: "default".into(),
        root: store::root(docs, "default"),
        scan: None,
    };
    cx.transfer_project(name, to, ids, reviewers)
}

struct Cx<'a> {
    docs: &'a StateDocs,
    clock: &'a Clock,
    sid: String,
    root: PathBuf,
    /// Canlı süreç taraması yapılandırması (`project_cwd` dördüncü kaynağı); `None` = bilinmiyor (Python'a).
    scan: Option<&'a cops_procscan::Config>,
}

impl Cx<'_> {
    fn file(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    /// `steward_lock(sid)` (`<kök>/.lock`); alınamazsa `None` (Python `LockTimeout` üretir).
    fn lock_of(root: &Path) -> Option<FileLock> {
        FileLock::exclusive_within(&root.join(".lock"), LOCK_WAIT).ok()
    }

    /// `_load_json` + sayı denetimi: `Some(None)` = yok.
    fn load(&self, path: &Path) -> Option<Option<Json>> {
        let v = store::load(self.docs, path)?;
        (!unsafe_doc(&v)).then_some(v)
    }

    /// Sözlük belge (yok ya da sözlük olmayan = boş).
    fn load_map(&self, path: &Path) -> Option<Map> {
        Some(match self.load(path)? {
            Some(Json::Object(m)) => m,
            _ => Map::new(),
        })
    }

    /// Liste belge (yok ya da liste olmayan = boş).
    fn load_list(&self, path: &Path) -> Option<Vec<Json>> {
        Some(match self.load(path)? {
            Some(Json::Array(a)) => a,
            _ => Vec::new(),
        })
    }

    /// `_save_json`: dosya 0600, DB kipinde satır. Hata `None`.
    fn save(&self, path: &Path, obj: &Json) -> Option<()> {
        let name = self.docs.name_for(path);
        mark_applied();
        self.docs
            .write(&name, path, obj, Some(0o600))
            .ok()
            .map(|_| ())
    }

    fn log(&self, root: &Path, event: &str, fields: Vec<(&str, Json)>) {
        log_event(
            self.docs,
            root,
            event,
            fields,
            &self.clock.stamp,
            self.clock.now,
        );
    }

    // ── loop-reset ───────────────────────────────────────────────────────────────

    fn loop_reset(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "reset the loop guard") {
            return Some(d);
        }
        let key = text(data, "key");
        let gone: Vec<String>;
        {
            let _l = Self::lock_of(&self.root)?;
            let path = self.file("state.json");
            let mut st = self.load_map(&path)?;
            let mut guard = match st.get("loop_guard") {
                None | Some(Json::Null) => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(v) if !v.truthy() => Map::new(),
                Some(_) => return None,
            };
            gone = guard
                .keys()
                .filter(|k| key.is_empty() || **k == key)
                .cloned()
                .collect();
            if !key.is_empty() && gone.is_empty() {
                return Some(store::error(&format!("no loop guard entry: {key}")));
            }
            for k in &gone {
                guard.shift_remove(k);
            }
            if guard.is_empty() {
                st.shift_remove("loop_guard");
            } else {
                st.insert("loop_guard".into(), Json::Object(guard));
            }
            self.save(&path, &Json::Object(st))?;
        }
        let keys = Json::Array(gone.iter().map(|k| s(k)).collect());
        self.log(
            &self.root,
            "loop_guard_reset",
            vec![("keys", keys.clone()), ("source", s("ui"))],
        );
        Some(store::object([("ok", Json::Bool(true)), ("cleared", keys)]))
    }

    // ── skip (D+) ────────────────────────────────────────────────────────────────

    /// `http_skip`: `last_directive_at` ve `skip_at[ad, çözülmüş ad] = now`, durum imzası varsa `skip_seen[ad]`. Python'un `TypeError`/
    /// `AttributeError` vereceği şekilsiz belge `None` (hiçbir şey yazılmadan). Anahtar sırası: Python küme kullanır (sıra
    /// süreç başına değişir), Rust `ad` sonra çözülmüş ad; sözlük anlamı aynı.
    fn skip(&self, data: &Map, resolve: &dyn Fn(&str, &str) -> Option<String>) -> Option<Json> {
        let name = pycompat::strip(&text(data, "name")).to_string();
        let reason = text(data, "reason");
        {
            let _l = Self::lock_of(&self.root)?;
            let path = self.file("state.json");
            let mut st = self.load_map(&path)?;
            let mut lda = match st.get("last_directive_at") {
                None => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(_) => return None,
            };
            let sig = match st.get("tour_sig") {
                None | Some(Json::Null) => None,
                Some(Json::Object(m)) => m.get(&name).cloned(),
                Some(v) if !v.truthy() => None,
                Some(_) => return None,
            };
            let mut seen = None;
            if sig.as_ref().is_some_and(Json::truthy) {
                seen = Some(match st.get("skip_seen") {
                    None => Map::new(),
                    Some(Json::Object(m)) => m.clone(),
                    Some(_) => return None,
                });
            }
            // `skip_at`: süresi dolanlar atılır, bu oturum yazılır (motor dürtmesi de susar). Sayıya çevrilemeyen değer = Python
            // `float()` hatası = `None`.
            let old = match st.get("skip_at") {
                Some(Json::Object(m)) => m.clone(),
                Some(v) if v.truthy() => return None,
                _ => Map::new(),
            };
            let mut skips = Map::new();
            for (k, t) in old.iter() {
                let at = match t {
                    v if !v.truthy() => 0.0,
                    Json::Float(f) => *f,
                    Json::Int(i) => *i as f64,
                    Json::Bool(_) => 1.0,
                    Json::BigInt(x) => x.parse().ok()?,
                    Json::Str(x) => pycompat::strip(x).parse().ok()?,
                    _ => return None,
                };
                if self.clock.now - at < SKIP_HOLD_SECONDS {
                    skips.insert(k.clone(), t.clone());
                }
            }
            let resolved = resolve(&self.sid, &name)?;
            let now = Json::Float(self.clock.now);
            lda.insert(name.clone(), now.clone());
            lda.insert(resolved.clone(), now.clone());
            st.insert("last_directive_at".into(), Json::Object(lda));
            skips.insert(name.clone(), now.clone());
            skips.insert(resolved, now.clone());
            st.insert("skip_at".into(), Json::Object(skips));
            if let (Some(mut m), Some(sig)) = (seen, sig) {
                m.insert(name.clone(), store::object([("at", now), ("sig", sig)]));
                st.insert("skip_seen".into(), Json::Object(m));
            }
            self.save(&path, &Json::Object(st))?;
        }
        self.log(
            &self.root,
            "skip",
            vec![("name", s(&name)), ("reason", s(&reason))],
        );
        Some(store::object([("ok", Json::Bool(true))]))
    }

    // ── review/pool (D+) ─────────────────────────────────────────────────────────

    /// `http_review_pool` -> `web_review.pool_action`: YALNIZ `add|enable|focus|unfocus` (belge yazımı). `disable|remove|only` çalışan
    /// işi iptal eder (`cancel_all`, Python `_JOBS`) ve uzak/sahipsiz/bozuk durumlar Python'a (`None`, yazım yok).
    fn review_pool(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "change the review pool") {
            return Some(d);
        }
        let cfg = store::settings(self.docs)?.steward_config(&self.sid).ok()?;
        if self.sid == "default" || cfg.str_of("role") != "reviewer" {
            return Some(store::error(&format!(
                "steward {} is not a reviewer",
                self.sid
            )));
        }
        let project = pycompat::strip(&text(data, "project")).to_string();
        if project.is_empty() || !valid_name(&project) {
            return Some(store::error("invalid project name"));
        }
        let action = text(data, "action");
        if ![
            "add", "remove", "enable", "disable", "focus", "unfocus", "only",
        ]
        .contains(&action.as_str())
        {
            return Some(store::error(
                "action must be add|remove|enable|disable|focus|unfocus|only",
            ));
        }
        if !["add", "enable", "focus", "unfocus"].contains(&action.as_str()) {
            return None;
        }
        // Python her eylemde `ownership()` okur (dual kipte projects belgelerini DB'ye yansıtır: okuma yan etkisi)
        let (owners, hosts) = crate::resolver::owners_hosts(self.docs, &self.sid)?;
        if matches!(action.as_str(), "add" | "enable") && hosts.contains_key(&project) {
            return None; // uzak proje: `remote_block_reason` (Python)
        }
        let path = self.file("review_pool.json");
        {
            let _l = Self::lock_of(&self.root)?;
            let mut pool = match self.load(&path)? {
                None => Map::new(),
                Some(Json::Object(m)) => m,
                Some(_) => return None, // bozuk depo: Python `StoreCorrupt` ile reddeder
            };
            let mut projects = match pool.get("projects") {
                None => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(_) => return None,
            };
            // `load_pool`: `projects` sözlüğü yoksa havuz `{"projects": {}}` (diğer anahtarlar atılır)
            if !matches!(pool.get("projects"), Some(Json::Object(_))) {
                pool = Map::new();
            }
            let now = Json::Float(self.clock.now);
            match action.as_str() {
                "add" => {
                    let e = projects.get(&project).cloned();
                    if e.is_none() && !owners.contains_key(&project) {
                        return None; // `project_cwd` çözücüsü (instances `cwd`) Python'da
                    }
                    let mut rec = match &e {
                        None => Map::new(),
                        Some(Json::Object(m)) => m.clone(),
                        Some(v) if !v.truthy() => Map::new(),
                        Some(_) => return None,
                    };
                    let added = rec
                        .get("added_at")
                        .filter(|v| v.truthy())
                        .cloned()
                        .unwrap_or(now);
                    rec.insert("enabled".into(), Json::Bool(true));
                    rec.insert("source".into(), s("manual"));
                    rec.insert("added_at".into(), added);
                    rec.insert("removed_at".into(), Json::Null);
                    projects.insert(project.clone(), Json::Object(rec));
                }
                _ => {
                    let Some(e) = projects.get(&project) else {
                        return Some(store::error(&format!("not in pool: {project}")));
                    };
                    let Json::Object(mut rec) = e.clone() else {
                        return None; // sözlük olmayan kayıt: Python `AttributeError`
                    };
                    match action.as_str() {
                        "enable" => {
                            rec.insert("enabled".into(), Json::Bool(true));
                            rec.insert("removed_at".into(), Json::Null);
                        }
                        "focus" => {
                            if !rec.get("enabled").is_some_and(Json::truthy)
                                || rec.get("removed_at").is_some_and(Json::truthy)
                            {
                                return Some(store::error(&format!(
                                    "project is not enabled in the pool: {project} (enable it first)"
                                )));
                            }
                            rec.insert("focus".into(), Json::Bool(true));
                        }
                        _ => {
                            rec.shift_remove("focus");
                        }
                    }
                    projects.insert(project.clone(), Json::Object(rec));
                }
            }
            pool.insert("projects".into(), Json::Object(projects));
            self.save(&path, &Json::Object(pool))?;
        }
        self.log(
            &self.root,
            "review_pool",
            vec![
                ("action", s(&action)),
                ("project", s(&project)),
                ("source", s("ui")),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("action", s(&action)),
            ("project", s(&project)),
            ("cancelled", Json::Array(Vec::new())),
        ]))
    }

    // ── review/where (D+) ────────────────────────────────────────────────────────

    /// `http_review_where` -> `web_review.set_where` (kimlikten bağımsız: uzak projenin SAHİBİ kimliğin `projects.json`'una yazar,
    /// günlük de sahibin köküne). `sw.upsert_project(...)` + `save_projects` taklidi: dosya yeniden yazılırken her kayıt
    /// `Project` veri sınıfına göre normalleşir ([`normalize_project`]). Python'a bırakılanlar: sahip reviewer, başka kimlikte
    /// aynı ad, sahibin dosyasında kayıt/sözlük yok, bozuk belge, kilit zaman aşımı, `~kullanıcı` yolu, sözlük/sayı bozuk alanlar.
    fn review_where(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "change a project's review location") {
            return Some(d);
        }
        let project = pycompat::strip(&text(data, "project")).to_string();
        let where_ = pycompat::strip(&text(data, "where")).to_string();
        if !["ask", "local", "remote", "off"].contains(&where_.as_str()) {
            return Some(store::error("where must be ask|local|remote|off"));
        }
        let (owners, hosts) = crate::resolver::owners_hosts(self.docs, &self.sid)?;
        let owner = owners.get(&project).filter(|o| !o.is_empty()).cloned();
        let owner = match owner {
            Some(o) if hosts.contains_key(&project) => o,
            _ => return Some(store::error(&format!("not a remote project: {project}"))),
        };
        let owner_root = store::root(self.docs, &owner);
        let projects_path = owner_root.join("projects.json");
        // `remote_projects`: sahibin `load_projects`ında kayıt olmalı
        let cur = match self.load(&projects_path)? {
            Some(Json::Object(m)) => m,
            _ => return None,
        };
        let cur_rec = cur.get(&project).and_then(Json::as_object)?;
        let mut local_path = String::new();
        if where_ == "local" {
            let given = text(data, "local_path");
            let raw = if !given.is_empty() {
                given
            } else {
                match cur_rec.get("local_path") {
                    None | Some(Json::Null) => String::new(),
                    Some(Json::Str(s)) => s.clone(),
                    Some(v) if !v.truthy() => String::new(),
                    Some(_) => return None,
                }
            };
            let path = expanduser(pycompat::strip(&raw))?;
            let is_git = path.starts_with('/')
                && Path::new(&path).is_dir()
                && Path::new(&path).join(".git").exists();
            if !path.starts_with('/') || !is_git {
                return Some(store::error(
                    "local requires an absolute path to a git repository",
                ));
            }
            local_path = path;
        }
        if reviewer_ids(&store::settings(self.docs)?).contains(&owner) {
            return None; // `ReviewerRefused`
        }
        let prev_local = cur_rec.get("local_path").cloned().unwrap_or_else(|| s(""));
        {
            let lock = self.docs.dir().join("steward/.ownership.lock");
            let _o = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
            let _l = Self::lock_of(&owner_root)?;
            // `project_owner(name, exclude=sid)`: başka (reviewer olmayan) kimlikte aynı ad = `OwnedElsewhere`
            let steward_dir = self.docs.dir().join("steward");
            let reviewers = reviewer_ids(&store::settings(self.docs)?);
            for sid in discover_ids(&steward_dir) {
                if sid == owner || reviewers.contains(&sid) {
                    continue;
                }
                let path = store::root(self.docs, &sid).join("projects.json");
                if let Some(Json::Object(m)) = self.load(&path)? {
                    if m.contains_key(&project) {
                        return None;
                    }
                }
            }
            let raw = match self.load(&projects_path)? {
                Some(Json::Object(m)) => m,
                _ => return None,
            };
            if !raw.get(&project).is_some_and(|v| v.as_object().is_some()) {
                return None; // `ValueError`/yeni kayıt yolu Python'da
            }
            let mut out = Map::new();
            for (name, rec) in &raw {
                let Some(rec) = rec.as_object().filter(|_| valid_name(name)) else {
                    continue; // `load_projects` bunları atar, `save_projects` dosyadan düşürür
                };
                let mut rec = normalize_project(name, rec)?;
                if *name == project {
                    rec.insert("review_where".into(), s(&where_));
                    if where_ == "local" {
                        rec.insert("local_path".into(), s(&local_path));
                    }
                    rec.insert("updated_at".into(), Json::Float(self.clock.now));
                }
                out.insert(name.clone(), Json::Object(rec));
            }
            self.save(&projects_path, &Json::Object(out))?;
        }
        self.log(
            &owner_root,
            "review_where",
            vec![
                ("project", s(&project)),
                ("where", s(&where_)),
                ("source", s("ui")),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("project", s(&project)),
            ("where", s(&where_)),
            (
                "local_path",
                if where_ == "local" {
                    s(&local_path)
                } else {
                    prev_local
                },
            ),
        ]))
    }

    // ── note, project/remove (D+) ────────────────────────────────────────────────

    /// `project_owner(name, exclude=exclude)`: başka (reviewer olmayan) kimlikte aynı ad var mı. `None` = okunamadı.
    fn owned_elsewhere(&self, exclude: &str, project: &str) -> Option<bool> {
        let steward_dir = self.docs.dir().join("steward");
        let reviewers = reviewer_ids(&store::settings(self.docs)?);
        for sid in discover_ids(&steward_dir) {
            if sid == exclude || reviewers.contains(&sid) {
                continue;
            }
            let path = store::root(self.docs, &sid).join("projects.json");
            if let Some(Json::Object(m)) = self.load(&path)? {
                if m.contains_key(project) {
                    return Some(true);
                }
            }
        }
        Some(false)
    }

    /// `load_projects(sid)` + `name in`: `Some(true)` kayıt var (nesne), `Some(false)` yok/sözlük değil; `None` okunamadı.
    fn has_project(&self, name: &str) -> Option<bool> {
        Some(match self.load(&self.file("projects.json"))? {
            Some(Json::Object(m)) => {
                valid_name(name) && m.get(name).is_some_and(|v| v.as_object().is_some())
            }
            _ => false,
        })
    }

    /// `http_note` -> `upsert_project(name, paths=sid, notes=text)`. Python'a bırakılanlar: sahip reviewer, başka kimlikte aynı ad,
    /// bozuk belge, kilit zaman aşımı, kilit altında kaybolan kayıt, Python'un farklı yazacağı alan türü.
    fn note(&self, data: &Map) -> Option<Json> {
        let raw = if data.get("project").is_some_and(Json::truthy) {
            text(data, "project")
        } else {
            text(data, "name")
        };
        let name = pycompat::strip(&raw).to_string();
        let note = pycompat::strip(&text(data, "text")).to_string();
        if !valid_name(&name) || note.is_empty() {
            return Some(store::error("project and text are required"));
        }
        if !self.has_project(&name)? {
            return Some(store::error("not a steward project"));
        }
        if reviewer_ids(&store::settings(self.docs)?).contains(&self.sid) {
            return None; // `ReviewerRefused`
        }
        let path = self.file("projects.json");
        {
            let lock = self.docs.dir().join("steward/.ownership.lock");
            let _o = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
            let _l = Self::lock_of(&self.root)?;
            if self.owned_elsewhere(&self.sid, &name)? {
                return None; // `OwnedElsewhere`
            }
            let Some(Json::Object(cur)) = self.load(&path)? else {
                return None;
            };
            if !cur.get(&name).is_some_and(|v| v.as_object().is_some()) {
                return None;
            }
            let mut out = Map::new();
            for (n, rec) in &cur {
                let Some(rec) = rec.as_object().filter(|_| valid_name(n)) else {
                    continue;
                };
                let mut rec = normalize_project(n, rec)?;
                if *n == name {
                    rec.insert("notes".into(), s(pycompat::prefix_chars(&note, 4000)));
                    rec.insert("updated_at".into(), Json::Float(self.clock.now));
                }
                out.insert(n.clone(), Json::Object(rec));
            }
            self.save(&path, &Json::Object(out))?;
        }
        self.log(
            &self.root,
            "note",
            vec![
                ("name", s(&name)),
                ("chars", Json::Int(note.chars().count() as i64)),
            ],
        );
        Some(store::object([("ok", Json::Bool(true))]))
    }

    /// `http_project_remove` -> `remove_project(name, sid)`: kaydı çıkarır, kalanlar `Project`e göre yeniden yazılır.
    /// Python'a bırakılanlar: bozuk belge, kilit zaman aşımı, kilit altında değişen kayıt.
    fn project_remove(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "remove a project") {
            return Some(d);
        }
        let name = pycompat::strip(&text(data, "name")).to_string();
        let miss = || {
            Some(store::error(&format!(
                "not a project of steward {}: {}",
                self.sid,
                pycompat::repr_str(&name)
            )))
        };
        let path = self.file("projects.json");
        {
            // Python kilitleri okumadan ÖNCE alır (kayıt yoksa da `.lock` dosyaları oluşur)
            let lock = self.docs.dir().join("steward/.ownership.lock");
            let _o = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
            let _l = Self::lock_of(&self.root)?;
            if !self.has_project(&name)? {
                return miss();
            }
            let Some(Json::Object(cur)) = self.load(&path)? else {
                return None;
            };
            let mut out = Map::new();
            for (n, rec) in &cur {
                let Some(rec) = rec.as_object().filter(|_| valid_name(n)) else {
                    continue;
                };
                if *n == name {
                    continue;
                }
                out.insert(n.clone(), Json::Object(normalize_project(n, rec)?));
            }
            self.save(&path, &Json::Object(out))?;
        }
        let source = text(data, "source");
        self.log(
            &self.root,
            "project_remove",
            vec![
                ("name", s(&name)),
                ("source", s(if source.is_empty() { "ui" } else { &source })),
            ],
        );
        Some(store::object([("ok", Json::Bool(true))]))
    }

    // ── service/add (D+) ─────────────────────────────────────────────────────────

    /// `http_service_add` -> `steward_jobs.add_service`. Sahiplik kilidi altında `services.json` + proje adı çakışması.
    /// Emin olunamayan her durum `None` (yazım yok): kalıp dışı URL (`urlsplit` eşi yalnız düz http(s) için), göreli/özel
    /// token yolu, kilit zaman aşımı, bozuk/eşlenmemiş belge.
    fn service_add(&self, data: &Map) -> Option<Json> {
        self.service_add_inner(data, true)
    }

    /// `log`: `http_service_add` `service_add` olayını yazar; CLI (`steward service add`) yazmaz.
    fn service_add_inner(&self, data: &Map, log: bool) -> Option<Json> {
        if let Some(d) = brain(data, "register a service") {
            return Some(d);
        }
        let raw_name = text(data, "name");
        let name = pycompat::strip(&raw_name).to_string();
        if !valid_name(&name) {
            return Some(store::error(&format!(
                "geçersiz servis adı {} (küçük harf/rakam/_, harfle başlar)",
                pycompat::repr_str(&name)
            )));
        }
        let mut mtch = text(data, "match");
        if mtch.is_empty() {
            mtch = "prefix".into();
        }
        if mtch != "prefix" && mtch != "exact" {
            return Some(store::error("match 'prefix' ya da 'exact' olmalı"));
        }
        let url = plain_url(&text(data, "url"))?;
        // NP-6 (`validate_url`): token genel ağa şifresiz çıkmasın
        if let Some(authority) = url.strip_prefix("http://") {
            let netloc = authority.split('/').next().unwrap_or("");
            let host = netloc.split(':').next().unwrap_or("").to_ascii_lowercase();
            if !local_http_host(&host) {
                return Some(store::error(REMOTE_HTTP_ERROR));
            }
        }
        let token_file = text(data, "token_file");
        let tf = if token_file.is_empty() {
            None
        } else {
            Some(abs_token(&token_file)?)
        };
        let tf = match tf {
            Some(tf) if std::fs::metadata(&tf).is_ok_and(|m| m.is_file()) => tf,
            _ => {
                return Some(store::error(&format!(
                    "token dosyası bulunamadı: {}",
                    pycompat::repr_str(&token_file)
                )))
            }
        };
        let label = text(data, "label");
        let svc_path = self.docs.dir().join("steward/services.json");
        {
            let lock = self.docs.dir().join("steward/.ownership.lock");
            let _l = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
            let raw = self.load(&svc_path)?;
            let raw_map = match &raw {
                Some(Json::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            let mut svcs: Map = raw_map
                .iter()
                .filter(|(n, v)| valid_name(n) && v.as_object().is_some())
                .map(|(n, v)| (n.clone(), v.clone()))
                .collect();
            if svcs.contains_key(&name) {
                return Some(store::error(&format!(
                    "servis {} zaten kayıtlı (önce: steward service rm {name})",
                    pycompat::repr_str(&name)
                )));
            }
            // `ownership_index(fresh=True)`: kimlik başına proje adları (reviewer boş), beyin adları, servisler
            let steward_dir = self.docs.dir().join("steward");
            let reviewers = reviewer_ids(&store::settings(self.docs)?);
            let mut by_sid: std::collections::BTreeMap<String, Vec<String>> = Default::default();
            for sid in discover_ids(&steward_dir) {
                let names = if reviewers.contains(&sid) {
                    Vec::new()
                } else {
                    let path = if sid == "default" {
                        steward_dir.join("projects.json")
                    } else {
                        steward_dir
                            .join("stewards")
                            .join(&sid)
                            .join("projects.json")
                    };
                    self.project_names(&path)?
                };
                by_sid.insert(sid, names);
            }
            let mut brains: std::collections::BTreeSet<String> = by_sid
                .keys()
                .map(|s| {
                    if s == "default" {
                        BRAIN_PREFIX.to_string()
                    } else {
                        format!("{BRAIN_PREFIX}_{s}")
                    }
                })
                .collect();
            brains.insert(BRAIN_PREFIX.to_string());
            for b in &brains {
                if name == *b || b.starts_with(&name) || name.starts_with(b.as_str()) {
                    return Some(store::error(&format!(
                        "ad {} rezerve (brain name {b})",
                        pycompat::repr_str(&name)
                    )));
                }
            }
            for (s, rec) in raw_map.iter().filter(|(n, _)| valid_name(n)) {
                let exact = rec
                    .as_object()
                    .and_then(|m| m.get("match"))
                    .is_some_and(|v| v.as_str() == Some("exact"));
                if name == *s || (!exact && name.starts_with(s.as_str())) {
                    return Some(store::error(&format!(
                        "ad {} rezerve (service {s})",
                        pycompat::repr_str(&name)
                    )));
                }
            }
            let mut seen: indexmap::IndexMap<&str, Vec<&str>> = Default::default();
            for (sid, names) in &by_sid {
                for n in names {
                    let l = seen.entry(n.as_str()).or_default();
                    if !l.contains(&sid.as_str()) {
                        l.push(sid);
                    }
                }
            }
            let hit = |p: &str| p == name || (mtch != "exact" && p.starts_with(name.as_str()));
            let mut owners: Vec<&str> = seen
                .iter()
                .filter(|(p, s)| s.len() == 1 && hit(p))
                .map(|(p, _)| *p)
                .collect();
            owners.sort_unstable();
            let mut conflicts: Vec<&str> = seen
                .iter()
                .filter(|(p, s)| s.len() > 1 && hit(p))
                .map(|(p, _)| *p)
                .collect();
            conflicts.sort_unstable();
            owners.extend(conflicts);
            if !owners.is_empty() {
                let shown: Vec<&str> = owners.into_iter().take(5).collect();
                return Some(store::error(&format!(
                    "ad {} mevcut projeyle çakışır: {}",
                    pycompat::repr_str(&name),
                    shown.join(", ")
                )));
            }
            let mut auth = Map::new();
            auth.insert("kind".into(), s("bearer"));
            auth.insert("token_file".into(), s(&tf));
            let mut rec = Map::new();
            rec.insert("url".into(), s(&url));
            rec.insert("auth".into(), Json::Object(auth));
            rec.insert("match".into(), s(&mtch));
            rec.insert(
                "label".into(),
                s(if label.is_empty() { &name } else { &label }),
            );
            rec.insert("watch".into(), Json::Bool(true));
            rec.insert("passive".into(), Json::Bool(true));
            rec.insert("added_at".into(), Json::Float(self.clock.now));
            svcs.insert(name.clone(), Json::Object(rec));
            self.save(&svc_path, &Json::Object(svcs))?;
        }
        if log {
            let default_root = store::root(self.docs, "default");
            self.log(
                &default_root,
                "service_add",
                vec![("name", s(&raw_name)), ("source", s("ui"))],
            );
        }
        let warning = match std::fs::metadata(&tf) {
            Ok(m) => {
                use std::os::unix::fs::PermissionsExt;
                let mode = m.permissions().mode() & 0o777;
                if mode & 0o077 != 0 {
                    format!(
                        "token dosyası 0o{mode:o} izinli (başkaları okuyabilir): chmod 600 {tf}"
                    )
                } else {
                    String::new()
                }
            }
            Err(_) => String::new(),
        };
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("warning", Json::from(warning.as_str())),
        ]))
    }

    /// `_project_meta(path)[0]`: dosya VARSA (`os.stat`) nesne değerli ve `valid_name` anahtarlar; `None` = Python'a.
    fn project_names(&self, path: &Path) -> Option<Vec<String>> {
        if std::fs::metadata(path).is_err() {
            return Some(Vec::new());
        }
        Some(match self.load(path)? {
            Some(Json::Object(m)) => m
                .iter()
                .filter(|(n, d)| valid_name(n) && d.as_object().is_some())
                .map(|(n, _)| n.clone())
                .collect(),
            _ => Vec::new(),
        })
    }

    // ── idea ─────────────────────────────────────────────────────────────────────

    fn ideas_load(&self) -> Option<Vec<Map>> {
        records(self.load(&self.file("ideas.json"))?, IDEA)
    }

    fn idea(&self, data: &Map) -> Option<Json> {
        if data.get("id").is_some_and(Json::truthy) {
            return self.idea_update(data);
        }
        let proj = pycompat::strip(&text(data, "project")).to_string();
        if !proj.is_empty() {
            let projects = self.load(&self.file("projects.json"))?;
            let known = projects
                .as_ref()
                .and_then(Json::as_object)
                .is_some_and(|m| {
                    m.get(&proj).is_some_and(|v| v.as_object().is_some())
                        && cops_ep_state::badge::valid_name(&proj)
                });
            if !known {
                return Some(store::error("unknown project"));
            }
        }
        let t = text(data, "text");
        let t = pycompat::prefix_chars(pycompat::strip(&t), MAX_IDEA_CHARS).to_string();
        if t.is_empty() {
            return Some(store::error("empty idea"));
        }
        let src = {
            let v = pycompat::str_or_empty(data.get("source"));
            if v.is_empty() {
                "api".to_string()
            } else {
                v
            }
        };
        let id = format!("i{}", self.clock.id_suffix);
        let mut idea = Map::new();
        idea.insert("id".into(), s(&id));
        idea.insert("text".into(), s(&t));
        idea.insert("created_at".into(), Json::Float(self.clock.now));
        idea.insert("status".into(), s("new"));
        idea.insert("project".into(), s(&proj));
        idea.insert("source".into(), s(&src));
        idea.insert("exported".into(), Json::Array(vec![]));
        idea.insert("reason".into(), s(""));
        {
            let _l = Self::lock_of(&self.root)?;
            let mut rows = self.ideas_load()?;
            rows.push(idea.clone());
            self.save(&self.file("ideas.json"), &rows_json(rows))?;
        }
        self.log(&self.root, "idea", vec![("id", s(&id))]);
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("idea", Json::Object(idea)),
        ]))
    }

    fn idea_update(&self, data: &Map) -> Option<Json> {
        let want = pycompat::str_of(data.get("id")?);
        let done: Map;
        {
            let _l = Self::lock_of(&self.root)?;
            let mut rows = self.ideas_load()?;
            let Some(pos) = rows
                .iter()
                .position(|r| r.get("id").and_then(Json::as_str) == Some(want.as_str()))
            else {
                return Some(store::error("unknown idea id"));
            };
            let row = &mut rows[pos];
            if let Some(Json::Str(st)) = data.get("status") {
                if ["new", "project", "dropped", "later", "exported"].contains(&st.as_str()) {
                    row.insert("status".into(), s(st));
                }
            }
            match data.get("project") {
                None | Some(Json::Null) => {}
                Some(v) => {
                    row.insert("project".into(), s(&pycompat::str_of(v)));
                }
            }
            match data.get("reason") {
                None | Some(Json::Null) => {}
                Some(v) => {
                    let one = pycompat::str_of(v)
                        .split(pycompat::is_space)
                        .filter(|w| !w.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    row.insert("reason".into(), s(pycompat::prefix_chars(&one, 300)));
                }
            }
            done = row.clone();
            self.save(&self.file("ideas.json"), &rows_json(rows))?;
        }
        let g = |k: &str| done.get(k).cloned().unwrap_or(Json::Null);
        self.log(
            &self.root,
            "idea_update",
            vec![
                ("id", g("id")),
                ("status", g("status")),
                ("project", g("project")),
                ("reason", g("reason")),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("idea", Json::Object(done)),
        ]))
    }

    // ── job/ack ──────────────────────────────────────────────────────────────────

    /// `find_job(jobs, job_id, service)`: ilk eşleşmenin indeksi.
    fn find_job(jobs: &[Json], id: &str, service: &Json) -> Option<usize> {
        let svc_any = !service.truthy();
        jobs.iter().position(|j| {
            j.as_object().is_some_and(|m| {
                pycompat::str_opt(m.get("id")) == id
                    && (svc_any || m.get("service").is_some_and(|v| v.py_eq(service)))
            })
        })
    }

    fn jobs_of(&self, root: &Path) -> Option<Vec<Json>> {
        let all = self.load_list(&root.join("jobs.json"))?;
        Some(
            all.into_iter()
                .filter(|j| j.as_object().is_some())
                .collect(),
        )
    }

    fn job_ack(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "ack a job") {
            return Some(d);
        }
        let id = text(data, "id");
        let svc_s = text(data, "service");
        let jobs = self.jobs_of(&self.root)?;
        let Some(pos) = Self::find_job(&jobs, &id, &s(&svc_s)) else {
            return Some(store::error("job not found"));
        };
        let j = jobs[pos].as_object()?;
        let state = j.get("state");
        let terminal = matches!(state, Some(Json::Str(x)) if ["done", "failed", "cancelled", "lost"].contains(&x.as_str()));
        if !terminal {
            let shown = match state {
                Some(v) if v.truthy() => pycompat::str_of(v),
                _ => "?".to_string(),
            };
            return Some(store::error(&format!("job is still open ({shown})")));
        }
        // mark_delivered(j["id"], j.get("service") or "", "result"): kilit altında yeniden okur
        let job_id = pycompat::str_opt(j.get("id"));
        let service = match j.get("service") {
            Some(v) if v.truthy() => v.clone(),
            _ => s(""),
        };
        {
            let _l = Self::lock_of(&self.root)?;
            let mut jobs = self.jobs_of(&self.root)?;
            if let Some(p) = Self::find_job(&jobs, &job_id, &service) {
                let m = jobs[p].as_object_mut()?;
                m.insert("delivered".into(), Json::Bool(true));
                m.insert("delivered_at".into(), Json::Float(self.clock.now));
                m.insert("attempts".into(), Json::Int(0));
                self.save(&self.file("jobs.json"), &Json::Array(jobs))?;
            }
        }
        Some(store::object([("ok", Json::Bool(true))]))
    }

    // ── service/rm ───────────────────────────────────────────────────────────────

    fn service_rm(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "remove a service") {
            return Some(d);
        }
        let name = pycompat::strip(&text(data, "name")).to_string();
        let svc_path = self.docs.dir().join("steward/services.json");
        let registered = |m: &Map| -> Map {
            m.iter()
                .filter(|(n, v)| cops_ep_state::badge::valid_name(n) && v.as_object().is_some())
                .map(|(n, v)| (n.clone(), v.clone()))
                .collect()
        };
        let svcs = match self.load(&svc_path)? {
            Some(Json::Object(m)) => registered(&m),
            _ => Map::new(),
        };
        if svcs.contains_key(&name) {
            let mut open = 0usize;
            for k in store::settings(self.docs)?.steward_ids() {
                for j in self.jobs_of(&store::root(self.docs, &k))? {
                    let m = j.as_object()?;
                    let st = m.get("state");
                    let is_open = match st {
                        Some(Json::Str(x)) => {
                            ["awaiting_approval", "queued", "running"].contains(&x.as_str())
                                || (!x.is_empty()
                                    && !["done", "failed", "cancelled", "lost"]
                                        .contains(&x.as_str()))
                        }
                        _ => false,
                    };
                    if is_open && pycompat::str_or_empty(m.get("service")) == name {
                        open += 1;
                    }
                }
            }
            if open > 0 {
                return Some(store::error(&format!(
                    "service {} has {open} open job(s); wait for them to finish",
                    pycompat::repr_str(&name)
                )));
            }
        }
        {
            let lock = self.docs.dir().join("steward/.ownership.lock");
            let _l = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
            let mut svcs = match self.load(&svc_path)? {
                Some(Json::Object(m)) => registered(&m),
                _ => Map::new(),
            };
            if !svcs.contains_key(&name) {
                return Some(store::error(&format!(
                    "service {} is not registered",
                    pycompat::repr_str(&name)
                )));
            }
            svcs.shift_remove(&name);
            self.save(&svc_path, &Json::Object(svcs))?;
        }
        let default_root = store::root(self.docs, "default");
        self.log(
            &default_root,
            "service_rm",
            vec![("name", s(&name)), ("source", s("ui"))],
        );
        Some(store::object([("ok", Json::Bool(true))]))
    }

    // ── review ───────────────────────────────────────────────────────────────────

    /// `_reviewer_cfg(sid)`: `Some(Some(hata))` = Python'un red yanıtı.
    fn not_reviewer(&self) -> Option<Option<Json>> {
        if crate::digests::is_reviewer(self.docs, &self.sid)? {
            Some(None)
        } else {
            Some(Some(store::error(&format!(
                "steward {} is not a reviewer",
                self.sid
            ))))
        }
    }

    /// `review.decide_finding(paths, fid, action, now, by="owner")` sonuçları (`fids` sırasıyla): TEK kilit altında tek okuma ve
    /// (değişen varsa) tek yazım. `None` = Python'a, hiçbir karar yazılmadı.
    fn decide_findings(&self, fids: &[String], action: &str) -> Option<Vec<Json>> {
        if !["approve", "reject", "undup"].contains(&action) {
            let e = store::error("action must be approve, reject or undup");
            return Some(vec![e; fids.len()]);
        }
        if fids.is_empty() {
            return Some(Vec::new()); // Python da depoya ve kilide dokunmaz
        }
        let path = self.file("findings.json");
        // bozuk depoyu kilit dosyası bile yaratmadan Python'a bırak (kanıt yedeğini o alır)
        self.load(&path)?;
        let _l = Self::lock_of(&self.root)?;
        let mut data = match self.load(&path)? {
            None => Map::new(),
            Some(Json::Object(m)) => m,
            Some(_) => return None, // `_refuse_corrupt`: sözlük olmayan depo Python'da
        };
        let out: Vec<Json> = fids
            .iter()
            .map(|fid| self.decide_in(&mut data, fid, action))
            .collect();
        if out.iter().any(|r| r.get("ok").is_some_and(Json::truthy)) {
            self.save(&path, &Json::Object(data))?;
        }
        Some(out)
    }

    /// Tek bulgunun kararı, bellekteki depoda (yazım ve kilit çağıranda). `ok: true` = `data` değişti.
    fn decide_in(&self, data: &mut Map, fid: &str, action: &str) -> Json {
        let Some(Json::Object(rec)) = data.get_mut(fid) else {
            return store::error(&format!("unknown finding: {fid}"));
        };
        let st = rec.get("state").cloned();
        let shown = pycompat::repr(st.as_ref().unwrap_or(&Json::Null));
        let state_json = st.clone().unwrap_or(Json::Null);
        let in_set = |set: &[&str]| matches!(&st, Some(Json::Str(x)) if set.contains(&x.as_str()));
        let new_state = if action == "undup" {
            if !in_set(&["dup"]) {
                return store::object([
                    ("ok", Json::Bool(false)),
                    (
                        "error",
                        s(&format!(
                            "cannot undup a finding in state {shown} (allowed: dup)"
                        )),
                    ),
                    ("state", state_json),
                ]);
            }
            rec.shift_remove("dup_of");
            "new"
        } else {
            let allowed: &[&str] = if action == "approve" {
                &["verified", "unclear"]
            } else {
                &["new", "verify_sent", "verified", "refuted", "unclear"]
            };
            if !in_set(allowed) {
                return store::object([
                    ("ok", Json::Bool(false)),
                    (
                        "error",
                        s(&format!(
                            "cannot {action} a finding in state {shown} (allowed: {})",
                            allowed.join(", ")
                        )),
                    ),
                    ("state", state_json),
                ]);
            }
            if in_set(&["verified", "refuted", "unclear"]) {
                rec.insert("verdict_state".into(), state_json);
            }
            if action == "approve" {
                "approved"
            } else {
                "rejected"
            }
        };
        rec.insert("state".into(), s(new_state));
        rec.insert("decided_by".into(), s("owner"));
        rec.insert("decided_at".into(), Json::Float(self.clock.now));
        store::object([
            ("ok", Json::Bool(true)),
            ("id", s(fid)),
            ("state", s(new_state)),
        ])
    }

    fn review_finding(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "decide on a review finding") {
            return Some(d);
        }
        if let Some(e) = self.not_reviewer()? {
            return Some(e);
        }
        let fid = pycompat::strip(&text(data, "id")).to_string();
        if fid.is_empty() {
            return Some(store::error("finding id required"));
        }
        let action = text(data, "action");
        let r = self
            .decide_findings(std::slice::from_ref(&fid), &action)?
            .pop()?;
        if r.get("ok").is_some_and(Json::truthy) {
            let state = r.get("state").cloned().unwrap_or(Json::Null);
            self.log(
                &self.root,
                "review_decide",
                vec![
                    ("id", s(&fid)),
                    ("action", s(&action)),
                    ("state", state),
                    ("by", s("owner")),
                ],
            );
        }
        Some(r)
    }

    fn review_bulk(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "decide on review findings in bulk") {
            return Some(d);
        }
        if let Some(e) = self.not_reviewer()? {
            return Some(e);
        }
        let strs = |k: &str| -> Option<Vec<String>> {
            match data.get(k) {
                Some(Json::Array(a)) => Some(a.iter().map(pycompat::str_of).collect()),
                _ => None,
            }
        };
        let (fids, sev) = (strs("fids"), strs("severities"));
        let (action, project) = (text(data, "action"), text(data, "project"));
        if action != "approve" && action != "reject" {
            return Some(store::error("action must be approve or reject"));
        }
        let targets: Vec<String> = match fids.filter(|f| !f.is_empty()) {
            Some(f) => f,
            None => {
                let all = match self.load(&self.file("findings.json"))? {
                    Some(Json::Object(m)) => m,
                    _ => Map::new(),
                };
                let mut keys: Vec<&String> = all.keys().collect();
                keys.sort();
                keys.into_iter()
                    .filter(|k| {
                        let Some(v) = all[*k].as_object() else {
                            return false;
                        };
                        v.get("state").and_then(Json::as_str) == Some("verified")
                            && (project.is_empty()
                                || v.get("project").and_then(Json::as_str) == Some(&project))
                            && sev.as_ref().is_none_or(|sv| {
                                sv.is_empty()
                                    || sv.contains(&pycompat::str_or_empty(v.get("severity")))
                            })
                    })
                    .cloned()
                    .collect()
            }
        };
        let (mut done, mut skipped) = (Vec::new(), Vec::new());
        // tek kilit + tek yazım: yarıda `None` dönüp yazılmış kararları günlüksüz bırakmak mümkün değil
        let results = self.decide_findings(&targets, &action)?;
        for (fid, r) in targets.iter().zip(results) {
            if r.get("ok").is_some_and(Json::truthy) {
                done.push(s(fid));
            } else {
                skipped.push(s(fid));
            }
        }
        if !done.is_empty() {
            self.log(
                &self.root,
                "review_bulk_decide",
                vec![
                    ("action", s(&action)),
                    ("project", s(&project)),
                    ("findings", Json::Array(done.clone())),
                ],
            );
        }
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("action", s(&action)),
            ("done", Json::Array(done)),
            ("skipped", Json::Array(skipped)),
        ]))
    }

    fn review_lesson(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "resend a lesson") {
            return Some(d);
        }
        if let Some(e) = self.not_reviewer()? {
            return Some(e);
        }
        let hid = pycompat::lower(pycompat::strip(&text(data, "id")));
        if text(data, "action") != "resend" || hid.chars().count() != 12 {
            return Some(store::error("action=resend and 12-char id required"));
        }
        let mut n = 0;
        for k in store::settings(self.docs)?.steward_ids() {
            if self.resend(&k, &hid)? {
                n += 1;
            }
        }
        self.log(
            &self.root,
            "lesson_resend",
            vec![("id", s(&hid)), ("n", Json::Int(n))],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("resent", Json::Int(n)),
        ]))
    }

    /// `steward_lessons.resend(hid, paths_for(sid))`; `None` = Python'a.
    fn resend(&self, sid: &str, hid: &str) -> Option<bool> {
        let root = store::root(self.docs, sid);
        let _l = Self::lock_of(&root)?;
        let path = root.join("state.json");
        let mut st = self.load_map(&path)?;
        let hid_j = s(hid);
        // `hid in (x or [])` / `hid in (x or {})`: yalnız liste/sözlük/boş kabul edilir
        let has = |st: &Map, k: &str, dict: bool| -> Option<bool> {
            match st.get(k) {
                None | Some(Json::Null) => Some(false),
                Some(Json::Array(a)) if !dict => Some(a.iter().any(|x| x.py_eq(&hid_j))),
                Some(Json::Object(m)) if dict => Some(m.contains_key(hid)),
                Some(v) if !v.truthy() => Some(false),
                Some(_) => None,
            }
        };
        let had = has(&st, "lessons_sent", false)?
            || has(&st, "lessons_fail", true)?
            || has(&st, "lessons_done", true)?;
        if !had {
            return Some(false);
        }
        let sent: Vec<Json> = match st.get("lessons_sent") {
            Some(Json::Array(a)) => a.iter().filter(|x| !x.py_eq(&hid_j)).cloned().collect(),
            _ => vec![],
        };
        st.insert("lessons_sent".into(), Json::Array(sent));
        for k in ["lessons_fail", "lessons_done", "lessons_sent_at"] {
            let mut d = match st.get(k) {
                None | Some(Json::Null) => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(v) if !v.truthy() => Map::new(),
                Some(_) => return None,
            };
            d.shift_remove(hid);
            st.insert(k.into(), Json::Object(d));
        }
        if let Some(Json::Object(m)) = st.get("lessons_sent_sig") {
            let mut d = m.clone();
            d.shift_remove(hid);
            st.insert("lessons_sent_sig".into(), Json::Object(d));
        }
        self.save(&path, &Json::Object(st))?;
        Some(true)
    }

    // ── panic ────────────────────────────────────────────────────────────────────

    /// `sw.panic_active()`: makine geneli bayrak dosyası.
    fn panic_active(&self) -> bool {
        self.docs.dir().join("steward/PANIC").exists()
    }

    fn panic(&self, data: &Map) -> Option<Json> {
        if data.get("actor").and_then(Json::as_str) == Some("brain") {
            return Some(store::error("brain cannot change the panic flag"));
        }
        let flag = self.docs.dir().join("steward/PANIC");
        if let Some(on) = data.get("on") {
            let on = on.truthy();
            let reason = pycompat::prefix_chars(&text(data, "reason"), 200).to_string();
            if on {
                std::fs::create_dir_all(flag.parent()?).ok()?;
                std::fs::write(&flag, format!("{} {reason}\n", self.clock.stamp)).ok()?;
            } else {
                match std::fs::remove_file(&flag) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
            self.log(
                &self.root,
                "panic",
                vec![("on", Json::Bool(on)), ("reason", s(&reason))],
            );
        }
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("panic", Json::Bool(flag.exists())),
        ]))
    }
}

/// Python `steward_jobs.validate_url` NP-6 iletisi.
const REMOTE_HTTP_ERROR: &str =
    "uzak servis https:// olmalı (http yalnız loopback ya da özel ağ IP'si)";

/// `steward_jobs._local_host`, [`plain_url`]in kabul ettiği hostlar için (IPv6 oraya giremez); tam eşi
/// `cops_steward_core::jobs2::local_host` (bağlanılamaz: Cargo.toml notu).
fn local_http_host(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|a| a.is_loopback() || a.is_private())
}

/// `validate_url` (`urlsplit` eşi) YALNIZ düz biçim için: `http(s)://host[:port][/yol]`, host `[A-Za-z0-9.-]+`, yol
/// `[A-Za-z0-9._~%/+-]*`. Kullanıcı bilgisi/sorgu/parça/IPv6/boşluk/şema hatası gibi her kalıp dışı girdi `None` (Python karar verir).
fn plain_url(url: &str) -> Option<String> {
    let u = pycompat::strip(url);
    let (scheme, rest) = u.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    let (netloc, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    let (host, port) = match netloc.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (netloc, None),
    };
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }
    if let Some(p) = port {
        if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    if !path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._~%/+-".contains(&b))
    {
        return None;
    }
    Some(format!(
        "{}://{}{}",
        scheme.to_ascii_lowercase(),
        netloc,
        path.trim_end_matches('/')
    ))
}

/// `os.path.abspath(os.path.expanduser(p))` YALNIZ mutlak sonuç için (`~`/`~/` = `HOME`, sonra sözcüksel `normpath`).
/// Göreli sonuç (çalışma dizinine bağlı), `~kullanıcı`, `HOME` yok ve tam iki `/` ile başlayan yol `None` (Python'a).
fn abs_token(p: &str) -> Option<String> {
    let expanded = if let Some(rest) = p.strip_prefix('~') {
        if !(rest.is_empty() || rest.starts_with('/')) {
            return None;
        }
        let home = std::env::var("HOME").ok()?;
        let joined = format!("{}{}", home.trim_end_matches('/'), rest);
        if joined.is_empty() {
            "/".to_string()
        } else {
            joined
        }
    } else {
        p.to_string()
    };
    if !expanded.starts_with('/') || (expanded.starts_with("//") && !expanded.starts_with("///")) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for c in expanded.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    Some(format!("/{}", parts.join("/")))
}

/// `reviewer_ids()`: ayarda `stewards.<sid>.role` (kırpılmış) `reviewer` olan geçerli özel kimlikler.
pub fn reviewer_ids(
    settings: &cops_state::settings::Settings,
) -> std::collections::BTreeSet<String> {
    settings
        .get("stewards")
        .and_then(Json::as_object)
        .map(|m| {
            m.iter()
                .filter(|(k, v)| {
                    valid_custom_id(k)
                        && v.as_object()
                            .and_then(|b| b.get("role"))
                            .and_then(Json::as_str)
                            .is_some_and(|r| pycompat::strip(r) == "reviewer")
                })
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// `discover_steward_ids()`: `default` + `steward/stewards/` altındaki `[a-z]+` adlı DİZİNLER (sıralı).
pub fn discover_ids(steward_dir: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(steward_dir.join("stewards"))
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str().map(String::from))
                .filter(|e| {
                    e != "default"
                        && !e.is_empty()
                        && e.bytes().all(|b| b.is_ascii_lowercase())
                        && steward_dir.join("stewards").join(e).is_dir()
                })
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids.insert(0, "default".into());
    ids
}

/// `os.path.expanduser`: `~`/`~/..` için `HOME`; `HOME` yoksa ya da `~kullanıcı` ise `None` (Python parola veritabanına bakar).
pub(crate) fn expanduser(path: &str) -> Option<String> {
    expanduser_with(path, std::env::var("HOME").ok())
}

fn expanduser_with(path: &str, home: Option<String>) -> Option<String> {
    if !path.starts_with('~') {
        return Some(path.to_string());
    }
    let i = path[1..].find('/').map_or(path.len(), |k| k + 1);
    if i != 1 {
        return None;
    }
    let home = home?;
    let joined = format!("{}{}", home.trim_end_matches('/'), &path[i..]);
    Some(if joined.is_empty() {
        "/".into()
    } else {
        joined
    })
}

/// `load_projects` + `dataclasses.asdict(Project)`: bilinmeyen alanlar düşer, eksikler varsayılan olur, `phase`/`host`/`only_task`
/// düzelir; anahtar sırası veri sınıfınınki. `None` = Python'un farklı yazabileceği tür (dize olmayan faz/host gibi).
pub fn normalize_project(name: &str, rec: &Map) -> Option<Map> {
    const PHASES: [&str; 5] = ["idea", "planning", "planned", "paused", "done"];
    let mut out = Map::new();
    let get = |k: &str, d: Json| rec.get(k).cloned().unwrap_or(d);
    out.insert("name".into(), s(name));
    let phase = match rec.get("phase") {
        None => s("planned"),
        Some(Json::Str(p)) if PHASES.contains(&p.as_str()) => Json::Str(p.clone()),
        Some(Json::Str(_)) | Some(Json::Null) | Some(Json::Bool(_)) | Some(Json::Int(_)) => {
            s("planned")
        }
        Some(_) => return None,
    };
    out.insert("phase".into(), phase);
    out.insert("kind".into(), get("kind", s("")));
    out.insert("goal".into(), get("goal", s("")));
    out.insert("priority".into(), get("priority", Json::Int(3)));
    out.insert(
        "cadence_minutes".into(),
        get("cadence_minutes", Json::Int(240)),
    );
    out.insert("notes".into(), get("notes", s("")));
    out.insert("model".into(), get("model", s("")));
    out.insert("effort".into(), get("effort", s("")));
    out.insert("last_visit".into(), get("last_visit", Json::Float(0.0)));
    out.insert("last_directive".into(), get("last_directive", s("")));
    out.insert("visits".into(), get("visits", Json::Int(0)));
    out.insert("created_at".into(), get("created_at", Json::Float(0.0)));
    out.insert("updated_at".into(), get("updated_at", Json::Float(0.0)));
    let host = match rec.get("host") {
        None | Some(Json::Null) => String::new(),
        Some(Json::Str(h)) => pycompat::strip(h).to_string(),
        Some(_) => return None,
    };
    out.insert("host".into(), s(if host == "local" { "" } else { &host }));
    out.insert("review_where".into(), get("review_where", s("")));
    out.insert("local_path".into(), get("local_path", s("")));
    let only = match rec.get("only_task") {
        None => false,
        Some(Json::Bool(b)) => *b,
        Some(Json::Int(n)) => *n == 1,
        Some(Json::Str(t)) => matches!(
            pycompat::lower(pycompat::strip(t)).as_str(),
            "on" | "true" | "1"
        ),
        Some(_) => false,
    };
    out.insert("only_task".into(), Json::Bool(only));
    Some(out)
}

#[cfg(test)]
mod where_tests {
    use super::expanduser_with;

    #[test]
    fn expanduser_matches_python() {
        let h = || Some("/home/u/".to_string());
        assert_eq!(expanduser_with("/a/b", h()).as_deref(), Some("/a/b"));
        assert_eq!(expanduser_with("rel", h()).as_deref(), Some("rel"));
        assert_eq!(expanduser_with("~", h()).as_deref(), Some("/home/u"));
        assert_eq!(expanduser_with("~/r/", h()).as_deref(), Some("/home/u/r/"));
        assert_eq!(expanduser_with("~", Some("/".into())).as_deref(), Some("/"));
        assert_eq!(
            expanduser_with("~", Some(String::new())).as_deref(),
            Some("/")
        );
        assert_eq!(expanduser_with("~x/r", h()), None);
        assert_eq!(expanduser_with("~/r", None), None);
    }
}
