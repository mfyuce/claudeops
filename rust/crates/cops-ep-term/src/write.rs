//! Dalga 3 C2: terminal YAZMA uçları, yerel dal: `POST /api/term/input|key|raw|resize|set-mode` (web.py `_term_input`,
//! `_term_key`, `_term_raw`, `_term_resize`, `_term_set_mode` + `term_dedup`).
//!
//! Kurallar (CLAUDE.md "tmux"; her biri `tests/write_tmux.rs`te ayrı sınanır):
//! * hedef HER ZAMAN çözülen TAM oturum adı + [`cops_tmux::exact_target`] (`=ad:`): ön ek eşleşmesi yanlış oturuma yazardı;
//!   çözüm her istekte TAZE (önbellek yok: yazma tek atımlık kullanıcı eylemi);
//! * metin/tuş verisi argv'ye GİRMEZ: `cops-tmux` stdin tamponu (`load-buffer -` + `paste-buffer`) kullanır;
//! * pane copy-mode'a sokulmaz, `capture-pane` çıktısı önce `strip_ansi` (set-mode okuması `cops-tmux`ten);
//! * maskeli giriş: insanın panelden yazdığı girdi `MaskGuard::UserTyped` (parola yazmak meşru, Python `guard=False`);
//!   MOTORUN yazdığı (`auto:true`, yalnız `/api/term/input`) girdi [`do_input_auto`]: maske kesin değilse `mask_blocked`, açık diyalog varsa `question_open`;
//! * `resize`: oturuma tmux istemcisi bağlıysa red (`watch.SizeFollower` sözleşmesi).
//!
//! Python'a BIRAKILAN istekler ([`RouteHook::handle_or_pass_body`] `None`): gövde nesne değil / bozuk, `host` yerel değil,
//! `exact:true`, `name`/`text`/`data`/`key`/`mode` metin değil (Python `str()` yorumu), imzalı iletim başlığı.
//! Aynı gövde Python'a bayt bayt iletilir (C0). Python'un `term_dedup` tablosu ile BU tablo ayrıdır: aile tek SIGHUP ile
//! geçer (Y1); devir anında iki tablo arasında yeniden teslim aynı tuşu iki kez yazabilir (kabul edilen risk, `docs/rs-ep-term.md`).
use crate::err::{err, Key};
use crate::resolve::{term_resolve_exact_with, term_resolve_with, Target};
use crate::{local_and_unsigned, Term};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, Map};
use cops_tmux::{MaskGuard, ALLOWED_SPECIAL_KEYS};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const INPUT_PATH: &str = "/api/term/input";
pub const KEY_PATH: &str = "/api/term/key";
pub const RAW_PATH: &str = "/api/term/raw";
pub const RESIZE_PATH: &str = "/api/term/resize";
pub const SET_MODE_PATH: &str = "/api/term/set-mode";
pub const PATHS: [&str; 5] = [INPUT_PATH, KEY_PATH, RAW_PATH, RESIZE_PATH, SET_MODE_PATH];

/// web.py `MAX_JSON_BODY_BYTES`.
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// web.py `MAX_TERM_RAW_CHARS`.
pub const MAX_RAW_CHARS: usize = 8192;
/// web.py `_MODE_CYCLE_MAX_PRESSES` / `_MODE_CYCLE_POLL_DELAY`.
const MODE_MAX_PRESSES: usize = 8;
const MODE_POLL_DELAY: Duration = Duration::from_millis(600);
/// `_term_set_mode` okuması: `tmux_capture(lines=2000)`.
const MODE_CAPTURE_LINES: u32 = 2000;

/// `term_dedup`: aynı `(yol, ad, input_id)` üçlüsü TTL içinde ikinci kez yazılmaz.
pub const DEDUP_TTL: Duration = Duration::from_secs(300);
pub const DEDUP_MAX: usize = 4096;
const DEDUP_MAX_ID: usize = 64;

#[derive(Default)]
pub struct Dedup {
    seen: Mutex<HashMap<(String, String, String), Instant>>,
}

