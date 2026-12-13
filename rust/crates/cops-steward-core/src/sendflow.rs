//! Oturuma gönderim ve teslim doğrulaması (C8a): `py/claudeops/commands/web_steward.py`nin `_pane_norm`, `_send_verified`,
//! ucli yardımcıları (`ucli_shorten_text`, `_UCLI_STUCK`/`_ucli_stuck_update`, `_ucli_box_text`, `_ucli_box_recheck`),
//! `_box_has_typed_input`, `_note_send_result`/`_SEND_FAILS`, `_send_fail_result` ve `_recover_dialog`un KAYIT/BİLDİRİM kararı.
//!
//! TASARIM: çekirdek pane'i AYRIŞTIRMAZ. `tmux_capture`, `strip_ansi` ve `input_box` (Rust'ta `cops-tmux::text`) çağıranda
//! (motor) kalır; makineler ÖNCEDEN ayrıştırılmış gözlem alır (`PaneObs`, ucli için `strip_ansi` uygulanmış capture metni) ve
//! "adım" döndürür: her yoklamada gözlem ver, eylemi (bekle / boşluk+Enter / Enter / yeniden gönder / sonuç) al. G/Ç, uyku
//! (`DELIVERY_VERIFY_DELAY` vb.), tmux yazımı, ntfy ve olay yazımı çağıranda kalır.
//!
//! Tüm metin dilimleri (`[:40]`, `[:120]`, `[:160]`) Python karakter (kod noktası) birimiyle.

use crate::pyc;
use fancy_regex::Regex;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

type Doc = Map<String, Value>;

// ── sabitler ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// py: web_steward.DELIVERY_VERIFY_POLLS
pub const DELIVERY_VERIFY_POLLS: u32 = 12;
/// py: web_steward.DELIVERY_VERIFY_DELAY (saniye; her yoklamadan ÖNCE uyunur)
pub const DELIVERY_VERIFY_DELAY: f64 = 1.0;
/// py: web_steward.DELIVERY_MAX_ENTERS
pub const DELIVERY_MAX_ENTERS: u32 = 3;
/// py: web_steward.DELIVERY_NUDGE_DELAY (boşluk ile Enter arası, saniye)
pub const DELIVERY_NUDGE_DELAY: f64 = 0.3;
/// py: web_steward.DELIVERY_MAX_RESENDS
pub const DELIVERY_MAX_RESENDS: u32 = 2;
/// py: web_steward.UCLI_BOX_CHECK_DELAY (her kutu yoklamasından önce, saniye)
pub const UCLI_BOX_CHECK_DELAY: f64 = 0.8;
/// py: web_steward.UCLI_BOX_POLLS
pub const UCLI_BOX_POLLS: u32 = 20;
/// py: web_steward.UCLI_BOX_EMPTY_OK
pub const UCLI_BOX_EMPTY_OK: u32 = 5;
/// py: web_steward.UCLI_BOX_MAX_ENTERS
pub const UCLI_BOX_MAX_ENTERS: u32 = 3;
/// py: web_steward.UCLI_SHORTEN_CHARS
pub const UCLI_SHORTEN_CHARS: usize = 1500;
/// py: web_steward.UCLI_STUCK_ASK_AFTER
pub const UCLI_STUCK_ASK_AFTER: i64 = 3;
/// py: web_steward.DIALOG_NOTIFY_SECONDS
pub const DIALOG_NOTIFY_SECONDS: f64 = 6.0 * 3600.0;
/// py: web_steward.SEND_FAIL_ALERT
pub const SEND_FAIL_ALERT: i64 = 3;

// ── pane gözlemi ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// Claude TUI pane'inin ÖNCEDEN ayrıştırılmış gözlemi. Tüm metinler `strip_ansi`DEN GEÇMİŞTİR (Python `_pane_norm`
/// `strip_ansi` + boşluk silme yapar; boşluk silme burada, `strip_ansi` çağıranda).
///
/// Kurulum (çağıran, Python ile aynı sırayla): `raw = tmux_capture(name) or ""`, `box = input_box(raw)`;
/// kutu varsa `Box { box_text: strip_ansi(box[0]), typed: strip_ansi(box[1]), outside: strip_ansi(box[2]) }`;
/// yoksa `NoBox { raw: strip_ansi(raw), tail12: strip_ansi("\n".join(strip_ansi(raw).splitlines()[-12:])) }`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "k", rename_all = "lowercase")]
pub enum PaneObs {
    /// `input_box` kutuyu buldu: kutu düz metni, kutuda YAZILI (gri öneri atılmış) metin, kutu dışı kalan metin.
    Box { box_text: String, typed: String, outside: String },
    /// Kutu tanınmadı: ham metin ve son 12 satır.
    NoBox { raw: String, tail12: String },
}

