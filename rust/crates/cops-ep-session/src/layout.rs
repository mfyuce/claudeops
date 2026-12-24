//! `py/claudeops/layout.py` Rust karşılığı: gnome-terminal pencerelerini sanal masaüstlerine dağıtma (grid yerleşimi).
//!
//! Saf mantık (grid, monitör/pencere çıktısı ayrıştırma, plan hesabı) dış dünyadan AYRIDIR: `xrandr`/`xdotool`/`wmctrl`/`ps`
//! çağrıları ve uyku [`Env`] üzerinden enjekte edilir; testler gerçek masaüstüne dokunmaz. Alt süreç argv'leri Python ile BİREBİR.
//! Sayılar Python `int` karşılığı `i64`; bölme/mod Python (taban) bölmesi (`div_euclid`/`rem_euclid`; bölen hep pozitif).
//! Uç gövdesi (`web._run_layout`) [`run_layout`]: kilit/bağımlılık/display tespiti [`LayoutEnv`] metotlarıdır (copsd bağlar).
use cops_ep_registry::err::err;
use cops_state::{Json, Map};
use std::collections::{BTreeMap, HashSet};

/// Varsayılan pencere/desktop sayısı (2x2).
pub const GRID: i64 = 4;
/// Geriye uyum sabiti (Python `_QUAD_COLS`).
const QUAD_COLS: i64 = 2;

/// `grid_dims`: (cols, rows); bilinmeyen değer 4'ün (2x2) düzenine düşer.
pub fn grid_dims(grid: i64) -> (i64, i64) {
    match grid {
        2 => (2, 1),
        4 => (2, 2),
        8 => (4, 2),
        _ => (2, 2),
    }
}

/// Ayardaki `layout_grid` değerini (`settings.get("layout_grid") or GRID`) tam sayıya çevirir: tam sayı ya da tam sayı değerli
/// ondalık (Python `4.0 == 4`) kendisi; başka her şey (metin, bool, liste...) sözlükte anahtar olamaz = varsayılan.
pub fn grid_from_json(v: Option<&Json>) -> i64 {
    match v {
        Some(j) if j.truthy() => match j {
            Json::Int(i) => *i,
            Json::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 => *f as i64,
            _ => GRID,
        },
        _ => GRID,
    }
}

/// Python `int(x)` (ayardaki `layout_reserve`; `reserve or 0` + `except (TypeError, ValueError)` → 0). Negatifi KIRPMAZ
/// ([`build_layout_plan`] `max(0, ..)` yapar).
pub fn reserve_from_json(v: Option<&Json>) -> i64 {
    match v {
        None | Some(Json::Null) => 0,
        Some(Json::Bool(b)) => i64::from(*b),
        Some(Json::Int(i)) => *i,
        Some(Json::BigInt(s)) => {
            if s.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        }
        Some(Json::Float(f)) => {
            if f.is_finite() {
                f.trunc() as i64 // `as` doyurur (Python büyük tam sayı verir; sonuç yine usable=1)
            } else {
                0
            }
        }
        Some(Json::Str(s)) => parse_py_int(s).unwrap_or(0),
        Some(_) => 0, // liste/nesne: TypeError → 0
    }
}

fn parse_py_int(s: &str) -> Option<i64> {
    let t = s.trim_matches(py_ws);
    let (neg, digits) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match digits.parse::<i64>() {
        Ok(n) => Some(if neg { -n } else { n }),
        Err(_) => Some(if neg { i64::MIN } else { i64::MAX }), // taşma: Python büyük tam sayı
    }
}

/// Python `str` boşluk kümesi (`isspace`): Unicode boşluk + `\x1c`-`\x1f`.
fn py_ws(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python `str.splitlines()` (satır sonu karakterleri; sondaki ayraç boş satır üretmez).
fn py_splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let is_break = matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if is_break {
            out.push(&s[start..i]);
            let mut next = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(j, '\n')) = it.peek() {
                    it.next();
                    next = j + 1;
                }
            }
            start = next;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Python `str.split(None, n)`: önde boşluk atılır, en çok `n` ayrım, son parça kalanın TAMAMI (sondaki boşluk korunur).
fn split_ws_n(s: &str, n: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s.trim_start_matches(py_ws);
    while !rest.is_empty() {
        if out.len() == n {
            out.push(rest);
            break;
        }
        match rest.find(py_ws) {
            None => {
                out.push(rest);
                break;
            }
            Some(i) => {
                out.push(&rest[..i]);
                rest = rest[i..].trim_start_matches(py_ws);
            }
        }
    }
    out
}

/// Hedef monitörün dikdörtgeni + grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenGeometry {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub cols: i64,
    pub rows: i64,
}

impl ScreenGeometry {
    /// Python varsayılanı: `cols=_QUAD_COLS`, `rows=GRID // _QUAD_COLS`.
    pub fn new(x: i64, y: i64, w: i64, h: i64) -> ScreenGeometry {
        ScreenGeometry {
            x,
            y,
            w,
            h,
            cols: QUAD_COLS,
            rows: GRID / QUAD_COLS,
        }
    }
    pub fn with_grid(x: i64, y: i64, w: i64, h: i64, cols: i64, rows: i64) -> ScreenGeometry {
        ScreenGeometry {
            x,
            y,
            w,
            h,
            cols,
            rows,
        }
    }
    /// `w // cols` (cols 0 olamaz: [`grid_dims`] hep ≥1; yine de panik yok, 0 döner).
    pub fn quad_w(&self) -> i64 {
        self.w.checked_div_euclid(self.cols).unwrap_or(0)
    }
    pub fn quad_h(&self) -> i64 {
        self.h.checked_div_euclid(self.rows).unwrap_or(0)
    }
    pub fn per_desktop(&self) -> i64 {
        self.cols * self.rows
    }
    /// `idx` (0..per_desktop-1) → (x, y) başlangıç koordinatı.
    pub fn quad_pos(&self, idx: i64) -> (i64, i64) {
        let (col, row) = if self.cols == 0 {
            (0, 0)
        } else {
            (idx.rem_euclid(self.cols), idx.div_euclid(self.cols))
        };
        (self.x + col * self.quad_w(), self.y + row * self.quad_h())
    }
}

