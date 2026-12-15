//! `watch.InputController`: mirror'ın klavye kip makinesi (normal / yazı / kısa tuş / ham onay / ham / geçmiş / eylem / onay).
//! Saf mantık: gönderici, geçmiş, eylem koşturucu ve tty (`Keys`) trait'lerin arkasında; görüntüleyici HER çağrıda parametre
//! (Python'daki paylaşılan `viewer` referansı yerine). Parite `tests/watch_input_parity.rs` (+ `py_watch_input_oracle.py`).
//! Bilinçli sınırlar: `merge` içindeki `end`/`start` JSON bool'u Python'da int sayılır (true=1): burada da öyle ele alınır;
//! `Viewer.host/session` Rust `Viewer`inde yok, denetleyici kendi `host`/`session`ını tutar.
use super::keys::{drop_last_char, drop_last_word, one_line, tail_fit, KeyParser, Tok};
use super::text::{clean_text, display_width, py_space, truthy, STYLE_LIVE, STYLE_SEVERE};
use super::transport::HTTP_TIMEOUT_SECONDS;
use super::view::Viewer;
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;

pub const TICK_SECONDS: f64 = 0.25;
pub const INPUT_TICK_SECONDS: f64 = 0.05;
pub const KEYS_MODE_SECONDS: f64 = 8.0;
pub const ACTION_MODE_SECONDS: f64 = 10.0;
pub const ACTION_CONFIRM_SECONDS: f64 = 8.0;
pub const ACTION_RESULT_SECONDS: f64 = 8.0;
pub const RAW_CONFIRM_SECONDS: f64 = 8.0;
pub const RAW_IDLE_LOCK_SECONDS: f64 = 60.0;
pub const RAW_COUNTDOWN_SECONDS: f64 = 15.0;
pub const RAW_EXIT_KEY: &str = "\x1d";
pub const FLASH_OK_SECONDS: f64 = 2.0;
pub const FLASH_ERR_SECONDS: f64 = 6.0;
pub const COMPOSE_MAX_CHARS: usize = 4000;
pub const HISTORY_MAX_REQUEST_LINES: i64 = 500;
pub const HISTORY_SHRINK_GRACE_SECONDS: f64 = 3.0;
pub const RAW_CHUNK_CHARS: usize = 8000;
pub const STYLE_INPUT: &str = "\x1b[0;48;5;54;38;5;255m";
pub const STYLE_RAW: &str = "\x1b[1;48;5;160;38;5;255m";
pub const STYLE_HISTORY: &str = "\x1b[0;48;5;94;38;5;255m";
pub const LOCAL_HOST_NAME: &str = "local";
pub const INPUT_HINT: &str = "i yaz · k tuş · R ham · a işlem · ↑ geçmiş";

const UP: [&str; 2] = ["\x1b[A", "\x1bOA"];
const DOWN: [&str; 2] = ["\x1b[B", "\x1bOB"];
const PGUP: [&str; 1] = ["\x1b[5~"];
const PGDN: [&str; 1] = ["\x1b[6~"];
const HOME: [&str; 4] = ["\x1b[H", "\x1bOH", "\x1b[1~", "\x1b[7~"];
const END: [&str; 4] = ["\x1b[F", "\x1bOF", "\x1b[4~", "\x1b[8~"];

/// `window_actions.Action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub id: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub short: &'static str,
    pub confirm: bool,
    pub does: &'static str,
}

pub const ACTIONS: [Action; 5] = [
    Action {
        id: "handover",
        key: "h",
        label: "Handover",
        short: "handover",
        confirm: false,
        does: "devir (handover) mesajı oturuma yazılır",
    },
    Action {
        id: "restart",
        key: "y",
        label: "Durdur + yeni isimle başlat",
        short: "durdur+yeni isim",
        confirm: true,
        does: "durdurulur, aynı projeden YENİ adla taze chat açılır",
    },
    Action {
        id: "stop",
        key: "d",
        label: "Durdur",
        short: "durdur",
        confirm: true,
        does: "oturum durdurulur",
    },
    Action {
        id: "newchat",
        key: "n",
        label: "Yeni chat aç",
        short: "yeni chat",
        confirm: false,
        does: "bu oturuma dokunmadan AYRI, ek bir chat açılır",
    },
    Action {
        id: "reset",
        key: "r",
        label: "Sıfırla",
        short: "sıfırla",
        confirm: true,
        does: "durdurulur, AYNI adla sıfırdan (--new) başlatılır; konuşma bir daha görünmez",
    },
];