impl Dedup {
    /// `term_dedup.valid_id`.
    pub fn valid_id(v: Option<&Json>) -> Option<String> {
        let s = v?.as_str()?;
        let n = s.chars().count();
        (n > 0 && n <= DEDUP_MAX_ID && !s.contains(' ') && s.chars().all(|c| !c.is_control()))
            .then(|| s.to_string())
    }

    /// `true` = yeni (işle), `false` = yakın zamanda görülmüş tekrar (yazma).
    pub fn claim(&self, path: &str, name: &str, id: &str, now: Instant) -> bool {
        let mut m = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        if m.len() >= DEDUP_MAX || (!m.is_empty() && m.len().is_multiple_of(64)) {
            m.retain(|_, t| now.saturating_duration_since(*t) <= DEDUP_TTL);
            if m.len() >= DEDUP_MAX {
                if let Some(k) = m.keys().next().cloned() {
                    m.remove(&k);
                }
            }
        }
        let key = (path.to_string(), name.to_string(), id.to_string());
        if let Some(t) = m.get(&key) {
            if now.saturating_duration_since(*t) <= DEDUP_TTL {
                return false;
            }
        }
        m.insert(key, now);
        true
    }

    pub fn release(&self, path: &str, name: &str, id: &str) {
        self.seen
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&(path.to_string(), name.to_string(), id.to_string()));
    }
}

// ---- hata şablonları (web.py ERR; tests/write_parity.rs Python metniyle karşılaştırır) -----------------------------------

