//! Uzak host sağlığı ve disk bekçisi (C8a): `py/claudeops/commands/web_steward.py`nin host devre kesicisi (`_HOST_HEALTH`,
//! `_backing_off`, `_clear_backoff`, `_remote_tick_done`), tick anlık görüntüsü (`_RemoteTick`, `_remote_snapshot`, `_host_fresh`),
//! bayat host yoklaması (`_probe_stale_hosts`), kullanılabilirlik (`_with_availability`), taşıma hatası eşlemesi
//! (`_is_transport_error`, `_remote_post`) ve disk bekçisinin (`disk_watch`, `_disk_notify`, `disk_top_dirs`) SAF karar kısımları.
//!
//! TASARIM: durum tipleri (`HostHealth`, `DiskWatch`, `RemoteTick`) Python modül durumunun eşidir; `now`/`day`/zaman AÇIK parametredir.
//! Poller önbelleği / yoklama / `time.time()` ucu `RemoteIo` ile verilir (çağıran gerçek `_remote`i sarar; çağrı SIRASI Python ile aynı:
//! `status` -> `time`). `_remote_post` ve `disk_watch` İKİ AŞAMALIDIR: ilk aşama (`remote_post_gate`/`DiskWatch::decide`) ne
//! yapılacağını söyler, çağıran G/Ç'yi (`_remote.post`, `subprocess`/`shutil`, `diag_log`, `notify_phone`, `threading.Thread`) yapar,
//! sonucu ikinci aşamaya (`remote_post_finish`, `disk_notify_body`) verir.
//!
//! Çağıranda kalan G/Ç: `_remote.status/probe/post` (ağ/önbellek), `time.time`/`time.strftime`, `sw.log_event` (`remote_unreachable`,
//! `remote_probe_recovered`; `_tick_once`taki `_RECOVERED_DOWN` boşaltma + `via="probe"` olayı), `diag_log`, `shutil.disk_usage`,
//! `subprocess.run(du)`, `notify_phone`, `threading.Thread`, `_HEALTH_LOCK`. `_fresh_hosts` (küme yinelemesi: sıra tanımsız) ve
//! `rt=None` yolu çağıranda kalır.

