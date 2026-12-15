//! `watch.Screen` ve `watch.Viewer`: terminale yazan ince katman + yalnız DEĞİŞENİ çizen görüntüleyici durumu.
//! Python ile birebir (tests/watch_view_parity.rs); saat, boyut ve yazıcı enjekte edilir, gerçek tty yalnız `Screen::real_size`.
use super::text::*;
use serde_json::Value;
use std::io::Write;

pub const POPUP_GRACE_SECONDS: f64 = 3.0;
pub const DEFAULT_HISTORY_WARN_AT: i64 = 1900;
/// `tmux_backend.HISTORY_LIMIT` (parite testi Python'daki değerle eşitliği denetler).
pub const HISTORY_LIMIT: i64 = 2000;
pub const STYLE_WARN_TEXT: &str = "\x1b[1;38;5;214m";

fn state_info(state: &str) -> (&'static str, &'static str, &'static str) {
    match state {
        "live" => ("●", "canlı", STYLE_LIVE),
        "waiting" => ("◌", "bekliyor", STYLE_WAITING),
        "reconnecting" => ("◌", "yeniden bağlanıyor", STYLE_RECONNECTING),
        _ => ("◌", "bağlanıyor", STYLE_WAITING),
    }
}

/// Gerçek terminale yazan katman; yazma hatası `dead`i işaretler.
pub struct Screen<W: Write> {
    out: W,
    title: String,
    size_fn: Option<Box<dyn Fn() -> (i64, i64)>>,
    bracketed_paste: bool,
    pub dead: bool,
}

impl<W: Write> Screen<W> {
    pub fn new(
        out: W,
        title: &str,
        size_fn: Option<Box<dyn Fn() -> (i64, i64)>>,
        bracketed_paste: bool,
    ) -> Self {
        let title = title
            .chars()
            .filter(|&c| (c as u32) >= 32 && c as u32 != 127)
            .collect();
        Self {
            out,
            title,
            size_fn,
            bracketed_paste,
            dead: false,
        }
    }

    pub fn write(&mut self, data: &str) {
        if self.dead || data.is_empty() {
            return;
        }
        if self
            .out
            .write_all(data.as_bytes())
            .and_then(|_| self.out.flush())
            .is_err()
        {
            self.dead = true;
        }
    }

    pub fn size(&self) -> (i64, i64) {
        match &self.size_fn {
            Some(f) => f(),
            None => real_size(),
        }
    }

    pub fn title_seq(&self) -> String {
        format!("\x1b]0;{}\x07", self.title)
    }

    pub fn enter(&mut self) {
        let s = format!(
            "\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[2J{}{}",
            if self.bracketed_paste {
                "\x1b[?2004h"
            } else {
                ""
            },
            self.title_seq()
        );
        self.write(&s);
    }

    pub fn leave(&mut self) {
        let s = format!(
            "{}\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l",
            if self.bracketed_paste {
                "\x1b[?2004l"
            } else {
                ""
            }
        );
        self.write(&s);
    }

    pub fn into_inner(self) -> W {
        self.out
    }
}

/// stdout tty boyutu; olmazsa `COLUMNS`/`LINES`, sonra 80x24 (Python `shutil.get_terminal_size` sırası, stdout için).
pub fn real_size() -> (i64, i64) {
    let mut ws = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: geçerli winsize işaretçisi, yalnız okuma amaçlı ioctl.
    let ok = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) } == 0;
    if ok && ws.ws_col > 0 && ws.ws_row > 0 {
        return (ws.ws_col as i64, ws.ws_row as i64);
    }
    let env = |k: &str| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|v| *v > 0)
    };
    (env("COLUMNS").unwrap_or(80), env("LINES").unwrap_or(24))
}

type Overlay = Box<dyn Fn(i64) -> Option<(String, String)>>;
type Follow = Box<dyn FnMut((i64, i64), (i64, i64))>;

