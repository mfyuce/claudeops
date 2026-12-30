//! `POST /api/term/open-window` (web.py `_open_window`): penceresiz (yalnız tmux) kalmış bir oturuma YENİ bir gnome-terminal
//! penceresi bağlar, CLI yeniden başlamaz. Sıra Python'la aynı: `_term_resolve` hata çerçevesi; `force` yoksa ve bağlı istemci
//! sayısı > 0 ise `window_already_attached` (sayı bilinmiyorsa, yani tmux sorulamadıysa, geçer: Python `None` falsy); sonra
//! pencere açılır, açılamazsa `term_session_gone`. Başarıda `{"ok": true}` ve `/ws` durum uyandırması (`_json_notify`).
//!
//! Pencereyi açan dış dünya [`WindowOpener`] arkasındadır (görünür pencere = test edilemez yan etki); copsd bağlamadıkça
//! (`Term::set_window_opener`) uç hiç kaydedilmez, Python cevaplar. Python'a BIRAKILAN istekler: gövde nesne değil/bozuk,
//! yerel olmayan `host`, `name`/`force` türü anlaşılamaz, imzalı iletim başlığı.
use crate::err::{err, Key};
use crate::write::{resolve, werr};
use crate::{local_and_unsigned, Term};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, Map};
use std::sync::Arc;

pub const PATH: &str = "/api/term/open-window";
/// Durum dizininde bu dosya varsa copsd uçu kaydeder. VARSAYILAN KAPALI.
pub const ACTIVATION_FILE: &str = "front_term_open_window";
const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// Pencereyi açan sınır. Gerçek uygulama `cops_providers::spawn_exec::open_window` + oturumun `cwd`si (`/proc`) +
/// `detect_display()`; testte sahte.
pub trait WindowOpener: Send + Sync {
    /// Python `open_window(session, s.cwd, display=detect_display())`: `name` istekteki ad (`s.cwd` onun sürecinden),
    /// `session` bağlanılacak tmux oturumu (içerideki CLI'de barındıran). `Ok(false)` oturum yok / pencere açılamadı.
    fn open(&self, name: &str, session: &str) -> Result<bool, String>;
    /// `web_ws.notify_status_changed()` (yalnız başarıdan sonra).
    fn wake(&self) {}
}

/// `web._open_window(name, lang, force)`; bloklayıcı (`spawn_blocking`te). `Err` = açıcı istisnası (Python 500).
pub fn do_open_window(
    t: &Term,
    w: &dyn WindowOpener,
    name: &str,
    en: bool,
    force: bool,
) -> Result<Json, String> {
    let target = match resolve(t, name, en) {
        Ok(x) => x,
        Err(e) => return Ok(e),
    };
    // içerideki CLI: barındıran oturumun penceresi
    let session = target.host.as_ref().map_or(&target.name, |h| &h.session);
    if !force {
        // `if clients:` — Err (bilinmiyor) ve 0 geçer
        if let Ok(n) = t.tmux.client_count(session) {
            if n > 0 {
                return Ok(werr(
                    en,
                    "window_already_attached",
                    &[("name", name), ("count", &n.to_string())],
                ));
            }
        }
    }
    if w.open(name, session)? {
        w.wake();
        let mut m = Map::new();
        m.insert("ok".into(), Json::Bool(true));
        Ok(Json::Object(m))
    } else {
        Ok(err(en, Key::TermSessionGone, name, ""))
    }
}

/// `POST /api/term/open-window` (yerel dal).
pub struct WindowHook(pub Arc<Term>);

impl RouteHook for WindowHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST"
            && view.path == PATH
            && self.0.window.get().is_some()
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
            let host = match m.get("host") {
                None | Some(Json::Null) => String::new(),
                Some(Json::Str(s)) => cops_state::pycompat::strip(s).to_string(),
                Some(v) if !v.truthy() => String::new(),
                Some(_) => return None,
            };
            if !(host.is_empty() || host == "local") {
                return None;
            }
            let en = m.get("lang").and_then(Json::as_str) == Some("en");
            let name = match m.get("name") {
                None => String::new(),
                Some(Json::Str(s)) => cops_state::pycompat::strip(s).to_string(),
                Some(_) => return None,
            };
            if name.is_empty() {
                return Some(json(400, &err(en, Key::NameRequired, "", "")));
            }
            // Python `bool(data.get("force", False))`
            let force = m.get("force").is_some_and(Json::truthy);
            let w = self.0.window.get()?.clone();
            let t = self.0.clone();
            let result =
                tokio::task::spawn_blocking(move || do_open_window(&t, &*w, &name, en, force))
                    .await;
            Some(match result {
                Ok(Ok(v)) => json(200, &v),
                Ok(Err(e)) => {
                    eprintln!("copsd: {PATH}: pencere açılamadı: {e}");
                    RouteResponse::error(500, "internal error")
                }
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
