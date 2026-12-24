//! G7 dilim 48: `GET /api/steward/review/lessons` (web_steward.py `http_review_lessons`; steward_lessons.py `read_lessons`,
//! `lesson_rows`, `target_project` ve onların saf yardımcıları `line_hash`, `signature`, `duplicate_ids`).
//!
//! ÇOĞALTMA: aynı mantık `cops-steward-core::lessons` içinde de var (tick'in ders iletimi için). ep-steward çekirdeğe
//! BAĞLANAMAZ (serde_json `preserve_order` copsd ikilisine yayılır: docs/rs-b0.md R1), bu yüzden burada `cops_state::Json`
//! üzerinde yeniden yazıldı; birleştirme B11 notunda. Bilinçli fark: çekirdek, Python'un istisna vereceği (ve vermeyeceği
//! bazı) bozuk türlerde `BadValue` döner; burada Python'un istisna verdiği YA DA emin olunamayan her tür `None` (= isteği
//! Python'a bırak), Python'un çalıştığı biçimler (liste/sözlük/dizge `lessons_sent`) aynen işlenir.
//!
//! Yalnız dosyalar: ders dosyaları (`<reviewer kökü>/ucli-lessons.md`, `read_lessons` hangi kökler: `reviewer_ids()` sıralı),
//! her kimliğin `state.json`u, ayar. Saat `GetPorts::now`.
use crate::getports::GetPorts;
use crate::post::reviewer_ids;
use crate::projview::{load_state, or_int};
use crate::{review, store};
use cops_review_core::flow::sha1_hex;
use cops_review_core::py::splitlines;
use cops_state::pycompat::{self, is_re_digit, is_space};
use cops_state::{Json, Map, StateDocs};
use std::collections::{BTreeMap, BTreeSet};

const LESSONS_FILE: &str = "ucli-lessons.md";
const AUTO_TAG: &str = "- [otomatik] ";
const FAIL_MAX: i64 = 5;
const STALE_HOURS: i64 = 24;

type Lesson = (String, String);

/// `target_project(value)` (`value` ayardan gelen dize; `steward_config` zaten `str(..).strip()` yapmıştır).
fn target_project(value: &str) -> String {
    let v = pycompat::strip(value);
    if matches!(
        pycompat::lower(v).as_str(),
        "" | "off" | "none" | "-" | "kapalı"
    ) {
        String::new()
    } else {
        v.to_string()
    }
}