use crate::pyc;
use crate::types::{Config, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

// ── sabitler ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// py: web_steward.REMOTE_STALE_SECONDS
pub const REMOTE_STALE_SECONDS: f64 = 60.0;
/// py: web_steward.REMOTE_READ_BUDGET_SECONDS
pub const REMOTE_READ_BUDGET_SECONDS: f64 = 10.0;
/// py: web_steward.MAX_REMOTE_CARDS_PER_TICK
pub const MAX_REMOTE_CARDS_PER_TICK: i64 = 1;
/// py: web_steward.REMOTE_CARD_BUDGET_SECONDS
pub const REMOTE_CARD_BUDGET_SECONDS: f64 = 10.0;
/// py: web_steward.READY_REMOTE_TIMEOUT_SECONDS
pub const READY_REMOTE_TIMEOUT_SECONDS: f64 = 3.0;
/// py: web_steward.REMOTE_DESTRUCTIVE_KINDS
pub const REMOTE_DESTRUCTIVE_KINDS: [&str; 3] = ["stop", "respawn", "restart"];
/// py: web_steward.MAX_DESTRUCTIVE_PER_HOST
pub const MAX_DESTRUCTIVE_PER_HOST: i64 = 1;
/// py: web_steward.REMOTE_STOP_TIMEOUT_SECONDS
pub const REMOTE_STOP_TIMEOUT_SECONDS: f64 = 60.0;
/// py: web_steward.REMOTE_INPUT_TIMEOUT_SECONDS
pub const REMOTE_INPUT_TIMEOUT_SECONDS: f64 = 60.0;
/// py: web_steward.REMOTE_HANDOVER_TIMEOUT_SECONDS
pub const REMOTE_HANDOVER_TIMEOUT_SECONDS: f64 = 60.0;
/// py: web_steward.REMOTE_START_TIMEOUT_SECONDS
pub const REMOTE_START_TIMEOUT_SECONDS: f64 = 120.0;
/// py: web_steward.REMOTE_READY_UNKNOWN_POLLS
pub const REMOTE_READY_UNKNOWN_POLLS: i64 = 3;
/// py: web_steward.REMOTE_READY_POLL_SECONDS
pub const REMOTE_READY_POLL_SECONDS: f64 = 2.0;
/// py: web_steward.REMOTE_BORN_TOLERANCE_SECONDS
pub const REMOTE_BORN_TOLERANCE_SECONDS: f64 = 5.0;
/// py: web_steward.REMOTE_BACKOFF_TICKS
pub const REMOTE_BACKOFF_TICKS: i64 = 3;
/// py: web_steward.REMOTE_BACKOFF_SECONDS
pub const REMOTE_BACKOFF_SECONDS: f64 = 600.0;
/// py: web_steward.REMOTE_DENIED_DEDUP_SECONDS
pub const REMOTE_DENIED_DEDUP_SECONDS: f64 = 3600.0;
/// py: web_steward.REMOTE_PROBES_PER_TICK
pub const REMOTE_PROBES_PER_TICK: i64 = 2;
/// py: web_steward.DISK_WARN_PCT
pub const DISK_WARN_PCT: f64 = 95.0;
/// Eşik çevresinde salınan doluluk aynı gün yeniden uyarmasın: bayrak ancak bu kadar puan altına inince sıfırlanır.
///
/// py: web_steward.DISK_REARM_PCT
pub const DISK_REARM_PCT: f64 = 2.0;
/// `notify_phone(body, title="claudeops disk")`.
pub const DISK_NOTIFY_TITLE: &str = "claudeops disk";

/// Python'un istisna fırlattığı durum (bozuk `last_ok_at` tipi: `ValueError`/`TypeError`/`AttributeError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PyError;

// ── tazelik ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `_host_fresh(st, now)`: `st` poller önbelleği kaydı (`None`/boş/`ok` yanlış = taze değil); `last_ok_at` Python `float(x or 0.0)`
/// (bozuk tipte `ValueError`/`TypeError` = `Err`; boş olmayan sözlük OLMAYAN `st` = `AttributeError` = `Err`).
///
/// py: web_steward._host_fresh
pub fn host_fresh(st: Option<&Value>, now: f64) -> Result<bool, PyError> {
    let Some(st) = st else { return Ok(false) };
    if !pyc::truthy(st) {
        return Ok(false);
    }
    let o = st.as_object().ok_or(PyError)?;
    if !o.get("ok").is_some_and(pyc::truthy) {
        return Ok(false);
    }
    let last = match o.get("last_ok_at") {
        Some(v) if pyc::truthy(v) => pyc::to_float(v).ok_or(PyError)?,
        _ => 0.0,
    };
    Ok(last != 0.0 && now - last <= REMOTE_STALE_SECONDS)
}

// ── devre kesici durumu ──────────────────────────────────────────────────────────────────────────────────────────────

/// `_HOST_HEALTH[host]`: ardışık hatalı tick sayısı, geri çekilme bitişi (epoch), son bildirilen `down`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HostEntry {
    pub streak: i64,
    pub until: f64,
    pub down: bool,
}

/// `remote_unreachable` olayına yol açan durum değişimi (`_remote_tick_done` çıktısı, `sorted` host sırasında).
#[derive(Debug, Clone, PartialEq)]
pub struct HostChange {
    pub host: String,
    /// `"down"` | `"up"`.
    pub state: &'static str,
    /// `down` için `hh["streak"]`, `up` için 0.
    pub streak: i64,
}

impl HostChange {
    /// `sw.log_event("remote_unreachable", paths=<çağıran>, host=h, state=state, **extra)` alanları (`paths` hariç);
    /// `extra` yalnız `down`da `{backoff_seconds, ticks}`.
    pub fn event_fields(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("host".into(), json!(self.host));
        m.insert("state".into(), json!(self.state));
        if self.state == "down" {
            m.insert("backoff_seconds".into(), json!(REMOTE_BACKOFF_SECONDS));
            m.insert("ticks".into(), json!(self.streak));
        }
        m
    }
}

