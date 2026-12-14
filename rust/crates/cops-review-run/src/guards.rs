//! D5: açık koşu bekçisi (C6c `cops-ep-orch::guards::open_runs` kalıbı). copsdev'in geri dönüş/etkinleştirme betiği devir ve
//! restart ÖNCESİ bunu sorar: bellek durumu (`_JOBS`, `_SELF_VERIFY`) süreçler arası paylaşılmaz, açık koşu varken geçiş koşuyu
//! yetim bırakır. Saf okuma: hiçbir şey yazmaz, hiçbir süreç başlatmaz, kilit almaz. Uzak `rvw_<proje>` oturumları (D9) kancayla gelir.
use crate::runner::Runner;
use cops_review_core::py;
use cops_review_core::store::ReviewStore;
use cops_state::json::Json;

/// Uzak review/doğrulama oturumları (`rvw_<proje>`): gerçek okuyucu D9'da (uzak panel); o zamana dek [`NoRemote`].
pub trait RemoteRuns: Sync {
    /// Açık uzak koşu/doğrulama oturumlarının adları.
    fn open_remote(&self) -> Vec<String>;
}

/// Uzak kol henüz bağlı değil.
pub struct NoRemote;
impl RemoteRuns for NoRemote {
    fn open_remote(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Açık koşuların dökümü. `is_empty()` = devir/geçiş GÜVENLİ.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenRuns {
    /// Bellekteki iş kayıtları (`_JOBS`) + yuva kayıtları (`_ACTIVE`): `proje|mod/slug`.
    pub jobs: Vec<String>,
    /// Canlı self doğrulama iş parçacığı olan projeler.
    pub self_verify: Vec<String>,
    /// `findings.json`da `verify_sent` bulgular (oturum/uzak/self hepsi; cevap bekliyor).
    pub verify_sent: Vec<String>,
    /// `review_history.json`da `status=running` çiftler.
    pub running_pairs: Vec<String>,
    /// Uzak `rvw_<proje>` oturumları.
    pub remote: Vec<String>,
    /// Okunamayan/bozuk belgeler (içeriği bilinemez: GÜVENLİ sayılmaz).
    pub unreadable: Vec<String>,
}

impl OpenRuns {
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }

    pub fn total(&self) -> usize {
        self.jobs.len()
            + self.self_verify.len()
            + self.verify_sent.len()
            + self.running_pairs.len()
            + self.remote.len()
            + self.unreadable.len()
    }

    /// Tek satır özet (günlük/ileti).
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        for (name, v) in [
            ("jobs", &self.jobs),
            ("self_verify", &self.self_verify),
            ("verify_sent", &self.verify_sent),
            ("running_pairs", &self.running_pairs),
            ("remote", &self.remote),
            ("unreadable", &self.unreadable),
        ] {
            if !v.is_empty() {
                parts.push(format!("{name}=[{}]", v.join(",")));
            }
        }
        if parts.is_empty() {
            "açık koşu yok".into()
        } else {
            parts.join(" ")
        }
    }
}

/// Dosya var ama JSON nesnesi olarak okunamıyor mu? (`load_*` bozuk dosyayı kanıt olarak yedekleyip boş sayar: bekçi bunu
/// "açık koşu yok" diye yorumlamasın ve dosyaya dokunmasın.)
fn unreadable(path: &std::path::Path) -> bool {
    match std::fs::read(path) {
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        Ok(b) => !matches!(
            String::from_utf8(b).ok().and_then(|t| Json::parse(&t).ok()),
            Some(Json::Object(_))
        ),
    }
}

/// Diskten + (varsa) çalışan `Runner`ın belleğinden açık koşular. `runner = None`: yalnız disk (servis kapalıyken betik).
pub fn open_runs(
    runner: Option<&Runner>,
    store: &ReviewStore,
    remote: &dyn RemoteRuns,
) -> OpenRuns {
    let mut o = OpenRuns::default();
    if let Some(r) = runner {
        o.jobs = r.busy_keys();
        o.self_verify = r.self_verify_projects();
    }
    let load_history = || {
        if unreadable(&store.paths.review_history) {
            Err(())
        } else {
            store.load_history().map_err(|_| ())
        }
    };
    let load_findings = || {
        if unreadable(&store.paths.findings) {
            Err(())
        } else {
            store.load_findings().map_err(|_| ())
        }
    };
    match load_history() {
        Ok(hist) => {
            if let Some(pairs) = hist.get("pairs").and_then(Json::as_object) {
                o.running_pairs = pairs
                    .iter()
                    .filter(|(_, rec)| py::is_str(rec.get("status"), "running"))
                    .map(|(k, _)| k.clone())
                    .collect();
            }
        }
        Err(_) => o.unreadable.push("review_history.json".into()),
    }
    match load_findings() {
        Ok(f) => {
            let mut ids: Vec<String> = f
                .iter()
                .filter(|(_, v)| py::is_str(v.get("state"), "verify_sent"))
                .map(|(k, _)| k.clone())
                .collect();
            ids.sort();
            o.verify_sent = ids;
        }
        Err(_) => o.unreadable.push("findings.json".into()),
    }
    o.remote = remote.open_remote();
    o
}
