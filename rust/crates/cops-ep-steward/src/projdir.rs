//! `web_steward._project_cwd(name)` ve `_project_cli(name)` eşi: proje klasörü / CLI çözücüsü (review/export, identity/transfer gibi
//! uçların önkoşulu, `docs/rs-ep-steward.md` §25/§27). SALT OKUR; hiçbir şey yazmaz.
//!
//! Python sırası (belirleyici): (1) `_name_host(name)` uzak ise `""`; (2) CANLI `fleet_status` (roster + models) `cwd`; (3)
//! `instances.get_instance(name)["cwd"]`; (4) `find_sessions(measure_cpu=False)` taraması (ad eşit VE cwd dolu, ilk eşleşme); hiçbiri
//! `""`. `_project_cli`: fleet `cli` (PROVIDERS içindeyse) > instance `cli` (PROVIDERS içindeyse) > `claude`; yerel/uzak ayrımı YOK.
//!
//! Dış dünya (fleet, süreç taraması) ÇAĞIRANDAN gelir ve TEMBEL alınır (Python da uzak adda fleet'e, fleet/instance cwd verdiyse
//! taramaya hiç bakmaz; tarama pahalı): kapanış `None` dönerse bilgi alınamadı = sonuç `None` (Python'a; Python hatayı yukarı
//! taşırdı). Her `None` "Python'a bırak" demektir: bozuk/okunamayan durum belgesi, `\n` içeren ad, dize olmayan doğru değerli
//! instance `cwd`, hashlenemeyen (liste/nesne) instance `cli` (Python `TypeError`). `Some("")` Python'un `""`udur.
//! `cops-steward-core`a BAĞLANMAZ (serde_json `preserve_order`, `docs/rs-b0.md` R1).
use crate::resolver::name_host;
use cops_state::instances::Instances;
use cops_state::roster::{Project, Roster, DEFAULT_CLI, PROVIDERS};
use cops_state::{Json, StateDocs};
use indexmap::IndexMap;

/// `find_sessions(measure_cpu=False)` satırından yalnız çözücünün baktığı iki alan (`Session.name`, `Session.cwd`); sıra korunur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCwd {
    pub name: String,
    pub cwd: String,
}

/// `_act("fleet_status")` çıktısı: {ad: kayıt}; `None` = alınamadı.
pub type Fleet = IndexMap<String, Project>;

/// Gerçek `fleet_status`: bu durum dizinindeki roster + models (`web._fleet_status`; okunamazsa `None`). [`live_resolver`]
/// kalıbı: çağıran bunu kapanış olarak verir.
///
/// [`live_resolver`]: crate::resolver::live_resolver
pub fn live_fleet(docs: &StateDocs) -> impl FnOnce() -> Option<Fleet> + '_ {
    move || Roster::new(docs).fleet_status().ok()
}

/// Gerçek canlı tarama: `find_sessions(measure_cpu=False)` -> `[(ad, cwd)]` (sıra korunur). `/proc` listelenemediyse `None`
/// (bilinmiyor; boş liste "hiç oturum yok" demektir ve Python'un yerine yanlış `""` döndürürdü): `posthook` `skip` yolundaki kalıp.
/// Çağrılana dek tarama YAPILMAZ (tembel; Python da fleet/instance cwd verdiyse taramaz).
pub fn live_scan(cfg: &cops_procscan::Config) -> impl FnOnce() -> Option<Vec<LiveCwd>> + '_ {
    move || {
        let scan = cops_procscan::find_sessions(cfg, cops_procscan::CpuMode::Skip);
        if scan.diag.proc_root_error.is_some() {
            return None;
        }
        Some(
            scan.sessions
                .into_iter()
                .map(|s| LiveCwd {
                    name: s.name,
                    cwd: s.cwd,
                })
                .collect(),
        )
    }
}

/// `_project_cwd(name)`. `fleet` ve `live` yalnız gerektiğinde, bu sırayla çağrılır.
pub fn project_cwd(
    docs: &StateDocs,
    name: &str,
    fleet: impl FnOnce() -> Option<Fleet>,
    live: impl FnOnce() -> Option<Vec<LiveCwd>>,
) -> Option<String> {
    if name.contains('\n') {
        return None;
    }
    if !name_host(docs, name)?.is_empty() {
        return Some(String::new());
    }
    if let Some(p) = fleet()?.get(name) {
        if !p.cwd.is_empty() {
            return Some(p.cwd.clone());
        }
    }
    if let Some(rec) = instance(docs, name) {
        match rec.get("cwd") {
            Some(Json::Str(s)) if !s.is_empty() => return Some(s.clone()),
            Some(v) if v.truthy() => return None, // dize olmayan doğru değer: Python onu AYNEN döndürür
            _ => {}
        }
    }
    for s in live()? {
        if s.name == name && !s.cwd.is_empty() {
            return Some(s.cwd);
        }
    }
    Some(String::new())
}

/// `_project_cli(name)`.
pub fn project_cli(
    docs: &StateDocs,
    name: &str,
    fleet: impl FnOnce() -> Option<Fleet>,
) -> Option<String> {
    if name.contains('\n') {
        return None;
    }
    if let Some(p) = fleet()?.get(name) {
        if PROVIDERS.contains(&p.cli.as_str()) {
            return Some(p.cli.clone());
        }
    }
    if let Some(rec) = instance(docs, name) {
        match rec.get("cli") {
            Some(Json::Str(s)) if PROVIDERS.contains(&s.as_str()) => return Some(s.clone()),
            // `x in PROVIDERS` sözlük araması: liste/nesne hashlenemez (TypeError); sayı/bool/null yalnız "yok"
            Some(Json::Array(_) | Json::Object(_)) => return None,
            _ => {}
        }
    }
    Some(DEFAULT_CLI.to_string())
}

/// `inst_mod.get_instance(name)`: okuyucu görünümü (bozuk belge boş, nesne olmayan kayıt atılır); boş kayıt `rec and ...` ile
/// kayıt yok sayılır, bu yüzden çağıran için fark etmez.
fn instance(docs: &StateDocs, name: &str) -> Option<cops_state::Map> {
    match Instances::new(docs).get(name)? {
        Json::Object(m) => Some(m),
        _ => None,
    }
}