/// `_HOST_HEALTH` (süreç içi, host başına; `_HEALTH_LOCK` çağıranda).
///
/// py: web_steward._HOST_HEALTH
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HostHealth {
    pub map: IndexMap<String, HostEntry>,
}

impl HostHealth {
    pub fn new() -> Self {
        Self::default()
    }

    /// `_backing_off(host, now)`: `float(entry.get("until") or 0.0) > now`.
    ///
    /// py: web_steward._backing_off
    pub fn backing_off(&self, host: &str, now: f64) -> bool {
        self.map.get(host).map_or(0.0, |e| e.until) > now
    }

    /// `_clear_backoff(host)`: yoklama host'u taze buldu; sayaç/geri çekilme/`down` sıfırlanır. Kayıt yoksa dokunmaz (False). Dönüş:
    /// önceden `down` muydu.
    ///
    /// py: web_steward._clear_backoff
    pub fn clear_backoff(&mut self, host: &str) -> bool {
        let Some(e) = self.map.get_mut(host) else { return false };
        let was_down = e.down;
        *e = HostEntry { streak: 0, until: 0.0, down: false };
        was_down
    }

    /// `_remote_tick_done(rt, paths)`: `failed`/`succeeded`/`read_ok` (okuması temiz dönen host'lar; yalnız sayacı sıfırlar)
    /// kümelerinin birleşimi `sorted` sırada; `failed` öteki kümelere karşı kazanır. `down`a geçişte (streak >= `REMOTE_BACKOFF_TICKS`, `until = now + REMOTE_BACKOFF_SECONDS` HER hatalı
    /// tick'te yenilenir) ve `up`a dönüşte değişim döner (olayı çağıran yazar).
    ///
    /// py: web_steward._remote_tick_done
    pub fn tick_done(
        &mut self,
        failed: &BTreeSet<String>,
        succeeded: &BTreeSet<String>,
        read_ok: &BTreeSet<String>,
        now: f64,
    ) -> Vec<HostChange> {
        let mut changes = Vec::new();
        for h in failed.iter().chain(succeeded).chain(read_ok).collect::<BTreeSet<_>>() {
            let hh = self.map.entry(h.clone()).or_default();
            if failed.contains(h) {
                hh.streak += 1;
                if hh.streak >= REMOTE_BACKOFF_TICKS {
                    hh.until = now + REMOTE_BACKOFF_SECONDS;
                    if !hh.down {
                        hh.down = true;
                        changes.push(HostChange { host: h.clone(), state: "down", streak: hh.streak });
                    }
                }
            } else {
                hh.streak = 0;
                hh.until = 0.0;
                if hh.down {
                    hh.down = false;
                    changes.push(HostChange { host: h.clone(), state: "up", streak: 0 });
                }
            }
        }
        changes
    }
}

// ── tick anlık görüntüsü ─────────────────────────────────────────────────────────────────────────────────────────────

/// Çağıranın verdiği uzak G/Ç ucu (`_remote` + `time.time`). Çağrı sırası Python ile aynıdır.
pub trait RemoteIo {
    /// `_remote.status(host)`: poller önbelleği kaydı (`last_ok_at` eklenmiş) ya da yok.
    fn status(&mut self, host: &str) -> Option<Value>;
    /// `_remote.probe(host)`: `Some(true|false)` yoklama sonucu; `None` = atlandı. Python'da istisna fırlatan yoklama de `None`
    /// verilir (Python `except Exception: ok = None`).
    fn probe(&mut self, host: &str) -> Option<bool>;
    /// `time.time()`.
    fn time(&mut self) -> f64;
}

