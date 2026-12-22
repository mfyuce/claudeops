//! `_v1_chat_completion` planlayıcısı (B2): doğrulama, oturum çözümü, baseline, gönderim, bekleme, yanıt kurma. Dış dünya
//! [`V1Host`]ta (gerçek uygulama sonraki dilim: cops-ep-term çözümü + cops-tmux gönderim + `cops-turns`). Bağ yok.

use crate::{
    completion, dialog_open, no_conversation, parse_request, reply_timeout, resolve_failed,
    send_failed, session_busy, stream_chunks, transcript_unreadable, Reply,
};
use cops_providers::pyjson::Py;
use cops_state::Json;

/// Çözülmüş oturum (`Session`in kullanılan alanları).
#[derive(Debug, Clone)]
pub struct Sess {
    pub name: String,
    pub sid: Option<String>,
    pub cwd: String,
    /// `Session.cli` (sağlayıcı adı).
    pub cli: String,
}

pub trait V1Host {
    /// `provider.last_exchange` değeri.
    type Exchange;
    /// `provider.snapshot_for_live_sid` değeri.
    type Snap;
    /// `_term_resolve(model, lang="en")`: `Err(err.get("error") or "")`.
    fn resolve(&self, model: &str) -> Result<Sess, String>;
    fn has_conversation(&self, s: &Sess) -> bool;
    /// `provider.last_exchange(s.cwd, s.sid)`; `None` = transkript okunamaz.
    fn baseline(&self, s: &Sess) -> Option<Self::Exchange>;
    /// YALNIZ `s.sid` yokken çağrılır.
    fn snapshot(&self, s: &Sess) -> Self::Snap;
    /// `open_dialog_reason(..., strict=True)`: boş değilse tuş BASILMAZ (açık diyalog ya da denetlenemedi).
    fn blocked(&self, s: &Sess) -> String;
    /// `turns.reply_marker(provider, s.cwd, s.sid)`: gönderimden ÖNCE alınır.
    fn reply_marker(&self, s: &Sess) -> Option<String>;
    /// `tmux_send_keys(name, prepare_input(text), settle_delay=...)`.
    fn send(&self, s: &Sess, text: &str) -> bool;
    /// `turns.wait_for_reply(s, provider, baseline, live_snapshot, baseline_marker=)`.
    fn wait(
        &self,
        s: &Sess,
        baseline: &Self::Exchange,
        snap: Option<&Self::Snap>,
        baseline_marker: Option<String>,
    ) -> Option<String>;
    /// Oturum başına kilit (düşünce bırakılır). `None` = süresi içinde alınamadı: mesaj GÖNDERİLMEZ (Python sınırsız
    /// bekler; copsd'de vekil isteği süreyle keser, kesilen istek mesajını sonradan yazmamalı).
    fn lock(&self, name: &str) -> Option<Box<dyn std::any::Any>>;
    /// Gönderimden hemen önce: isteğin cevabını bekleyen kalmayacak kadar geç mi (`true` = gönderme).
    fn too_late(&self) -> bool {
        false
    }
    /// `"chatcmpl-" + secrets.token_hex(12)`.
    fn new_id(&self) -> String;
    /// `int(time.time())`.
    fn now(&self) -> i64;
}

/// Sonuç: tek JSON gövde ya da SSE parça dizisi (durum 200).
#[derive(Debug, Clone)]
pub enum Out {
    Json(Reply),
    Stream(Vec<Json>),
}

pub fn chat_completion<H: V1Host>(host: &H, data: &Py) -> Out {
    let req = match parse_request(data) {
        Ok(r) => r,
        Err(rep) => return Out::Json(rep),
    };
    let model = req.model;
    let s = match host.resolve(&model) {
        Ok(s) => s,
        Err(e) => return Out::Json(resolve_failed(&e, &model)),
    };
    if !host.has_conversation(&s) {
        return Out::Json(no_conversation(&model));
    }
    let Some(_guard) = host.lock(&s.name) else {
        return Out::Json(session_busy(&s.name));
    };
    let Some(baseline) = host.baseline(&s) else {
        return Out::Json(transcript_unreadable(&model));
    };
    let snap = s.sid.is_none().then(|| host.snapshot(&s));
    let blocked = host.blocked(&s);
    if !blocked.is_empty() {
        return Out::Json(dialog_open(&s.name, &blocked));
    }
    let marker = host.reply_marker(&s);
    if host.too_late() {
        return Out::Json(session_busy(&s.name));
    }
    if !host.send(&s, &req.user_text) {
        return Out::Json(send_failed(&s.name));
    }
    let Some(reply) = host.wait(&s, &baseline, snap.as_ref(), marker) else {
        return Out::Json(reply_timeout(&model));
    };
    let (id, created) = (host.new_id(), host.now());
    if req.want_stream {
        Out::Stream(stream_chunks(&id, created, &model, &reply))
    } else {
        Out::Json(completion(&id, created, &model, &reply))
    }
}
