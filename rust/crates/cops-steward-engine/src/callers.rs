//! C8 B5 (`docs/rs-stew.md`): kütüphane işlevlerinin ÇAĞIRANDAN beklediği girdilerin GERÇEK uygulamaları. Bugüne dek bunlar
//! yalnız testlerde sahte kapanıştı; copsdev bağlarken burada hazır bulur. Anahtar KAPALI, rota/tick bağı YOK; hiçbir şey yazmaz
//! (yalnız [`append_qa_with`] `SORU-CEVAP.md`ye satır ekler, o da `qalog` işidir).
//!
//! | girdi | Python | Rust |
//! |---|---|---|
//! | `ideaexport::ExportCtx::cwd_of` / `persist`/`qa_in`/`cardjob`/`directive_in` `cwd_of` | `_cwd_resolver()` | [`CwdResolver`] |
//! | tek proje klasörü (`_project_cwd`) | `web_steward._project_cwd` | [`project_cwd_real`] (`cops-ep-steward::projdir`, çoğaltma YOK) |
//! | `ExportCtx::observe` | `steward_config(sid).mode == "observe"` | [`observe_of`] / [`observe_of_sid`] |
//! | `ExportCtx::stamp` | `time.strftime("%Y-%m-%d")` | [`local_stamp`] |
//! | `now` (`append_qa`, ...) | `time.time()` | [`real_now`] / [`Clock`] |
//!
//! Tek yazım yolu denetimi (`StoreWriter`) `tests/callers_parity.rs` + `docs/rs-stew.md` B5: burada kod yok.
//!
//! Bilinçli farklar (hepsi "Python'un yapacağı şeyi Rust yapamıyor" yönünde, sonuç ASLA uydurulmaz):
//! * `_cwd_resolver` / `_project_cwd` dize OLMAYAN doğru değerli instance `cwd`'yi Python AYNEN döndürür (tip hatası zinciri);
//!   burada `None` (= çağıran Python'a bırakır / "" sayar). [`CwdResolver::resolve`] bunu `""` yapar: yerel klasör YOK = hiçbir
//!   yere yazılmaz (kapalı düşer).
//! * `time.localtime(now)` Python'da bazı değerlerde istisna verir (aşırı yıl, NaN); burada `None`.
//! * `_ownership_index()` istisna verirse (bozuk `projects.json`) Python `hosts = {}` kullanır (uzak projeyi yerel sanabilir);
//!   BİREBİR aynısı yapılır. Bozuk `settings.json` ise Python'da istisna değil VARSAYILAN ayardır: aynısı (uzak host'lar yine bulunur).
//! * Fikir aktarımında `observe` YALNIZ uzak projeleri kuru koşuya çevirir (Python `http_idea_export` yerel klasöre
//!   `observe+brain`de de yazar); bu davranış `ideaexport.rs`te Python'dan aynen taşındı.
use crate::reader::Reader;
use cops_state::instances::Instances;
use cops_state::roster::Roster;
use cops_state::settings::Settings;
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::types::Config;
use std::collections::{HashMap, HashSet};
use std::path::Path;

// ---- (1) proje klasörü çözücüleri --------------------------------------------------------------------------------------------

/// `web_steward._project_cwd(name)`: tek proje için (uzak ad `""`, fleet, instance, canlı tarama). Mantık
/// `cops-ep-steward::projdir::project_cwd`te (Python gerçek işleviyle parite); burada yalnız GERÇEK fleet (`roster.tsv` +
/// `models.tsv`) ve GERÇEK canlı tarama (`cops-procscan`) bağlanır. `None` = bilgi alınamadı / Python'a bırakılan durum.
pub fn project_cwd_real(
    docs: &StateDocs,
    name: &str,
    scan: &cops_procscan::Config,
) -> Option<String> {
    cops_ep_steward::projdir::project_cwd(
        docs,
        name,
        cops_ep_steward::projdir::live_fleet(docs),
        cops_ep_steward::projdir::live_scan(scan),
    )
}