impl PaneObs {
    /// `before` sayımının bakacağı metin: kutu varsa kutu dışı, yoksa tüm pane.
    fn outside(&self) -> &str {
        match self {
            PaneObs::Box { outside, .. } => outside,
            PaneObs::NoBox { raw, .. } => raw,
        }
    }
}

/// `re.sub(r"\s+", "", s)` (`strip_ansi` zaten uygulanmış metinde): Python `\s` = `str.isspace`.
///
/// py: web_steward._pane_norm
pub fn pane_norm_stripped(s: &str) -> String {
    s.chars().filter(|c| !pyc::is_space(*c)).collect()
}

// ── _send_verified ───────────────────────────────────────────────────────────────────────────────────────────────────

/// `_send_verified` dönüşü.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Delivered,
    Failed,
    Unverified,
}

impl Delivery {
    pub fn as_str(self) -> &'static str {
        match self {
            Delivery::Delivered => "delivered",
            Delivery::Failed => "failed",
            Delivery::Unverified => "unverified",
        }
    }
}

/// `SendVerify` adımı: çağıranın yapacağı eylem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Bir sonraki yoklamaya geç (uyku + capture çağıranda).
    Wait,
    /// `tmux_send_raw(name, " ", guard=True)` + `sleep(DELIVERY_NUDGE_DELAY)` (yalnız `nudge`), sonra
    /// `tmux_send_raw(name, "\r", guard=True)`.
    Enter { nudge: bool },
    /// `_send(name, cli, message, sid)` yeniden; False dönerse sonuç `failed` (`resend_failed`).
    Resend,
    /// Sonuç.
    Done(Delivery),
}

/// `_send_verified` karar makinesi. Çağıran akışı (Python ile aynı):
///
/// 1. `first = capture`; `sv = SendVerify::new(cli, strip_ansi(message), &obs(first))`;
/// 2. `ok = _send(..)`; `sv.after_send(ok)`: `Done(..)` ise biter, `Wait` ise 3'e;
/// 3. `while sv.polling() { sleep(DELIVERY_VERIFY_DELAY); step = sv.observe(&obs(capture)); ... }`;
///    `Enter`/`Resend` eylemi uygula, `Done` ise dön; `polling()` bitince sonuç `Failed` (`Delivery::Failed`).
///
/// py: web_steward._send_verified
#[derive(Debug, Clone)]
pub struct SendVerify {
    ucli: bool,
    head: String,
    before: usize,
    enters: u32,
    resends: u32,
    polls: u32,
}

impl SendVerify {
    /// Giriş: `message_stripped` = `strip_ansi(message)`; `first` = gönderimden ÖNCEKİ capture gözlemi.
    pub fn new(cli: &str, message_stripped: &str, first: &PaneObs) -> Self {
        let head = pyc::head(&pane_norm_stripped(message_stripped), 40).to_string();
        let before =
            if head.is_empty() { 0 } else { pane_norm_stripped(first.outside()).matches(head.as_str()).count() };
        SendVerify { ucli: cli == "ucli", head, before, enters: 0, resends: 0, polls: 0 }
    }

    /// İlk `_send` sonucu: başarısız = `failed`; ucli ya da boş başlık = `unverified`; aksi halde yoklamaya geç.
    pub fn after_send(&self, ok: bool) -> Step {
        if !ok {
            return Step::Done(Delivery::Failed);
        }
        if self.ucli || self.head.is_empty() {
            return Step::Done(Delivery::Unverified);
        }
        Step::Wait
    }

    /// Yoklama sürüyor mu (`for i in range(DELIVERY_VERIFY_POLLS)`). Bitince sonuç `failed`.
    pub fn polling(&self) -> bool {
        self.polls < DELIVERY_VERIFY_POLLS
    }