pub fn by_id(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

fn by_key(k: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.key == k)
}

/// `window_actions.Result` (ad alanı çubukta kullanılmaz).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActResult {
    pub ok: bool,
    pub message: String,
}

/// `InputSender` (sıralı arka plan POST): (seq, tür, başarılı mı, hata).
pub trait Sender {
    fn submit(&mut self, kind: &str, payload: &str) -> u64;
    fn take_results(&mut self) -> Vec<(u64, String, bool, String)>;
    fn close(&mut self);
}
/// `HistoryClient`: (start, end, yanıt, hata).
pub trait History {
    fn request(&mut self, start: i64, end: i64);
    fn take_results(&mut self) -> Vec<(i64, i64, Option<Value>, String)>;
    fn close(&mut self);
}
/// `ActionRunner`.
pub trait Actions {
    fn busy(&self) -> bool;
    fn progress(&self) -> (String, String);
    fn start(&mut self, action_id: &str) -> bool;
    fn take_result(&mut self) -> Option<(String, ActResult)>;
    fn close(&mut self);
}
/// `Keys.set_passthrough`.
pub trait Keys {
    fn set_passthrough(&mut self, on: bool);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Compose,
    Keys,
    RawAsk,
    Raw,
    History,
    Actions,
    Confirm,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Normal => "normal",
            Mode::Compose => "compose",
            Mode::Keys => "keys",
            Mode::RawAsk => "rawask",
            Mode::Raw => "raw",
            Mode::History => "history",
            Mode::Actions => "actions",
            Mode::Confirm => "confirm",
        }
    }
}

fn short_key(tok: &str) -> Option<&'static str> {
    Some(match tok {
        "\r" | "\n" => "Enter",
        "\x1b" => "Escape",
        "\t" => "Tab",
        "\x1b[Z" => "BTab",
        "\x1b[A" | "\x1bOA" => "Up",
        "\x1b[B" | "\x1bOB" => "Down",
        "\x1b[C" | "\x1bOC" => "Right",
        "\x1b[D" | "\x1bOD" => "Left",
        _ => return None,
    })
}

fn key_label(name: &str) -> &'static str {
    match name {
        "Enter" => "Enter",
        "Escape" => "Esc",
        "Tab" => "Tab",
        "BTab" => "Shift-Tab",
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        _ => "→",
    }
}

fn flash_style(kind: &str) -> &'static str {
    match kind {
        "ok" => STYLE_LIVE,
        "err" => STYLE_SEVERE,
        _ => STYLE_INPUT,
    }
}

/// Python `isinstance(x, int)` (bool dahil: bool int'in alt sınıfı).
fn loose_int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Bool(b) => Some(*b as i64),
        n @ Value::Number(_) => n.as_i64(),
        _ => None,
    }
}

/// Python `isinstance(x, int) and not isinstance(x, bool)` (`_geometry`).
fn strict_int(v: Option<&Value>) -> Option<i64> {
    match v? {
        n @ Value::Number(_) => n.as_i64(),
        _ => None,
    }
}

fn in_set(tok: &str, set: &[&str]) -> bool {
    set.contains(&tok)
}

type Flash = (String, String, f64);

pub struct InputController<'a> {
    host: String,
    session: String,
    sender: Box<dyn Sender + 'a>,
    history: Option<Box<dyn History + 'a>>,
    keys: Option<Box<dyn Keys + 'a>>,
    actions: Option<Box<dyn Actions + 'a>>,
    pending: Option<&'static Action>,
    clock: &'a dyn Fn() -> f64,
    parser: KeyParser,
    pub mode: Mode,
    pub buf: String,
    mode_until: Option<f64>,
    last_input: f64,
    raw_buf: Vec<String>,
    flash: Option<Flash>,
    labels: HashMap<u64, String>,
    h_top: i64,
    h_ref: i64,
    h_lines: HashMap<i64, String>,
    h_wanted: Option<(i64, i64)>,
    h_error: String,
    h_loading: bool,
    h_low_since: Option<f64>,
}

