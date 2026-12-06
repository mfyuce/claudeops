//! C1 (dalga 3): `GET /` = panelin `index.html`i (Python `web.py` `_do_get_inner` kök dalı + `_serve_static("/")`).
//!
//! Kimliği vekil denetler (`RouteTable::get`: `web.token`); yetkisiz istek Python'a gider ([`RouteHook::pass_unauthorized`]:
//! Python'un 401 sayfası aynen kalır, JSON 401 DEĞİL). Dosya her istekte diskten okunur (yeniden derleme sonrası yeniden
//! başlatma gerekmez). `dist` altında GERÇEK bir dosya değilse (yok, dizin, dışarı kaçan symlink) ya da okunamazsa istek
//! Python'a bırakılır. Güvenlik başlıkları (CSP, `X-Frame-Options` ...) vekilin ortak `harden`ından gelir.
//! Çok kullanıcı kipinde kaydedilmez ([`crate::routes::register`]). Geri dönüş: `front_force_proxy` dosyasına `=/` satırı + SIGHUP.
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use std::path::{Path, PathBuf};

/// Kayıt deseni (tam eşleşme).
pub const ROOT_PATH: &str = "/";

pub struct IndexHook {
    dist: PathBuf,
}

impl IndexHook {
    pub fn new(dist: PathBuf) -> IndexHook {
        IndexHook { dist }
    }

    async fn response(&self) -> Option<RouteResponse> {
        let dist = self.dist.clone();
        // `resolve_static_path` ile aynı kural: dist altında gerçek dosya, kaçış yok.
        let body = tokio::task::spawn_blocking(move || read_index(&dist))
            .await
            .ok()??;
        Some(RouteResponse {
            status: 200,
            headers: vec![
                ("Content-Type".into(), "text/html; charset=utf-8".into()),
                ("Cache-Control".into(), "no-cache".into()),
            ],
            body,
        })
    }
}

/// `dist/index.html` baytları; dist dışına çıkan ya da dosya olmayan yol `None`.
fn read_index(dist: &Path) -> Option<Vec<u8>> {
    let root = dist.canonicalize().ok()?;
    let f = root.join("index.html").canonicalize().ok()?;
    if f.starts_with(&root) && f.is_file() {
        std::fs::read(f).ok()
    } else {
        None
    }
}

impl RouteHook for IndexHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == ROOT_PATH).then_some(0)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        // `may_pass` kayıtlarda çağrılmaz; yine de güvenli yanıt.
        Box::pin(async {
            self.response()
                .await
                .unwrap_or_else(|| RouteResponse::error(404, "not found"))
        })
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn pass_unauthorized(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, _view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(self.response())
    }
}