/// Dış dünya: `xdotool`/`wmctrl`/`xrandr`/`ps` çalıştırma ve uyku.
pub trait Env {
    /// Python `_run`: `argv`yi `DISPLAY=display` + yalnız `HOME`/`PATH` ortamıyla çalıştırır (10 sn zaman aşımı), STDOUT'un
    /// `strip()`lenmiş hâlini döndürür; zaman aşımı/komut yoksa `""` (çıkış kodu YOK sayılır, hata fırlatmaz).
    fn run(&self, argv: &[&str], display: &str) -> String;
    fn sleep(&self, secs: f64);
    /// `ps -eo pid,comm` stdout'u (Python `_gnome_terminal_server_pid`; hata = `""`). Çıktı ayrıştırması [`gnome_terminal_pid_from_ps`].
    fn ps_pid_comm(&self) -> String;
}

/// `web._run_layout` ön koşulları (BAĞ: copsd gerçek uygulaması).
pub trait LayoutEnv: Env {
    // BAĞ: copsd gerçek uygulaması (`web._missing_layout_deps`: eksik `xdotool`/`wmctrl`/`xrandr` adları).
    fn missing_layout_deps(&self) -> Vec<String>;
    // BAĞ: copsd gerçek uygulaması (`web._screen_locked`; ekran kilidi kapısı `cops-cli/src/watch/sys.rs`te benzer kod var).
    fn screen_locked(&self) -> bool;
    // BAĞ: copsd gerçek uygulaması (`detect_display()`; bulunamazsa `""`).
    fn detect_display(&self) -> String;
    // BAĞ: copsd gerçek uygulaması (`os.environ.get("DISPLAY")` dolu mu).
    fn display_env_set(&self) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    pub name: String,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub primary: bool,
}

fn take_digits(s: &str) -> Option<(i64, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    s[..n].parse::<i64>().ok().map(|v| (v, &s[n..]))
}

/// `^(\S+) connected (primary )?(\d+)x(\d+)\+(\d+)\+(\d+)` (satırın başına çapalı, sonuna DEĞİL).
fn parse_monitor_line(line: &str) -> Option<Monitor> {
    let ws_at = line.find(py_ws)?;
    if ws_at == 0 {
        return None;
    }
    let name = &line[..ws_at];
    let rest = line[ws_at..].strip_prefix(" connected ")?;
    let (rest, primary) = match rest.strip_prefix("primary ") {
        Some(r) => (r, true),
        None => (rest, false),
    };
    let (w, rest) = take_digits(rest)?;
    let rest = rest.strip_prefix('x')?;
    let (h, rest) = take_digits(rest)?;
    let rest = rest.strip_prefix('+')?;
    let (x, rest) = take_digits(rest)?;
    let rest = rest.strip_prefix('+')?;
    let (y, _) = take_digits(rest)?;
    Some(Monitor {
        name: name.to_string(),
        x,
        y,
        w,
        h,
        primary,
    })
}

/// `xrandr --query` çıktısındaki her connected monitör (Python `_list_monitors` ayrıştırması).
pub fn parse_monitors(out: &str) -> Vec<Monitor> {
    py_splitlines(out)
        .into_iter()
        .filter_map(parse_monitor_line)
        .collect()
}

/// `_list_monitors`.
pub fn list_monitors<E: Env + ?Sized>(env: &E, display: &str) -> Vec<Monitor> {
    parse_monitors(&env.run(&["xrandr", "--query"], display))
}

/// Hedef monitör seçimi: `screen_y` verilirse o Y'deki ilk monitör, yoksa primary, yoksa ilk.
pub fn pick_monitor(monitors: &[Monitor], screen_y: Option<i64>) -> Option<&Monitor> {
    let mut target = None;
    if let Some(sy) = screen_y {
        target = monitors.iter().find(|m| m.y == sy);
    }
    if target.is_none() {
        target = monitors.iter().find(|m| m.primary);
    }
    if target.is_none() {
        target = monitors.first();
    }
    target
}

/// `xdotool getdisplaygeometry` çıktısı → (w, h); iki sayı değilse varsayılan 1680x1050.
pub fn parse_display_geometry(out: &str) -> (i64, i64) {
    let parts = split_ws_n(out, usize::MAX);
    if parts.len() == 2 {
        if let (Ok(w), Ok(h)) = (parts[0].parse::<i64>(), parts[1].parse::<i64>()) {
            return (w, h);
        }
    }
    (1680, 1050)
}

/// `_get_screen`: hedef monitörün gerçek dikdörtgeni; `xrandr` okunamazsa `xdotool getdisplaygeometry` yedeği.
pub fn get_screen<E: Env + ?Sized>(
    env: &E,
    display: &str,
    screen_y: Option<i64>,
    grid: i64,
) -> ScreenGeometry {
    let (cols, rows) = grid_dims(grid);
    let monitors = list_monitors(env, display);
    if let Some(t) = pick_monitor(&monitors, screen_y) {
        return ScreenGeometry::with_grid(t.x, t.y, t.w, t.h, cols, rows);
    }
    let out = env.run(&["xdotool", "getdisplaygeometry"], display);
    let (w, h) = parse_display_geometry(&out);
    ScreenGeometry::with_grid(0, screen_y.unwrap_or(0), w, h, cols, rows)
}

/// `_base_from_name`: `hc54` → `hc`, `node_b:hc54` → `hc` (host öneki yok sayılır; `:` sonrası boşsa ad olduğu gibi).
pub fn base_from_name(name: &str) -> String {
    let n = match name.split_once(':') {
        Some((_, after)) if !after.is_empty() => after,
        _ => name,
    };
    // `^([a-z]+)\d+$`: `$` sondaki TEK `\n`den önce de eşleşir.
    let core = n.strip_suffix('\n').unwrap_or(n);
    let letters = core.bytes().take_while(u8::is_ascii_lowercase).count();
    let rest = &core[letters..];
    if letters >= 1 && !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
        core[..letters].to_string()
    } else {
        n.to_string()
    }
}