    /// Bir yoklamanın gözlemi -> eylem (uyku çağıranda, gözlemden ÖNCE).
    pub fn observe(&mut self, obs: &PaneObs) -> Step {
        if !self.polling() {
            return Step::Done(Delivery::Failed);
        }
        let i = self.polls;
        self.polls += 1;
        let (outside, unsent) = match obs {
            PaneObs::Box { box_text, typed, outside } => (
                outside.as_str(),
                pane_norm_stripped(box_text).contains("[Pastedtext")
                    || pane_norm_stripped(typed).contains(self.head.as_str()),
            ),
            PaneObs::NoBox { raw, tail12 } => (raw.as_str(), pane_norm_stripped(tail12).contains("[Pastedtext")),
        };
        if unsent {
            if self.enters >= DELIVERY_MAX_ENTERS {
                return Step::Done(Delivery::Failed);
            }
            let nudge = self.enters > 0;
            self.enters += 1;
            return Step::Enter { nudge };
        }
        if pane_norm_stripped(outside).matches(self.head.as_str()).count() > self.before {
            return Step::Done(Delivery::Delivered);
        }
        if i >= 3 && self.resends < DELIVERY_MAX_RESENDS {
            self.resends += 1;
            return Step::Resend;
        }
        Step::Wait
    }
}

// ── ucli ─────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// D12 "kısalt" adımı: `limit` (varsayılan 1500) aşılırsa baş (2/3) + işaret + son (1/3) parça.
///
/// py: web_steward.ucli_shorten_text
pub fn ucli_shorten_text(text: &str) -> String {
    let limit = UCLI_SHORTEN_CHARS;
    if pyc::len(text) <= limit {
        return text.to_string();
    }
    let head = pyc::head(text, limit * 2 / 3);
    let tail = pyc::tail(text, limit / 3);
    format!("{head}\n[... metin ucli kutusunda takıldığı için kısaltıldı; ayrıntı TODO.md/dosyalarda ...]\n{tail}")
}

/// `_send` içindeki metin seçimi: ucli ve `stuck_n` (art arda takılma) >= 2 ise kısalt; aksi halde aynen.
///
/// py: web_steward._send
pub fn send_text(cli: &str, stuck_n: i64, text: &str) -> String {
    if cli == "ucli" && stuck_n >= 2 {
        ucli_shorten_text(text)
    } else {
        text.to_string()
    }
}

/// `_UCLI_STUCK` + `_UCLI_STUCK_NOTIFIED`: art arda takılan ucli gönderim sayacı ve 6 saatlik bildirim sınırı. `now` açık.
///
/// py: web_steward._UCLI_STUCK
#[derive(Debug, Default, Clone)]
pub struct UcliStuck {
    stuck: HashMap<String, i64>,
    notified: HashMap<String, f64>,
}

impl UcliStuck {
    pub fn new() -> Self {
        Self::default()
    }

    /// `_UCLI_STUCK.get(name, 0)`.
    pub fn count(&self, name: &str) -> i64 {
        self.stuck.get(name).copied().unwrap_or(0)
    }

    /// Gönderim sonucuna göre sayaç. Dönen: `""` | `"shorten"` (2. takılma) | `"ask"` (3. ve sonrası, 6 saatte bir).
    ///
    /// py: web_steward._ucli_stuck_update
    pub fn update(&mut self, name: &str, stuck: bool, now: f64) -> &'static str {
        if !stuck {
            self.stuck.remove(name);
            return "";
        }
        let n = self.count(name) + 1;
        self.stuck.insert(name.to_string(), n);
        if n >= UCLI_STUCK_ASK_AFTER {
            let due = self.notified.get(name).is_none_or(|last| now - last >= DIALOG_NOTIFY_SECONDS);
            if due {
                self.notified.insert(name.to_string(), now);
                return "ask";
            }
            return "";
        }
        if n >= 2 {
            "shorten"
        } else {
            ""
        }
    }

    /// Durum görüntüsü (`{"stuck": {..}, "notified": {..}}`; test karşılaştırması).
    pub fn snapshot(&self) -> Value {
        json!({"stuck": self.stuck, "notified": self.notified})
    }
}

