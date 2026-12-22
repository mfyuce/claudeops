//! C6c dilim 1 (`docs/rs-c6c.md`): `/api/ucli/*` ve `/api/io/*` SALT OKUMA uçları Rust'ta.
//!
//! Planlayıcılar `cops-ep-ucli` içindedir ([`cops_ep_ucli::dispatch_get`], Python kehanetli paritesi orada); burası yalnız
//! HTTP bağıdır. YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa (açılışta bakılır; varsayılan KAPALI) ve çok kullanıcı kipinde
//! DEĞİLKEN kaydedilir (çok kullanıcıda `approvals` görünürlüğü kişiye bağlıdır, Python cevaplar).
//!
//! Python'a bırakılan istekler (kanca `None` döner, bayt bayt iletilir):
//! - imzalı iletim (`x-cops-fwd*`): uzak host kendi cevabını Python'dan alır;
//! - `host=<uzak>` (`checks`, `checks-mode`, `metrics*`, `compare`: Python `web_hosts.proxy_get` yapar);
//! - hesaplama paniği ya da `spawn_blocking` hatası.
//!
//! Yazan uçlardan YALNIZ `POST /api/ucli/{ask,checks,checks-mode}` (dilim 2, aynı anahtar, [`UcliWriteHook`]); `approvals` POST ve `io/ask`
//! henüz yok: kayıtlı değildir, Python cevaplar.
//! Geri dönüş: dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.

use crate::routes::RouteCtx;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_ucli::post::{dispatch_post, Caller};
use cops_ep_ucli::real_env::RealUcliEnv;
use cops_ep_ucli::{dispatch_get, Ctx, Viewer, GET_PATHS};
use cops_providers::pyjson::Py;
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_proxy::routes::RouteTable;
use std::path::Path;
use std::sync::Arc;

/// Etkinleştirme dosyası (durum dizininde).
pub const ACTIVATION_FILE: &str = "front_ucli_read";

/// Python'da `host=` yönlendirmesi olan yollar (`web.py` `do_GET`, TBD#264); diğerleri `host`u okumaz.
const HOST_ROUTED: [&str; 5] = [
    "/api/ucli/checks",
    "/api/ucli/checks-mode",
    "/api/ucli/metrics",
    "/api/ucli/metrics/sessions",
    "/api/ucli/compare",
];

/// Kaydedilen yollar: `cops-ep-ucli` GET yolları. `/api/status/*` eşleri (Rust'a özgü, `status.read` önekinde) başka yerde.
pub fn paths() -> &'static [&'static str] {
    &GET_PATHS
}

fn signed_forward(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

/// Bu isteği Rust cevaplamalı mı (G/Ç yok): `GET`, bilinen yol, imzasız, yerel.
fn ours(view: &RequestView) -> bool {
    view.method == "GET"
        && GET_PATHS.contains(&view.path.as_str())
        && !signed_forward(view)
        && (!HOST_ROUTED.contains(&view.path.as_str())
            || cops_ep_state::local_host(&view.raw_query))
}

/// `Reply` -> Python `_json(obj, status)` baytları.
fn response(reply: &cops_ep_ucli::Reply) -> RouteResponse {
    RouteResponse {
        status: reply.status,
        headers: vec![(
            "Content-Type".into(),
            "application/json; charset=utf-8".into(),
        )],
        body: reply.body_bytes(),
    }
}

pub struct UcliReadHook {
    env: Arc<RealUcliEnv>,
}

impl UcliReadHook {
    pub fn new(env: Arc<RealUcliEnv>) -> UcliReadHook {
        UcliReadHook { env }
    }

    /// Hesap (engelleyici): `None` = Python'a. Görünürlük süzgeci: tek kullanıcı kipinde herkes (`Viewer::all`, Python `p is None`).
    fn serve(&self, view: &RequestView) -> Option<RouteResponse> {
        let ctx = Ctx { env: &*self.env };
        dispatch_get(&ctx, &view.path, &view.raw_query, &Viewer::all()).map(|r| response(&r))
    }
}

impl RouteHook for UcliReadHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        ours(view).then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass: çağrılmaz
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let me = UcliReadHook {
            env: self.env.clone(),
        };
        Box::pin(async move {
            tokio::task::spawn_blocking(move || me.serve(&view))
                .await
                .ok()
                .flatten()
        })
    }
}

/// Dilim 2: kaydedilen POST yolları (`cops_ep_ucli::post::POST_PATHS`in `approvals` ve `io/ask` dışı alt kümesi).
pub const POST_PATHS: [&str; 3] = ["/api/ucli/ask", "/api/ucli/checks-mode", "/api/ucli/checks"];

/// Python `web_hosts.HOST_ROUTED_PATHS`te olan POST yolları (gövdede `host` uzaksa Python proxy'ler).
const POST_HOST_ROUTED: [&str; 2] = ["/api/ucli/checks", "/api/ucli/checks-mode"];

/// Python `do_POST` gövde sınırı (`MAX_JSON_BODY_BYTES`).
const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// `_host_from_body` yerel mi: yok / yanlış değer / `""` / `"local"` yerel; başka her şey (uzak ad, metin olmayan doğru değer) Python'a.
fn body_host_local(m: &cops_state::Map) -> bool {
    match m.get("host") {
        None => true,
        Some(v) if !v.truthy() => true,
        Some(cops_state::Json::Str(h)) => {
            let h = cops_state::pycompat::strip(h);
            h.is_empty() || h == "local"
        }
        Some(_) => false,
    }
}