/// `str.format` ile aynı tek geçişli yer tutucu doldurma (değer yorumlanmaz).
fn fill(tpl: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut rest = tpl;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) => match params.iter().find(|(k, _)| *k == &after[..j]) {
                Some((_, v)) => {
                    out.push_str(v);
                    rest = &after[j + 1..];
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            },
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Bu uçlara özgü hata anahtarları (`code`, tr, en).
pub const WRITE_ERRORS: [(&str, &str, &str); 18] = [
    (
        "nested_not_foreground",
        "{name}: {session} içinde ön planda değil (askıda ya da arka planda); yazılan kabukta çalışırdı, gönderilmedi",
        "{name}: not in the foreground inside {session} (suspended or background); the text would run in the shell, not sent",
    ),
    (
        "nested_unsupported",
        "{name}: {session} içinde elle açılmış; bu eylem desteklenmiyor (terminalden elle yapın)",
        "{name}: started by hand inside {session}; this action is not supported (do it from the terminal)",
    ),
    (
        "term_mask_blocked",
        "{name}: pane parola bekliyor olabilir (durum kesin değil), otomatik gönderim yapılmadı",
        "{name}: the pane may be waiting for a password (state not certain), automatic send skipped",
    ),
    (
        "question_open",
        "{name}: oturum bir diyalogda cevap bekliyor; mesaj diyaloğa yazılacağı için gönderilmedi. Önce soruyu cevaplayın ya da kapatın.",
        "{name}: the session is waiting on a dialog; the message would be typed into it, so it was not sent. Answer or dismiss the dialog first.",
    ),
    (
        "resize_attached",
        "{name}: oturuma bağlı bir terminal istemcisi var; boyutu onun penceresi belirler, mirror boyutlandırmaz",
        "{name}: a terminal client is attached; its window decides the size, the mirror will not resize",
    ),
    (
        "resize_bad_size",
        "{name}: geçersiz boyut (sütun 20-500, satır 5-200)",
        "{name}: invalid size (columns 20-500, rows 5-200)",
    ),
    ("invalid_key", "geçersiz tuş", "invalid key"),
    (
        "term_raw_too_long",
        "canlı yazma: tek seferde en fazla {limit} karakter gönderilebilir",
        "live typing: at most {limit} characters can be sent at once",
    ),
    (
        "mode_cycle_unsupported",
        "{name}: {cli} CLI'ında canlı izin-modu değiştirme yok (Shift+Tab döngüsü sadece claude'da tanımlı)",
        "{name}: the {cli} CLI has no live permission-mode switching (the Shift+Tab cycle is only defined for claude)",
    ),
    (
        "mode_not_cyclable",
        "{mode}: Shift+Tab döngüsüyle hedeflenemez (canlıyken sadece şunlar: {modes}) — diğer modlar için session'ı o modla yeniden başlatın",
        "{mode}: not reachable via the Shift+Tab cycle (live-changeable ones: {modes}) — for other modes, restart the session with that mode",
    ),
    (
        "mode_cycle_unreachable",
        "{name}: {mode} bu session'ın Shift+Tab döngüsünde yok — tam tur atıldı, başlangıç moduna ({current}) geri dönüldü, hiçbir şey değişmedi",
        "{name}: {mode} isn't in this session's Shift+Tab cycle — went a full loop and came back to the starting mode ({current}), nothing changed",
    ),
    (
        "mode_cycle_failed",
        "{name}: {mode} moduna ulaşılamadı (şu an: {current}) — CLI'nin döngüsü bu session için farklı olabilir, terminalden elle Shift+Tab deneyin",
        "{name}: couldn't reach {mode} mode (currently: {current}) — this session's cycle may differ, try Shift+Tab manually from the terminal",
    ),
    (
        "window_already_attached",
        "{name}: zaten bağlı {count} pencere var — ikincisi yeni bir session AÇMAZ, aynı ekranı aynalar (tmux pane'i istemcilere göre yeniden boyutlandırır). Pencereyi bulamıyorsanız önce masaüstlerine bakın; yine de istiyorsanız istek `force` ile gönderilmeli",
        "{name}: {count} window(s) already attached — a second one does NOT open a new session, it mirrors the same screen (and tmux resizes the pane to fit the clients). Check your other desktops first; send the request with `force` if you really want another one",
    ),
    (
        "mirror_local",
        "{name}: yerel session'ın zaten kendi terminal penceresi var (mirror yalnız uzak host session'ları içindir); penceresi yoksa \"pencere aç\" kullanın",
        "{name}: a local session already has its own terminal window (mirror is for remote-host sessions only); if it has none, use \"open window\"",
    ),
    (
        "mirror_bad_target",
        "{name}: geçersiz host/ad (harf, rakam, _ . - dışında karakter var)",
        "{name}: invalid host/name (characters other than letters, digits, _ . -)",
    ),
    (
        "unknown_host",
        "{name}: kayıtlı bir uzak host değil",
        "{name}: not a registered remote host",
    ),
    (
        "no_x11",
        "X11 display bulunamadı (Wayland'da çalışmaz)",
        "X11 display not found (doesn't work on Wayland)",
    ),
    (
        "mirror_launch_failed",
        "{name}: mirror penceresi açılamadı (gnome-terminal/DISPLAY sorunu olabilir)",
        "{name}: couldn't open the mirror window (could be a gnome-terminal/DISPLAY issue)",
    ),
];

/// web.py `_err(lang, code, **params)` (bu dosyanın anahtarları).
pub fn werr(en: bool, code: &str, params: &[(&str, &str)]) -> Json {
    let (_, tr, enm) = WRITE_ERRORS
        .iter()
        .find(|(c, _, _)| *c == code)
        .copied()
        .unwrap_or((code, "", ""));
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert(
        "error".into(),
        Json::Str(fill(if en { enm } else { tr }, params)),
    );
    m.insert("code".into(), Json::Str(code.into()));
    Json::Object(m)
}

fn ok() -> Json {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(true));
    Json::Object(m)
}

fn with(mut v: Json, k: &str, x: Json) -> Json {
    if let Some(m) = v.as_object_mut() {
        m.insert(k.into(), x);
    }
    v
}

fn is_ok(v: &Json) -> bool {
    v.get("ok").and_then(Json::as_bool) == Some(true)
}

// ---- işleyiciler (bloklayıcı; spawn_blocking'te) ---------------------------------------------------------------------

/// Çözülmüş hedef ya da Python'un döndüreceği hata çerçevesi. Çözüm TAZE ve çok kullanıcıda yalnız tam ad.
pub(crate) fn resolve(t: &Term, name: &str, en: bool) -> Result<Target, Json> {
    resolve_x(t, name, en, false)
}