/// `update` "ask" döndürünce `notify_phone` metni.
///
/// py: web_steward._send
pub fn ucli_stuck_ask_text(name: &str) -> String {
    format!(
        "ucli oturumu {name}: giriş kutusu art arda {UCLI_STUCK_ASK_AFTER} gönderimde takıldı (Enter ve kısaltma işe yaramadı). Elle bakmak gerekebilir."
    )
}

const UCLI_PROMPT: &str = "ucli>";

static UCLI_TURN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| pyc::py_regex(r"(?i)waiting for response|^\s*(?:\[[^\]]*\]\s*$|[●⏺▸→•]|tool\b)"));

/// ucli giriş kutusundaki metin. Girdi: `strip_ansi(tmux_capture(name, lines=10) or "")` (capture çağıranda). Son satırlarda
/// `ucli>` içeren SON satırı bul; metin = istemden sonrası + onu izleyen (kaymış) satırlar; istemden sonra tur çıktısı varsa `""`.
///
/// py: web_steward._ucli_box_text
pub fn ucli_box_text(stripped_capture: &str) -> String {
    let lines = pyc::splitlines(stripped_capture);
    let Some(idx) = lines.iter().rposition(|l| l.contains(UCLI_PROMPT)) else { return String::new() };
    let first = lines[idx].rsplit_once(UCLI_PROMPT).map_or("", |(_, after)| after);
    let mut parts: Vec<&str> = vec![pyc::strip(first)];
    for l in &lines[idx + 1..] {
        if pyc::strip(l).is_empty() {
            continue;
        }
        if pyc::is_match(&UCLI_TURN_RE, &pyc::ci_input(l)) {
            return String::new();
        }
        parts.push(pyc::strip(l));
    }
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

/// `ucli_send_stuck` olayının alanları (`sw.log_event("ucli_send_stuck", paths=<sid>, name, left, enters)`).
#[derive(Debug, Clone, PartialEq)]
pub struct UcliStuckEvent {
    /// `left[:120]`
    pub left: String,
    pub enters: u32,
}

/// `_ucli_box_recheck` sonucu: `stuck` = fonksiyon dönüşü; `event` = yazılacak olay.
#[derive(Debug, Clone, PartialEq)]
pub struct UcliOutcome {
    pub stuck: bool,
    pub event: Option<UcliStuckEvent>,
}

/// `_ucli_box_recheck` adımı.
#[derive(Debug, Clone, PartialEq)]
pub enum UcliStep {
    /// Sonraki yoklamaya geç.
    Wait,
    /// `tmux_send_raw(name, "\r", guard=True)`.
    Enter,
    /// Sonuç (döngü `return`/`break`).
    Done(UcliOutcome),
}

/// `_ucli_box_recheck` makinesi. Çağıran: `while rc.polling() { sleep(UCLI_BOX_CHECK_DELAY); step = rc.observe(&strip_ansi(
/// capture(lines=10))); ... }`; `Done` gelmeden `polling()` biterse `rc.finish()`. Python'daki `except Exception: False` çağıranda
/// (G/Ç hatası = `stuck=false`, olay yok).
///
/// py: web_steward._ucli_box_recheck
#[derive(Debug, Clone, Default)]
pub struct UcliRecheck {
    enters: u32,
    empties: u32,
    polls: u32,
    left: String,
}

impl UcliRecheck {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn polling(&self) -> bool {
        self.polls < UCLI_BOX_POLLS
    }

    fn stuck_outcome(&self) -> UcliOutcome {
        UcliOutcome {
            stuck: true,
            event: Some(UcliStuckEvent { left: pyc::head(&self.left, 120).to_string(), enters: self.enters }),
        }
    }

    pub fn observe(&mut self, stripped_capture: &str) -> UcliStep {
        self.polls += 1;
        self.left = ucli_box_text(stripped_capture);
        if self.left.is_empty() {
            self.empties += 1;
            if self.empties >= UCLI_BOX_EMPTY_OK {
                return UcliStep::Done(UcliOutcome { stuck: false, event: None });
            }
            return UcliStep::Wait;
        }
        self.empties = 0;
        if self.enters >= UCLI_BOX_MAX_ENTERS {
            return UcliStep::Done(self.stuck_outcome());
        }
        self.enters += 1;
        UcliStep::Enter
    }

    /// Yoklamalar `Done` olmadan bitti: son okuma doluysa takılı.
    pub fn finish(&self) -> UcliOutcome {
        if self.left.is_empty() {
            UcliOutcome { stuck: false, event: None }
        } else {
            self.stuck_outcome()
        }
    }
}

// ── _box_has_typed_input ─────────────────────────────────────────────────────────────────────────────────────────────

/// Giriş kutusunda GÖNDERİLMEMİŞ yazılı metin var mı. `ucli`: `ucli_box_text` boş değilse; diğerleri: `typed_input_in_box`
/// (`tmux_pane_snapshot` + `typed_input_in_box` çağıranda) `Some(true)` ise. Pane okunamaz/snapshot `None`/kutu yok (`None`)
/// ve Python'daki `except Exception` (G/Ç istisnası) = `false` (çağıranda: istisna -> `false` verin).
///
/// py: web_steward._box_has_typed_input
pub fn box_has_typed_input(cli: &str, ucli_box_text: &str, typed_in_box: Option<bool>) -> bool {
    if cli == "ucli" {
        return !ucli_box_text.is_empty();
    }
    typed_in_box == Some(true)
}

// ── gönderim hatası / diyalog kayıtları ──────────────────────────────────────────────────────────────────────────────

fn is_en(lang: &str) -> bool {
    lang == "en"
}

/// `_note_send_result` eşiği aşılınca: olay (`send_failed_streak`) + sahibe ntfy.
#[derive(Debug, Clone, PartialEq)]
pub struct SendFailAlert {
    pub name: String,
    pub n: i64,
    pub error: String,
}

impl SendFailAlert {
    /// Olay alanları: `name`, `n`, `error[:120]` (`paths` çağıranda: `sw.paths_for(cfg.sid)`).
    pub fn event(&self) -> Doc {
        let mut d = Doc::new();
        d.insert("name".into(), json!(self.name));
        d.insert("n".into(), json!(self.n));
        d.insert("error".into(), json!(pyc::head(&self.error, 120)));
        d
    }

    /// ntfy metni (`cfg.lang != "en"` = Türkçe).
    pub fn text(&self, lang: &str) -> String {
        let err = if self.error.is_empty() { "send failed" } else { self.error.as_str() };
        if is_en(lang) {
            format!("Messages to {} failed {} times in a row ({err}); the session may be stuck.", self.name, self.n)
        } else {
            format!("{} oturumuna {} kezdir mesaj GİDEMİYOR ({err}); oturum takılı olabilir.", self.name, self.n)
        }
    }
}

/// Diyalog kaydı yeni bildirim eşiğini aştı: olay (`dialog_stuck`) + sahibe ntfy.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogAlert {
    pub name: String,
    pub kind: String,
    pub head: String,
}