/// Bkz. modül belgesi.
pub struct Viewer<'a, W: Write> {
    pub screen: Screen<W>,
    clock: &'a dyn Fn() -> f64,
    resize: bool,
    pub state: String,
    pub detail: String,
    pub severe: bool,
    pub retry_in: Option<f64>,
    pub transport_name: String,
    pub hint: String,
    pub history_warn_at: i64,
    pub frame: Option<Value>,
    pub fresh_at: Option<f64>,
    pub trouble_since: Option<f64>,
    pub popup_hidden: bool,
    frame_key: Option<(Value, Value, Value)>,
    body_dirty: bool,
    status_key: Option<(String, String, i64, i64)>,
    pub context_text: String,
    popup_key: Option<(Option<Popup>, i64, i64)>,
    last_size: Option<(i64, i64)>,
    resized_for: Option<(i64, i64)>,
    pub follow: Option<Follow>,
    pub overlay: Option<Overlay>,
    /// Çağıranın o çizim için hesapladığı çubuk (denetleyici `bar` görüntüleyiciyi ödünç aldığından kapanış olamaz).
    pub overlay_text: Option<(String, String)>,
    body_override: Option<Vec<String>>,
}

fn pos_int(v: Option<&Value>) -> Option<i64> {
    v.filter(|v| v.is_i64() || v.is_u64())
        .and_then(Value::as_i64)
}

impl<'a, W: Write> Viewer<'a, W> {
    pub fn new(screen: Screen<W>, resize: bool, clock: &'a dyn Fn() -> f64) -> Self {
        Self {
            screen,
            clock,
            resize,
            state: "connecting".into(),
            detail: String::new(),
            severe: false,
            retry_in: None,
            transport_name: String::new(),
            hint: String::new(),
            history_warn_at: DEFAULT_HISTORY_WARN_AT,
            frame: None,
            fresh_at: None,
            trouble_since: None,
            popup_hidden: false,
            frame_key: None,
            body_dirty: true,
            status_key: None,
            context_text: String::new(),
            popup_key: None,
            last_size: None,
            resized_for: None,
            follow: None,
            overlay: None,
            overlay_text: None,
            body_override: None,
        }
    }

    pub fn body_override(&self) -> Option<&[String]> {
        self.body_override.as_deref()
    }

    pub fn set_body_override(&mut self, lines: Option<&[String]>) {
        if lines.map(<[String]>::to_vec) != self.body_override {
            self.body_override = lines.map(<[String]>::to_vec);
            self.body_dirty = true;
        }
    }

    pub fn apply_frame(&mut self, frame: &Value) {
        let (state, detail) = classify_frame(frame);
        if state == "live" {
            let g = |k: &str| frame.get(k).cloned().unwrap_or(Value::Null);
            let key = (g("text"), g("cols"), g("rows"));
            if self.frame_key.as_ref() != Some(&key) {
                self.frame_key = Some(key);
                self.body_dirty = true;
            }
            self.frame = Some(frame.clone());
            self.fresh_at = Some((self.clock)());
            self.trouble_since = None;
            self.popup_hidden = false;
        } else {
            self.note_trouble();
        }
        self.state = state.into();
        self.detail = clean_text(&detail);
        self.severe = false;
        self.retry_in = None;
    }

    pub fn confirm_fresh(&mut self) {
        if self.state == "live" {
            self.fresh_at = Some((self.clock)());
        }
    }

    pub fn apply_failure(&mut self, detail: &str, severe: bool) {
        self.note_trouble();
        self.state = "reconnecting".into();
        self.detail = clean_text(detail);
        self.severe = severe;
    }

    fn note_trouble(&mut self) {
        if self.trouble_since.is_none() {
            self.trouble_since = Some((self.clock)());
        }
    }

    pub fn dismiss_popup(&mut self) {
        if self.trouble_since.is_some() {
            self.popup_hidden = true;
        }
    }

    pub fn popup_visible(&self) -> bool {
        (self.state == "reconnecting" || self.state == "waiting")
            && !self.popup_hidden
            && self
                .trouble_since
                .is_some_and(|t| (self.clock)() - t >= POPUP_GRACE_SECONDS)
    }

    fn popup(&self, cols: i64, body_rows: i64) -> Option<Popup> {
        if !self.popup_visible() {
            return None;
        }
        let (title, hint) = describe_problem(&self.state, &self.detail, self.severe);
        let style = if self.severe {
            STYLE_SEVERE
        } else {
            state_info(&self.state).2
        };
        popup_layout(&title, &self.detail, &hint, style, cols, body_rows)
    }