/// `web_steward._cwd_resolver()`: filo anlık görüntüsü BİR kez alınır (160 projede her ad için tarama/yeniden okuma yok), sonra
/// ad -> yerel klasör. Sıra: uzak proje (`_ownership_index().hosts`) `""` > fleet `cwd` (`roster.tsv`, `normpath`) > instance
/// `cwd` > `""`. Canlı süreç taraması YOK (Python gibi: çalışan projeler kart yenilemeden zaten dışlanır).
#[derive(Debug, Clone, Default)]
pub struct CwdResolver {
    /// fleet: ad -> `cwd` (yalnız DOLU olanlar; boş `cwd` Python'da da düşer)
    fleet: HashMap<String, String>,
    /// uzak projeler (`hosts[ad]` doğru)
    hosts: HashSet<String>,
    /// `instances.json` okuyucu görünümü (yalnız nesne kayıtlar)
    instances: cops_state::Map,
}

impl CwdResolver {
    /// Gerçek durum dizininden anlık görüntü. `Err` = fleet okunamadı (Python `fleet_status` eylemi istisna verir, adım düşer).
    /// Sahiplik indeksi okunamazsa Python gibi `hosts = {}` (bkz. modül notu).
    pub fn snapshot(dir: &Path) -> Result<CwdResolver, String> {
        // yalnız okur: gölge tick de çağırır, canlı DB'ye içe aktarma yapmamalı (R1-11)
        let docs = StateDocs::new(StateDir::at(dir)).into_read_only();
        let fleet = Roster::new(&docs)
            .fleet_status()
            .map_err(|e| format!("fleet_status: {e}"))?;
        let reader = Reader::read_only(dir);
        let hosts: HashSet<String> = reader
            .ownership_index(&settings_or_default(&reader))
            .map(|i| {
                i.hosts
                    .into_iter()
                    .filter(|(_, h)| !h.is_empty())
                    .map(|(p, _)| p)
                    .collect()
            })
            .unwrap_or_default();
        Ok(CwdResolver {
            fleet: fleet
                .into_iter()
                .filter(|(_, p)| !p.cwd.is_empty())
                .map(|(n, p)| (n, p.cwd))
                .collect(),
            hosts,
            instances: Instances::new(&docs).load(),
        })
    }

    /// Parçalardan kur (test / çağıranın kendi anlık görüntüsü).
    pub fn from_parts(
        fleet_cwd: HashMap<String, String>,
        remote: HashSet<String>,
        instances: cops_state::Map,
    ) -> CwdResolver {
        CwdResolver {
            fleet: fleet_cwd
                .into_iter()
                .filter(|(_, c)| !c.is_empty())
                .collect(),
            hosts: remote,
            instances,
        }
    }

    /// `resolve(name)`; `None` = Python dize olmayan doğru bir `cwd` döndürürdü (sonuç uydurulmaz).
    pub fn try_resolve(&self, name: &str) -> Option<String> {
        if self.hosts.contains(name) {
            return Some(String::new()); // uzak proje: yerel klasör YOK
        }
        if let Some(c) = self.fleet.get(name) {
            return Some(c.clone());
        }
        match self.instances.get(name).and_then(|r| r.get("cwd")) {
            Some(Json::Str(s)) if !s.is_empty() => Some(s.clone()),
            Some(v) if v.truthy() => None,
            _ => Some(String::new()),
        }
    }

    /// `cwd_of` kapanışlarının beklediği biçim: bilinmeyen / uzak / tutarsız = `""` (yerel klasör yok, hiçbir şey yazılmaz).
    pub fn resolve(&self, name: &str) -> String {
        self.try_resolve(name).unwrap_or_default()
    }

    /// `&dyn Fn(&str) -> String` olarak geçirilebilir kapanış (`ExportCtx::cwd_of: &c.as_fn()`).
    pub fn as_fn(&self) -> impl Fn(&str) -> String + '_ {
        move |n| self.resolve(n)
    }
}

// ---- (2) observe -------------------------------------------------------------------------------------------------------------

/// `steward_config(sid).mode == "observe"`.
pub fn observe_of(cfg: &Config) -> bool {
    cfg.mode == "observe"
}

/// Python `load_settings()`: `settings.json` yok/okunamıyor/bozuk ise VARSAYILANLAR (hata yok; `store_backend` son iyi okuma
/// ayrıntısı belge kipini etkiler, kimlik/kip kararını değil). Bozuk ayar = varsayılan kip `observe` (en güvenlisi).
fn settings_or_default(reader: &Reader) -> Settings {
    reader
        .settings()
        .unwrap_or_else(|_| Settings::from_text(None))
}