/// `_layout_sort_key`: `host:ad` başlığında sıralamayı yalnız `ad` belirler, host ikinci anahtar.
pub fn layout_sort_key(name: &str) -> (&str, &str) {
    match name.split_once(':') {
        Some((host, base)) => (base, host),
        None => (name, ""),
    }
}

/// `ps -eo pid,comm` çıktısından `gnome-terminal-` sürecinin pid'i (yoksa `""`).
pub fn gnome_terminal_pid_from_ps(out: &str) -> String {
    for line in py_splitlines(out) {
        let parts = split_ws_n(line, 1);
        if parts.len() == 2 && parts[1].trim_matches(py_ws) == "gnome-terminal-" {
            return parts[0].trim_matches(py_ws).to_string();
        }
    }
    String::new()
}

/// Ekleme sırası korunan, var olan anahtarı yerinde güncelleyen sözlük (Python `dict`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrdMap(pub Vec<(String, String)>);

impl OrdMap {
    pub fn new() -> OrdMap {
        OrdMap(Vec::new())
    }
    pub fn set(&mut self, k: &str, v: &str) {
        if let Some(e) = self.0.iter_mut().find(|(a, _)| a == k) {
            e.1 = v.to_string();
        } else {
            self.0.push((k.to_string(), v.to_string()));
        }
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    pub fn contains_key(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(a, b)| (a.as_str(), b.as_str()))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Başlığın başındaki spinner/özel karakterler sıyrılır (`^[^A-Za-z0-9~/]+ ?` → boş).
fn clean_title(title: &str) -> &str {
    title.trim_start_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '~' || c == '/'))
}

/// `wmctrl -l -p` çıktısı → `{win_id: title}` (yalnız `gtp` pid'li pencereler).
pub fn parse_windows(out: &str, gtp: &str) -> OrdMap {
    let mut result = OrdMap::new();
    for line in py_splitlines(out) {
        let parts = split_ws_n(line, 4); // WID DESK PID HOST TITLE
        if parts.len() < 5 {
            continue;
        }
        if parts[2] != gtp {
            continue;
        }
        result.set(parts[0], clean_title(parts[4]));
    }
    result
}

/// `_list_windows`: gnome-terminal pencereleri (sunucu pid'i yoksa `wmctrl` HİÇ çağrılmaz).
pub fn list_windows<E: Env + ?Sized>(env: &E, display: &str) -> OrdMap {
    let gtp = gnome_terminal_pid_from_ps(&env.ps_pid_comm());
    if gtp.is_empty() {
        return OrdMap::new();
    }
    let out = env.run(&["wmctrl", "-l", "-p"], display);
    parse_windows(&out, &gtp)
}

/// `re.search(r"([a-z]+\d+)$", title)` grup 1 (sondaki TEK `\n` öncesi de eşleşir).
fn tail_name(title: &str) -> Option<&str> {
    let t = title.strip_suffix('\n').unwrap_or(title);
    let digits = t.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let head = &t[..t.len() - digits];
    let letters = head
        .bytes()
        .rev()
        .take_while(u8::is_ascii_lowercase)
        .count();
    if letters == 0 {
        None
    } else {
        Some(&t[t.len() - digits - letters..])
    }
}

/// `_is_claude_window`: `known_names` varsa TAM eşleşme, yoksa eski regex sezgisi.
pub fn is_claude_window(title: &str, known_names: Option<&HashSet<String>>) -> bool {
    match known_names {
        Some(k) => k.contains(title),
        None => tail_name(title).is_some(),
    }
}

/// `_session_name_from_title`.
pub fn session_name_from_title(
    title: &str,
    known_names: Option<&HashSet<String>>,
) -> Option<String> {
    match known_names {
        Some(k) => k.contains(title).then(|| title.to_string()),
        None => tail_name(title).map(str::to_string),
    }
}

/// `LayoutPlan`: `assignments` = (win_id, desktop, x, y).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutPlan {
    pub assignments: Vec<(String, i64, i64, i64)>,
    pub screen: ScreenGeometry,
    pub total: usize,
    pub skipped: usize,
}

/// `build_layout_plan` (saf). `reserve`: her desktop'ta SON `reserve` yuva boş (negatif = 0; en az 1 yuva kalır).
/// Döner: (plan, name_to_winid).
pub fn build_layout_plan(
    windows: &OrdMap,
    screen: &ScreenGeometry,
    pinned_names: &[String],
    groups: &[Vec<String>],
    claude_only: bool,
    known_names: Option<&HashSet<String>>,
    reserve: i64,
) -> (LayoutPlan, OrdMap) {
    let reserve_n = reserve.max(0);
    let usable = (screen.per_desktop() - reserve_n).max(1);

    // 1. Session ismine göre pencereleri eşle
    let mut name_to_wid = OrdMap::new();
    let mut skipped = 0usize;
    for (wid, title) in windows.iter() {
        if claude_only && !is_claude_window(title, known_names) {
            skipped += 1;
            continue;
        }
        if let Some(name) = session_name_from_title(title, known_names) {
            name_to_wid.set(&name, wid);
        }
    }

    let mut plan = LayoutPlan {
        assignments: Vec::new(),
        screen: *screen,
        total: name_to_wid.len(),
        skipped,
    };

    // 2. Pinned → ws0 (yinelenen pin adı korunur; `[:usable]` kırpar)
    let ws0_names: Vec<&String> = pinned_names
        .iter()
        .filter(|n| name_to_wid.contains_key(n))
        .collect();
    for (idx, name) in ws0_names.iter().take(usable as usize).enumerate() {
        if let Some(wid) = name_to_wid.get(name) {
            let (x, y) = screen.quad_pos(idx as i64);
            plan.assignments.push((wid.to_string(), 0, x, y));
        }
    }

    // 3. Kalanlar: önce group'lar (base eşleşmesi), sonra tekler
    let placed: HashSet<&str> = ws0_names.iter().map(|s| s.as_str()).collect();
    let mut group_flat: Vec<&str> = Vec::new();
    let mut group_seen: HashSet<&str> = HashSet::new();
    for grp in groups {
        for (n, _) in name_to_wid.iter() {
            if grp.contains(&base_from_name(n)) && !placed.contains(n) && !group_seen.contains(n) {
                group_flat.push(n);
                group_seen.insert(n);
            }
        }
    }
    let mut singles: Vec<&str> = name_to_wid
        .iter()
        .map(|(n, _)| n)
        .filter(|n| !placed.contains(n) && !group_seen.contains(n))
        .collect();
    singles.sort_by(|a, b| layout_sort_key(a).cmp(&layout_sort_key(b))); // kararlı sıralama (Python `sorted`)
    let mut ordered = group_flat;
    ordered.extend(singles);

    // 4. ws1, ws2, ... artan sırayla
    let mut ws = 1i64;
    let mut slot = 0i64;
    for name in ordered {
        if placed.contains(name) {
            continue;
        }
        let Some(wid) = name_to_wid.get(name) else {
            continue;
        };
        let (x, y) = screen.quad_pos(slot);
        plan.assignments.push((wid.to_string(), ws, x, y));
        slot += 1;
        if slot >= usable {
            slot = 0;
            ws += 1;
        }
    }

    (plan, name_to_wid)
}