impl<'a> InputController<'a> {
    pub fn new(
        host: &str,
        session: &str,
        sender: Box<dyn Sender + 'a>,
        history: Option<Box<dyn History + 'a>>,
        keys: Option<Box<dyn Keys + 'a>>,
        actions: Option<Box<dyn Actions + 'a>>,
        clock: &'a dyn Fn() -> f64,
    ) -> Self {
        Self {
            host: host.into(),
            session: session.into(),
            sender,
            history,
            keys,
            actions,
            pending: None,
            clock,
            parser: KeyParser::new(),
            mode: Mode::Normal,
            buf: String::new(),
            mode_until: None,
            last_input: 0.0,
            raw_buf: vec![],
            flash: None,
            labels: HashMap::new(),
            h_top: 0,
            h_ref: 0,
            h_lines: HashMap::new(),
            h_wanted: None,
            h_error: String::new(),
            h_loading: false,
            h_low_since: None,
        }
    }

    // ── dış arayüz ──

    pub fn tick_seconds(&self) -> f64 {
        if self.mode == Mode::Normal {
            TICK_SECONDS
        } else {
            INPUT_TICK_SECONDS
        }
    }

    /// True = görüntüleyiciden çık.
    pub fn handle<W: Write>(&mut self, v: &mut Viewer<'_, W>, chunk: &str) -> bool {
        let now = (self.clock)();
        self.collect_results(now);
        self.collect_action(now);
        self.expire(now);
        let mut quit = false;
        for tok in self.parser.feed(chunk, now) {
            match self.mode {
                Mode::Raw => self.on_raw(v, &tok, now),
                Mode::Actions => self.on_actions(v, &tok, now),
                Mode::Confirm => self.on_confirm(v, &tok, now),
                Mode::Compose => self.on_compose(v, &tok, now),
                Mode::Keys => self.on_keys(v, &tok, now),
                Mode::RawAsk => self.on_rawask(&tok, now),
                Mode::History => self.on_history(v, &tok, now),
                Mode::Normal => {
                    if self.on_normal(v, &tok, now) {
                        quit = true;
                        break;
                    }
                }
            }
        }
        self.flush_raw();
        if self.mode == Mode::History {
            self.history_tick(v, now);
        }
        quit
    }

    pub fn shutdown<W: Write>(&mut self, v: &mut Viewer<'_, W>) {
        if self.mode == Mode::Raw {
            let n = (self.clock)();
            self.leave_raw(None, n);
        }
        if self.mode == Mode::History {
            self.leave_history(v, None);
        }
        if let Some(h) = self.history.as_mut() {
            h.close();
        }
        self.sender.close();
        if let Some(a) = self.actions.as_mut() {
            a.close();
        }
    }

