//! Claude güven diyaloğu (Python `trust_dialog.py` portu). Saf mantık + enjekte edilebilir G/Ç ([`TrustIo`]): testler tmux'a dokunmaz.
//! Diyalog görülürse YALNIZ KAYITLI klasörde "Yes" seçilir; kayıtsızda DOKUNULMAZ ("unregistered": sahibe sorulur).

const MARKERS: [&str; 3] = [
    "is this a project you created or one you trust",
    "do you trust the files in this folder",
    "trust this folder",
];
const PROMPT_MARKERS: [&str; 6] = [
    "? for shortcuts",
    "shift+tab to cycle",
    "bypass permissions",
    "accept edits",
    "auto mode",
    "esc to interrupt",
];
const CALM_NO_MARKER_FACTOR: u32 = 3;

/// `handle` dönüşü.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    None,
    Accepted,
    Unregistered,
}

impl Trust {
    pub fn as_str(self) -> &'static str {
        match self {
            Trust::None => "none",
            Trust::Accepted => "accepted",
            Trust::Unregistered => "unregistered",
        }
    }
}

fn nonblank(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.trim().is_empty()).collect()
}

fn last_n<'a>(lines: &'a [&'a str], n: usize) -> &'a [&'a str] {
    &lines[lines.len().saturating_sub(n)..]
}

/// Diyalog pane'in SONUNDADIR ve hazır-istem altbilgisini kaplar (konuşma geçmişinde geçen yazı diyalog DEĞİL).
pub fn is_trust_dialog(text: &str) -> bool {
    let lines = nonblank(text);
    let low = last_n(&lines, 30).join("\n").to_lowercase();
    if !MARKERS.iter().any(|m| low.contains(m)) {
        return false;
    }
    let tail = last_n(&lines, 6).join("\n").to_lowercase();
    !PROMPT_MARKERS.iter().any(|m| tail.contains(m))
}

fn word_end(s: &str) -> bool {
    s.chars()
        .next()
        .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
}

fn is_ptr(c: char) -> bool {
    matches!(c, '❯' | '>' | '›')
}

/// `^\s*(imleç\s*)?` : (imleç var mı, kalan).
fn lead(line: &str) -> (bool, &str) {
    let t = line.trim_start();
    match t.chars().next() {
        Some(c) if is_ptr(c) => (true, t[c.len_utf8()..].trim_start()),
        _ => (false, t),
    }
}

fn starts_ci<'a>(s: &'a str, word: &str) -> Option<&'a str> {
    let head: String = s.chars().take(word.chars().count()).collect();
    if head.to_lowercase() == word {
        Some(&s[head.len()..])
    } else {
        None
    }
}

/// (rakam, imleç zaten üstünde mi); numarasız menüde rakam "" (bkz. [`yes_moves`]).
pub fn yes_option(text: &str) -> Option<(String, bool)> {
    for line in text.lines() {
        let (ptr, rest) = lead(line);
        let mut ch = rest.chars();
        if let Some(d) = ch.next().filter(|c| c.is_ascii_digit()) {
            if let Some(after) = ch.as_str().strip_prefix('.') {
                if let Some(r) = starts_ci(after.trim_start(), "yes") {
                    if word_end(r) {
                        return Some((d.to_string(), ptr));
                    }
                }
            }
        }
    }
    yes_moves(text).map(|m| (String::new(), m == 0))
}

/// Numarasız menüde imleçten "Yes" satırına ok tuşu sayısı (+ aşağı, - yukarı); menü/imleç/Yes yoksa None.
pub fn yes_moves(text: &str) -> Option<i32> {
    let lines = nonblank(text);
    let mut opts: Vec<(bool, bool)> = vec![];
    for line in last_n(&lines, 12).iter().rev() {
        let (ptr, rest) = lead(line);
        let yes = starts_ci(rest, "yes").is_some_and(word_end);
        let no = starts_ci(rest, "no").is_some_and(word_end);
        if yes || no {
            opts.insert(0, (ptr, yes));
        } else if !opts.is_empty() {
            break;
        }
    }
    let ptr: Vec<usize> = (0..opts.len()).filter(|&i| opts[i].0).collect();
    let yes: Vec<usize> = (0..opts.len()).filter(|&i| opts[i].1).collect();
    if ptr.len() != 1 || yes.len() != 1 {
        return None;
    }
    Some(yes[0] as i32 - ptr[0] as i32)
}

