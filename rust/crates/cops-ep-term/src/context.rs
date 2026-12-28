//! C2 ailesi: `POST /api/context` (web.py `_context`). `/context` komutunu İsimle hedeflenen TEK oturumun tmux pane'ine
//! yazar, 2 sn bekler, pane'i okur ve bağlam doluluğunu ayrıştırır (`docs/rs-ep-registry.md` "`/api/context` sınıflaması").
//!
//! Yan etki yalnız pane'e `/context` (+ gerekirse `Escape`) tuşudur; durum belgesine yazmaz, K5 olayı yoktur, `/ws`
//! uyandırması yoktur (Python `_json`, `_json_notify` değil). Yetki `usage.read` (`cops-auth` tablosunda, vekil kapısı).
//!
//! Dallar Python'la aynı sırada (hepsi HTTP 200): `not_running`/`ambiguous_name` hata çerçevesi; sonra `ok:true` ile
//! `available:false` ve `reason`: `unsupported`, `no_tmux`, `busy`, `masked`, `mask_unknown` (TBD#367: parola durumu
//! bilinmiyorsa enjeksiyon YOK), `send_failed`, `parse_failed`. Başarı: `available:true, entries`.
//!
//! tmux kuralları: hedef TAM ad + `exact_target` (`cops-tmux`), metin argv'ye girmez (stdin tamponu), çıktı `strip_ansi`ten
//! geçer, parola kapısı gönderime en yakın ikinci yoklamayla (`MaskGuard::RefuseMasked`) tekrarlanır.
//! Python'a BIRAKILAN istekler: gövde nesne değil/bozuk, yerel olmayan `host`, `name` metin değil, imzalı iletim başlığı.
use crate::err::{err, Key};
use crate::resolve::{find_for_action_with, Found};
use crate::{local_and_unsigned, Term};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, Map};
use cops_tmux::MaskGuard;
use std::sync::Arc;
use std::time::Duration;

pub const PATH: &str = "/api/context";
/// Durum dizininde bu dosya varsa copsd uçu kaydeder (açılışta/SIGHUP'ta bakılır). VARSAYILAN KAPALI.
pub const ACTIVATION_FILE: &str = "front_context_local";

/// web.py `MAX_JSON_BODY_BYTES`.
const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// web.py `CONTEXT_SETTLE_SECONDS`.
pub const SETTLE: Duration = Duration::from_secs(2);
/// `tmux_capture(name)` varsayılanı.
const CAPTURE_LINES: u32 = 2000;

fn unavailable(reason: &str) -> Json {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(true));
    m.insert("available".into(), Json::Bool(false));
    m.insert("reason".into(), Json::Str(reason.into()));
    Json::Object(m)
}

