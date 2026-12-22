//! C4 bağlama: D sınıfı `/api/steward/*` POST uçları ([`crate::post::handle`]) için `RouteTable::post` kancası. VARSAYILAN KAPALI:
//! copsd YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa (açılışta bakılır) kaydeder. Geri dönüş: dosyayı sil + yeniden başlat,
//! ya da `front_force_proxy`ye uç öneki ekle + SIGHUP (uç bazında; yazım Python'a döner).
//!
//! İlkeler: kanca Python'u TAKLİT eder, emin olamadığı her durumda `None` (gövde Python'a bayt bayt yeniden iletilir, hiçbir şey
//! yazılmamış olur): JSON olmayan ya da nesne olmayan gövde, çok kullanıcı kipi, uzak `host`/imzalı kimlik
//! iletimi, [`crate::post::handle`] `None`. Yazan her yanıttan (`ok: true`) SONRA `/ws` yayını uyandırılır (Python
//! `_json_notify`/`notify_status_changed` karşılığı; `ctx.wake`). `StateDocs` YAZMA kipindedir (copsd'nin salt okuma `docs`undan
//! ayrı nesne); Python ile aynı `flock` dosyasını (`<kök>/.lock`) kullanır.
use crate::post::{handle, handle_plus_scan, Clock, D_PATHS, D_PLUS_PATHS};
use crate::resolver::live_resolver;
use cops_auth::authz::{BoxFut, RequestView};
use cops_procscan::{find_sessions, Config, CpuMode};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::{pytime, Json, StateDocs};
use std::sync::Arc;
use std::time::Duration;

/// Durum dizinindeki etkinleştirme dosyası (içeriği önemsiz; varlığına bakılır).
pub const ACTIVATION_FILE: &str = "front_steward_post_local";

/// web.py `MAX_JSON_BODY_BYTES`. Bunu aşan gövde Python'a YENİDEN İLETİLEMEZ (vekil okumadı): vekil 413 verir, Python da öyle.
/// Daha küçük tutulursa Python'un kabul ettiği istek (ör. 200.000 karakterlik `spec_text`) reddedilir.
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// Ayar ve denetim kancalarının rota süre sınırı. Beyin açılışı (`brain`, `up`) spawn kilidi 60 sn + hazır bekleme 60 sn + bir kez
/// yeniden başlatma sürebilir, `tick`/`tour` daha uzun; varsayılan 60 sn iş sürerken 503 verirdi. Python'da süre sınırı yok.
pub(crate) const LONG_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// `skip` yolu (canlı oturum çözücüsü ister: süreç taraması olmadan kaydedilmez).
const SKIP: &str = "/api/steward/skip";

pub struct StewardPostHook {
    docs: Arc<StateDocs>,
    wake: Arc<dyn WakeSink>,
    multi_user: bool,
    /// Süreç taraması (`find_sessions(measure_cpu=False)`) yapılandırması; `None` = `skip` Python'da.
    scan: Option<Config>,
}

impl StewardPostHook {
    /// `docs` YAZMA kipinde olmalıdır (salt okumaysa panik: yanlış bağlama açılışta görünür).
    pub fn new(
        docs: Arc<StateDocs>,
        wake: Arc<dyn WakeSink>,
        multi_user: bool,
        scan: Option<Config>,
    ) -> StewardPostHook {
        assert!(
            !docs.is_read_only(),
            "cops-ep-steward: POST kancası için StateDocs yazma kipinde olmalı"
        );
        StewardPostHook {
            docs,
            wake,
            multi_user,
            scan,
        }
    }

    fn handles(&self, path: &str) -> bool {
        D_PATHS.contains(&path)
            || (D_PLUS_PATHS.contains(&path) && (path != SKIP || self.scan.is_some()))
    }

    /// Kancanın üstlendiği yollar (kayıt için): D sınıfı + `service/add`; `skip` yalnız süreç taraması kuruluysa.
    pub fn paths(&self) -> Vec<&'static str> {
        D_PATHS
            .iter()
            .chain(D_PLUS_PATHS.iter())
            .copied()
            .filter(|p| *p != SKIP || self.scan.is_some())
            .collect()
    }
}

/// `Clock` şimdi: `time.time()`, `time.strftime("%Y-%m-%dT%H:%M:%S")` (yerel saat), `_new_id` soneki
/// `%Y%m%d_%H%M%S_` + `secrets.token_hex(2)`. Saat/rastgelelik okunamazsa `None`.
pub fn clock_now() -> Option<Clock> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    let stamp = pytime::local_isoformat_seconds(now)?;
    let compact: String = stamp
        .chars()
        .filter(|c| *c != '-' && *c != ':')
        .map(|c| if c == 'T' { '_' } else { c })
        .collect();
    let mut rnd = [0u8; 2];
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom").ok()?, &mut rnd).ok()?;
    Some(Clock {
        now,
        stamp,
        id_suffix: format!("{compact}_{:02x}{:02x}", rnd[0], rnd[1]),
    })
}

impl RouteHook for StewardPostHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (!self.multi_user
            && view.method == "POST"
            && self.handles(&view.path)
            && !view
                .headers
                .iter()
                .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd")))
        .then_some(BODY_LIMIT)
    }

    /// Vekil `may_pass_body` kayıtta [`RouteHook::handle_or_pass_body`]yi çağırır; buraya yalnız yanlış kayıtla gelinir.
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let (docs, wake, scan) = (self.docs.clone(), self.wake.clone(), self.scan.clone());
        Box::pin(async move {
            let raw = req.body.ok()?;
            let body = if raw.is_empty() {
                Json::Object(Default::default())
            } else {
                let text = std::str::from_utf8(&raw).ok()?;
                match Json::parse(text) {
                    Ok(v @ Json::Object(_)) => v,
                    _ => return None, // geçersiz JSON / nesne değil: Python karar verir (400 ya da dönüşüm)
                }
            };
            let (path, query) = (req.view.path.clone(), req.view.raw_query.clone());
            let out = tokio::task::spawn_blocking(move || {
                let clock = clock_now()?;
                if D_PATHS.contains(&path.as_str()) {
                    return handle(&docs, &path, &query, &body, &clock);
                }
                // D+: `skip` canlı oturum adlarını ister (`_scan`); tarama düşerse (`/proc` listelenemedi) Python'a
                let live: Vec<String> = match &scan {
                    Some(cfg) => {
                        let s = find_sessions(cfg, CpuMode::Skip);
                        if s.diag.proc_root_error.is_some() {
                            return None;
                        }
                        s.sessions.into_iter().map(|x| x.name).collect()
                    }
                    None => Vec::new(),
                };
                let resolve = live_resolver(&docs, &live);
                handle_plus_scan(&docs, &path, &query, &body, &clock, &resolve, scan.as_ref())
            })
            .await
            .unwrap_or_else(|e| {
                eprintln!("copsd: steward POST: görev düştü: {e}");
                None
            })?;
            if out.as_object().and_then(|m| m.get("ok")) == Some(&Json::Bool(true)) {
                wake.wake();
            }
            Some(cops_ep_state::json_response(&out))
        })
    }
}
