//! `POST /api/term/mirror-window` (web.py `_open_mirror_window`): UZAK bir oturumun terminalini bu makinenin masaüstünde
//! `cops watch` penceresi olarak açar. YEREL-only: `host` oturumun host'udur, yönlendirme hedefi DEĞİL (kanca `host`u
//! Python'a bırakma ölçütü olarak kullanmaz). Yan etki yalnız pencere (+ öne getirme); durum yazılmaz, `/ws` uyandırması yok
//! (Python `_json`, `_json_notify` değil).
//!
//! Sıra Python'la aynı: host boş/`local` -> `mirror_local`; ad/host karakter kümesi (`^[A-Za-z0-9_][A-Za-z0-9_.-]*$`, Python
//! `$` sondaki tek `\n`i de kabul eder) -> `mirror_bad_target`; kayıtsız host -> `unknown_host`; önbellekte aynı adlı 2+
//! ÇALIŞAN satır -> `ambiguous_name` (`force` dahil); satır yok -> `not_running`; tmux'suz -> `not_tmux_backed`; X11 soketi
//! yok -> `no_x11`; açık mirror varsa ve `force` yoksa `already_open` + öne getirme; açılamadıysa `mirror_launch_failed`.
//!
//! Dış dünya [`MirrorOps`] arkasında; copsd bağlamadıkça uç kaydedilmez (Python cevaplar). Python'a BIRAKILAN istekler:
//! bozuk/nesne olmayan gövde, metin olmayan `name`/`host`, imzalı iletim başlığı.
use crate::err::{err, Key};
use crate::write::werr;
use crate::{local_and_unsigned, Term};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, Map};
use std::sync::Arc;

pub const PATH: &str = "/api/term/mirror-window";
/// Durum dizininde bu dosya varsa copsd uçu kaydeder. VARSAYILAN KAPALI.
pub const ACTIVATION_FILE: &str = "front_term_mirror_window";
const BODY_LIMIT: usize = 2 * 1024 * 1024;
const LOCAL_HOST_NAME: &str = "local";

/// Uzak host önbelleğindeki oturum satırı (yalnız bu uçun baktığı alanlar; Python `r.get(..)` doğruluk değeri).
#[derive(Debug, Clone)]
pub struct MirrorRow {
    pub name: String,
    pub running: bool,
    pub tmux: bool,
}

/// Mirror ucunun dış dünyası. Gerçek uygulama: `hosts.get_host`, poller önbelleği (`get_cached`), `cops_procscan::mirrors`,
/// `spawn_exec::open_mirror_window`, `detect_display`; testte sahte.
pub trait MirrorOps: Send + Sync {
    /// Bu host için yanıt Rust verisinden verilebilir mi; `false` = istek Python'a (hiçbir yan etki yapılmadan).
    fn ready(&self, _host: &str) -> bool {
        true
    }
    /// `get_host(host) is not None`.
    fn host_registered(&self, host: &str) -> bool;
    /// `(web_hosts.get_cached(host) or {}).get("sessions") or []` içindeki sözlük satırları (ağ çağrısı yok).
    fn cached_rows(&self, host: &str) -> Vec<MirrorRow>;
    /// `detect_display()`.
    fn detect_display(&self) -> String;
    /// `/tmp/.X11-unix/X<n>` var mı.
    fn x11_socket_exists(&self, n: &str) -> bool {
        std::path::Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
    }
    /// `bool(mirrors.running_mirrors().get(spec))`.
    fn mirror_running(&self, spec: &str) -> bool;
    /// `mirrors.focus_window(spec, display)`.
    fn focus(&self, spec: &str, display: &str) -> bool;
    /// `open_mirror_window(host, name, port, display=display)`.
    fn launch(&self, host: &str, name: &str, port: u16, display: &str) -> bool;
    /// Panelin DIŞARIDAN dinlenen portu (`cops watch --port`). Python `server.server_address[1]`.
    fn port(&self) -> u16;
}