const RESUME_MARKERS: [&str; 4] = [
    "resume a conversation",
    "select a conversation to resume",
    "resume session",
    "choose a conversation",
];
const LOGIN_MARKERS: [&str; 4] = [
    "select login method",
    "paste code here",
    "choose the text style",
    "let's get started",
];

/// `_MENU_RE`: `^\s*[❯>›]?\s*\d\.\s+\S`.
fn is_menu_line(line: &str) -> bool {
    let (_, rest) = lead(line);
    let mut ch = rest.chars();
    if !ch.next().is_some_and(|c| c.is_ascii_digit()) {
        return false;
    }
    ch.as_str()
        .strip_prefix('.')
        .is_some_and(|a| a.starts_with(char::is_whitespace) && !a.trim().is_empty())
}

/// `trust_dialog.classify`ın TÜR yarısı: pane'de girdi bekleyen diyalog (`trust`, `resume_picker`, `login`, `permission`,
/// `unknown_dialog`) ya da `None`. SAF.
pub fn classify_kind(text: &str) -> Option<&'static str> {
    let lines = nonblank(text);
    if lines.is_empty() {
        return None;
    }
    if is_trust_dialog(text) {
        return Some("trust");
    }
    let tail = last_n(&lines, 8).join("\n").to_lowercase();
    if PROMPT_MARKERS.iter().any(|m| tail.contains(m)) {
        return None;
    }
    let low30 = last_n(&lines, 30).join("\n").to_lowercase();
    if RESUME_MARKERS.iter().any(|m| low30.contains(m)) {
        return Some("resume_picker");
    }
    if LOGIN_MARKERS.iter().any(|m| low30.contains(m)) {
        return Some("login");
    }
    let menu = last_n(&lines, 10)
        .iter()
        .filter(|l| is_menu_line(l))
        .count();
    let hints = [
        "enter to confirm",
        "esc to cancel",
        "to select",
        "use arrow",
    ];
    if menu >= 2 && hints.iter().any(|h| tail.contains(h)) {
        if tail.contains("do you want to proceed") || tail.contains("do you want to allow") {
            return Some("permission");
        }
        return Some("unknown_dialog");
    }
    None
}

/// Enjekte edilen G/Ç (üretimde tmux; testte sahte). `name` hep tam ad (hedef `=ad`).
pub trait TrustIo {
    fn capture(&self, name: &str) -> Option<String>;
    fn send_key(&self, name: &str, key: &str) -> bool;
    fn send_raw(&self, name: &str, text: &str) -> bool;
    fn strip(&self, text: &str) -> String;
    fn log(&self, event: &str, name: &str);
    fn alive(&self) -> bool;
    fn sleep(&self, secs: f64);
}

/// Pane'i `wait` sn izler (Python `handle`; varsayılanlar wait=20, step=1, calm_polls=3).
pub fn handle(
    io: &dyn TrustIo,
    name: &str,
    registered: bool,
    wait: f64,
    step: f64,
    calm_polls: u32,
) -> Trust {
    let (mut waited, mut calm) = (0.0, 0u32);
    while waited <= wait {
        if !io.alive() {
            return Trust::None;
        }
        let text = io.strip(&io.capture(name).unwrap_or_default());
        if is_trust_dialog(&text) {
            if !registered {
                io.log("trust_dialog_unregistered", name);
                return Trust::Unregistered;
            }
            let Some((digit, on_it)) = yes_option(&text) else {
                io.log("trust_dialog_no_yes_option", name);
                return Trust::Unregistered;
            };
            if !on_it && !digit.is_empty() {
                io.send_raw(name, &digit);
                io.sleep(0.3);
            } else if !on_it {
                let moves = yes_moves(&text).unwrap_or(0);
                for _ in 0..moves.abs() {
                    io.send_key(name, if moves > 0 { "Down" } else { "Up" });
                    io.sleep(0.15);
                }
                if yes_moves(&io.strip(&io.capture(name).unwrap_or_default())) != Some(0) {
                    io.log("trust_dialog_cursor_not_on_yes", name);
                    return Trust::Unregistered;
                }
            }
            io.send_key(name, "Enter");
            io.log("trust_dialog_accepted", name);
            return Trust::Accepted;
        }
        calm = if text.trim().is_empty() { 0 } else { calm + 1 };
        let low = text.to_lowercase();
        let has_prompt = PROMPT_MARKERS.iter().any(|m| low.contains(m));
        if calm
            >= if has_prompt {
                calm_polls
            } else {
                calm_polls * CALM_NO_MARKER_FACTOR
            }
        {
            return Trust::None;
        }
        io.sleep(step);
        waited += step;
    }
    Trust::None
}
