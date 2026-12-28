//! C8c canlı bağ (TBD#488): `engine=rust` kimliğin `/api/steward/*` isteklerini loopback'teki `cops-stewardd`ye aktarır.
//! VARSAYILAN KAPALI: yalnız durum dizininde [`engine_route::ACTIVATION_FILE`] varsa ve tek kullanıcı kipinde kaydedilir.
//! Dosya iki satırdır: loopback `adres:port` ve `cops-stewardd --secret-file` yolu. Geri dönüş: dosyayı sil + restart.
//!
//! - Python motorlu kimlikte kanca isteği ÜSTLENMEZ: mevcut Rust kancaları ve Python aynen çalışır. Tek istisna: en az bir
//!   kimlik Rust motorundayken POST'un kimliği gövdede olabileceği için gövde okunur; Python kimliği Python'a gider.
//! - Rust kimlikleri bellekte tutulur (`settings.json`, saniyede bir tazelenir; `route` G/Ç yapamaz).
//! - stewardd [`PASS_HEADER`] derse istek Python'a. Bağlantı KURULAMAZSA da Python'a (hiç bayt gitmedi). POST bağlandıktan
//!   sonra düşerse 503: yazım yapılmış olabilir, Python'a yinelenmez.
//! - `POST /q/<id>` (telefondan cevap, [`QuestionProxy`]): kimlik `s=` sorgusundan (yoksa `default`; formu üreten sayfa yazar).
//!   Yetki sorunun `k=` anahtarıdır, stewardd denetler. Sunulamazsa 503 sayfası: Python `rust` kimliğe zaten yazmaz. GET Python'da.
//! - stewardd 401 derse (gizli uyuşmuyor; istek İŞLENMEDİ) istemciye taşınmaz, panel onu kendi token'ı sanırdı: GET Python'a,
//!   POST 502.
use crate::routes::RouteCtx;
use bytes::Bytes;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_steward::store::settings;
use cops_proxy::engine_route::{self, Route};
use cops_proxy::front::{read_secret_file, SecretFile};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_proxy::routes::RouteTable;
use cops_proxy::upstream_guard::Guard;
use cops_state::{Json, StateDir, StateDocs};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

pub const PATTERN: &str = "/api/steward/*";
pub const QUESTION_PATTERN: &str = "/q/*";
/// web_steward `MAX_FORM_BYTES`.
const FORM_LIMIT: usize = 16 * 1024;
pub const PASS_HEADER: &str = "x-cops-stewardd";
const SECRET_HEADER: &str = "x-cops-front-secret";
/// web.py `MAX_JSON_BODY_BYTES` (`cops-stewardd` gövde sınırı da bu).
const BODY_LIMIT: usize = 2 << 20;
/// Gövdesindeki `host` alanı yönlendirme değil projenin makinesi olan uçlar (`cops-stewardd` ile aynı liste).
const PROJECT_HOST_PATHS: [&str; 2] = ["/api/steward/project", "/api/steward/register"];
const REPLY_LIMIT: usize = 16 << 20;
/// `tick`/`tour` uzun sürer.
const TIMEOUT: Duration = Duration::from_secs(600);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const REFRESH: Duration = Duration::from_secs(1);

type Sids = Arc<RwLock<HashSet<String>>>;

struct EngineProxy {
    addr: SocketAddr,
    secret: String,
    rust: Sids,
    /// Başarılı yazımdan sonra `/ws` yayını (Python `_json_notify`).
    wake: Arc<dyn WakeSink>,
}

/// `engine=rust` olan kimlikler; `settings.json` okunamıyorsa `None` (son iyi küme kalır).
fn rust_sids(docs: &StateDocs) -> Option<HashSet<String>> {
    let s = settings(docs)?;
    let is_rust = |v: &Json| v.get("engine").and_then(Json::as_str) == Some("rust");
    let mut out = HashSet::new();
    if s.get("steward").is_some_and(is_rust) {
        out.insert("default".to_string());
    }
    if let Some(m) = s.get("stewards").and_then(Json::as_object) {
        out.extend(
            m.iter()
                .filter(|(k, v)| *k != "default" && is_rust(v))
                .map(|(k, _)| k.clone()),
        );
    }
    Some(out)
}