/// `_RemoteTick`: bir tick'in uzak host durumu.
///
/// py: web_steward._RemoteTick
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteTick {
    pub now: f64,
    /// Poller önbelleği kayıtları (`None` = kayıt yok).
    pub statuses: BTreeMap<String, Option<Value>>,
    pub fresh: BTreeSet<String>,
    pub failed: BTreeSet<String>,
    pub succeeded: BTreeSet<String>,
    /// Okuması temiz dönen host'lar (yalnız geri çekilme sayacını sıfırlar).
    pub read_ok: BTreeSet<String>,
    pub destructive: IndexMap<String, i64>,
    pub started: BTreeSet<(String, String)>,
}

impl RemoteTick {
    pub fn new(now: f64) -> Self {
        RemoteTick {
            now,
            statuses: BTreeMap::new(),
            fresh: BTreeSet::new(),
            failed: BTreeSet::new(),
            succeeded: BTreeSet::new(),
            read_ok: BTreeSet::new(),
            destructive: IndexMap::new(),
            started: BTreeSet::new(),
        }
    }

    /// `_remote_snapshot(hosts, now)`: boş host atılır, tekilleşir, sıralı sırada `status` çağrılır; taze = `_host_fresh && !_backing_off`.
    /// `host_fresh` hatası (bozuk `last_ok_at`) Python'daki gibi dışarı çıkar.
    ///
    /// py: web_steward._remote_snapshot
    pub fn snapshot<'a>(
        hosts: impl IntoIterator<Item = &'a str>,
        now: f64,
        io: &mut dyn RemoteIo,
        health: &HostHealth,
    ) -> Result<RemoteTick, PyError> {
        let names: BTreeSet<&str> = hosts.into_iter().filter(|h| !h.is_empty()).collect();
        let mut rt = RemoteTick::new(now);
        for h in names {
            let st = io.status(h);
            rt.statuses.insert(h.to_string(), st);
        }
        for (h, st) in &rt.statuses {
            if host_fresh(st.as_ref(), now)? && !health.backing_off(h, now) {
                rt.fresh.insert(h.clone());
            }
        }
        Ok(rt)
    }

    /// `rt.blocked(host)`: bu tick'te host'a taşıma hatası alınmışsa devre kesik.
    ///
    /// py: web_steward._RemoteTick.blocked
    pub fn blocked(&self, host: &str) -> bool {
        self.failed.contains(host)
    }

    /// `rt.refresh(host)`: önbellekten yenile (`io.status` sonra `io.time`), görüntü ve taze kümesi güncellenir.
    ///
    /// py: web_steward._RemoteTick.refresh
    pub fn refresh(&mut self, host: &str, io: &mut dyn RemoteIo, health: &HostHealth) -> Result<(), PyError> {
        let st = io.status(host);
        self.statuses.insert(host.to_string(), st.clone());
        let t = io.time();
        let ok = host_fresh(st.as_ref(), t)? && !health.backing_off(host, t);
        if ok {
            self.fresh.insert(host.to_string());
        } else {
            self.fresh.remove(host);
        }
        Ok(())
    }
}

/// `_probe_stale_hosts(rt)`: adaylar `sorted(statuses - fresh)`; en çok `REMOTE_PROBES_PER_TICK` yoklama (atlanan `None` bütçe
/// yemez). Toparlanan (yoklama doğru) host: listeye eklenir, `clear_backoff` önceden `down` ise `recovered_down`a girer (olayı çağıran
/// yazar), sonra `refresh`. Yoklama başarısızsa (`false`) yalnız bütçe yenir. `refresh` hatası dışarı çıkar (Python'da `try` dışı).
///
/// py: web_steward._probe_stale_hosts, web_steward._RECOVERED_DOWN
pub fn probe_stale_hosts(
    rt: &mut RemoteTick,
    health: &mut HostHealth,
    recovered_down: &mut BTreeSet<String>,
    io: &mut dyn RemoteIo,
) -> Result<Vec<String>, PyError> {
    let mut recovered = Vec::new();
    let mut tried = 0;
    let candidates: Vec<String> = rt.statuses.keys().filter(|h| !rt.fresh.contains(*h)).cloned().collect();
    for h in candidates {
        if tried >= REMOTE_PROBES_PER_TICK {
            break;
        }
        let Some(ok) = io.probe(&h) else { continue };
        tried += 1;
        if ok {
            recovered.push(h.clone());
            if health.clear_backoff(&h) {
                recovered_down.insert(h.clone());
            }
            rt.refresh(&h, io, health)?;
        }
    }
    Ok(recovered)
}

