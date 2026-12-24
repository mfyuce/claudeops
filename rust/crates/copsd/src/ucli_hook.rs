//! C6c dilim 1 (`docs/rs-c6c.md`): `/api/ucli/*` ve `/api/io/*` SALT OKUMA uçları Rust'ta.
//!
//! Planlayıcılar `cops-ep-ucli` içindedir ([`cops_ep_ucli::dispatch_get`], Python kehanetli paritesi orada); burası yalnız
//! HTTP bağıdır. YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa (açılışta bakılır; varsayılan KAPALI) ve çok kullanıcı kipinde
//! DEĞİLKEN kaydedilir (çok kullanıcıda `approvals` görünürlüğü kişiye bağlıdır, Python cevaplar).
//!
//! Python'a bırakılan istekler (kanca `None` döner, bayt bayt iletilir):
//! - imzalı iletim (`x-cops-fwd*`): uzak host kendi cevabını Python'dan alır;
//! - `host=<uzak>` (`checks`, `checks-mode`, `metrics*`, `compare`: Python `web_hosts.proxy_get` yapar);
//! - okumada (GET) hesaplama paniği ya da `spawn_blocking` hatası; yazan uçta panik 500 olur, istek yeniden oynatılmaz.
//!
//! Yazan uçlar: `POST /api/ucli/{ask,checks,checks-mode}` (dilim 2, aynı anahtar, [`UcliWriteHook`]); `approvals` (dilim 3, `front_ucli_approvals`) ve `io/ask` (dilim 4, `front_ucli_ask`)
//! AYRI anahtarlarla; anahtarı yoksa kayıtlı değildir, Python cevaplar.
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

/// Dilim 3 etkinleştirme dosyası (sürdürme koşucusu + açılış kurtarması; AYRI anahtar).
pub const APPROVALS_ACTIVATION_FILE: &str = "front_ucli_approvals";
const APPROVALS_PATH: [&str; 1] = ["/api/ucli/approvals"];

/// Dilim 4 etkinleştirme dosyası (`POST /api/io/ask`; AYRI anahtar: alt süreç koşturur, anahtar gövdede gelir).
pub const ASK_ACTIVATION_FILE: &str = "front_ucli_ask";
const IO_ASK_PATH: [&str; 1] = ["/api/io/ask"];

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
    paths: &'static [&'static str],
    /// Sürdürme sahipliği (`approvals` kancasında): süreç ömrü boyunca tutulur, düşünce kilit bırakılır.
    _owner: Option<Arc<cops_providers::real::boot::ResumeOwner>>,
}

impl UcliWriteHook {
    pub fn new(env: Arc<RealUcliEnv>) -> UcliWriteHook {
        UcliWriteHook {
            env,
            paths: &POST_PATHS,
            _owner: None,
        }
    }

    /// Dilim 4: `POST /api/io/ask` (tmux'suz tek atımlık soru; alt süreç en çok 90 sn).
    pub fn io_ask(env: Arc<RealUcliEnv>) -> UcliWriteHook {
        UcliWriteHook {
            env,
            paths: &IO_ASK_PATH,
            _owner: None,
        }
    }