    pub fn bar<W: Write>(&mut self, v: &Viewer<'_, W>, cols: i64) -> Option<(String, String)> {
        let now = (self.clock)();
        let flash = self.live_flash(now);
        if self.mode == Mode::Normal {
            if let Some(a) = self.actions.as_ref() {
                if a.busy() {
                    let (label, step) = a.progress();
                    return Some((format!(" … {label}: {step}"), STYLE_INPUT.into()));
                }
            }
        }
        match self.mode {
            Mode::Actions => {
                let menu: Vec<String> = ACTIONS.iter().map(|a| format!("{} {}", a.key, a.short)).collect();
                return Some((
                    format!(" ⚙ işlem ▸ {}    (başka tuş: iptal)", menu.join(" · ")),
                    STYLE_INPUT.into(),
                ));
            }
            Mode::Confirm => {
                if let Some(p) = self.pending {
                    return Some((
                        format!(
                            " ⚠ {}: {}? {} · y: onayla · başka tuş: vazgeç",
                            p.label,
                            self.target(),
                            p.does
                        ),
                        STYLE_RAW.into(),
                    ));
                }
            }
            Mode::Compose => return Some(self.compose_bar(v, cols, &flash)),
            Mode::History => return Some(self.history_bar(v)),
            Mode::Keys => {
                return Some((
                    " ⌨ kısa tuş ▸ Enter · Esc · ↑ ↓ ← → · Tab · Shift-Tab    (başka tuş ya da k: iptal)".into(),
                    STYLE_INPUT.into(),
                ))
            }
            Mode::RawAsk => {
                return Some((
                    " ⚠ HAM GEÇİŞ açılsın mı? Her tuş (Ctrl-C dahil) oturuma gider · Enter: onayla · Esc: vazgeç".into(),
                    STYLE_RAW.into(),
                ))
            }
            Mode::Raw => {
                let mut text = " ⚠ HAM GEÇİŞ · her tuş oturuma gider · Ctrl-] çıkış".to_string();
                if let Some(f) = &flash {
                    if f.1 == "err" {
                        text.push_str(&format!(" · {}", f.0));
                    }
                }
                let remaining = RAW_IDLE_LOCK_SECONDS - (now - self.last_input);
                if remaining <= RAW_COUNTDOWN_SECONDS {
                    text.push_str(&format!(
                        " · {} sn sonra kilitlenir",
                        (remaining.ceil() as i64).max(0)
                    ));
                }
                return Some((text, STYLE_RAW.into()));
            }
            _ => {}
        }
        flash.map(|f| (format!(" {}", f.0), flash_style(&f.1).into()))
    }

    // ── bildirim, sonuçlar, zaman aşımları ──

    fn set_flash(&mut self, text: &str, kind: &str, until: f64) {
        self.flash = Some((clean_text(text), kind.into(), until));
    }

    fn error(&mut self, text: &str, now: f64) {
        self.set_flash(text, "err", now + FLASH_ERR_SECONDS);
    }

    fn live_flash(&mut self, now: f64) -> Option<Flash> {
        if self.flash.as_ref().is_some_and(|f| now >= f.2) {
            self.flash = None;
        }
        self.flash.clone()
    }