// ── kullanılabilirlik ────────────────────────────────────────────────────────────────────────────────────────────────

/// `_with_availability(world, cfg, now, rt)` (`rt` verilmiş yol): `unavailable` = host'u taze olmayan uzak projeler; `observe`
/// DIŞI kipte `remote_actions` kapalıysa TÜM uzak projeler. Uzak proje yoksa `world` aynen (mevcut `unavailable` dahil) döner;
/// aksi halde `unavailable` ÜZERİNE YAZILIR (birleşim değil). `fresh` = `rt.fresh`.
///
/// py: web_steward._with_availability
pub fn with_availability(world: &World, cfg: &Config, fresh: &BTreeSet<String>) -> World {
    if world.hosts.is_empty() {
        return world.clone();
    }
    let mut down: BTreeSet<String> =
        world.hosts.iter().filter(|(_, h)| !fresh.contains(*h)).map(|(p, _)| p.clone()).collect();
    if cfg.mode != "observe" && !cfg.remote_actions {
        down.extend(world.hosts.keys().cloned());
    }
    let mut w = world.clone();
    w.unavailable = down;
    w
}

// ── taşıma hatası + uzak gönderim eşlemesi ───────────────────────────────────────────────────────────────────────────

/// `_is_transport_error(host, parsed, status)`: 502/503/504 ya da (`status` 0/200, `parsed` sözlük, `ok is False`, `error` metni
/// `"<host> unreachable:"` ile başlar). 404 ve uygulama düzeyi ret taşıma hatası DEĞİL.
///
/// py: web_steward._is_transport_error
pub fn is_transport_error(host: &str, parsed: &Value, status: i64) -> bool {
    if matches!(status, 502..=504) {
        return true;
    }
    if !matches!(status, 0 | 200) {
        return false;
    }
    let Some(o) = parsed.as_object() else { return false };
    if o.get("ok") != Some(&Value::Bool(false)) {
        return false;
    }
    // `str(parsed.get("error") or "")`: metin dışı değerin `str`si hiçbir zaman "<host> unreachable:" ile başlayamaz
    o.get("error").and_then(Value::as_str).is_some_and(|e| e.starts_with(&format!("{host} unreachable:")))
}

/// `_remote_post` birinci aşama sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum PostGate {
    /// Gövdede `host` anahtarı var: Python `ValueError("remote action body must not carry 'host'")` fırlatır.
    BodyHasHost,
    /// Devre kesik (`rt.blocked(host)`): istek ATILMAZ, bu sözlük döner.
    HostDown(Value),
    /// İsteği gönder (`_remote.post(path, host, dict(body), timeout=timeout)`).
    Send,
}

/// `_remote_post`un gönderim öncesi kapıları (sıra: gövdede host -> devre kesici).
///
/// py: web_steward._remote_post
pub fn remote_post_gate(host: &str, body_has_host: bool, rt: Option<&RemoteTick>) -> PostGate {
    if body_has_host {
        return PostGate::BodyHasHost;
    }
    if rt.is_some_and(|r| r.blocked(host)) {
        return PostGate::HostDown(json!({"ok": false, "error": "host_down", "host": host}));
    }
    PostGate::Send
}