impl DialogAlert {
    /// Olay alanları: `name`, `kind`, `head[:160]`.
    pub fn event(&self) -> Doc {
        let mut d = Doc::new();
        d.insert("name".into(), json!(self.name));
        d.insert("kind".into(), json!(self.kind));
        d.insert("head".into(), json!(pyc::head(&self.head, 160)));
        d
    }

    pub fn text(&self, lang: &str) -> String {
        if is_en(lang) {
            format!(
                "{} is stuck at a dialog ({}): {}. Open its terminal and answer by hand; the engine pressed no keys.",
                self.name, self.kind, self.head
            )
        } else {
            format!(
                "{} oturumu diyalogda takılı ({}): {}. Panelden terminali açıp elle geç; motor kör tuş basmadı.",
                self.name, self.kind, self.head
            )
        }
    }
}

/// `_recover_dialog`un trust-kabul DIŞI dalının sonucu.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogBlock {
    /// `diag_log("send_blocked_dialog", name=, kind=, head=<bu>)`: `head[:160]`.
    pub diag_head: String,
    pub alert: Option<DialogAlert>,
}

#[derive(Debug, Clone)]
struct DialogRec {
    kind: String,
    head: String,
    since: f64,
    notified_at: f64,
}

#[derive(Debug, Clone)]
struct FailRec {
    n: i64,
    since: f64,
    notified_at: f64,
    error: String,
}

/// `_DIALOG_STUCK` + `_SEND_FAILS` (bellek içi). `now` açık; `name not in _DIALOG_STUCK` koşulu aynı yapıda.
///
/// py: web_steward._DIALOG_STUCK, web_steward._SEND_FAILS
#[derive(Debug, Default, Clone)]
pub struct SendState {
    dialog: HashMap<String, DialogRec>,
    fails: HashMap<String, FailRec>,
}