/// Etkinleştirme dosyası: loopback adres + gizli dosya yolu.
fn parse_activation(text: &str) -> Result<(SocketAddr, String), String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let addr: SocketAddr = lines
        .next()
        .ok_or("adres satırı yok")?
        .parse()
        .map_err(|e| format!("adres: {e}"))?;
    if !addr.ip().is_loopback() {
        return Err(format!("{addr}: yalnız loopback"));
    }
    let file = lines.next().ok_or("gizli dosya satırı yok")?;
    // S25: ön kapı gizlisiyle aynı kural (düzenli dosya, grup/diğer izni yok, boyut sınırı)
    let secret = match read_secret_file(std::path::Path::new(file)) {
        SecretFile::Value(s) if !s.is_empty() => s,
        SecretFile::Value(_) => return Err(format!("{file}: boş gizli")),
        SecretFile::Missing => return Err(format!("{file}: dosya yok")),
        SecretFile::Unusable(why) => return Err(format!("{file}: {why}")),
    };
    Ok((addr, secret))
}

pub(crate) fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    let file = ctx.state_dir.join(engine_route::ACTIVATION_FILE);
    if ctx.multi_user || !file.is_file() {
        return;
    }
    let (addr, secret) = match std::fs::read_to_string(&file)
        .map_err(|e| e.to_string())
        .and_then(|t| parse_activation(&t))
    {
        Ok(v) => v,
        Err(e) => {
            eprintln!(
                "copsd: {} geçersiz, motor vekili KAPALI: {e}",
                file.display()
            );
            return;
        }
    };
    let docs = StateDocs::new(StateDir::at(&ctx.state_dir)).into_read_only();
    let rust: Sids = Arc::new(RwLock::new(rust_sids(&docs).unwrap_or_default()));
    let weak = Arc::downgrade(&rust);
    std::thread::spawn(move || loop {
        std::thread::sleep(REFRESH);
        let Some(set) = weak.upgrade() else { return };
        if let (Some(new), Ok(mut w)) = (rust_sids(&docs), set.write()) {
            *w = new;
        };
    });
    let hook = Arc::new(EngineProxy {
        addr,
        secret,
        rust,
        wake: ctx.wake.clone(),
    });
    table.own_auth(
        "POST",
        QUESTION_PATTERN,
        Arc::new(QuestionProxy(hook.clone())),
    );
    table.first("GET", PATTERN, hook.clone());
    table.first("POST", PATTERN, hook);
    eprintln!("copsd: {PATTERN} rust kimlikleri cops-stewardd'ye ({addr})");
}

/// Panel token'ı stewardd'ye gitmez.
fn without_token(raw: &str) -> String {
    raw.split('&')
        .filter(|kv| !kv.is_empty() && *kv != "token" && !kv.starts_with("token="))
        .collect::<Vec<_>>()
        .join("&")
}

/// Yanıt `{"ok": true, ...}` mi.
fn reply_ok(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .is_ok_and(|v| v.get("ok") == Some(&serde_json::Value::Bool(true)))
}

const SECRET_MISMATCH: &str =
    "gizli uyuşmuyor (401): gizli dosyası yenilendiyse copsd ve cops-stewardd birlikte yeniden başlatılmalı";

enum Fail {
    /// Bağlantı kurulamadı: hiç bayt gitmedi.
    Connect(String),
    /// İstek gitmiş olabilir.
    Sent(String),
    /// stewardd gizliyi reddetti (401): istek işlenmedi.
    Secret,
}

impl EngineProxy {
    fn is_rust(&self, sid: &str) -> bool {
        self.rust.read().is_ok_and(|s| s.contains(sid))
    }

    fn goes_to_engine(&self, view: &RequestView, body: Option<&[u8]>) -> bool {
        if view.method == "GET" && view.path == engine_route::ENGINE_STATUS {
            return self.rust.read().is_ok_and(|s| !s.is_empty());
        }
        engine_route::route(
            &view.path,
            &view.raw_query,
            body,
            &|s| self.is_rust(s),
            &|_| None,
        ) == Ok(Route::Stewardd)
    }