/// `_remote.post` sonucu: yanıt `(parsed, status)` ya da istisna. `repr` = Python `repr(e)` (ör. `RuntimeError('boom')`; çağıran kurar).
#[derive(Debug, Clone, Copy)]
pub enum PostIo<'a> {
    Reply { parsed: &'a Value, status: i64 },
    Raised { repr: &'a str },
}

/// `diag_log("remote_transport_error", host=, path=, status=, error=)` alanları.
#[derive(Debug, Clone, PartialEq)]
pub struct TransportDiag {
    pub host: String,
    pub path: String,
    pub status: i64,
    /// `str(...)[:200]` (kod noktası).
    pub error: String,
}

/// `remote_post_finish` çıktısı.
#[derive(Debug, Clone, PartialEq)]
pub struct PostResult {
    pub out: Value,
    pub diag: Option<TransportDiag>,
}

/// `_remote_post` ikinci aşama: istisna `{ok: false, error: "<host> unreachable: <repr>"}`/durum 0; taşıma hatasında `diag` +
/// `rt.failed`, değilse `rt.succeeded` (`rt` varsa); 404 -> `remote_not_found`; sözlük olmayan yanıt `bad response from <host>`;
/// taşıma hatasında `ok=False, code=host_down, host` eklenir.
///
/// py: web_steward._remote_post
pub fn remote_post_finish(host: &str, path: &str, io: PostIo<'_>, rt: Option<&mut RemoteTick>) -> PostResult {
    let (parsed, status): (Value, i64) = match io {
        PostIo::Reply { parsed, status } => (parsed.clone(), status),
        PostIo::Raised { repr } => (json!({"ok": false, "error": format!("{host} unreachable: {repr}")}), 0),
    };
    let transport = is_transport_error(host, &parsed, status);
    let mut diag = None;
    if transport {
        let err = match &parsed {
            Value::Object(o) => o.get("error").map_or_else(|| "None".to_string(), pyc::str_of),
            other => pyc::str_of(other),
        };
        diag = Some(TransportDiag {
            host: host.to_string(),
            path: path.to_string(),
            status,
            error: pyc::head(&err, 200).to_string(),
        });
    }
    if let Some(rt) = rt {
        let set = if transport { &mut rt.failed } else { &mut rt.succeeded };
        set.insert(host.to_string());
    }
    if status == 404 {
        let out = json!({"ok": false, "error": format!("remote endpoint not found on {host}: {path}"),
                         "code": "remote_not_found", "host": host});
        return PostResult { out, diag };
    }
    let mut out = match &parsed {
        Value::Object(o) => o.clone(),
        _ => {
            let mut m = Map::new();
            m.insert("ok".into(), json!(false));
            m.insert("error".into(), json!(format!("bad response from {host}")));
            m
        }
    };
    if transport {
        out.insert("ok".into(), json!(false));
        out.insert("code".into(), json!("host_down"));
        out.insert("host".into(), json!(host));
    }
    PostResult { out: Value::Object(out), diag }
}

// ── disk bekçisi ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// `disk_watch`un `diag_log("disk_full_warning", ...)` alanları ve telefon bildirimi başlığı metni.
#[derive(Debug, Clone, PartialEq)]
pub struct DiskWarning {
    /// `round(pct, 1)`.
    pub pct: f64,
    /// `round(free / 2**30, 1)`.
    pub free_gb: f64,
    /// `Yerel disk %{pct:.0f} dolu ({free_gb:.0f} GB boş). Silme yapılmadı.`
    pub head: String,
}

/// `disk_watch` dönüş sözlüğü `{pct, free_gb, warned}`.
#[derive(Debug, Clone, PartialEq)]
pub struct DiskReading {
    pub pct: f64,
    pub free_gb: f64,
    pub warned: bool,
}

/// `_DISK_WATCH`: son gün ve o gün bildirim yapıldı mı.
///
/// py: web_steward._DISK_WATCH
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiskWatch {
    pub day: String,
    pub notified: bool,
}

impl DiskWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// `disk_watch` karar kısmı: `pct = 100*used/(used+free)` (`df` gibi: root'a ayrılan bloklar sayılmaz; toplam 0 -> 0); gün
    /// değişir ya da doluluk eşiğin `DISK_REARM_PCT` altına inerse bayrak sıfırlanır;
    /// `pct >= threshold` ve bayrak kapalıysa uyarı (bayrak açılır). Uyarı varsa çağıran `diag_log("disk_full_warning", path=,
    /// pct=, free_gb=)` yazar ve (iş parçacığında) `disk_notify_body(head, du_sonucu)` ile `notify_phone(..., DISK_NOTIFY_TITLE)` yollar.
    ///
    /// py: web_steward.disk_watch
    pub fn decide(&mut self, used: i64, free: i64, day: &str, threshold: f64) -> (DiskReading, Option<DiskWarning>) {
        let usable = used + free;
        let pct = if usable != 0 { 100.0 * used as f64 / usable as f64 } else { 0.0 };
        let free_gb = free as f64 / 1_073_741_824.0;
        if self.day != day || pct < threshold - DISK_REARM_PCT {
            self.day = day.to_string();
            self.notified = false;
        }
        let mut warning = None;
        if pct >= threshold && !self.notified {
            self.notified = true;
            warning = Some(DiskWarning {
                pct: pyc::round_to(pct, 1),
                free_gb: pyc::round_to(free_gb, 1),
                head: format!("Yerel disk %{pct:.0} dolu ({free_gb:.0} GB boş). Silme yapılmadı."),
            });
        }
        let warned = warning.is_some();
        (DiskReading { pct, free_gb, warned }, warning)
    }
}