/// `POST /api/ucli/{ask,checks,checks-mode}`. Gövde JSON nesnesi değilse ya da `host` uzaksa Python (400 / `proxy`).
pub struct UcliWriteHook {
    env: Arc<RealUcliEnv>,
}

impl UcliWriteHook {
    pub fn new(env: Arc<RealUcliEnv>) -> UcliWriteHook {
        UcliWriteHook { env }
    }

    fn serve(&self, view: &RequestView, body: &[u8]) -> Option<RouteResponse> {
        if signed_forward(view) {
            return None;
        }
        let text = std::str::from_utf8(body).ok()?;
        let text = if text.is_empty() { "{}" } else { text };
        let json = cops_state::Json::parse(text).ok()?;
        let m = json.as_object()?;
        if POST_HOST_ROUTED.contains(&view.path.as_str()) && !body_host_local(m) {
            return None;
        }
        let py = Py::parse(text)?;
        let who = Caller {
            uid: "panel".into(),
            ip: view.client_ip.to_string(),
        };
        dispatch_post(&*self.env, &view.path, &py, &who).map(|r| response(&r))
    }
}

impl RouteHook for UcliWriteHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && POST_PATHS.contains(&view.path.as_str())).then_some(BODY_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass_body: çağrılmaz
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let me = UcliWriteHook {
            env: self.env.clone(),
        };
        Box::pin(async move {
            let b = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) | Err(BodyError::Read) => return None,
            };
            tokio::task::spawn_blocking(move || me.serve(&req.view, &b))
                .await
                .ok()
                .flatten()
        })
    }
}

/// Etkin mi (dosya var).
pub fn enabled(state_dir: &Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

/// `RealUcliEnv`: paylaşılan oturum çekirdeğinin (model önbelleği, canlı sorgu) ve yazılabilir belge deposunun üstüne kurulur.
pub fn build_env(ctx: &RouteCtx) -> Result<Arc<RealUcliEnv>, &'static str> {
    let paths = crate::session_hook::paths_of(ctx)?;
    let svc = ctx.shared_session_svc()?;
    Ok(Arc::new(RealUcliEnv::new(
        paths,
        Arc::new(svc.rt.probe()),
        svc.rt.models.clone(),
        svc.docs.clone(),
    )))
}

/// Rotaları kaydeder; ön koşul eksikse hiçbir şey kaydetmez (neden stderr'e).
pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    if !enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: /api/ucli + /api/io okumaları Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let env = match build_env(ctx) {
        Ok(e) => e,
        Err(why) => {
            eprintln!("copsd: /api/ucli + /api/io okumaları Python'da: {why}");
            return;
        }
    };
    let wr: Arc<dyn RouteHook> = Arc::new(UcliWriteHook::new(env.clone()));
    for p in POST_PATHS {
        table.post(p, wr.clone());
    }
    let hook: Arc<dyn RouteHook> = Arc::new(UcliReadHook::new(env));
    for p in paths() {
        table.get(p, hook.clone());
    }
    eprintln!(
        "copsd: /api/ucli + /api/io okumaları ({} yol) + POST ask|checks|checks-mode (C6c dilim 1-2) Rust'ta",
        paths().len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(method: &str, path: &str, q: &str, hdrs: &[(&str, &str)]) -> RequestView {
        RequestView {
            method: method.into(),
            path: path.into(),
            raw_query: q.into(),
            headers: hdrs
                .iter()
                .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
                .collect(),
            client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
            peer_loopback: true,
        }
    }

    #[test]
    fn claims_only_local_unsigned_gets() {
        assert!(ours(&view("GET", "/api/io/providers", "", &[])));
        assert!(ours(&view("GET", "/api/ucli/checks", "host=local", &[])));
        assert!(ours(&view("GET", "/api/ucli/checks", "host=", &[])));
        // uzak host: Python proxy_get yapar
        assert!(!ours(&view("GET", "/api/ucli/checks", "host=yuhem", &[])));
        assert!(!ours(&view("GET", "/api/ucli/compare", "host=yuhem", &[])));
        // host'u okumayan yol: Python da yerel cevaplar
        assert!(ours(&view("GET", "/api/io/sessions", "host=yuhem", &[])));
        // imzalı iletim Python'a
        assert!(!ours(&view(
            "GET",
            "/api/io/providers",
            "",
            &[("X-Cops-Fwd-Sig", "x")]
        )));
        // yazan yöntem / bilinmeyen yol
        assert!(!ours(&view("POST", "/api/ucli/checks", "", &[])));
        assert!(!ours(&view("GET", "/api/ucli/ask", "", &[])));
    }

    #[test]
    fn off_without_activation_file() {
        let d = tempfile_dir();
        assert!(!enabled(&d));
        std::fs::write(d.join(ACTIVATION_FILE), "").unwrap();
        assert!(enabled(&d));
        std::fs::remove_dir_all(&d).ok();
    }

    fn tempfile_dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "ucli-hook-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