/// `exact`: Python `_term_resolve(exact=True)` (yalnız `/api/term/input` `exact:true`): tam ad değilse `no_exact_match`.
fn resolve_x(t: &Term, name: &str, en: bool, exact: bool) -> Result<Target, Json> {
    let base = !t.cache.is_exact_only();
    let r = if exact {
        term_resolve_exact_with(&*t.probe, name, en, base)
    } else {
        term_resolve_with(&*t.probe, name, en, base)
    };
    match r {
        Ok(Ok(target)) => Ok(target),
        Ok(Err(e)) => Err(e),
        // Python: tarama istisnası 500 verir; burada da hata çerçevesi değil, çağıran 500 görsün
        Err(e) => Err(err(en, Key::NotRunning, &format!("{name} ({e})"), "")),
    }
}

/// Python `_not_foreground`: içerideki CLI ön planda değilse yazılan her şey KABUKTA çalışırdı.
fn not_foreground(target: &Target, name: &str, en: bool) -> Option<Json> {
    let host = target.host.as_ref().filter(|h| !h.foreground)?;
    Some(werr(
        en,
        "nested_not_foreground",
        &[("name", name), ("session", &host.session)],
    ))
}

fn gone(en: bool, name: &str) -> Json {
    err(en, Key::TermSessionGone, name, "")
}

pub fn do_input(t: &Term, name: &str, text: &str, en: bool) -> Json {
    do_input_x(t, name, text, en, false)
}

/// [`do_input`] + `exact:true` (yalnız tam ad).
pub fn do_input_x(t: &Term, name: &str, text: &str, en: bool, exact: bool) -> Json {
    let target = match resolve_x(t, name, en, exact) {
        Ok(x) => x,
        Err(e) => return e,
    };
    if let Some(e) = not_foreground(&target, name, en) {
        return e;
    }
    let cli = cops_providers::Cli::parse(&target.cli);
    let prepared = cli.prepare_input(text);
    let settle = Duration::from_secs_f64(cli.input_settle_delay());
    match t
        .tmux
        .send_text(&target.name, &prepared, settle, MaskGuard::UserTyped)
    {
        Ok(()) => {
            t.notify_activity();
            ok()
        }
        Err(_) => gone(en, name),
    }
}

/// `_term_input(auto=True)`: metni insan değil MOTOR yolluyor (TBD#367): parola durumu "gizli girdi yok" diye KESİN değilse
/// (`pane_is_masked_input` `Some(false)` değil) gönderilmez; açık diyalog varsa (`open_dialog_reason`) gönderilmez.
/// Sıra Python'la aynı: çözüm, maske, diyalog, gönderim (`MaskGuard::RefuseMasked`: gönderime en yakın ikinci yoklama).
pub fn do_input_auto(t: &Term, name: &str, text: &str, en: bool) -> Json {
    do_input_auto_x(t, name, text, en, false)
}

/// [`do_input_auto`] + `exact:true` (yalnız tam ad).
pub fn do_input_auto_x(t: &Term, name: &str, text: &str, en: bool, exact: bool) -> Json {
    let target = match resolve_x(t, name, en, exact) {
        Ok(x) => x,
        Err(e) => return e,
    };
    if let Some(host) = &target.host {
        // motor metni elle açılmış CLI'ye gitmez
        return werr(
            en,
            "nested_unsupported",
            &[("name", name), ("session", &host.session)],
        );
    }
    if t.tmux.pane_is_masked_input(&target.name) != Some(false) {
        return with(
            werr(en, "term_mask_blocked", &[("name", name)]),
            "code",
            Json::Str("mask_blocked".into()),
        );
    }
    if !t.probe.open_dialog(&target.name).is_empty() {
        return werr(en, "question_open", &[("name", name)]);
    }
    let cli = cops_providers::Cli::parse(&target.cli);
    let prepared = cli.prepare_input(text);
    let settle = Duration::from_secs_f64(cli.input_settle_delay());
    match t
        .tmux
        .send_text(&target.name, &prepared, settle, MaskGuard::RefuseMasked)
    {
        Ok(()) => {
            t.notify_activity();
            ok()
        }
        Err(_) => gone(en, name),
    }
}