/// `" ".join(s.split())`.
fn collapse_ws(s: &str) -> String {
    s.split(is_space)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `line_hash`: boşluk dizileri tek boşluk, sha1'in ilk 12 onaltılık hanesi.
fn line_hash(line: &str) -> String {
    sha1_hex(collapse_ws(line).as_bytes())[..12].to_string()
}

/// `^(?:- \[otomatik\]\s+)?\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(?::\d{2})?\s+` ile eşleşen önek uzunluğu (bayt). Regex motoru
/// KULLANILMAZ: Python `\s` (U+001C..U+001F dahil) ve `\d` (Unicode Nd) Rust'ın `\s`/`\d`sinden ayrışır. Açgözlü gruplar
/// geri izlemeyle başka sonuç vermez (`\s+` sonrası hep rakam/boşluk olmayan bir karakter beklenir), bu yüzden tek geçiş yeter.
fn ts_prefix_len(s: &str) -> Option<usize> {
    let ws_len = |t: &str| t.len() - t.trim_start_matches(is_space).len();
    let mut start = 0;
    if let Some(rest) = s.strip_prefix("- [otomatik]") {
        let n = ws_len(rest);
        if n > 0 {
            start = "- [otomatik]".len() + n;
        }
    }
    let rest = &s[start..];
    // sabit kalıp: D D D D - D D - D D [ T] D D : D D
    const PAT: &str = "dddd-dd-dd*dd:dd";
    let mut it = rest.char_indices();
    for p in PAT.chars() {
        let (_, ch) = it.next()?;
        let ok = match p {
            'd' => is_re_digit(ch),
            '*' => ch == ' ' || ch == 'T',
            lit => ch == lit,
        };
        if !ok {
            return None;
        }
    }
    let after_minutes = rest.len() - it.as_str().len();
    let tail = &rest[after_minutes..];
    // `(?::\d{2})?` açgözlü; ardından `\s+` tutmazsa saniyesiz denenir (orada `\s+` ':' üstünde tutmaz)
    let mut sec = tail.char_indices();
    if let (Some((_, ':')), Some((_, a)), Some((_, b))) = (sec.next(), sec.next(), sec.next()) {
        if is_re_digit(a) && is_re_digit(b) {
            let t2 = sec.as_str();
            let n = ws_len(t2);
            if n > 0 {
                return Some(rest.len() - t2.len() + start + n);
            }
        }
    }
    let n = ws_len(tail);
    (n > 0).then_some(start + after_minutes + n)
}

/// `^proje=\S+\s+` ile eşleşen önek uzunluğu (bayt).
fn project_prefix_len(s: &str) -> Option<usize> {
    let rest = s.strip_prefix("proje=")?;
    let non_ws = rest.len() - rest.trim_start_matches(|c: char| !is_space(c)).len();
    if non_ws == 0 {
        return None;
    }
    let after = &rest[non_ws..];
    let ws = after.len() - after.trim_start_matches(is_space).len();
    (ws > 0).then_some("proje=".len() + non_ws + ws)
}

/// `re.sub(r"\d+", "N", s)` (`\d` = Unicode ondalık rakam).
fn digits_to_n(s: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for ch in s.chars() {
        if is_re_digit(ch) {
            if !in_run {
                out.push('N');
                in_run = true;
            }
        } else {
            in_run = false;
            out.push(ch);
        }
    }
    out
}

/// `signature(line)`.
fn signature(line: &str) -> String {
    let s = pycompat::strip(line);
    let s = ts_prefix_len(s).map_or(s, |n| &s[n..]);
    let text = project_prefix_len(s).map_or(s, |n| &s[n..]);
    let (head, sep, error) = match text.split_once(" hata=") {
        Some((h, e)) => (h, " hata=", e),
        None => (text, "", ""),
    };
    line_hash(&format!("{head}{sep}{}", digits_to_n(error)))
}

/// `duplicate_ids(lessons)`.
fn duplicate_ids(lessons: &[Lesson]) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut dups = BTreeSet::new();
    for (h, ln) in lessons {
        if !seen.insert(signature(ln)) {
            dups.insert(h.clone());
        }
    }
    dups
}

/// `read_lessons(roots)`: her kökün `ucli-lessons.md` içeriği (`errors="replace"`; okunamayan `None` = atlanır).
fn read_lessons(texts: &[Option<String>]) -> Vec<Lesson> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for text in texts.iter().flatten() {
        for ln in splitlines(text) {
            let ln = pycompat::strip(ln);
            if !ln.starts_with(AUTO_TAG) {
                continue;
            }
            let h = line_hash(ln);
            if seen.insert(h.clone()) {
                out.push((h, ln.to_string()));
            }
        }
    }
    out
}

/// `set(v or [])` yalnız `in` ile sorgulanır: dizge öğeleri. `None` = Python `TypeError` (yinelenemeyen ya da
/// hashlenemeyen öğe). Dizgede karakterler (12 karakterlik özete eşit olamaz) yok sayılır.
fn str_set(v: Option<&Json>) -> Option<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    match v {
        None => {}
        Some(j) if !j.truthy() => {}
        Some(Json::Array(a)) => {
            for x in a {
                match x {
                    Json::Str(s) => {
                        out.insert(s.clone());
                    }
                    Json::Array(_) | Json::Object(_) => return None,
                    _ => {}
                }
            }
        }
        Some(Json::Object(m)) => out.extend(m.keys().cloned()),
        Some(Json::Str(_)) => {}
        Some(_) => return None,
    }
    Some(out)
}

/// `dict(v or {})`; dolu ama sözlük olmayan değer `None` (Python bazı biçimlerde çalışır, bazılarında fırlatır: Python'a).
fn dict_or_empty(v: Option<&Json>) -> Option<Map> {
    match v {
        None => Some(Map::new()),
        Some(j) if !j.truthy() => Some(Map::new()),
        Some(Json::Object(m)) => Some(m.clone()),
        Some(_) => None,
    }
}

/// `float(at)` (yalnız `at` doğruyken çağrılır); `None` = `TypeError`/`ValueError`.
fn to_float(at: &Json) -> Option<f64> {
    match at {
        Json::Int(i) => Some(*i as f64),
        Json::Float(f) => Some(*f),
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        Json::Str(s) => pycompat::parse_float(s),
        _ => None,
    }
}