/// Python `_MIRROR_ARG_RE.match(s)`: `$` sondaki tek `\n`den önce de eşleşir.
fn arg_ok(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let mut ch = s.chars();
    matches!(ch.next(), Some(c) if c.is_ascii_alphanumeric() || c == '_')
        && ch.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `_x11_display_ok`: `:N[.S]` ise soket var mı; başka biçim sorgulanamaz, geçer.
fn x11_ok(ops: &dyn MirrorOps, display: &str) -> bool {
    let Some(rest) = display.strip_prefix(':') else {
        return true;
    };
    let (n, scr) = match rest.split_once('.') {
        Some((n, s)) => (n, Some(s)),
        None => (rest, None),
    };
    let digits = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
    if !digits(n) || scr.is_some_and(|s| !digits(s)) {
        return true;
    }
    ops.x11_socket_exists(n)
}

/// `web._open_mirror_window(name, host, port, lang, force)` (`require_running=True`, `focus=True`); bloklayıcı.
pub fn do_mirror(ops: &dyn MirrorOps, name: &str, host: &str, en: bool, force: bool) -> Json {
    if host.is_empty() || host == LOCAL_HOST_NAME {
        return werr(en, "mirror_local", &[("name", name)]);
    }
    if !(arg_ok(name) && arg_ok(host)) {
        return werr(
            en,
            "mirror_bad_target",
            &[("name", &format!("{host}:{name}"))],
        );
    }
    if !ops.host_registered(host) {
        return werr(en, "unknown_host", &[("name", host)]);
    }
    let hits: Vec<MirrorRow> = ops
        .cached_rows(host)
        .into_iter()
        .filter(|r| r.name == name && r.running)
        .collect();
    if hits.len() > 1 {
        let spec = format!("{host}:{name}");
        let c = vec![spec; hits.len()].join(", ");
        return err(en, Key::AmbiguousName, name, &c);
    }
    match hits.first() {
        None => return err(en, Key::NotRunning, name, ""),
        Some(r) if !r.tmux => return err(en, Key::NotTmuxBacked, name, ""),
        _ => {}
    }
    let display = ops.detect_display();
    if !x11_ok(ops, &display) {
        return werr(en, "no_x11", &[]);
    }
    let spec = format!("{host}:{name}");
    let mut m = Map::new();
    if ops.mirror_running(&spec) && !force {
        m.insert("ok".into(), Json::Bool(true));
        m.insert("already_open".into(), Json::Bool(true));
        m.insert("focused".into(), Json::Bool(ops.focus(&spec, &display)));
        return Json::Object(m);
    }
    if !ops.launch(host, name, ops.port(), &display) {
        return werr(en, "mirror_launch_failed", &[("name", &spec)]);
    }
    m.insert("ok".into(), Json::Bool(true));
    m.insert("already_open".into(), Json::Bool(false));
    Json::Object(m)
}

/// `POST /api/term/mirror-window` (yerel-only dal).
pub struct MirrorHook(pub Arc<Term>);

impl RouteHook for MirrorHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST"
            && view.path == PATH
            && self.0.mirror.get().is_some()
            && local_and_unsigned(view))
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
            let body = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) => {
                    let mut m = Map::new();
                    m.insert("ok".into(), Json::Bool(false));
                    m.insert(
                        "error".into(),
                        Json::Str(
                            "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body"
                                .into(),
                        ),
                    );
                    return Some(json(400, &Json::Object(m)));
                }
                Err(BodyError::Read) => return None,
            };
            let text = std::str::from_utf8(&body).ok()?;
            let data = Json::parse(if text.is_empty() { "{}" } else { text }).ok()?;
            let m = data.as_object()?.clone();
            let en = m.get("lang").and_then(Json::as_str) == Some("en");
            let field = |k: &str| -> Option<String> {
                match m.get(k) {
                    None => Some(String::new()),
                    Some(Json::Str(s)) => Some(cops_state::pycompat::strip(s).to_string()),
                    Some(_) => None,
                }
            };
            let name = field("name")?;
            if name.is_empty() {
                return Some(json(400, &err(en, Key::NameRequired, "", "")));
            }
            let host = field("host")?;
            let force = m.get("force").is_some_and(Json::truthy);
            let ops = self.0.mirror.get()?.clone();
            let result = tokio::task::spawn_blocking(move || {
                ops.ready(&host)
                    .then(|| do_mirror(&*ops, &name, &host, en, force))
            })
            .await;
            Some(match result {
                Ok(v) => json(200, &v?),
                Err(e) => {
                    eprintln!("copsd: {PATH}: görev düştü: {e}");
                    RouteResponse::error(500, "internal error")
                }
            })
        })
    }
}

fn json(status: u16, v: &Json) -> RouteResponse {
    let mut r = cops_ep_state::json_response(v);
    r.status = status;
    r
}