/// `web._context(name, lang)`; bloklayıcıdır (`spawn_blocking`te çağrılır). `settle`: komuttan sonraki okuma bekleyişi.
pub fn do_context(t: &Term, name: &str, en: bool, settle: Duration) -> Json {
    let s = match find_for_action_with(&*t.probe, name, !t.cache.is_exact_only()) {
        Ok(Found::None) => return err(en, Key::NotRunning, name, ""),
        Ok(Found::Ambiguous(procs)) => {
            let c: Vec<&str> = procs.iter().map(|s| s.name.as_str()).collect();
            return err(en, Key::AmbiguousName, name, &c.join(", "));
        }
        Ok(Found::Exact(mut procs)) => procs.remove(0),
        Ok(Found::UniqueBase(s)) => s,
        // Python: tarama istisnası; `write::resolve` ile aynı çerçeve
        Err(e) => return err(en, Key::NotRunning, &format!("{name} ({e})"), ""),
    };
    let cli = cops_providers::Cli::parse(&s.cli);
    let Some(command) = cli.context_command() else {
        return unavailable("unsupported");
    };
    if !t.probe.tmux_backed(s.pid) {
        return unavailable("no_tmux");
    }
    if t.probe.host_pane(s.pid, &s.name).is_some() {
        return unavailable("nested");
    }
    if t.probe.busy(&s.name, &s.cli) == Some(true) {
        return unavailable("busy");
    }
    match t.tmux.pane_is_masked_input(&s.name) {
        Some(false) => {}
        Some(true) => return unavailable("masked"),
        None => return unavailable("mask_unknown"),
    }
    let sent = t.tmux.send_text(
        &s.name,
        command,
        Duration::from_secs_f64(cli.input_settle_delay()),
        MaskGuard::RefuseMasked,
    );
    if sent.is_err() {
        return unavailable("send_failed");
    }
    std::thread::sleep(settle);
    // Python `strip_ansi(tmux_capture(...) or "")`: okunamayan ekran boş metin
    let text = t
        .tmux
        .capture_plain(&s.name, CAPTURE_LINES)
        .unwrap_or_default();
    if cli.context_needs_dismiss() {
        let _ = t
            .tmux
            .send_special_key(&s.name, "Escape", MaskGuard::RefuseMasked);
    }
    let entries = match cli.parse_context_text(&text) {
        Some(e) if !e.is_empty() => e,
        _ => return unavailable("parse_failed"),
    };
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(true));
    m.insert("available".into(), Json::Bool(true));
    m.insert(
        "entries".into(),
        Json::Array(
            entries
                .into_iter()
                .map(|e| {
                    let mut o = Map::new();
                    o.insert("label".into(), Json::Str(e.label));
                    o.insert("percent".into(), Json::Str(e.percent));
                    o.insert("detail".into(), Json::Str(e.detail));
                    Json::Object(o)
                })
                .collect(),
        ),
    );
    Json::Object(m)
}

/// `POST /api/context` (yerel dal).
pub struct ContextHook(pub Arc<Term>);

impl RouteHook for ContextHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == PATH && local_and_unsigned(view))
            .then_some(BODY_LIMIT)
    }

    /// Bu yol yalnız `handle_or_pass_body` ile işlenir (`may_pass_body`); `handle` çağrılmaz.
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
            // Python `str(data.get("name", "")).strip()`: metin olmayan dolu değer Python'a
            let name = match m.get("name") {
                None => String::new(),
                Some(Json::Str(s)) => cops_state::pycompat::strip(s).to_string(),
                Some(_) => return None,
            };
            if name.is_empty() {
                return Some(json(400, &err(en, Key::NameRequired, "", "")));
            }
            let t = self.0.clone();
            let result =
                tokio::task::spawn_blocking(move || do_context(&t, &name, en, SETTLE)).await;
            Some(match result {
                Ok(v) => json(200, &v),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoSessions;
    use cops_tmux::Tmux;

    async fn call(body: &str) -> Option<(u16, String)> {
        let t = Term::new(Box::new(NoSessions), Tmux::with_socket("cxet-context-unit"));
        let hook = ContextHook(t);
        hook.handle_or_pass_body(RouteRequest {
            view: RequestView {
                method: "POST".into(),
                path: PATH.into(),
                raw_query: String::new(),
                headers: vec![],
                client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
                peer_loopback: true,
            },
            body: Ok(bytes::Bytes::from(body.to_string())),
            https: false,
        })
        .await
        .map(|r| (r.status, String::from_utf8(r.body).unwrap()))
    }

    #[tokio::test]
    async fn body_rules_match_python() {
        let (st, b) = call("{}").await.unwrap();
        assert_eq!(st, 400);
        assert!(b.contains("name_required"));
        let (st, b) = call(r#"{"name": "  ", "lang": "en"}"#).await.unwrap();
        assert_eq!((st, b.contains("name is required")), (400, true));
        let (st, b) = call(r#"{"name": "yok"}"#).await.unwrap();
        assert_eq!(st, 200);
        assert!(b.contains("not_running"));
        // Python'a bırakılanlar: uzak host, metin olmayan ad, nesne olmayan/bozuk gövde
        assert!(call(r#"{"name": "a", "host": "node_b"}"#).await.is_none());
        assert!(call(r#"{"name": 5}"#).await.is_none());
        assert!(call("[1]").await.is_none());
        assert!(call("{bozuk").await.is_none());
        assert!(call(r#"{"name": "yok", "host": "local"}"#).await.is_some());
    }
}
