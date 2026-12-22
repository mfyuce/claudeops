//! ucli dersleri köprüsü, C8a: `py/claudeops/steward_lessons.py`nin saf kısmının birebir karşılığı.
//!
//! Reviewer'ın `ucli-lessons.md` dosyasındaki `AUTO_TAG` satırları (dersler) hedef projenin çalışan, boşta oturumuna tek
//! `deliver_lesson` eylemiyle iletilir; gönderilenler alıcı kimliğin state'inde satır özetiyle (`lessons_sent`) tutulur,
//! aynı imzalı (aynı model/durum/hata türü) ders bir kez gider. SAF: dosya içeriği ve state parametreyle, saat `now` ile
//! gelir. Kilit altında state yazan `mark_sent`/`mark_failed`/`mark_done`/`resend` G/Ç'dir, burada yok.

use crate::cards::BadValue;
use crate::consts_gen::MARK_LESSON;
use crate::prompts::{bad, is_project_session, items_of, object_of};
use crate::pyc;
use crate::recovery::{dict_of, doc, int_of};
use crate::types::{Action, Project, SessionView, World};
use crate::world::pick_delivery_view;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::sync::LazyLock;

type Doc = Map<String, Value>;

/// Ders: (satır özeti, satır).
pub type Lesson = (String, String);

/// py: steward_lessons.LESSONS_FILE
pub const LESSONS_FILE: &str = "ucli-lessons.md";
/// Reviewer'ın kendi yazdığı satırlar; elle ya da başka oturumun eklediği notlar iletilmez.
///
/// py: steward_lessons.AUTO_TAG
pub const AUTO_TAG: &str = "- [otomatik] ";
/// `lessons_sent` üst sınırı.
///
/// py: steward_lessons.SENT_MAX
pub const SENT_MAX: i64 = 500;
/// Bir mesajda en çok bu kadar ders.
///
/// py: steward_lessons.BATCH_MAX
pub const BATCH_MAX: usize = 5;
/// Bu kadar başarısız iletimden sonra ders bırakılır.
///
/// py: steward_lessons.FAIL_MAX
pub const FAIL_MAX: i64 = 5;
/// Mesajdaki ders satırı üst sınırı (kod noktası).
///
/// py: steward_lessons.LINE_CHARS
pub const LINE_CHARS: usize = 700;
/// Dosyada tutulan `AUTO_TAG` satırı üst sınırı.
///
/// py: steward_lessons.FILE_MAX
pub const FILE_MAX: i64 = 200;
/// `STEWARD-LESSON: <id> <durum> [not]` durumları.
///
/// py: steward_lessons.ACK_STATUSES
pub const ACK_STATUSES: [&str; 5] = ["todo", "tbd", "fixed", "no-action", "duplicate"];
/// `lessons_done` üst sınırı.
///
/// py: steward_lessons.DONE_MAX
pub const DONE_MAX: i64 = 500;
/// İletildi ama bu kadar saat onaysız kalan ders `stale`.
///
/// py: steward_lessons.STALE_HOURS
pub const STALE_HOURS: i64 = 24;
/// İmzada atılan proje adı (Python deseni).
///
/// py: steward_lessons._SIG_PROJECT_RE
pub const SIG_PROJECT_RE: &str = r"^proje=\S+\s+";
/// İmzada atılan `[otomatik]` etiketi + zaman damgası (Python deseni).
///
/// py: steward_lessons._SIG_TS_RE
pub const SIG_TS_RE: &str = r"^(?:- \[otomatik\]\s+)?\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(?::\d{2})?\s+";

// `\d` iki tarafta da Unicode ondalık rakam; `\s`/`\S` `pyc::py_pattern` ile Python tanımına çevrilir (bakış yok).
static SIG_PROJECT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(&pyc::py_pattern(SIG_PROJECT_RE)).ok());
static SIG_TS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(&pyc::py_pattern(SIG_TS_RE)).ok());
static DIGITS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\d+").ok());

/// `lessons_project` ayarından hedef proje adı; kapalı = "". Ayarlarda boş değer anahtarı sildiği için kapatmak
/// `off`/`none`/`-`/`kapalı` ile yapılır (büyük/küçük harf duyarsız, Python `str.lower`). Dizge olmayan değer Python
/// `str()` biçimiyle okunur.
///
/// py: steward_lessons.target_project
pub fn target_project(value: &Value) -> String {
    let s = if pyc::truthy(value) { pyc::str_of(value) } else { String::new() };
    let v = pyc::strip(&s);
    if matches!(v.to_lowercase().as_str(), "" | "off" | "none" | "-" | "kapalı") {
        String::new()
    } else {
        v.to_string()
    }
}