/// `_disk_notify` gövdesi: `head` + her (bayt, yol) için `\n{b / 2**30:.1f} GB {p}` (`du` hatası/boş = yalnız `head`).
///
/// py: web_steward._disk_notify
pub fn disk_notify_body(head: &str, top: &[(i64, String)]) -> String {
    let mut s = head.to_string();
    for (b, p) in top {
        s.push_str(&format!("\n{:.1} GB {p}", *b as f64 / 1_073_741_824.0));
    }
    s
}

/// `disk_top_dirs`in baktığı kökler (sıralı): `/tmp/claude-<uid>` + `<home>/{.claude,work,Downloads,backups,Android}`.
///
/// py: web_steward.disk_top_dirs
pub fn disk_roots(home: &str, uid: u32) -> Vec<String> {
    let mut v = vec![format!("/tmp/claude-{uid}")];
    for d in [".claude", "work", "Downloads", "backups", "Android"] {
        v.push(format!("{home}/{d}"));
    }
    v
}

/// `disk_top_dirs` ayrıştırma hatası.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DuError {
    /// `kb.isdigit()` doğru ama `int(kb)` `ValueError` (üst simge rakam `²`, daire içi rakam vb.): Python işlevi fırlatır
    /// (`_disk_notify` bunu yutar: `top = []`).
    NotDecimal,
    /// `int(kb) * 1024` i64'e sığmaz (Python sınırsız tamsayı; gerçek `du` çıktısında olamaz). Parite DIŞI.
    Overflow,
}

/// `disk_top_dirs` saf kısmı: kök başına `du -xk --max-depth=1` çıktısı (`None` = `du` başarısız/zaman aşımı: kök atlanır).
/// Satır `\t` ile bölünür; `kb.isdigit()` ve yol boş değil ve `!= root` ise (bayt = `int(kb)*1024`, yol) toplanır; sonuç
/// (bayt, yol) çiftinin azalan sırası, ilk `n`.
///
/// py: web_steward.disk_top_dirs
pub fn disk_top_dirs(outputs: &[(String, Option<String>)], n: usize) -> Result<Vec<(i64, String)>, DuError> {
    let mut out: Vec<(i64, String)> = Vec::new();
    for (root, stdout) in outputs {
        let Some(stdout) = stdout else { continue };
        for ln in pyc::splitlines(stdout) {
            let (kb, path) = ln.split_once('\t').unwrap_or((ln, ""));
            if pyc::str_is_digit(kb) && !path.is_empty() && path != root {
                let mut v: i64 = 0;
                for c in kb.chars() {
                    if !pyc::is_decimal(c) {
                        return Err(DuError::NotDecimal);
                    }
                    v = v
                        .checked_mul(10)
                        .and_then(|x| x.checked_add(pyc::decimal_value(c)))
                        .ok_or(DuError::Overflow)?;
                }
                out.push((v.checked_mul(1024).ok_or(DuError::Overflow)?, path.to_string()));
            }
        }
    }
    out.sort_by(|a, b| b.cmp(a));
    out.truncate(n);
    Ok(out)
}