/// `<prefix>A,B` kalıbını (ilk eşleşen yerde) bul: `signed` ise sayılar `-?\d+`; ayraç `sep`.
fn find_pair(s: &str, prefix: &str, sep: char, signed: bool) -> Option<(i64, i64)> {
    fn num(s: &str, signed: bool) -> Option<(i64, &str)> {
        let (neg, r) = if signed {
            match s.strip_prefix('-') {
                Some(r) => (true, r),
                None => (false, s),
            }
        } else {
            (false, s)
        };
        take_digits(r).map(|(v, rest)| (if neg { -v } else { v }, rest))
    }
    for (i, _) in s.match_indices(prefix) {
        let after = &s[i + prefix.len()..];
        let Some((a, r)) = num(after, signed) else {
            continue;
        };
        let Some(r) = r.strip_prefix(sep) else {
            continue;
        };
        let Some((b, _)) = num(r, signed) else {
            continue;
        };
        return Some((a, b));
    }
    None
}

/// `_place_window`: un-maximize + move + resize, okuyarak doğrula (konum VE boyut ±80 px), en çok 3 deneme.
pub fn place_window<E: Env + ?Sized>(
    env: &E,
    wid: &str,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    display: &str,
) -> bool {
    for _attempt in 0..3 {
        let pos = env.run(&["xdotool", "getwindowgeometry", wid], display);
        let m_pos = find_pair(&pos, "Position: ", ',', true);
        let m_size = find_pair(&pos, "Geometry: ", 'x', false);
        if let (Some((px, py)), Some((pw, ph))) = (m_pos, m_size) {
            if (px - x).abs() <= 80
                && (py - y).abs() <= 80
                && (pw - w).abs() <= 80
                && (ph - h).abs() <= 80
            {
                return true;
            }
        }
        env.run(
            &[
                "wmctrl",
                "-i",
                "-r",
                wid,
                "-b",
                "remove,maximized_vert,maximized_horz",
            ],
            display,
        );
        env.run(
            &["xdotool", "windowmove", wid, &x.to_string(), &y.to_string()],
            display,
        );
        env.run(
            &["xdotool", "windowsize", wid, &w.to_string(), &h.to_string()],
            display,
        );
        env.sleep(0.3);
    }
    false
}

/// `apply_layout`: her desktop'a geçip o desktop'taki pencereleri taşır; oturmayan pencere id'leri döner.
pub fn apply_layout<E: Env + ?Sized>(env: &E, plan: &LayoutPlan, display: &str) -> Vec<String> {
    let mut by_ws: BTreeMap<i64, Vec<(&str, i64, i64)>> = BTreeMap::new();
    for (wid, ws, x, y) in &plan.assignments {
        by_ws.entry(*ws).or_default().push((wid.as_str(), *x, *y));
    }
    let mut failed = Vec::new();
    for (ws, items) in &by_ws {
        env.run(&["wmctrl", "-s", &ws.to_string()], display);
        env.sleep(0.35);
        for &(wid, x, y) in items {
            env.run(
                &["xdotool", "set_desktop_for_window", wid, &ws.to_string()],
                display,
            );
            if !place_window(
                env,
                wid,
                x,
                y,
                plan.screen.quad_w(),
                plan.screen.quad_h(),
                display,
            ) {
                failed.push(wid.to_string());
            }
        }
    }
    env.run(&["wmctrl", "-s", "0"], display);
    failed
}

/// `_run_layout` girdisi: ayarlar + canlı oturum adları (`find_sessions` ∪ `mirrors.running_mirrors()`; yalnız `claude_only` iken kullanılır).
pub struct LayoutCfg<'a> {
    pub settings: &'a Json,
    pub known_names: &'a [String],
}

/// `_err` (kayıt dışı anahtar/biçim hatasında yine de `{ok,error,code}` biçimi).
fn layout_err(lang: &str, key: &str, args: &[(&str, &str)]) -> Json {
    err(lang, key, args).unwrap_or_else(|_| {
        let mut m = Map::new();
        m.insert("ok".into(), Json::Bool(false));
        m.insert("error".into(), Json::from(key.to_string()));
        m.insert("code".into(), Json::from(key.to_string()));
        Json::Object(m)
    })
}

fn csv_names(s: &str) -> Vec<String> {
    s.split(',')
        .map(|b| b.trim_matches(py_ws))
        .filter(|b| !b.is_empty())
        .map(str::to_string)
        .collect()
}