/// Satır özeti: boşluk dizileri tek boşluk, sha1'in ilk 12 onaltılık hanesi.
///
/// py: steward_lessons.line_hash
pub fn line_hash(line: &str) -> String {
    pyc::head(&pyc::sha1_hex(pyc::collapse_ws(line).as_bytes()), 12).to_string()
}

/// `re.sub(<^ desen>, "", s, count=1)`
fn cut_head<'a>(re: &Option<Regex>, s: &'a str) -> &'a str {
    match re.as_ref().and_then(|r| r.find(s)) {
        Some(m) if m.start() == 0 => s.get(m.end()..).unwrap_or(s),
        _ => s,
    }
}

/// Dersin imzası (model/durum/hata türü): zaman damgası, `[otomatik]` etiketi ve proje adı atılır, ` hata=` sonrasındaki
/// rakam dizileri `N` olur (model adındaki rakamlar kalır). Aynı imza = aynı ders.
///
/// py: steward_lessons.signature
pub fn signature(line: &str) -> String {
    let text = cut_head(&SIG_PROJECT, cut_head(&SIG_TS, pyc::strip(line)));
    let (head, sep, error) = match text.split_once(" hata=") {
        Some((h, e)) => (h, " hata=", e),
        None => (text, "", ""),
    };
    let error = match DIGITS.as_ref() {
        Some(r) => r.replace_all(error, "N").into_owned(),
        None => error.to_string(),
    };
    line_hash(&format!("{head}{sep}{error}"))
}

/// Aynı imzayı listede daha önce üretmiş bir dersin özetleri (`duplicate`, iletilmez).
///
/// py: steward_lessons.duplicate_ids
pub fn duplicate_ids(lessons: &[Lesson]) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut dups = BTreeSet::new();
    for (h, ln) in lessons {
        if !seen.insert(signature(ln)) {
            dups.insert(h.clone());
        }
    }
    dups
}