    fn collect_results(&mut self, now: f64) {
        for (seq, _kind, ok, err) in self.sender.take_results() {
            let label = self.labels.remove(&seq);
            if ok {
                if let Some(l) = label.filter(|l| !l.is_empty()) {
                    self.set_flash(&format!("✓ {l} gönderildi"), "ok", now + FLASH_OK_SECONDS);
                }
            } else {
                let l = label
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| "tuş".into());
                self.error(&format!("✗ {l} gönderilemedi: {err}"), now);
            }
        }
    }

    fn expire(&mut self, now: f64) {
        if matches!(
            self.mode,
            Mode::Keys | Mode::RawAsk | Mode::Actions | Mode::Confirm
        ) && self.mode_until.is_some_and(|u| now >= u)
        {
            self.reset_normal();
        } else if self.mode == Mode::Raw && now - self.last_input >= RAW_IDLE_LOCK_SECONDS {
            self.leave_raw(Some("ham geçiş boşta kilitlendi"), now);
        }
    }

    fn gate<W: Write>(&self, v: &Viewer<'_, W>) -> Option<&'static str> {
        match &v.frame {
            Some(f) if v.state == "live" => {
                if f.get("masked").is_some_and(truthy) {
                    Some("✗ pane maskeli girişte (parola istemi?): buradan gönderilmez, web popup'ını kullanın")
                } else {
                    None
                }
            }
            _ => Some("✗ bağlantı canlı değil: gönderilmedi"),
        }
    }

    fn send(&mut self, kind: &str, payload: &str, label: Option<&str>, now: f64) {
        let seq = self.sender.submit(kind, payload);
        if let Some(l) = label.filter(|l| !l.is_empty()) {
            self.labels.insert(seq, l.into());
            self.set_flash(
                &format!("… {l} gönderiliyor"),
                "info",
                now + HTTP_TIMEOUT_SECONDS,
            );
        }
    }

    // ── normal ──

    fn reset_normal(&mut self) {
        self.mode = Mode::Normal;
        self.buf.clear();
        self.mode_until = None;
        self.pending = None;
    }

    fn on_normal<W: Write>(&mut self, v: &mut Viewer<'_, W>, tok: &Tok, now: f64) -> bool {
        let Tok::Key(tok) = tok else { return false };
        let tok = tok.as_str();
        if in_set(tok, &UP) {
            self.enter_history(v, "up1", now);
            return false;
        }
        if in_set(tok, &PGUP) {
            self.enter_history(v, "pgup", now);
            return false;
        }
        if in_set(tok, &HOME) {
            self.enter_history(v, "home", now);
            return false;
        }
        let low = tok.to_lowercase();
        if low == "q" {
            if self.actions.as_ref().is_some_and(|a| a.busy()) {
                self.error("✗ eylem sürüyor: bitince çıkın", now);
                return false;
            }
            return true;
        }
        if low == "a" && self.actions.is_some() {
            if self.actions.as_ref().is_some_and(|a| a.busy()) {
                self.error("✗ başka bir eylem sürüyor", now);
            } else {
                self.mode = Mode::Actions;
                self.mode_until = Some(now + ACTION_MODE_SECONDS);
            }
            return false;
        }
        if low == "x" {
            v.dismiss_popup();
        } else if low == "i" {
            self.mode = Mode::Compose;
            self.buf.clear();
        } else if low == "k" {
            self.mode = Mode::Keys;
            self.mode_until = Some(now + KEYS_MODE_SECONDS);
        } else if tok == "R" {
            self.mode = Mode::RawAsk;
            self.mode_until = Some(now + RAW_CONFIRM_SECONDS);
        }
        false
    }

    // ── eylemler ──

    fn target(&self) -> String {
        if self.host == LOCAL_HOST_NAME {
            self.session.clone()
        } else {
            format!("{}:{}", self.host, self.session)
        }
    }

    fn collect_action(&mut self, now: f64) {
        let Some(a) = self.actions.as_mut() else {
            return;
        };
        if let Some((_id, r)) = a.take_result() {
            let kind = if r.ok { "ok" } else { "err" };
            self.set_flash(&r.message, kind, now + ACTION_RESULT_SECONDS);
        }
    }

    fn on_actions<W: Write>(&mut self, v: &Viewer<'_, W>, tok: &Tok, now: f64) {
        let action = match tok {
            Tok::Key(t) => by_key(&t.to_lowercase()),
            Tok::Paste(_) => None,
        };
        self.reset_normal();
        let Some(action) = action else { return };
        if action.confirm {
            self.mode = Mode::Confirm;
            self.pending = Some(action);
            self.mode_until = Some(now + ACTION_CONFIRM_SECONDS);
            return;
        }
        self.start_action(v, action, now);
    }

    fn on_confirm<W: Write>(&mut self, v: &Viewer<'_, W>, tok: &Tok, now: f64) {
        let action = self.pending;
        self.reset_normal();
        if let (Some(a), Tok::Key(t)) = (action, tok) {
            if t == "y" || t == "Y" {
                self.start_action(v, a, now);
            }
        }
    }

    fn start_action<W: Write>(&mut self, v: &Viewer<'_, W>, action: &Action, now: f64) {
        if self.actions.is_none() {
            return;
        }
        if action.id == "handover" {
            if let Some(reason) = self.gate(v) {
                self.error(reason, now);
                return;
            }
        }
        let started = self.actions.as_mut().is_some_and(|a| a.start(action.id));
        if !started {
            self.error("✗ başka bir eylem sürüyor", now);
            return;
        }
        self.flash = None;
    }

    // ── yazı satırı ──

    fn insert(&mut self, text: &str) {
        self.buf.push_str(text);
        if self.buf.chars().count() > COMPOSE_MAX_CHARS {
            self.buf = self.buf.chars().take(COMPOSE_MAX_CHARS).collect();
        }
    }

    fn on_compose<W: Write>(&mut self, v: &Viewer<'_, W>, tok: &Tok, now: f64) {
        self.flash = None;
        match tok {
            Tok::Paste(p) => self.insert(&one_line(p)),
            Tok::Key(t) => {
                let t = t.as_str();
                if t == "\r" || t == "\n" {
                    self.submit_compose(v, now);
                } else if t == "\x1b" {
                    self.reset_normal();
                } else if t == "\x7f" || t == "\x08" {
                    self.buf = drop_last_char(&self.buf);
                } else if t == "\x15" {
                    self.buf.clear();
                } else if t == "\x17" {
                    self.buf = drop_last_word(&self.buf);
                } else if t.chars().count() == 1 {
                    let c = t.chars().next().unwrap_or(' ');
                    let o = c as u32;
                    if o >= 32 && o != 127 && !(0x80..0xA0).contains(&o) {
                        self.insert(t);
                    }
                }
            }
        }
    }

    fn submit_compose<W: Write>(&mut self, v: &Viewer<'_, W>, now: f64) {
        let text = self.buf.trim_matches(py_space).to_string();
        if text.is_empty() {
            return;
        }
        if let Some(reason) = self.gate(v) {
            self.error(reason, now);
            return;
        }
        self.send("text", &text, Some("mesaj"), now);
        self.reset_normal();
    }

    fn compose_bar<W: Write>(
        &self,
        v: &Viewer<'_, W>,
        cols: i64,
        flash: &Option<Flash>,
    ) -> (String, String) {
        if let Some(f) = flash {
            if f.1 == "err" {
                return (format!(" {}", f.0), STYLE_SEVERE.into());
            }
        }
        let mut hint = if v.state == "live" {
            "⏎ gönder · Esc iptal"
        } else {
            "bağlantı canlı değil: gönderilmez"
        };
        let (prefix, cursor) = (" ✎ ▸ ", "█");
        let room = cols - display_width(prefix) - display_width(cursor) - 1;
        let mut hint_w = display_width(hint) + 2;
        if room < hint_w + 12 {
            hint = "";
            hint_w = 0;
        }
        let body = tail_fit(&self.buf, room - hint_w);
        let left = format!("{prefix}{body}{cursor}");
        let gap = if hint.is_empty() {
            0
        } else {
            (cols - display_width(&left) - display_width(hint) - 1).max(1)
        };
        (
            format!("{left}{}{hint}", " ".repeat(gap as usize)),
            STYLE_INPUT.into(),
        )
    }

    // ── kısa tuş ──

    fn on_keys<W: Write>(&mut self, v: &Viewer<'_, W>, tok: &Tok, now: f64) {
        let name = match tok {
            Tok::Key(t) => short_key(t),
            Tok::Paste(_) => None,
        };
        self.reset_normal();
        let Some(name) = name else { return };
        if let Some(reason) = self.gate(v) {
            self.error(reason, now);
            return;
        }
        self.send("key", name, Some(key_label(name)), now);
    }

    // ── geçmişte kaydırma ──

    /// (görünen satır, pane satırı, history_size)
    fn geometry<W: Write>(&self, v: &Viewer<'_, W>) -> Option<(i64, i64, i64)> {
        let frame = v.frame.as_ref()?;
        let obj = frame.as_object()?;
        if obj.is_empty() {
            return None;
        }
        let rows = strict_int(obj.get("rows"))?;
        let hist = strict_int(obj.get("history_size"))?;
        if rows < 1 {
            return None;
        }
        Some(((v.screen.size().1 - 1).max(1).min(rows), rows, hist.max(0)))
    }

    fn enter_history<W: Write>(&mut self, v: &mut Viewer<'_, W>, how: &str, now: f64) {
        if self.history.is_none() {
            return;
        }
        let geo = self.geometry(v);
        let (view, rows, hist) = match (&v.state[..], geo) {
            ("live", Some(g)) => g,
            _ => {
                self.error("✗ bağlantı canlı değil: geçmiş alınamaz", now);
                return;
            }
        };
        if hist <= 0 && rows <= view {
            self.set_flash("kaydırılacak geçmiş yok", "info", now + FLASH_ERR_SECONDS);
            return;
        }
        self.mode = Mode::History;
        self.h_ref = hist;
        self.h_lines = HashMap::new();
        self.h_error.clear();
        self.h_wanted = None;
        self.h_loading = true;
        self.h_low_since = None;
        self.h_top = rows - view;
        self.scroll(v, how);
    }

    fn scroll<W: Write>(&mut self, v: &mut Viewer<'_, W>, how: &str) {
        let Some((view, _rows, _)) = self.geometry(v) else {
            self.leave_history(v, None);
            return;
        };
        let page = (view - 1).max(1);
        let top = match how {
            "up1" => self.h_top - 1,
            "down1" => self.h_top + 1,
            "pgup" => self.h_top - page,
            "pgdn" => self.h_top + page,
            _ => -self.h_ref,
        };
        self.h_top = top.max(-self.h_ref);
    }

    fn leave_history<W: Write>(&mut self, v: &mut Viewer<'_, W>, why: Option<&str>) {
        self.mode = Mode::Normal;
        self.h_lines = HashMap::new();
        self.h_wanted = None;
        self.h_error.clear();
        self.h_loading = false;
        v.set_body_override(None);
        if let Some(w) = why {
            let until = (self.clock)() + FLASH_ERR_SECONDS;
            self.set_flash(w, "info", until);
        }
    }

    fn sync_ref(&mut self, hist: i64) {
        if hist <= self.h_ref {
            return;
        }
        let grew = hist - self.h_ref;
        self.h_lines = self.h_lines.drain().map(|(k, v)| (k - grew, v)).collect();
        self.h_top -= grew;
        self.h_ref = hist;
        self.h_wanted = None;
    }

    fn merge(&mut self, payload: &Value) {
        let hs = loose_int(payload.get("history_size")).unwrap_or(0);
        self.sync_ref(hs);
        if self.mode != Mode::History {
            return;
        }
        let shift = self.h_ref - hs;
        let start = loose_int(payload.get("start")).unwrap_or(0);
        let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
        let lines: Vec<&str> = text.split('\n').collect();
        for (i, line) in lines.iter().enumerate() {
            self.h_lines
                .insert(start + i as i64 - shift, (*line).into());
        }
        if let Some(end) = loose_int(payload.get("end")) {
            let mut k = start + lines.len() as i64;
            while k <= end {
                self.h_lines.insert(k - shift, String::new());
                k += 1;
            }
        }
    }

    fn history_tick<W: Write>(&mut self, v: &mut Viewer<'_, W>, now: f64) {
        let geo = self.geometry(v);
        let (Some((view, rows, hist)), true) = (geo, self.history.is_some()) else {
            self.leave_history(v, None);
            return;
        };
        self.sync_ref(hist);
        if hist < self.h_ref {
            match self.h_low_since {
                None => self.h_low_since = Some(now),
                Some(t) if now - t > HISTORY_SHRINK_GRACE_SECONDS => {
                    self.leave_history(v, Some("geçmiş değişti, canlıya dönüldü"));
                    return;
                }
                _ => {}
            }
        } else {
            self.h_low_since = None;
        }
        let results = self
            .history
            .as_mut()
            .map(|h| h.take_results())
            .unwrap_or_default();
        for (_s, _e, payload, err) in results {
            match payload {
                None => self.h_error = clean_text(&err),
                Some(p) => {
                    self.h_error.clear();
                    self.merge(&p);
                    if self.mode != Mode::History {
                        return;
                    }
                }
            }
        }
        let top = self.h_top.max(-self.h_ref);
        if top >= rows - view {
            self.leave_history(v, None);
            return;
        }
        self.h_top = top;
        let lo = -self.h_ref;
        let near_lo = lo.max(top - view / 2);
        let near_hi = (rows - 1).min(top + view - 1 + view / 2);
        let want = (lo.max(top - view), (rows - 1).min(top + 2 * view - 1));
        let missing = (near_lo..=near_hi).any(|k| !self.h_lines.contains_key(&k));
        if missing && Some(want) != self.h_wanted {
            let want = (want.0, want.1.min(want.0 + HISTORY_MAX_REQUEST_LINES - 1));
            self.h_wanted = Some(want);
            if let Some(h) = self.history.as_mut() {
                h.request(want.0, want.1);
            }
        }
        self.h_loading = (0..view).any(|i| !self.h_lines.contains_key(&(top + i)));
        if !self.h_loading {
            let lines: Vec<String> = (0..view)
                .map(|i| self.h_lines[&(top + i)].clone())
                .collect();
            v.set_body_override(Some(&lines));
        }
    }

    fn on_history<W: Write>(&mut self, v: &mut Viewer<'_, W>, tok: &Tok, now: f64) {
        let Tok::Key(t) = tok else { return };
        let t = t.as_str();
        self.h_wanted = None;
        if in_set(t, &UP) {
            self.scroll(v, "up1");
        } else if in_set(t, &DOWN) {
            self.scroll(v, "down1");
        } else if in_set(t, &PGUP) {
            self.scroll(v, "pgup");
        } else if in_set(t, &PGDN) {
            self.scroll(v, "pgdn");
        } else if in_set(t, &HOME) || t == "g" {
            self.scroll(v, "home");
        } else if in_set(t, &END) || matches!(t, "G" | "\x1b" | "q" | "Q") {
            self.leave_history(v, None);
        } else if matches!(t.to_lowercase().as_str(), "i" | "k" | "x") || t == "R" {
            self.leave_history(v, None);
            self.on_normal(v, tok, now);
        }
    }

    fn history_bar<W: Write>(&self, v: &Viewer<'_, W>) -> (String, String) {
        let (view, rows, _) = self.geometry(v).unwrap_or((1, 1, 0));
        let (back, total) = ((rows - view) - self.h_top, self.h_ref + (rows - view));
        let head = format!(" ⇡ GEÇMİŞ {back}/{total}");
        if !self.h_error.is_empty() {
            return (
                format!("{head} · ✗ {} · End: canlı", self.h_error),
                STYLE_HISTORY.into(),
            );
        }
        let mut text = format!("{head} satır · PgUp/PgDn ↑↓ gez · Home başa · End/Esc/q canlı");
        if self.h_loading {
            text.push_str(" · yükleniyor…");
        }
        (text, STYLE_HISTORY.into())
    }

    // ── ham geçiş ──

    fn on_rawask(&mut self, tok: &Tok, now: f64) {
        if matches!(tok, Tok::Key(t) if t == "\r" || t == "\n") {
            self.mode = Mode::Raw;
            self.mode_until = None;
            self.last_input = now;
            self.raw_buf.clear();
            if let Some(k) = self.keys.as_mut() {
                k.set_passthrough(true);
            }
        } else {
            self.reset_normal();
        }
    }

    fn leave_raw(&mut self, why: Option<&str>, now: f64) {
        self.flush_raw();
        self.reset_normal();
        if let Some(k) = self.keys.as_mut() {
            k.set_passthrough(false);
        }
        if let Some(w) = why {
            self.set_flash(w, "info", now + FLASH_ERR_SECONDS);
        }
    }

    fn on_raw<W: Write>(&mut self, v: &Viewer<'_, W>, tok: &Tok, now: f64) {
        self.last_input = now;
        if matches!(tok, Tok::Key(t) if t == RAW_EXIT_KEY) {
            self.leave_raw(Some("ham geçiş kapandı"), now);
            return;
        }
        let data = match tok {
            Tok::Paste(p) => {
                if p.contains('\n') || p.contains('\r') {
                    self.error(
                        "✗ çok satırlı yapıştırma ham geçişte gönderilmez: yazı satırını (i) kullanın",
                        now,
                    );
                    return;
                }
                p.clone()
            }
            Tok::Key(t) => t.clone(),
        };
        if let Some(reason) = self.gate(v) {
            self.error(reason, now);
            return;
        }
        self.raw_buf.push(data);
    }

    fn flush_raw(&mut self) {
        if self.raw_buf.is_empty() {
            return;
        }
        let data: Vec<char> = std::mem::take(&mut self.raw_buf).concat().chars().collect();
        for chunk in data.chunks(RAW_CHUNK_CHARS) {
            let s: String = chunk.iter().collect();
            let now = (self.clock)();
            self.send("raw", &s, None, now);
        }
    }
}