    /// `Ok(None)` = stewardd "Python'a" dedi.
    async fn forward(
        &self,
        view: &RequestView,
        body: Bytes,
    ) -> Result<Option<RouteResponse>, Fail> {
        let stream = tokio::time::timeout(CONNECT_TIMEOUT, Guard::system().connect(self.addr))
            .await
            .map_err(|_| Fail::Connect("bağlantı süre aşımı".into()))?
            .map_err(|e| Fail::Connect(e.to_string()))?;
        let sent = |e: hyper::Error| Fail::Sent(e.to_string());
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(sent)?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let query = without_token(&view.raw_query);
        let target = if query.is_empty() {
            view.path.clone()
        } else {
            format!("{}?{query}", view.path)
        };
        let req = hyper::Request::builder()
            .method(view.method.as_str())
            .uri(target)
            .header("host", self.addr.to_string())
            .header(
                "content-type",
                if view.path.starts_with("/q/") {
                    "application/x-www-form-urlencoded"
                } else {
                    "application/json"
                },
            )
            .header("content-length", body.len())
            .header("connection", "close")
            .header(SECRET_HEADER, &self.secret)
            .body(Full::new(body))
            .map_err(|e| Fail::Connect(e.to_string()))?;
        let resp = tx.send_request(req).await.map_err(sent)?;
        if resp.headers().get(PASS_HEADER).is_some_and(|v| v == "pass") {
            return Ok(None);
        }
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(Fail::Secret);
        }
        let headers = ["content-type", "cache-control", "content-disposition"]
            .iter()
            .filter_map(|n| {
                let v = resp.headers().get(*n)?.to_str().ok()?;
                Some((n.to_string(), v.to_string()))
            })
            .collect();
        let body = Limited::new(resp.into_body(), REPLY_LIMIT)
            .collect()
            .await
            .map_err(|e| Fail::Sent(e.to_string()))?
            .to_bytes()
            .to_vec();
        Ok(Some(RouteResponse {
            status,
            headers,
            body,
        }))
    }
}

impl RouteHook for EngineProxy {
    fn route(&self, view: &RequestView) -> Option<usize> {
        if !cops_ep_state::local_host(&view.raw_query)
            || view
                .headers
                .iter()
                .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
        {
            return None;
        }
        let claimed = match view.method.as_str() {
            "GET" => self.goes_to_engine(view, None),
            // Kimlik gövdede olabilir: Rust kimliği varsa ve uç kimliğe bağlıysa üstlen, karar gövdeyle.
            "POST" => {
                self.rust.read().is_ok_and(|s| !s.is_empty())
                    && engine_route::route(&view.path, "", None, &|_| true, &|_| None)
                        == Ok(Route::Stewardd)
            }
            _ => false,
        };
        claimed.then_some(BODY_LIMIT)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn timeout(&self) -> Duration {
        TIMEOUT
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            match self.forward(&view, Bytes::new()).await {
                Ok(r) => r,
                Err(Fail::Connect(e) | Fail::Sent(e)) => {
                    eprintln!("copsd: {}: cops-stewardd: {e}", view.path);
                    None
                }
                Err(Fail::Secret) => {
                    eprintln!("copsd: {}: cops-stewardd: {SECRET_MISMATCH}", view.path);
                    None
                }
            }
        })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let Ok(body) = req.body else {
                return Some(RouteResponse::error(413, "body too large"));
            };
            // Uzak `host` yazımı Python'un (bozuk JSON'da da karar Python'un).
            if !PROJECT_HOST_PATHS.contains(&req.view.path.as_str()) {
                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) {
                    let host = v.get("host").and_then(|h| h.as_str()).unwrap_or("").trim();
                    if !host.is_empty() && host != "local" {
                        return None;
                    }
                }
            }
            if !self.goes_to_engine(&req.view, Some(&body)) {
                return None;
            }
            match self.forward(&req.view, body).await {
                Ok(Some(r)) => {
                    if reply_ok(&r.body) {
                        self.wake.wake();
                    }
                    Some(r)
                }
                Ok(None) => None,
                Err(Fail::Connect(e)) => {
                    eprintln!("copsd: {}: cops-stewardd: {e}", req.view.path);
                    None
                }
                Err(Fail::Secret) => {
                    eprintln!("copsd: {}: cops-stewardd: {SECRET_MISMATCH}", req.view.path);
                    Some(RouteResponse::error(
                        502,
                        "steward engine rejected the proxy secret",
                    ))
                }
                Err(Fail::Sent(e)) => {
                    eprintln!("copsd: {}: cops-stewardd: {e}", req.view.path);
                    Some(RouteResponse::error(503, "steward engine did not answer"))
                }
            }
        })
    }
}