/// Çalışma alanlarının `ucli-lessons.md` içeriklerindeki dersler, dosya sırasıyla, yinelenen özet tek. Dosyayı okumak
/// çağıranda: `texts` her kök için içerik (`String::from_utf8_lossy`, Python'daki `errors="replace"`), okunamayan
/// dosya `None` (Python `OSError`ı atlar). Yalnız (kırpılmış hâli) `AUTO_TAG` ile başlayan satır ders sayılır.
///
/// py: steward_lessons.read_lessons
pub fn read_lessons(texts: &[Option<&str>]) -> Vec<Lesson> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for text in texts.iter().flatten() {
        // Python metin kipi `\r\n`/`\r`yi `\n`e çevirir; `splitlines` üçünü de tek satır sonu saydığından sonuç aynı
        for ln in pyc::splitlines(text) {
            let ln = pyc::strip(ln);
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

/// `AUTO_TAG` satırlarından yalnız SON `keep` tanesi kalır; başka satırlar (başlık, elle not) olduğu gibi. `keep <= 0`
/// ya da sınır aşılmamışsa metin aynen.
///
/// py: steward_lessons.prune_lessons
pub fn prune_lessons(text: &str, keep: i64) -> String {
    let lines = pyc::splitlines_keepends(text);
    let auto: Vec<usize> =
        lines.iter().enumerate().filter(|(_, ln)| ln.starts_with(AUTO_TAG)).map(|(i, _)| i).collect();
    let n = i64::try_from(auto.len()).unwrap_or(i64::MAX);
    if keep <= 0 || n <= keep {
        return text.to_string();
    }
    let drop: BTreeSet<usize> = auto.iter().take(usize::try_from(n - keep).unwrap_or(0)).copied().collect();
    lines.iter().enumerate().filter(|(i, _)| !drop.contains(i)).map(|(_, ln)| *ln).collect()
}

/// `set(v or [])` (yalnız `in` ile sorgulanır): dizge öğeleri; dizgede karakterler, sözlükte anahtarlar. Dizge olmayan
/// hashlenebilir öğe hiçbir özete eşit olmaz. Liste/sözlük öğesi ya da yinelenemeyen değer `BadValue` (`TypeError`).
fn str_set(v: Option<&Value>) -> Result<BTreeSet<String>, BadValue> {
    let mut out = BTreeSet::new();
    for x in items_of(v)? {
        match x {
            Value::String(s) => {
                out.insert(s);
            }
            Value::Array(_) | Value::Object(_) => return Err(bad(&x)),
            _ => {}
        }
    }
    Ok(out)
}

/// `state.lessons_sent_sig` değerleri: gönderilmiş derslerin imzaları.
fn sent_signatures(state: &Doc) -> Result<Vec<String>, BadValue> {
    Ok(dict_of(state.get("lessons_sent_sig"))?.values().filter_map(Value::as_str).map(String::from).collect())
}

/// İletilmemiş dersler: gönderilmemiş, yinelenen imzalı değil, gönderilmiş bir dersle aynı imzalı değil ve
/// `FAIL_MAX` kez başarısız olmamış. Bozuk tipli `lessons_sent` hemen, `lessons_fail` (ya da kaydı) Python'daki gibi
/// yalnız sayacı okunan ders için `BadValue`.
///
/// py: steward_lessons.pending
pub fn pending(lessons: &[Lesson], state: &Doc) -> Result<Vec<Lesson>, BadValue> {
    let sent = str_set(state.get("lessons_sent"))?;
    let fails = state.get("lessons_fail").filter(|v| pyc::truthy(v));
    let dups = duplicate_ids(lessons);
    let mut told: BTreeSet<String> =
        lessons.iter().filter(|(h, _)| sent.contains(h)).map(|(_, ln)| signature(ln)).collect();
    told.extend(sent_signatures(state)?); // satır dosyadan budanmış olabilir
    let mut out = Vec::new();
    for (h, ln) in lessons {
        if sent.contains(h) || dups.contains(h) || told.contains(&signature(ln)) {
            continue;
        }
        let n = match fails {
            None => 0,
            Some(Value::Object(f)) => int_of(f.get(h))?,
            Some(other) => return Err(bad(other)), // Python: `fails.get` AttributeError
        };
        if n < FAIL_MAX {
            out.push((h.clone(), ln.clone()));
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)] // Python imzası birebir
/// Gönderilmemiş dersleri (en çok `BATCH_MAX`) `project`in çalışan, boşta oturumuna iletecek TEK `deliver_lesson`
/// eylemi + `last_directive_at`i güncellenmiş state. Proje kapalı (""), ders yok, proje bu kimliğin değil ya da
/// yalnız görev, oturum yok/meşgul/alt ajanlı ya da `planned` aynı oturuma dokunmuşsa hiçbir şey (state aynen). Bozuk
/// tipli `lessons_sent`/`lessons_fail`/`last_directive_at` `BadValue` (yalnız Python'un okuduğu noktada).
///
/// py: steward_lessons.plan_lesson_deliveries
pub fn plan_lesson_deliveries(
    views: &[SessionView],
    projects: &IndexMap<String, Project>,
    lessons: &[Lesson],
    state: &Doc,
    now: f64,
    project: &str,
    planned: &[Action],
    world: Option<&World>,
) -> Result<(Vec<Action>, Doc), BadValue> {
    let nothing = || Ok((Vec::new(), state.clone()));
    if project.is_empty() || lessons.is_empty() {
        return nothing();
    }
    let todo = pending(lessons, state)?;
    if todo.is_empty() {
        return nothing();
    }
    let own = world.map(|w| w.own_projects(projects));
    let projects = own.as_ref().unwrap_or(projects);
    if projects.get(project).is_none_or(|p| p.only_task) {
        return nothing(); // yalnız görev: ders = yeni iş, itilmez
    }
    let mine: Vec<SessionView> = views
        .iter()
        .filter(|v| {
            is_project_session(v, projects)
                && world.is_none_or(|w| w.session_class(&v.name, v.blueprint.as_deref()) == "own")
        })
        .cloned()
        .collect();
    let Some(v) = pick_delivery_view(&mine, project, "") else { return nothing() };
    if v.busy == Some(true) || v.subagent_active || v.subagent_unknown || planned.iter().any(|a| a.name == v.name) {
        return nothing();
    }
    let batch = todo.get(..BATCH_MAX).unwrap_or(todo.as_slice());
    let mut lda = dict_of(state.get("last_directive_at"))?;
    lda.insert(v.name.clone(), json!(now));
    let mut st = state.clone();
    st.insert("last_directive_at".into(), Value::Object(lda));
    let hashes: Vec<&str> = batch.iter().map(|(h, _)| h.as_str()).collect();
    let lines: Vec<&str> = batch.iter().map(|(_, ln)| ln.as_str()).collect();
    let payload = doc(json!({"project": project, "hashes": hashes, "lines": lines}));
    Ok((vec![Action::new("deliver_lesson", &v.name, "lesson", payload)], st))
}

/// Proje oturumuna gidecek ders bildirimi (direktif şablonuna `extra` olarak gömülür). Satırlar `LINE_CHARS`
/// kod noktasına kırpılır. `ids` doluysa onay satırı (`STEWARD-LESSON: <id> <durum> [not]`) istenir; sayısı satırlarla
/// aynıysa her satır `[id]` ile başlar. `lang` yalnız `en` ise İngilizce.
///
/// py: steward_lessons.build_lesson_message
pub fn build_lesson_message(lines: &[String], lang: &str, ids: Option<&[String]>) -> String {
    let ids = ids.filter(|i| !i.is_empty());
    let mut rows: Vec<String> = lines.iter().map(|ln| pyc::head(ln, LINE_CHARS).to_string()).collect();
    if let Some(ids) = ids.filter(|i| i.len() == rows.len()) {
        rows = ids.iter().zip(&rows).map(|(i, r)| format!("[{i}] {r}")).collect();
    }
    let body = rows.join("\n");
    let statuses = ACK_STATUSES.join("|");
    if lang == "en" {
        let ack = if ids.is_none() {
            String::new()
        } else {
            format!(
                "\nWhen a lesson is handled, confirm it at the END of your reply, one line each, at line start: \
                 `{MARK_LESSON} <id> <status> [short note]`; status: {statuses} (todo/tbd: written to \
                 TODO.md/TOBEDECIDED.md, fixed: fixed, no-action: nothing to do, with reason, duplicate: already handled)."
            )
        };
        return format!(
            "[reviewer lessons] The reviewer could not finish these model/project pairs with ucli. For each: find the \
             cause, write it to TODO/TBD and fix it. Do not re-open lessons already handled.{ack}\n{body}"
        );
    }
    let ack = if ids.is_none() {
        String::new()
    } else {
        format!(
            "\nHer ders işlenince yanıtının SONUNDA, satır başında ayrı satır olarak onayla: `{MARK_LESSON} <id> <durum> \
             [kısa not]`; durum: {statuses} (todo/tbd: TODO.md/TOBEDECIDED.md'ye yazdım, fixed: düzelttim, no-action: \
             gerekçeyle işlem yok, duplicate: zaten işlenmiş)."
        )
    };
    format!(
        "[reviewer dersleri] Reviewer aşağıdaki model/proje çiftlerinde ucli ile review'u bitiremedi. Her biri için: \
         nedenini bul, TODO/TBD'ye yaz ve düzelt. Zaten işlenmiş dersi yeniden açma.{ack}\n{body}"
    )
}

/// `<id> <durum> [not]` -> (id, durum, not); kimlik 12 onaltılık karakter (köşeli parantez/ters tırnak atılır, küçük
/// harfe çevrilir), durum `ACK_STATUSES`ten biri, not en çok 300 kod noktası. Biçim/durum geçersizse `None`.
///
/// py: steward_lessons.parse_ack
pub fn parse_ack(text: &str) -> Option<(String, String, String)> {
    let parts = pyc::split_ws_max(pyc::strip_chars(pyc::strip(text), "`"), 2);
    let (first, second) = (parts.first()?, parts.get(1)?);
    let hid = pyc::strip_chars(first, "[]`").to_lowercase();
    let status = pyc::strip_chars(second, "`,.:;").to_lowercase();
    let hex = |s: &str| s.chars().all(|c| "0123456789abcdef".contains(c));
    if pyc::len(&hid) != 12 || !hex(&hid) || !ACK_STATUSES.contains(&status.as_str()) {
        return None;
    }
    let note = parts.get(2).map_or("", |p| pyc::strip(p));
    Some((hid, status, pyc::head(note, 300).to_string()))
}

/// UI satırları: durum `pending` (hiç gitmedi) | `failed` (`FAIL_MAX` başarısız iletim) | `sent` (iletildi, onay yok) |
/// `stale` (iletildi, `STALE_HOURS` saattir onaysız) | `done` (onaylandı ya da yinelenen imza: `ack` = durum).
/// `states`: alıcı kimliklerin state'leri (gönderildi/zaman/onay birleşir, başarısızlık sayısı en büyüğü). Bozuk tipli
/// alan, sayıya çevrilemeyen sayaç/zaman ya da sözlük olmayan dolu onay kaydı `BadValue`.
///
/// py: steward_lessons.lesson_rows
pub fn lesson_rows(lessons: &[Lesson], states: &[Doc], now: f64) -> Result<Vec<Doc>, BadValue> {
    let mut sent = BTreeSet::new();
    let mut sent_at = Doc::new();
    let mut fails: IndexMap<String, i64> = IndexMap::new();
    let mut done = Doc::new();
    let mut told = BTreeSet::new();
    for st in states {
        told.extend(sent_signatures(st)?);
        sent.extend(str_set(st.get("lessons_sent"))?);
        sent_at.extend(dict_of(st.get("lessons_sent_at"))?);
        for (h, n) in dict_of(st.get("lessons_fail"))? {
            let n = int_of(Some(&n))?;
            let prev = fails.get(&h).copied().unwrap_or(0);
            fails.insert(h, n.max(prev));
        }
        done.extend(dict_of(st.get("lessons_done"))?);
    }
    let dups = duplicate_ids(lessons);
    let mut out = Vec::new();
    for (h, ln) in lessons {
        let mut d = done.get(h).cloned().unwrap_or(Value::Null);
        if !pyc::truthy(&d) && !sent.contains(h) && (dups.contains(h) || told.contains(&signature(ln))) {
            d = json!({"status": "duplicate", "note": "aynı imzalı ders daha önce üretilmişti", "at": null, "session": ""});
        }
        let n_fail = fails.get(h).copied().unwrap_or(0);
        let status = if pyc::truthy(&d) {
            "done"
        } else if sent.contains(h) {
            let stale = match sent_at.get(h).filter(|a| pyc::truthy(a)) {
                Some(at) => now - pyc::to_float(at).ok_or_else(|| bad(at))? > (STALE_HOURS * 3600) as f64,
                None => false,
            };
            if stale {
                "stale"
            } else {
                "sent"
            }
        } else if n_fail >= FAIL_MAX {
            "failed"
        } else {
            "pending"
        };
        let rec = object_of(Some(&d))?; // `(d or {}).get(...)`: dolu ama sözlük olmayan kayıt AttributeError
        let get = |k: &str, default: Value| rec.and_then(|r| r.get(k)).cloned().unwrap_or(default);
        out.push(doc(json!({
            "id": h, "line": ln.strip_prefix(AUTO_TAG).unwrap_or(ln.as_str()), "status": status, "fails": n_fail,
            "sent_at": sent_at.get(h).cloned().unwrap_or(Value::Null), "ack": get("status", json!("")),
            "note": get("note", json!("")), "ack_at": get("at", Value::Null), "session": get("session", json!(""))
        })));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile_and_strip_only_at_start() {
        assert!(SIG_PROJECT.is_some() && SIG_TS.is_some() && DIGITS.is_some());
        let a = "- [otomatik] 2026-11-08 10:00 proje=ncs model=glm-5.3 durum=error hata=zaman aşımı 305 s";
        let b = "- [otomatik] 2026-11-09T11:30:59  proje=vrk model=glm-5.3 durum=error hata=zaman aşımı 9 s";
        assert_eq!(signature(a), signature(b));
        assert_ne!(signature(a), signature(&a.replace("glm-5.3", "glm-5.4")));
        assert_eq!(cut_head(&SIG_PROJECT, "x proje=a b"), "x proje=a b");
    }

    #[test]
    fn prune_keeps_last_auto_lines() {
        let text = format!("# başlık\n{AUTO_TAG}1\n- elle not\n{AUTO_TAG}2\r\n{AUTO_TAG}3");
        assert_eq!(prune_lessons(&text, 2), format!("# başlık\n- elle not\n{AUTO_TAG}2\r\n{AUTO_TAG}3"));
        assert_eq!(prune_lessons(&text, 0), text);
        assert_eq!(prune_lessons(&text, 3), text);
    }
}