pub fn do_key(t: &Term, name: &str, key: &str, en: bool) -> Json {
    if !ALLOWED_SPECIAL_KEYS.contains(&key) {
        return werr(en, "invalid_key", &[]);
    }
    let target = match resolve(t, name, en) {
        Ok(x) => x,
        Err(e) => return e,
    };
    if let Some(e) = not_foreground(&target, name, en) {
        return e;
    }
    match t
        .tmux
        .send_special_key(&target.name, key, MaskGuard::UserTyped)
    {
        Ok(()) => {
            t.notify_activity();
            ok()
        }
        Err(_) => gone(en, name),
    }
}

pub fn do_raw(t: &Term, name: &str, data: &str, en: bool) -> Json {
    if data.is_empty() {
        return ok();
    }
    if data.chars().count() > MAX_RAW_CHARS {
        return werr(
            en,
            "term_raw_too_long",
            &[("limit", &MAX_RAW_CHARS.to_string())],
        );
    }
    let target = match resolve(t, name, en) {
        Ok(x) => x,
        Err(e) => return e,
    };
    if let Some(e) = not_foreground(&target, name, en) {
        return e;
    }
    match t.tmux.send_raw(&target.name, data, MaskGuard::UserTyped) {
        Ok(()) => {
            t.notify_activity();
            ok()
        }
        Err(_) => gone(en, name),
    }
}

/// `cols`/`rows`: yalnız JSON tam sayı (Python `isinstance(int)`, bool ve `80.0` değil).
pub fn do_resize(
    t: &Term,
    name: &str,
    cols: Option<&Json>,
    rows: Option<&Json>,
    release: bool,
    en: bool,
) -> Json {
    let target = match resolve(t, name, en) {
        Ok(x) => x,
        Err(e) => return e,
    };
    if release {
        let released = t.tmux.release_size(&target.name).is_ok();
        return with(ok(), "released", Json::Bool(released));
    }
    let dim = |v: Option<&Json>, lo: i64, hi: i64| match v {
        Some(Json::Int(n)) if (lo..=hi).contains(n) => Some(*n as u32),
        _ => None,
    };
    let (Some(c), Some(r)) = (dim(cols, 20, 500), dim(rows, 5, 200)) else {
        return werr(en, "resize_bad_size", &[("name", name)]);
    };
    match t.tmux.client_count(&target.name) {
        Ok(0) => {}
        _ => return werr(en, "resize_attached", &[("name", name)]),
    }
    if t.tmux.resize_window(&target.name, c, r).is_err() {
        return gone(en, name);
    }
    t.notify_activity();
    with(
        with(ok(), "cols", Json::Int(i64::from(c))),
        "rows",
        Json::Int(i64::from(r)),
    )
}

pub fn do_set_mode(t: &Term, name: &str, target_mode: &str, en: bool) -> Json {
    let target = match resolve(t, name, en) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let cli = cops_providers::Cli::parse(&target.cli);
    let cyclable = cli.cyclable_modes();
    if cyclable.is_empty() {
        return werr(
            en,
            "mode_cycle_unsupported",
            &[("name", name), ("cli", &target.cli)],
        );
    }
    if !cyclable.contains(&target_mode) {
        return werr(
            en,
            "mode_not_cyclable",
            &[("mode", target_mode), ("modes", &cyclable.join("/"))],
        );
    }
    if let Some(e) = not_foreground(&target, name, en) {
        return e;
    }
    let detect = |t: &Term| -> Option<&'static str> {
        let text = t.tmux.capture(&target.name, MODE_CAPTURE_LINES).ok()?;
        crate::mode::detect(&text, &target.cli)
    };
    let start = detect(t);
    let mode_json = |m: Option<&str>| m.map_or(Json::Null, |m| Json::Str(m.into()));
    if start == Some(target_mode) {
        return with(
            with(ok(), "mode", mode_json(start)),
            "presses",
            Json::Int(0),
        );
    }
    let mut current = start;
    for i in 0..MODE_MAX_PRESSES {
        if t.tmux
            .send_special_key(&target.name, "BTab", MaskGuard::UserTyped)
            .is_err()
        {
            return gone(en, name);
        }
        std::thread::sleep(MODE_POLL_DELAY);
        current = detect(t);
        if current == Some(target_mode) {
            return with(
                with(ok(), "mode", mode_json(current)),
                "presses",
                Json::Int(i as i64 + 1),
            );
        }
        if start.is_some() && current == start {
            return werr(
                en,
                "mode_cycle_unreachable",
                &[
                    ("name", name),
                    ("mode", target_mode),
                    ("current", current.unwrap_or("?")),
                ],
            );
        }
    }
    werr(
        en,
        "mode_cycle_failed",
        &[
            ("name", name),
            ("mode", target_mode),
            ("current", current.unwrap_or("?")),
        ],
    )
}