    /// Dilim 3: `POST /api/ucli/approvals` (cevabı yazar, sürdürmeyi arka planda başlatır).
    pub fn approvals(
        env: Arc<RealUcliEnv>,
        owner: Arc<cops_providers::real::boot::ResumeOwner>,
    ) -> UcliWriteHook {
        UcliWriteHook {
            env,
            paths: &APPROVALS_PATH,
            _owner: Some(owner),
        }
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
        (view.method == "POST" && self.paths.contains(&view.path.as_str())).then_some(BODY_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass_body: çağrılmaz
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    /// `io/ask` alt süreci 90 sn'ye dek sürer (vekil varsayılanı 60 sn).
    fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(120)
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let me = UcliWriteHook {
            env: self.env.clone(),
            paths: self.paths,
            _owner: None,
        };
        Box::pin(async move {
            let b = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) => return Some(crate::orch_hook::too_large()),
                Err(BodyError::Read) => return None,
            };
            let done = tokio::task::spawn_blocking(move || me.serve(&req.view, &b)).await;
            crate::v1_hook::no_replay(done, || RouteResponse::error(500, "internal error"))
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
    // PROC-07 (`io/ask`: aynı adlı canlı filo oturumu reddi) `/proc` taramasını ister; `with_scan` olmadan hiç canlı oturum görülmez.
    let scan = cops_procscan::Config::for_dirs(Path::new(&paths.home), &ctx.state_dir);
    Ok(Arc::new(
        RealUcliEnv::new(
            paths,
            Arc::new(svc.rt.probe()),
            svc.rt.models.clone(),
            svc.docs.clone(),
        )
        .with_scan(scan),
    ))
}

/// Rotaları kaydeder; ön koşul eksikse hiçbir şey kaydetmez (neden stderr'e).
///
/// `front_ucli_read`: GET okumaları + POST `ask|checks|checks-mode`. `front_ucli_approvals` (AYRI): POST `approvals` + sürdürme
/// koşucusu + açılış kurtarması. Sürdürme sahipliği ([`ResumeOwner::claim`]) alınamazsa (başka süreç tutuyor) `approvals`
/// kaydedilmez, Python cevaplar. KillMode notu: `claudeops-front.service` `KillMode=control-group` (22 Ara ölçüldü), front restart'ı
/// 1800 sn'lik sürdürme çocuğunu öldürür; açılış kurtarması kaydı `resuming`den `suspended`a geri alır (cevap diskte durur).
pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    let read = enabled(&ctx.state_dir);
    let approvals = ctx.state_dir.join(APPROVALS_ACTIVATION_FILE).is_file();
    let ask = ctx.state_dir.join(ASK_ACTIVATION_FILE).is_file();
    if !read && !approvals && !ask {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: /api/ucli + /api/io Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let env = match build_env(ctx) {
        Ok(e) => e,
        Err(why) => {
            eprintln!("copsd: /api/ucli + /api/io Python'da: {why}");
            return;
        }
    };
    if read {
        let wr: Arc<dyn RouteHook> = Arc::new(UcliWriteHook::new(env.clone()));
        for p in POST_PATHS {
            table.post(p, wr.clone());
        }
        let hook: Arc<dyn RouteHook> = Arc::new(UcliReadHook::new(env.clone()));
        for p in paths() {
            table.get(p, hook.clone());
        }
        eprintln!(
            "copsd: /api/ucli + /api/io okumaları ({} yol) + POST ask|checks|checks-mode (C6c dilim 1-2) Rust'ta",
            paths().len()
        );
    }
    if ask {
        table.post("/api/io/ask", Arc::new(UcliWriteHook::io_ask(env.clone())));
        eprintln!("copsd: POST /api/io/ask (C6c dilim 4) Rust'ta");
    }
    if approvals {
        register_approvals(table, ctx, env);
    }
}

fn register_approvals(table: &mut RouteTable, ctx: &RouteCtx, env: Arc<RealUcliEnv>) {
    use cops_providers::real::boot::{BootRecovery, ResumeOwner};
    let (paths, svc) = match (crate::session_hook::paths_of(ctx), ctx.shared_session_svc()) {
        (Ok(p), Ok(s)) => (p, s),
        _ => {
            eprintln!("copsd: POST /api/ucli/approvals Python'da: oturum çekirdeği kurulamadı");
            return;
        }
    };
    let owner = match ResumeOwner::claim(&paths) {
        Ok(o) => Arc::new(o),
        Err(e) => {
            eprintln!(
                "copsd: POST /api/ucli/approvals Python'da: sürdürme sahipliği alınamadı ({e})"
            );
            return;
        }
    };
    // Açılış kurtarması (canlı sürdürme varsa ya da /proc okunamazsa koşmaz; sonuç tanı günlüğünde).
    match svc.rt.recover_approvals_at_boot(&owner) {
        BootRecovery::Recovered(n) => eprintln!("copsd: onay kurtarma: {n} kayıt geri alındı"),
        other => eprintln!("copsd: onay kurtarma: {other:?}"),
    }
    table.post(
        "/api/ucli/approvals",
        Arc::new(UcliWriteHook::approvals(env, owner)),
    );
    eprintln!("copsd: POST /api/ucli/approvals + ucli-resume (C6c dilim 3) Rust'ta");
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
        assert!(!ours(&view("GET", "/api/ucli/checks", "host=node_b", &[])));
        assert!(!ours(&view("GET", "/api/ucli/compare", "host=node_b", &[])));
        // host'u okumayan yol: Python da yerel cevaplar
        assert!(ours(&view("GET", "/api/io/sessions", "host=node_b", &[])));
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