/// `lesson_rows(lessons, states, now)`; `None` = Python (istisna ya da emin olunamayan tür).
fn lesson_rows(lessons: &[Lesson], states: &[Map], now: f64) -> Option<Vec<Json>> {
    let mut sent: BTreeSet<String> = BTreeSet::new();
    let mut sent_at = Map::new();
    let mut fails: BTreeMap<String, i64> = BTreeMap::new();
    let mut done = Map::new();
    let mut told: BTreeSet<String> = BTreeSet::new();
    for st in states {
        let sigs = dict_or_empty(st.get("lessons_sent_sig"))?;
        told.extend(
            sigs.iter()
                .filter_map(|(_, g)| g.as_str().map(String::from)),
        );
        sent.extend(str_set(st.get("lessons_sent"))?);
        sent_at.extend(dict_or_empty(st.get("lessons_sent_at"))?);
        for (h, n) in dict_or_empty(st.get("lessons_fail"))? {
            let n = or_int(Some(&n))?;
            let prev = fails.get(&h).copied().unwrap_or(0);
            fails.insert(h, n.max(prev));
        }
        done.extend(dict_or_empty(st.get("lessons_done"))?);
    }
    let dups = duplicate_ids(lessons);
    let mut out = Vec::new();
    for (h, ln) in lessons {
        let mut d = done.get(h).cloned().unwrap_or(Json::Null);
        if !d.truthy() && !sent.contains(h) && (dups.contains(h) || told.contains(&signature(ln))) {
            d = store::object([
                ("status", Json::from("duplicate")),
                ("note", Json::from("aynı imzalı ders daha önce üretilmişti")),
                ("at", Json::Null),
                ("session", Json::from("")),
            ]);
        }
        let n_fail = fails.get(h).copied().unwrap_or(0);
        let status = if d.truthy() {
            "done"
        } else if sent.contains(h) {
            match sent_at.get(h).filter(|a| a.truthy()) {
                Some(at) if now - to_float(at)? > (STALE_HOURS * 3600) as f64 => "stale",
                _ => "sent",
            }
        } else if n_fail >= FAIL_MAX {
            "failed"
        } else {
            "pending"
        };
        // `(d or {}).get(..)`: dolu ama sözlük olmayan kayıt `AttributeError`
        let rec: Option<&Map> = match &d {
            j if !j.truthy() => None,
            Json::Object(m) => Some(m),
            _ => return None,
        };
        let get = |k: &str, default: Json| rec.and_then(|r| r.get(k)).cloned().unwrap_or(default);
        out.push(store::object([
            ("id", Json::from(h.as_str())),
            ("line", Json::from(ln.strip_prefix(AUTO_TAG).unwrap_or(ln))),
            ("status", Json::from(status)),
            ("fails", Json::Int(n_fail)),
            ("sent_at", sent_at.get(h).cloned().unwrap_or(Json::Null)),
            ("ack", get("status", Json::from(""))),
            ("note", get("note", Json::from(""))),
            ("ack_at", get("at", Json::Null)),
            ("session", get("session", Json::from(""))),
        ]));
    }
    Some(out)
}

/// `GET /api/steward/review/lessons[?steward=<sid>]`.
pub fn review_lessons(docs: &StateDocs, ports: &dyn GetPorts, raw_query: &str) -> Option<Json> {
    // `_reviewer_cfg(sid)`: reviewer değilse Python'un red yanıtı
    if let Err(e) = review::reviewer(docs, raw_query)? {
        return Some(e);
    }
    let settings = store::settings(docs)?;
    let texts: Vec<Option<String>> = reviewer_ids(&settings)
        .iter()
        .map(|i| {
            std::fs::read(store::root(docs, i).join(LESSONS_FILE))
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        })
        .collect();
    let lessons = read_lessons(&texts);
    let ids = settings.steward_ids();
    let mut states = Vec::new();
    let mut projects: BTreeSet<String> = BTreeSet::new();
    for i in &ids {
        states.push(load_state(docs, i)?);
        projects.insert(target_project(
            settings.steward_config(i).ok()?.str_of("lessons_project"),
        ));
    }
    projects.remove("");
    let rows = lesson_rows(&lessons, &states, ports.now())?;
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("lessons", Json::Array(rows)),
        (
            "target",
            Json::from(projects.iter().next().map_or("", String::as_str)),
        ),
    ]))
}