// ---- kanca ---------------------------------------------------------------------------------------------------------

/// Bir yazma ucu. Beşi de `RouteTable::post` (panel kimliği vekilde) + `may_pass_body`.
pub struct WriteHook {
    term: Arc<Term>,
    path: &'static str,
}

impl WriteHook {
    pub fn new(term: Arc<Term>, path: &'static str) -> WriteHook {
        debug_assert!(PATHS.contains(&path));
        WriteHook { term, path }
    }
}

/// Gövdeden alınan, Python `str(data.get(k, ""))` ile aynı yorumlanabilen metin; metin olmayan dolu değer `Err(())` =
/// Python'a bırak. Yok/`null`: Python `str(None)` = `"None"` olurdu, bu yüzden `null` da Python'a.
fn text_field(m: &Map, k: &str) -> Result<String, ()> {
    match m.get(k) {
        None => Ok(String::new()),
        Some(Json::Str(s)) => Ok(s.clone()),
        Some(_) => Err(()),
    }
}

/// Python `str.strip()`.
fn strip(s: &str) -> String {
    cops_state::pycompat::strip(s).to_string()
}

impl RouteHook for WriteHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == self.path && local_and_unsigned(view))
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
                // Python: 2 MiB aşımı `geçersiz/aşırı büyük istek gövdesi` 400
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
            // Yerel olmayan `host`, exact/auto: Python
            let host = match m.get("host") {
                None | Some(Json::Null) => String::new(),
                Some(Json::Str(s)) => strip(s),
                Some(v) if !v.truthy() => String::new(),
                Some(_) => return None,
            };
            if !(host.is_empty() || host == "local") {
                return None;
            }
            // `exact:true` yalnız `/api/term/input` okur (Python `_term_input(exact=...)`); diğer yollar yok sayar
            let exact =
                self.path == INPUT_PATH && m.get("exact").and_then(Json::as_bool) == Some(true);
            // Python `auto=data.get("auto") is True`; yalnız `/api/term/input` okur
            let auto = self.path == INPUT_PATH && m.get("auto") == Some(&Json::Bool(true));
            let en = m.get("lang").and_then(Json::as_str) == Some("en");
            let name = strip(&text_field(&m, "name").ok()?);
            let path = self.path;
            let dedup_path = matches!(path, INPUT_PATH | KEY_PATH | RAW_PATH);
            let iid = Dedup::valid_id(m.get("input_id"));
            if let (true, Some(id)) = (dedup_path && !name.is_empty(), iid.as_deref()) {
                if !self.term.dedup.claim(path, &name, id, Instant::now()) {
                    let mut dup = Map::new();
                    dup.insert("ok".into(), Json::Bool(true));
                    dup.insert("dup".into(), Json::Bool(true));
                    return Some(json(200, &Json::Object(dup)));
                }
            }
            if name.is_empty() {
                return Some(json(400, &err(en, Key::NameRequired, "", "")));
            }
            // Alanlar: Python'a bırakma kararı claim'den ÖNCE verilemez ama alan okuma yan etkisizdir; claim yapıldıysa
            // bırakmak çift yazım riski doğurur, bu yüzden alanlar claim'den önce doğrulanır.
            let fields = Fields::read(path, &m, auto, exact).ok();
            let Some(fields) = fields else {
                if let (true, Some(id)) = (dedup_path, iid.as_deref()) {
                    self.term.dedup.release(path, &name, id);
                }
                return None;
            };
            let t = self.term.clone();
            let n = name.clone();
            let result = tokio::task::spawn_blocking(move || fields.run(&t, &n, en)).await;
            let result = match result {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("copsd: {path}: görev düştü: {e}");
                    if let (true, Some(id)) = (dedup_path, iid.as_deref()) {
                        self.term.dedup.release(path, &name, id);
                    }
                    return Some(RouteResponse::error(500, "internal error"));
                }
            };
            if let (true, Some(id)) = (dedup_path, iid.as_deref()) {
                if !is_ok(&result) {
                    self.term.dedup.release(path, &name, id);
                }
            }
            Some(json(200, &result))
        })
    }
}