impl SendState {
    pub fn new() -> Self {
        Self::default()
    }

    /// `_DIALOG_STUCK.pop(name, None)` (`_send`te diyalog yok / trust diyaloğu geçildi).
    pub fn dialog_clear(&mut self, name: &str) {
        self.dialog.remove(name);
    }

    /// `_note_send_result`: başarı sayacı siler; art arda `SEND_FAIL_ALERT` hata + 6 saat + diyalogda takılı DEĞİL = uyarı.
    ///
    /// py: web_steward._note_send_result
    pub fn note_send_result(&mut self, name: &str, ok: bool, error: &str, now: f64) -> Option<SendFailAlert> {
        if ok {
            self.fails.remove(name);
            return None;
        }
        let in_dialog = self.dialog.contains_key(name);
        let rec = self.fails.entry(name.to_string()).or_insert(FailRec {
            n: 0,
            since: now,
            notified_at: 0.0,
            error: String::new(),
        });
        rec.n += 1;
        rec.error = error.to_string();
        if rec.n >= SEND_FAIL_ALERT && now - rec.notified_at >= DIALOG_NOTIFY_SECONDS && !in_dialog {
            rec.notified_at = now;
            return Some(SendFailAlert { name: name.to_string(), n: rec.n, error: error.to_string() });
        }
        None
    }

    /// `_recover_dialog`un kayıt/bildirim kararı (trust-kabul dışı dal: tanınmayan/başka diyalog, trust ama klasör kayıtsız ya da
    /// kabul edilemedi). Kayıt güncellenir; `notified_at` 6 saati aştıysa uyarı döner. `diag_log` çağıranda.
    ///
    /// py: web_steward._recover_dialog
    pub fn dialog_blocked(&mut self, name: &str, kind: &str, head: &str, now: f64) -> DialogBlock {
        let rec = self.dialog.entry(name.to_string()).or_insert(DialogRec {
            kind: String::new(),
            head: String::new(),
            since: now,
            notified_at: 0.0,
        });
        rec.kind = kind.to_string();
        rec.head = head.to_string();
        let mut alert = None;
        if now - rec.notified_at >= DIALOG_NOTIFY_SECONDS {
            rec.notified_at = now;
            alert = Some(DialogAlert { name: name.to_string(), kind: kind.to_string(), head: head.to_string() });
        }
        DialogBlock { diag_head: pyc::head(head, 160).to_string(), alert }
    }

    /// `_send` False döndükten sonraki sonuç sözlüğü: son hata `dialog:<tür>` ise `dialog_blocked:<tür>` (+ `code`, `dialog`).
    ///
    /// py: web_steward._send_fail_result
    pub fn send_fail_result(&self, name: &str) -> Doc {
        let err = self.fails.get(name).map_or("", |f| f.error.as_str());
        let mut d = Doc::new();
        d.insert("ok".into(), json!(false));
        if let Some(kind) = err.strip_prefix("dialog:") {
            d.insert("error".into(), json!(format!("dialog_blocked:{kind}")));
            d.insert("code".into(), json!("dialog_blocked"));
            d.insert("dialog".into(), json!(pyc::head(self.dialog.get(name).map_or("", |s| s.head.as_str()), 160)));
        } else {
            d.insert("error".into(), json!("send failed"));
        }
        d
    }

    /// `dict(_DIALOG_STUCK)` (test karşılaştırması).
    pub fn dialog_snapshot(&self) -> Value {
        let m: Doc = self
            .dialog
            .iter()
            .map(|(k, r)| {
                (k.clone(), json!({"kind": r.kind, "head": r.head, "since": r.since, "notified_at": r.notified_at}))
            })
            .collect();
        Value::Object(m)
    }

    /// `dict(_SEND_FAILS)` (test karşılaştırması).
    pub fn fails_snapshot(&self) -> Value {
        let m: Doc = self
            .fails
            .iter()
            .map(|(k, r)| {
                (k.clone(), json!({"n": r.n, "since": r.since, "notified_at": r.notified_at, "error": r.error}))
            })
            .collect();
        Value::Object(m)
    }
}