    pub fn set_retry_in(&mut self, seconds: Option<f64>) {
        self.retry_in = seconds;
    }

    pub fn status(&self) -> (String, String) {
        let (icon, label, mut style) = state_info(&self.state);
        if self.severe {
            style = STYLE_SEVERE;
        }
        let mut head = format!("{icon} {label}");
        if let Some(r) = self.retry_in.filter(|r| *r > 0.0) {
            head.push_str(&format!(" ({} sn)", r.ceil() as i64));
        }
        let mut parts = vec![head];
        if self.state != "live" {
            if let Some(f) = self.fresh_at {
                parts.push(format!(
                    "son güncelleme {} önce",
                    fmt_age((self.clock)() - f)
                ));
            }
        }
        if !self.detail.is_empty() {
            parts.push(self.detail.clone());
        }
        if let Some((c, r)) = self.pane_size() {
            parts.push(format!("{c}×{r}"));
        }
        if let Some(l) = self.lines_part(style) {
            parts.push(l);
        }
        for p in [&self.context_text, &self.transport_name, &self.hint] {
            if !p.is_empty() {
                parts.push(p.clone());
            }
        }
        (format!(" {}", parts.join(" · ")), style.to_string())
    }

    fn lines_part(&self, style: &str) -> Option<String> {
        let frame = self.frame.as_ref()?;
        if frame.get("alternate_screen").is_some_and(truthy) {
            return None;
        }
        let hist = pos_int(frame.get("history_size")).filter(|h| *h >= 0)?;
        let text = format!("{hist}/{HISTORY_LIMIT} satır");
        Some(if hist >= self.history_warn_at {
            format!("{STYLE_WARN_TEXT}{text}{style}")
        } else {
            text
        })
    }

    fn pane_size(&self) -> Option<(i64, i64)> {
        let f = self.frame.as_ref()?;
        let (c, r) = (pos_int(f.get("cols"))?, pos_int(f.get("rows"))?);
        (c > 0 && r > 0).then_some((c, r))
    }

    pub fn render(&mut self) {
        let (cols, rows) = self.screen.size();
        let mut out = String::new();
        let pane = self.pane_size();
        if let (true, Some(p)) = (self.resize, pane) {
            if Some(p) != self.resized_for {
                out.push_str(&format!("\x1b[8;{};{}t", p.1 + 1, p.0));
                self.resized_for = Some(p);
            }
        }
        if let (Some(f), true, Some(p)) = (self.follow.as_mut(), self.resize, pane) {
            if self.resized_for == Some(p) {
                f((cols, rows), (p.0, p.1 + 1));
            }
        }
        if Some((cols, rows)) != self.last_size {
            self.last_size = Some((cols, rows));
            self.body_dirty = true;
            self.status_key = None;
            out.push_str(&self.screen.title_seq());
        }
        let popup = self.popup(cols, rows - 1);
        let pk = (popup.clone(), cols, rows);
        if self.popup_key.as_ref() != Some(&pk) {
            self.popup_key = Some(pk);
            self.body_dirty = true;
        }
        if self.body_dirty {
            let lines: Vec<String> = if let Some(o) = &self.body_override {
                o.iter()
                    .take((rows - 1).max(0) as usize)
                    .map(|l| truncate_ansi(l, cols))
                    .collect()
            } else if let Some(f) = &self.frame {
                let lite = f.get("lite").is_some_and(truthy);
                fit_lines(
                    f.get("text").and_then(Value::as_str).unwrap_or(""),
                    cols,
                    rows - 1,
                    lite,
                )
            } else {
                vec![]
            };
            out.push_str(&build_body(&lines, rows - 1));
            if let Some(p) = &popup {
                out.push_str(&build_popup(p));
            }
            self.body_dirty = false;
        }
        let (mut text, mut style) = self.status();
        if let Some(ov) = &self.overlay {
            if let Some((t, s)) = ov(cols) {
                text = t;
                style = s;
            }
        }
        if let Some((t, s)) = self.overlay_text.clone() {
            text = t;
            style = s;
        }
        let key = (text.clone(), style.clone(), cols, rows);
        if self.status_key.as_ref() != Some(&key) {
            out.push_str(&build_status(&text, &style, cols, rows));
            self.status_key = Some(key);
        }
        self.screen.write(&out);
    }
}