/// `web._run_layout`: yerleşim ucunun gövdesi. Yanıt anahtar sırası Python sözlüğüyle aynı
/// (`ok,total,skipped,assignments,applied,failed`; atama `name,ws,x,y`).
#[allow(clippy::too_many_arguments)] // Python imzası (pin, groups, claude_only, screen_y, dry_run, lang) + env/cfg; birebir tutuldu
pub fn run_layout<E: LayoutEnv + ?Sized>(
    env: &E,
    cfg: &LayoutCfg,
    pin: &str,
    groups: &[String],
    claude_only: bool,
    screen_y: Option<i64>,
    dry_run: bool,
    lang: &str,
) -> Json {
    let missing = env.missing_layout_deps();
    if !missing.is_empty() {
        let joined = missing.join(", ");
        return layout_err(lang, "missing_deps", &[("missing", joined.as_str())]);
    }
    if env.screen_locked() {
        return layout_err(lang, "screen_locked_layout", &[]);
    }

    let display = env.detect_display();
    if !env.display_env_set() && display.is_empty() {
        return layout_err(lang, "no_x11", &[]);
    }

    let pinned = csv_names(pin);
    let group_lists: Vec<Vec<String>> = groups
        .iter()
        .filter(|g| !g.trim_matches(py_ws).is_empty())
        .map(|g| csv_names(g))
        .collect();
    let grid = grid_from_json(cfg.settings.get("layout_grid"));
    let reserve = reserve_from_json(cfg.settings.get("layout_reserve"));

    let windows = list_windows(env, &display);
    let screen = get_screen(env, &display, screen_y, grid);
    let known: Option<HashSet<String>> =
        claude_only.then(|| cfg.known_names.iter().cloned().collect());
    let (plan, name_to_wid) = build_layout_plan(
        &windows,
        &screen,
        &pinned,
        &group_lists,
        claude_only,
        known.as_ref(),
        reserve,
    );

    let mut assignments = Vec::new();
    for (wid, ws, x, y) in &plan.assignments {
        let title = windows.get(wid).unwrap_or(wid);
        let name = name_to_wid
            .iter()
            .find(|(_, w)| *w == wid.as_str())
            .map_or(title, |(n, _)| n);
        let mut m = Map::new();
        m.insert("name".into(), Json::from(name.to_string()));
        m.insert("ws".into(), Json::Int(*ws));
        m.insert("x".into(), Json::Int(*x));
        m.insert("y".into(), Json::Int(*y));
        assignments.push(Json::Object(m));
    }

    let failed = if dry_run {
        Vec::new()
    } else {
        apply_layout(env, &plan, &display)
    };

    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(true));
    m.insert("total".into(), Json::Int(plan.total as i64));
    m.insert("skipped".into(), Json::Int(plan.skipped as i64));
    m.insert("assignments".into(), Json::Array(assignments));
    m.insert("applied".into(), Json::Bool(!dry_run));
    m.insert("failed".into(), Json::Int(failed.len() as i64));
    Json::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Sahte masaüstü: komut çıktıları sabit; pencere konumları `windowmove`/`windowsize` ile değişir (takılı pencere yok sayar).
    struct Fake {
        monitors: String,
        disp: String,
        wmctrl: String,
        ps: String,
        stuck: HashSet<String>,
        init: HashMap<String, (i64, i64, i64, i64)>,
        wins: RefCell<HashMap<String, (i64, i64, i64, i64)>>,
        calls: RefCell<Vec<Json>>,
        missing: Vec<String>,
        locked: bool,
        display: String,
        env_display: bool,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                monitors: String::new(),
                disp: String::new(),
                wmctrl: String::new(),
                ps: "  PID COMMAND\n 100 bash\n 200 gnome-terminal-\n".into(),
                stuck: HashSet::new(),
                init: HashMap::new(),
                wins: RefCell::new(HashMap::new()),
                calls: RefCell::new(Vec::new()),
                missing: vec![],
                locked: false,
                display: ":1".into(),
                env_display: false,
            }
        }
        fn log(&self, parts: Vec<Json>) {
            self.calls.borrow_mut().push(Json::Array(parts));
        }
        fn geom(&self, wid: &str) -> (i64, i64, i64, i64) {
            let mut w = self.wins.borrow_mut();
            *w.entry(wid.to_string())
                .or_insert_with(|| self.init.get(wid).copied().unwrap_or((0, 0, 1000, 1000)))
        }
    }

    impl Env for Fake {
        fn run(&self, argv: &[&str], _display: &str) -> String {
            self.log(argv.iter().map(|s| Json::from(*s)).collect());
            match argv {
                ["xrandr", "--query"] => self.monitors.trim().to_string(),
                ["xdotool", "getdisplaygeometry"] => self.disp.trim().to_string(),
                ["wmctrl", "-l", "-p"] => self.wmctrl.trim().to_string(),
                ["xdotool", "getwindowgeometry", wid] => {
                    let (x, y, w, h) = self.geom(wid);
                    format!("Window {wid}\n  Position: {x},{y} (screen: 0)\n  Geometry: {w}x{h}")
                }
                ["xdotool", "windowmove", wid, x, y] => {
                    let g = self.geom(wid);
                    if !self.stuck.contains(*wid) {
                        self.wins.borrow_mut().insert(
                            wid.to_string(),
                            (x.parse().unwrap(), y.parse().unwrap(), g.2, g.3),
                        );
                    }
                    String::new()
                }
                ["xdotool", "windowsize", wid, w, h] => {
                    let g = self.geom(wid);
                    if !self.stuck.contains(*wid) {
                        self.wins.borrow_mut().insert(
                            wid.to_string(),
                            (g.0, g.1, w.parse().unwrap(), h.parse().unwrap()),
                        );
                    }
                    String::new()
                }
                _ => String::new(),
            }
        }
        fn sleep(&self, secs: f64) {
            self.log(vec![Json::from("sleep"), Json::from(secs)]);
        }
        fn ps_pid_comm(&self) -> String {
            self.log(vec![
                Json::from("ps"),
                Json::from("-eo"),
                Json::from("pid,comm"),
            ]);
            self.ps.clone()
        }
    }

    impl LayoutEnv for Fake {
        fn missing_layout_deps(&self) -> Vec<String> {
            self.missing.clone()
        }
        fn screen_locked(&self) -> bool {
            self.locked
        }
        fn detect_display(&self) -> String {
            self.display.clone()
        }
        fn display_env_set(&self) -> bool {
            self.env_display
        }
    }

    fn names(v: &[&str]) -> HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn grid_and_geometry() {
        assert_eq!(grid_dims(2), (2, 1));
        assert_eq!(grid_dims(8), (4, 2));
        assert_eq!(grid_dims(3), (2, 2));
        let s = ScreenGeometry::with_grid(10, 20, 1001, 501, 4, 2);
        assert_eq!((s.quad_w(), s.quad_h(), s.per_desktop()), (250, 250, 8));
        assert_eq!(s.quad_pos(5), (10 + 250, 20 + 250));
        assert_eq!(ScreenGeometry::new(0, 0, 10, 10).per_desktop(), 4);
        let j = |t: &str| Json::parse(t).unwrap();
        assert_eq!(grid_from_json(Some(&j("8.0"))), 8);
        assert_eq!(grid_from_json(Some(&j("\"8\""))), GRID);
        assert_eq!(grid_from_json(Some(&j("0"))), GRID);
        assert_eq!(grid_from_json(None), GRID);
        assert_eq!(reserve_from_json(Some(&j("\" 2 \""))), 2);
        assert_eq!(reserve_from_json(Some(&j("1.7"))), 1);
        assert_eq!(reserve_from_json(Some(&j("\"x\""))), 0);
        assert_eq!(reserve_from_json(Some(&j("[1]"))), 0);
        assert_eq!(reserve_from_json(Some(&j("true"))), 1);
    }

    #[test]
    fn monitors_parse_and_pick() {
        let out = "Screen 0: minimum 320 x 200\nHDMI-1 connected primary 1920x1080+0+0 (normal) 527mm x 296mm\n   1920x1080 60.00*+\neDP-1 connected 1920x1080+0+1080 (normal)\nDP-2 disconnected (normal)\n eDP-2 connected 1x1+0+0\nX  connected 1x1+0+0\nbad connected 10x20+5\n";
        let m = parse_monitors(out);
        assert_eq!(m.len(), 2);
        assert!(m[0].primary && m[0].name == "HDMI-1" && !m[1].primary);
        assert_eq!(pick_monitor(&m, Some(1080)).unwrap().name, "eDP-1");
        assert_eq!(pick_monitor(&m, Some(7)).unwrap().name, "HDMI-1");
        assert_eq!(pick_monitor(&m, None).unwrap().name, "HDMI-1");
        let nop = parse_monitors("A connected 1x2+3+4\nB connected 5x6+7+8");
        assert_eq!(pick_monitor(&nop, None).unwrap().name, "A");
        assert_eq!(parse_display_geometry("1280 720"), (1280, 720));
        assert_eq!(parse_display_geometry("x"), (1680, 1050));
        assert_eq!(parse_display_geometry("1280 abc"), (1680, 1050));
    }

    #[test]
    fn names_and_sorting() {
        assert_eq!(base_from_name("hc54"), "hc");
        assert_eq!(base_from_name("node_b:hc54"), "hc");
        assert_eq!(base_from_name("trino"), "trino");
        assert_eq!(base_from_name("host:"), "host:");
        assert_eq!(base_from_name("rustrino20260825_1"), "rustrino20260825_1");
        assert_eq!(layout_sort_key("node_b:hc54"), ("hc54", "node_b"));
        assert_eq!(layout_sort_key("hc54"), ("hc54", ""));
        // regex sezgisi yanlış pozitif verir (`x3`): known_names yolunun varlık sebebi
        assert!(is_claude_window("ssh x3", None));
        assert!(!is_claude_window("vim", None));
        assert!(is_claude_window("hc54", None));
        assert!(is_claude_window("a b hc54\n", None));
        assert_eq!(
            session_name_from_title("node_b:hc54", None).as_deref(),
            Some("hc54")
        );
        let k = names(&["trino"]);
        assert!(is_claude_window("trino", Some(&k)));
        assert!(!is_claude_window("hc54", Some(&k)));
        assert_eq!(session_name_from_title("hc54", Some(&k)), None);
    }

    #[test]
    fn windows_parse() {
        let out = "0x01 0 200 host ✳ hc54\n0x02 0 999 host other\n0x03 0 200 host   ~/x  \n0x04 0 200 host\n";
        let w = parse_windows(out, "200");
        assert_eq!(
            w.0,
            vec![
                ("0x01".to_string(), "hc54".to_string()),
                ("0x03".to_string(), "~/x  ".to_string())
            ]
        );
        assert_eq!(
            gnome_terminal_pid_from_ps(" PID COMMAND\n 7 gnome-terminal-\n"),
            "7"
        );
        assert_eq!(gnome_terminal_pid_from_ps(" PID COMMAND\n 7 bash\n"), "");
    }

    #[test]
    fn plan_pins_groups_and_singles() {
        let mut w = OrdMap::new();
        for (i, t) in ["zz1", "hc54", "hcr54", "node_b:aa2", "aa2", "p9"]
            .iter()
            .enumerate()
        {
            w.set(&format!("0x{i}"), t);
        }
        let k = names(&["zz1", "hc54", "hcr54", "node_b:aa2", "aa2", "p9"]);
        let s = ScreenGeometry::with_grid(0, 0, 1000, 1000, 2, 2);
        let (p, n2w) = build_layout_plan(
            &w,
            &s,
            &["p9".to_string(), "none".to_string()],
            &[vec!["hc".to_string()]],
            true,
            Some(&k),
            1,
        );
        assert_eq!(n2w.len(), 6);
        // reserve=1: desktop başına 3 yuva; pin ws0 yuva 0; hc grubu ws1; sonra aa2, node_b:aa2, hcr54, zz1 sırası
        assert_eq!(p.assignments[0], ("0x5".into(), 0, 0, 0));
        assert_eq!(p.assignments[1], ("0x1".into(), 1, 0, 0));
        assert_eq!(p.assignments.len(), 6);
        assert_eq!(p.assignments[2], ("0x4".into(), 1, 500, 0)); // aa2 (çıplak önce)
        assert_eq!(p.assignments[3], ("0x3".into(), 1, 0, 500)); // node_b:aa2
        assert_eq!(p.assignments[4].1, 2);
    }

    #[test]
    fn apply_retries_and_reports_stuck() {
        let mut f = Fake::new();
        f.stuck.insert("0x2".into());
        f.init.insert("0x1".into(), (0, 0, 500, 500));
        let p = LayoutPlan {
            assignments: vec![("0x1".into(), 1, 0, 0), ("0x2".into(), 1, 500, 0)],
            screen: ScreenGeometry::with_grid(0, 0, 1000, 1000, 2, 2),
            total: 2,
            skipped: 0,
        };
        let failed = apply_layout(&f, &p, ":1");
        assert_eq!(failed, vec!["0x2".to_string()]);
        let calls = f.calls.borrow();
        // 0x1 ilk okumada zaten yerinde: windowmove yok
        assert!(!calls
            .iter()
            .any(|c| c.to_compact().contains("windowmove\", \"0x1\"")));
        assert_eq!(
            calls.last().unwrap().to_compact(),
            r#"["wmctrl", "-s", "0"]"#
        );
        assert_eq!(
            calls
                .iter()
                .filter(|c| c.to_compact().contains("windowmove\", \"0x2\""))
                .count(),
            3
        );
    }

    #[test]
    fn run_layout_guards_and_dry_run() {
        let settings = Json::parse("{}").unwrap();
        let cfg = LayoutCfg {
            settings: &settings,
            known_names: &["hc54".to_string()],
        };
        let mut f = Fake::new();
        f.missing = vec!["wmctrl".into(), "xdotool".into()];
        let r = run_layout(&f, &cfg, "", &[], true, None, true, "en");
        assert_eq!(r.get("code").and_then(Json::as_str), Some("missing_deps"));
        assert!(r
            .get("error")
            .and_then(Json::as_str)
            .unwrap()
            .contains("wmctrl, xdotool"));
        f.missing.clear();
        f.locked = true;
        assert_eq!(
            run_layout(&f, &cfg, "", &[], true, None, true, "tr")
                .get("code")
                .and_then(Json::as_str),
            Some("screen_locked_layout")
        );
        f.locked = false;
        f.display.clear();
        assert_eq!(
            run_layout(&f, &cfg, "", &[], true, None, true, "tr")
                .get("code")
                .and_then(Json::as_str),
            Some("no_x11")
        );
        f.display = ":1".into();
        f.monitors = "HDMI-1 connected primary 1000x1000+0+0".into();
        f.wmctrl = "0x01 0 200 h ✳ hc54\n0x02 0 200 h vim".into();
        let r = run_layout(&f, &cfg, "", &[], true, None, true, "tr");
        assert_eq!(
            r.to_compact(),
            r#"{"ok": true, "total": 1, "skipped": 1, "assignments": [{"name": "hc54", "ws": 1, "x": 0, "y": 0}], "applied": false, "failed": 0}"#
        );
        // dry-run: yerleştirme komutu yok
        assert!(!f
            .calls
            .borrow()
            .iter()
            .any(|c| c.to_compact().contains("windowmove")));
        let r = run_layout(&f, &cfg, "", &[], true, None, false, "tr");
        assert_eq!(r.get("applied"), Some(&Json::Bool(true)));
    }

    /// Python kehaneti: AYNI sahte masaüstü senaryoları `py/claudeops/layout.py`'ye (subprocess.run/time.sleep yamalı) verilir;
    /// pencere listesi, ekran, plan, başarısız liste VE alt süreç çağrı günlüğü (argv + uyku) JSON bayt eşit olmalı.
    #[test]
    fn python_oracle_parity() {
        let py = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
        if !py.join("claudeops/layout.py").is_file() {
            return;
        }
        let mon2 = "Screen 0: min\nHDMI-1 connected primary 1000x1000+0+0 (normal)\n   1920x1080 60.00*+\neDP-1 connected 1920x1080+0+1000 (normal)\nDP-2 disconnected\n";
        let wm = "0x01 0 200 h ✳ hc54\n0x02 0 200 h trino\n0x03 0 999 h other7\n0x04 0 200 h node_b:hc54\n0x05 0 200 h vim\n0x06 0 200 h ssh x3\n0x07 0 200 h ⠋ hcr54\n0x08 0 200 h zeta7\n0x09 0 200 h  aa2\n0x0a 0 200 h node_b:aa2\n0x0b 0 200 h aa2\n";
        let scs = serde_json::json!([
            {"monitors": mon2, "disp": "", "wm": wm, "known": ["hc54","trino","node_b:hc54","zeta7","hcr54","aa2","node_b:aa2"], "pinned": ["trino"], "groups": [["hc"]], "claude_only": true, "grid": 4, "reserve": 0, "screen_y": null, "stuck": [], "init": {"0x01": [0,0,500,500]}},
            {"monitors": mon2, "disp": "", "wm": wm, "known": null, "pinned": [], "groups": [], "claude_only": true, "grid": 8, "reserve": 1, "screen_y": 1000, "stuck": ["0x02"], "init": {}},
            {"monitors": mon2, "disp": "", "wm": wm, "known": null, "pinned": ["hc54","hc54","zeta7"], "groups": [["hc","aa"],["trino"]], "claude_only": false, "grid": 2, "reserve": "1", "screen_y": null, "stuck": [], "init": {}},
            {"monitors": "", "disp": "1280 720", "wm": wm, "known": ["hc54","zeta7"], "pinned": [], "groups": [], "claude_only": true, "grid": 3, "reserve": 1.7, "screen_y": 40, "stuck": ["0x01","0x08"], "init": {}},
            {"monitors": "", "disp": "junk", "wm": wm, "known": ["hc54"], "pinned": ["hc54"], "groups": [], "claude_only": true, "grid": 8.0, "reserve": "x", "screen_y": null, "stuck": [], "init": {}},
            {"monitors": mon2, "disp": "", "wm": wm, "known": ["hc54","trino","zeta7","hcr54","aa2"], "pinned": [], "groups": [], "claude_only": true, "grid": 2, "reserve": 5, "screen_y": null, "stuck": [], "init": {"0x01": [0,0,500,1000]}}
        ]);
        let script = r#"
import json, sys, subprocess, time
sys.path.insert(0, sys.argv[1])
from claudeops import layout as L
scs = json.load(sys.stdin)
out = []
for s in scs:
    calls = []
    state = {}
    stuck = set(s["stuck"])
    def geom(w):
        return state.setdefault(w, list(s["init"].get(w, [0, 0, 1000, 1000])))
    def fake_run(cmd, *a, **kw):
        calls.append(list(cmd))
        o = ""
        if cmd[:2] == ["xrandr", "--query"]: o = s["monitors"]
        elif cmd[:2] == ["xdotool", "getdisplaygeometry"]: o = s["disp"]
        elif cmd[:3] == ["wmctrl", "-l", "-p"]: o = s["wm"]
        elif cmd[0] == "ps": o = "  PID COMMAND\n 100 bash\n 200 gnome-terminal-\n"
        elif cmd[:2] == ["xdotool", "getwindowgeometry"]:
            g = geom(cmd[2]); o = "Window %s\n  Position: %d,%d (screen: 0)\n  Geometry: %dx%d" % (cmd[2], g[0], g[1], g[2], g[3])
        elif cmd[:2] == ["xdotool", "windowmove"]:
            g = geom(cmd[2])
            if cmd[2] not in stuck: g[0] = int(cmd[3]); g[1] = int(cmd[4])
        elif cmd[:2] == ["xdotool", "windowsize"]:
            g = geom(cmd[2])
            if cmd[2] not in stuck: g[2] = int(cmd[3]); g[3] = int(cmd[4])
        return subprocess.CompletedProcess(cmd, 0, o, "")
    subprocess.run = fake_run
    time.sleep = lambda x: calls.append(["sleep", x])
    windows = L._list_windows(":1")
    screen = L._get_screen(":1", screen_y=s["screen_y"], grid=s["grid"])
    known = set(s["known"]) if s["known"] is not None else None
    plan, n2w = L.build_layout_plan(windows=windows, screen=screen, pinned_names=s["pinned"], groups=s["groups"],
        claude_only=s["claude_only"], known_names=known, reserve=s["reserve"])
    failed = L.apply_layout(plan, ":1")
    out.append(json.dumps({"windows": windows, "screen": [screen.x, screen.y, screen.w, screen.h, screen.cols, screen.rows],
        "assign": [list(a) for a in plan.assignments], "total": plan.total, "skipped": plan.skipped,
        "n2w": n2w, "failed": failed, "calls": calls}, ensure_ascii=False))
print(json.dumps(out))
"#;
        let mut child = std::process::Command::new("python3")
            .args(["-I", "-c", script, py.to_str().unwrap()])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(scs.to_string().as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "python kehaneti çalışmadı");
        let want: Vec<String> = serde_json::from_slice(&o.stdout).unwrap();

        for (i, s) in scs.as_array().unwrap().iter().enumerate() {
            let sv = |k: &str| s[k].as_str().unwrap().to_string();
            let mut f = Fake::new();
            f.monitors = sv("monitors");
            f.disp = sv("disp");
            f.wmctrl = sv("wm");
            f.stuck = s["stuck"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            for (k, v) in s["init"].as_object().unwrap() {
                let a: Vec<i64> = v
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n.as_i64().unwrap())
                    .collect();
                f.init.insert(k.clone(), (a[0], a[1], a[2], a[3]));
            }
            let windows = list_windows(&f, ":1");
            let grid = grid_from_json(Some(&Json::parse(&s["grid"].to_string()).unwrap()));
            let screen = get_screen(&f, ":1", s["screen_y"].as_i64(), grid);
            let known: Option<HashSet<String>> = s["known"]
                .as_array()
                .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect());
            let strs = |k: &str| -> Vec<String> {
                s[k].as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect()
            };
            let groups: Vec<Vec<String>> = s["groups"]
                .as_array()
                .unwrap()
                .iter()
                .map(|g| {
                    g.as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_str().unwrap().to_string())
                        .collect()
                })
                .collect();
            let reserve = reserve_from_json(Some(&Json::parse(&s["reserve"].to_string()).unwrap()));
            let (plan, n2w) = build_layout_plan(
                &windows,
                &screen,
                &strs("pinned"),
                &groups,
                s["claude_only"].as_bool().unwrap(),
                known.as_ref(),
                reserve,
            );
            let failed = apply_layout(&f, &plan, ":1");
            let omap = |m: &OrdMap| {
                let mut o = Map::new();
                for (k, v) in m.iter() {
                    o.insert(k.to_string(), Json::from(v.to_string()));
                }
                Json::Object(o)
            };
            let mut o = Map::new();
            o.insert("windows".into(), omap(&windows));
            o.insert(
                "screen".into(),
                Json::Array(
                    [
                        screen.x,
                        screen.y,
                        screen.w,
                        screen.h,
                        screen.cols,
                        screen.rows,
                    ]
                    .iter()
                    .map(|n| Json::Int(*n))
                    .collect(),
                ),
            );
            o.insert(
                "assign".into(),
                Json::Array(
                    plan.assignments
                        .iter()
                        .map(|(w, ws, x, y)| {
                            Json::Array(vec![
                                Json::from(w.clone()),
                                Json::Int(*ws),
                                Json::Int(*x),
                                Json::Int(*y),
                            ])
                        })
                        .collect(),
                ),
            );
            o.insert("total".into(), Json::Int(plan.total as i64));
            o.insert("skipped".into(), Json::Int(plan.skipped as i64));
            o.insert("n2w".into(), omap(&n2w));
            o.insert(
                "failed".into(),
                Json::Array(failed.into_iter().map(Json::from).collect()),
            );
            o.insert("calls".into(), Json::Array(f.calls.borrow().clone()));
            assert_eq!(Json::Object(o).to_compact(), want[i], "senaryo {i}");
        }
    }
}