/// Kimliğin ayarını (`settings.json`, `steward` / `stewards.<sid>`; okunamazsa varsayılanlar, Python gibi) okuyup [`observe_of`].
/// `Err` = kimlik geçersiz (Python `ValueError`) ya da ayar çözümlenemedi. Not: `PANIC` dosyası MODU DEĞİŞTİRMEZ (`steward_config` onu bilmez; yalnız tick'in kendi
/// kuralı `cfg.mode = "observe"` yapar, fikir aktarımı etkilenmez).
pub fn observe_of_sid(reader: &Reader, sid: &str) -> Result<bool, String> {
    Ok(observe_of(
        &reader.config(&settings_or_default(reader), sid)?,
    ))
}

// ---- (3)(4) saat -------------------------------------------------------------------------------------------------------------

/// Saat kaynağı (`time.time()`): üretimde [`SystemClock`], testte sabit.
pub trait Clock {
    fn now(&self) -> f64;
}

/// Gerçek duvar saati.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        real_now()
    }
}

/// `time.time()`: epoch'tan beri saniye (float, alt saniye dahil). Sistem saati epoch'tan önceyse negatif.
pub fn real_now() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// `time.strftime("%Y-%m-%d", time.localtime(now))`: YEREL saat dilimi (`TZ` ortam değişkeni, yoksa `/etc/localtime`; DST dahil).
/// `%Y` glibc gibi yıl sayısı, dolgusuz. `now` küsuratı aşağı yuvarlanır (`time.localtime` gibi). `None` = Python istisna verirdi
/// (NaN/sonsuz, yıl aralığı dışı).
pub fn local_stamp(now: f64) -> Option<String> {
    use chrono::{Datelike, TimeZone};
    if !now.is_finite() {
        return None;
    }
    let secs = now.floor();
    if !(-9.2e18..9.2e18).contains(&secs) {
        return None;
    }
    let d = chrono::Local.timestamp_opt(secs as i64, 0).single()?;
    Some(format!("{}-{:02}-{:02}", d.year(), d.month(), d.day()))
}

/// `time.strftime("%Y-%m-%d")` (bugün, verilen saat kaynağıyla).
pub fn today_stamp(clock: &dyn Clock) -> Option<String> {
    local_stamp(clock.now())
}

/// `qa_log.append_qa(..., now=now)`: `now=None` gerçek saati (`time.time()`) okur; `Some(0.0)` 0 olarak kalır (Python `is None`).
pub fn append_qa_with(
    local_path: &str,
    kind: &str,
    actor: &str,
    text: &str,
    ref_: &str,
    now: Option<f64>,
    clock: &dyn Clock,
) -> bool {
    crate::qalog::append_qa(
        local_path,
        kind,
        actor,
        text,
        ref_,
        now.unwrap_or_else(|| clock.now()),
    )
}

/// [`append_qa_with`] gerçek saatle.
pub fn append_qa_at(
    local_path: &str,
    kind: &str,
    actor: &str,
    text: &str,
    ref_: &str,
    now: Option<f64>,
) -> bool {
    append_qa_with(local_path, kind, actor, text, ref_, now, &SystemClock)
}

// ---- fikir aktarımı girdileri (hepsi bir arada) ---------------------------------------------------------------------------------

/// `ideaexport::ExportCtx`in çağıran girdileri: istek başı BİR kez kurulur.
///
/// ```ignore
/// let inp = ExportInputs::load(dir, sid, &SystemClock)?;
/// let cwd_of = inp.cwd.as_fn();
/// let ctx = ExportCtx { env: &env, writer: &writer, sid, observe: inp.observe, stamp: &inp.stamp, now: inp.now, cwd_of: &cwd_of };
/// ```
#[derive(Debug, Clone)]
pub struct ExportInputs {
    pub cwd: CwdResolver,
    pub observe: bool,
    pub stamp: String,
    pub now: f64,
}

impl ExportInputs {
    /// `Err`: fleet/ayar okunamadı, kimlik geçersiz ya da `time.strftime` istisna verirdi.
    pub fn load(dir: &Path, sid: &str, clock: &dyn Clock) -> Result<ExportInputs, String> {
        let now = clock.now();
        Ok(ExportInputs {
            cwd: CwdResolver::snapshot(dir)?,
            observe: observe_of_sid(&Reader::new(dir), sid)?,
            stamp: local_stamp(now).ok_or_else(|| format!("yerel tarih çözülemedi: {now}"))?,
            now,
        })
    }
}