/// `POST /q/<id>`: Rust kimliğinin sorusuna telefondan cevap.
struct QuestionProxy(Arc<EngineProxy>);

/// Cevap yazılmadı (ya da yazıldığı bilinmiyor): sayfa bunu açıkça söyler, istek yinelenmez.
fn answer_page(status: u16, tr: &str, en: &str) -> RouteResponse {
    RouteResponse {
        status,
        headers: vec![
            ("Content-Type".into(), "text/html; charset=utf-8".into()),
            ("Cache-Control".into(), "no-store".into()),
        ],
        body: format!(
            "<!doctype html><meta charset='utf-8'><meta name='viewport' content='width=device-width'><p>{tr}</p><p>{en}</p>"
        )
        .into_bytes(),
    }
}

fn not_saved() -> RouteResponse {
    answer_page(
        503,
        "Cevap KAYDEDİLMEDİ. Soruyu panelden yeniden aç.",
        "The answer was NOT saved. Open the question again from the panel.",
    )
}

impl RouteHook for QuestionProxy {
    fn route(&self, view: &RequestView) -> Option<usize> {
        let sid = |_: &str| {
            let s = cops_auth::query_param(&view.raw_query, "s").unwrap_or_default();
            let s = s.trim();
            Some(if s.is_empty() { "default" } else { s }.to_string())
        };
        let to = engine_route::route(
            &view.path,
            &view.raw_query,
            None,
            &|s| self.0.is_rust(s),
            &sid,
        );
        (view.method == "POST" && to == Ok(Route::Stewardd)).then_some(FORM_LIMIT)
    }

    fn timeout(&self) -> Duration {
        TIMEOUT
    }

    fn handle(&self, req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async move {
            let Ok(body) = req.body else {
                return RouteResponse::error(400, "invalid or oversized form");
            };
            match self.0.forward(&req.view, body).await {
                Ok(Some(r)) => {
                    if r.status == 200 {
                        self.0.wake.wake();
                    }
                    r
                }
                Ok(None) => not_saved(),
                Err(Fail::Connect(e)) => {
                    eprintln!("copsd: /q/: cops-stewardd: {e}");
                    not_saved()
                }
                Err(Fail::Secret) => {
                    eprintln!("copsd: /q/: cops-stewardd: {SECRET_MISMATCH}");
                    not_saved()
                }
                Err(Fail::Sent(e)) => {
                    eprintln!("copsd: /q/: cops-stewardd: {e}");
                    answer_page(
                        503,
                        "Cevabın kaydedildiği doğrulanamadı. Panelden bak.",
                        "Could not confirm that the answer was saved. Check the panel.",
                    )
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_needs_loopback_and_secret() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s");
        std::fs::write(&f, "abc\n").unwrap();
        mode(&f, 0o600);
        let ok = format!("127.0.0.1:9\n{}\n", f.display());
        assert_eq!(parse_activation(&ok).unwrap().1, "abc");
        assert!(parse_activation(&format!("10.0.0.1:9\n{}", f.display())).is_err());
        assert!(parse_activation("127.0.0.1:9").is_err());
        std::fs::write(&f, "\n").unwrap();
        assert!(parse_activation(&ok).is_err());
    }

    fn mode(f: &std::path::Path, m: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(m)).unwrap();
    }

    /// S25: grup/diğer okuyabilen gizli dosyası kullanılmaz.
    #[test]
    fn activation_refuses_loose_secret_file() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s");
        std::fs::write(&f, "abc\n").unwrap();
        for m in [0o644, 0o640, 0o604] {
            mode(&f, m);
            let text = format!("127.0.0.1:9\n{}\n", f.display());
            assert!(parse_activation(&text).is_err(), "{m:o}");
        }
    }

    #[test]
    fn token_is_not_forwarded() {
        assert_eq!(without_token("token=x&steward=iso"), "steward=iso");
        assert_eq!(without_token("token=x"), "");
        assert_eq!(without_token("tokens=1"), "tokens=1");
    }
}
