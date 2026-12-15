//! C9 (`docs/rs-c9.md`): reviewer koşucusunun HTTP yüzü. VARSAYILAN KAPALI: YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa,
//! tek kullanıcı kipinde ve gömen ikili [`crate::Hooks::review`] verdiyse kaydedilir (çekirdek `copsd` tek başına bir şey
//! kaydetmez: gerçek uygulama steward çekirdeğine bağlı, `copsd`e bağlanamaz, docs/rs-b0 R1).
//!
//! TEK SÜREÇ ŞARTI: koşucu uçları (`review/run|cancel|verify|pool`, GET `state|live|chat|runs`) ve reviewer tick'i AYNI süreçte
//! olmalı (`_JOBS`/`_ACTIVE` bellek durumu); kısmi taşıma iptali kırar. Geri dönüş: dosyayı sil + restart, ama YALNIZ
//! [`ReviewFront::open_runs`] `false` iken (açık koşu varken yeniden başlatma süren işi öldürür).
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_review_run::front::{ExportOutcome, ReviewFront};
use cops_state::json::Json;
use std::sync::Arc;

/// `front_*` kalıbı: dosya VARSA uçlar açılır (açılışta bir kez bakılır).
pub const ACTIVATION_FILE: &str = "front_review";
pub const GET_PATHS: [&str; 4] = cops_review_run::http::GET_PATHS;
pub const EXPORT_PATH: &str = "/api/steward/review/export";
/// POST yolları: koşucu yolları + `review/pool` (yalnız `disable|remove|only`) + `review/export` (uzak kol).
pub const POST_PATHS: [&str; 5] = [
    cops_review_run::http::RUN,
    cops_review_run::http::CANCEL,
    cops_review_run::http::VERIFY,
    cops_review_run::http::POOL,
    EXPORT_PATH,
];
const BODY_LIMIT: usize = 64 * 1024;

/// `urllib.parse.parse_qs`: yüzde çözme, `+` boşluk, boş değerler atılır.
pub fn parse_qs(raw: &str) -> Vec<(String, String)> {
    fn dec(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'+' => out.push(b' '),
                b'%' if b
                    .get(i + 1..i + 3)
                    .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) =>
                {
                    let v = u8::from_str_radix(
                        std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("0"),
                        16,
                    )
                    .unwrap_or(0);
                    out.push(v);
                    i += 2;
                }
                c => out.push(c),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    raw.split('&')
        .filter_map(|p| p.split_once('='))
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (dec(k), dec(v)))
        .collect()
}

/// Yerel, vekilsiz, tek kullanıcı isteği mi (`StewardHook` ile aynı kural).
fn ours(view: &RequestView, multi_user: bool) -> bool {
    !multi_user
        && cops_ep_state::local_host(&view.raw_query)
        && !view
            .headers
            .iter()
            .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

/// GET `review/state|live|chat|runs`.
pub struct ReviewGetHook {
    front: Arc<dyn ReviewFront>,
    multi_user: bool,
}

impl ReviewGetHook {
    pub fn new(front: Arc<dyn ReviewFront>, multi_user: bool) -> ReviewGetHook {
        ReviewGetHook { front, multi_user }
    }
}

impl RouteHook for ReviewGetHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET"
            && GET_PATHS.contains(&view.path.as_str())
            && ours(view, self.multi_user))
        .then_some(BODY_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let front = self.front.clone();
        Box::pin(async move {
            let (path, qs) = (view.path.clone(), parse_qs(&view.raw_query));
            tokio::task::spawn_blocking(move || front.get(&path, &qs))
                .await
                .unwrap_or_else(|e| {
                    eprintln!("copsd: review GET: görev düştü: {e}");
                    None
                })
                .map(|v| cops_ep_state::json_response(&v))
        })
    }
}

/// POST yolları. `review/pool` ve `review/export` için `inner` (ep-steward D+ kancası, yoksa `None`) ÖNCE sorulur
/// (`add|enable|focus|unfocus`, yerel export); `inner` Python'a bırakırsa `pool` Rust koşucu koluna düşer.
pub struct ReviewPostHook {
    front: Arc<dyn ReviewFront>,
    inner: Option<Arc<dyn RouteHook>>,
    wake: Arc<dyn WakeSink>,
    multi_user: bool,
}

impl ReviewPostHook {
    pub fn new(
        front: Arc<dyn ReviewFront>,
        inner: Option<Arc<dyn RouteHook>>,
        wake: Arc<dyn WakeSink>,
        multi_user: bool,
    ) -> ReviewPostHook {
        ReviewPostHook {
            front,
            inner,
            wake,
            multi_user,
        }
    }

    async fn inner_first(&self, req: &RouteRequest) -> Option<RouteResponse> {
        let inner = self.inner.as_ref()?;
        let clone = RouteRequest {
            view: req.view.clone(),
            body: req.body.clone(),
            https: req.https,
        };
        inner.handle_or_pass_body(clone).await
    }
}

impl RouteHook for ReviewPostHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST"
            && POST_PATHS.contains(&view.path.as_str())
            && ours(view, self.multi_user))
        .then_some(BODY_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let path = req.view.path.clone();
            let qs = parse_qs(&req.view.raw_query);
            let raw = req.body.clone().ok()?;
            let body = if raw.is_empty() {
                Json::Object(Default::default())
            } else {
                match Json::parse(std::str::from_utf8(&raw).ok()?) {
                    Ok(v @ Json::Object(_)) => v,
                    _ => return None, // geçersiz JSON / nesne değil: Python karar verir
                }
            };
            let front = self.front.clone();
            if path == EXPORT_PATH {
                let (f, b, q) = (front, body, qs);
                let out = tokio::task::spawn_blocking(move || f.export(&b, &q))
                    .await
                    .ok()?;
                return match out {
                    ExportOutcome::Done(j) => {
                        if j.as_object().and_then(|m| m.get("ok")) == Some(&Json::Bool(true)) {
                            self.wake.wake();
                        }
                        Some(cops_ep_state::json_response(&j))
                    }
                    ExportOutcome::Local => self.inner_first(&req).await,
                    ExportOutcome::Python => None,
                };
            }
            if path == cops_review_run::http::POOL {
                if let Some(r) = self.inner_first(&req).await {
                    return Some(r);
                }
            }
            let out = tokio::task::spawn_blocking(move || front.post(&path, &body, &qs))
                .await
                .unwrap_or_else(|e| {
                    eprintln!("copsd: review POST: görev düştü: {e}");
                    None
                })?;
            if out.as_object().and_then(|m| m.get("ok")) == Some(&Json::Bool(true)) {
                self.wake.wake();
            }
            Some(cops_ep_state::json_response(&out))
        })
    }
}