fn json(status: u16, v: &Json) -> RouteResponse {
    let mut r = cops_ep_state::json_response(v);
    r.status = status;
    r
}

/// Yol başına gövde alanları (yalnız metin/tam sayı; başkası Python'a).
enum Fields {
    Input(String, bool),
    InputAuto(String, bool),
    Key(String),
    Raw(String),
    Resize {
        cols: Option<Json>,
        rows: Option<Json>,
        release: bool,
    },
    SetMode(String),
}

impl Fields {
    fn read(path: &str, m: &Map, auto: bool, exact: bool) -> Result<Fields, ()> {
        Ok(match path {
            INPUT_PATH if auto => Fields::InputAuto(text_field(m, "text")?, exact),
            INPUT_PATH => Fields::Input(text_field(m, "text")?, exact),
            KEY_PATH => Fields::Key(text_field(m, "key")?),
            RAW_PATH => Fields::Raw(text_field(m, "data")?),
            RESIZE_PATH => Fields::Resize {
                cols: m.get("cols").cloned(),
                rows: m.get("rows").cloned(),
                release: m.get("release").is_some_and(Json::truthy),
            },
            _ => Fields::SetMode(text_field(m, "mode")?),
        })
    }

    fn run(self, t: &Term, name: &str, en: bool) -> Json {
        match self {
            Fields::Input(x, e) => do_input_x(t, name, &x, en, e),
            Fields::InputAuto(x, e) => do_input_auto_x(t, name, &x, en, e),
            Fields::Key(x) => do_key(t, name, &x, en),
            Fields::Raw(x) => do_raw(t, name, &x, en),
            Fields::Resize {
                cols,
                rows,
                release,
            } => do_resize(t, name, cols.as_ref(), rows.as_ref(), release, en),
            Fields::SetMode(x) => do_set_mode(t, name, &x, en),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_is_single_pass_and_keeps_unknown_braces() {
        assert_eq!(
            fill("{name}: {x} {a}", &[("name", "{a}"), ("a", "Z")]),
            "{a}: {x} Z"
        );
        assert_eq!(fill("a { b", &[]), "a { b");
    }

    #[test]
    fn dedup_claims_once_and_release_reopens() {
        let d = Dedup::default();
        let t0 = Instant::now();
        assert!(d.claim("/p", "a", "1", t0));
        assert!(!d.claim("/p", "a", "1", t0));
        assert!(d.claim("/p", "ab", "1", t0), "başka ad ayrı kayıt");
        assert!(d.claim("/q", "a", "1", t0), "başka yol ayrı kayıt");
        d.release("/p", "a", "1");
        assert!(d.claim("/p", "a", "1", t0));
        assert!(d.claim("/p", "a", "1", t0 + DEDUP_TTL + Duration::from_secs(1)));
    }

    #[test]
    fn valid_id_rules_like_python() {
        let s = |x: &str| Json::Str(x.into());
        assert_eq!(Dedup::valid_id(Some(&s("abc"))).as_deref(), Some("abc"));
        assert_eq!(Dedup::valid_id(Some(&s(""))), None);
        assert_eq!(Dedup::valid_id(Some(&s("a b"))), None);
        assert_eq!(Dedup::valid_id(Some(&s("a\nb"))), None);
        assert_eq!(Dedup::valid_id(Some(&s(&"x".repeat(65)))), None);
        assert_eq!(Dedup::valid_id(Some(&Json::Int(5))), None);
        assert_eq!(Dedup::valid_id(None), None);
    }
}
