//! C8d dilim 18: Python `_tick_once_inner` KUYRUĞUNDAKİ günlük bakım adımları: `maybe_daily_summary` (özet yaz + ntfy + `summary` olayı +
//! `compact_log` + `rotate_log`, kaçan günler önce) ve `maybe_pending_digest` (günde 2 dilimde bekleyen sahip soruları özeti).
//! Saf mantık `cops-steward-core` (`report`, `notify`); burada yalnız dosya/durum yapıştırıcısı. Bildirim enjekte edilir (`notify`).
use crate::storewrite::StoreWriter;
use cops_state::fsutil::FileLock;
use cops_state::Json;
use cops_steward_core::consts_gen::{PENDING_DIGEST_HOURS, SUMMARY_CATCHUP_DAYS};
use cops_steward_core::report;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// py `NTFY_SUMMARY_CHARS`.
pub const NTFY_SUMMARY_CHARS: usize = 1500;
/// py `steward.LOG_MAX_BYTES`.
pub const LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;

/// Kimlik ayarlarından gereken alanlar.
pub struct TailCfg<'a> {
    pub sid: &'a str,
    pub lang: &'a str,
    pub summary_hour: i64,
    /// `maybe_dry_ask`: ayarın bugünkü değerleri (`dry` ise sorulabilir)
    pub wake_gate: &'a str,
    pub keepwarm: &'a str,
    /// `rotate_log` eşiği (varsayılan [`LOG_MAX_BYTES`]; test küçültür).
    pub log_max_bytes: u64,
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn jstr(s: &str) -> Json {
    Json::from(s)
}

fn log_path(store: &StoreWriter) -> PathBuf {
    store.root().join("log.jsonl")
}

fn daily_file(store: &StoreWriter, date: &str) -> PathBuf {
    store.root().join("daily").join(format!("{date}.md"))
}

/// py `atomic_write_text` (tmp + fsync + rename).
fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// py `orphan_summary()` (durum dosyasından, tarama yok): `{servers, procs}`; dosya/alan okunamazsa `None` (satır atlanır).
pub fn orphan_summary(state_dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(state_dir.join("periodic_state.json")).ok();
    let st: Value = text
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    let obj = |v: Option<&Value>| {
        v.filter(|x| x.is_object())
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}))
    };
    let d = obj(st.get("orphan_watch").and_then(|o| o.get("detail")));
    let len = |v: Option<&Value>| v.and_then(Value::as_array).map_or(0, Vec::len);
    Some(serde_json::json!({
        "servers": len(obj(d.get("sockets")).get("orphans")),
        "procs": len(d.get("procs")),
    }))
}

/// py `_write_summary`: özeti yaz + gönder + logla; sonra o günün `tick` satırlarını katla ve gerekirse devret.
fn write_summary(
    store: &StoreWriter,
    cfg: &TailCfg<'_>,
    date: &str,
    late: bool,
    now: f64,
    orphans: Option<&Value>,
    notify: &mut dyn FnMut(&str) -> bool,
) -> String {
    let reader = store.reader();
    let state = reader.state(cfg.sid).unwrap_or_default();
    let questions = reader.questions(cfg.sid).unwrap_or_default();
    let ideas = reader.ideas(cfg.sid).unwrap_or_default();
    let bytes = std::fs::read(log_path(store)).unwrap_or_default();
    let entries = report::log_entries_for_date(&bytes, date);
    let text = report::summary_text(
        date, cfg.lang, &state, &questions, &ideas, &entries, orphans,
    );
    let path = daily_file(store, date);
    let _ = write_text(&path, &text);
    let note = if !late {
        ""
    } else if cfg.lang != "en" {
        "(gecikmiş özet) "
    } else {
        "(late summary) "
    };
    let body = head(&format!("{note}{text}"), NTFY_SUMMARY_CHARS);
    let sent = if cfg.sid == "default" {
        notify(&body)
    } else {
        notify(&head(&format!("[{}] {body}", cfg.sid), NTFY_SUMMARY_CHARS))
    };
    let path_s = path.to_string_lossy().into_owned();
    store.log(
        "summary",
        vec![
            ("date", jstr(date)),
            ("path", jstr(&path_s)),
            ("notified", Json::from(sent)),
            ("chars", Json::from(text.chars().count() as i64)),
            ("late", Json::from(late)),
        ],
        now,
    );
    let folded = compact_log(store, date);
    let rotated = rotate_log(store, cfg.log_max_bytes);
    if folded > 0 || rotated {
        store.log(
            "log_compact",
            vec![
                ("date", jstr(date)),
                ("ticks", Json::from(folded)),
                ("rotated", Json::from(rotated)),
            ],
            now,
        );
    }
    path_s
}

/// py `_log_guard`: `log.jsonl.lock` (ekleyen `logwrite` ile AYNI kilit); alınamazsa Python gibi kilitsiz sürer. Dosyayı yeniden
/// yazan/devreden adım kilitsiz koşarsa araya eklenen satır kaybolur.
fn log_guard(log: &Path) -> Option<FileLock> {
    let mut p = log.to_path_buf().into_os_string();
    p.push(".lock");
    FileLock::exclusive_within(Path::new(&p), std::time::Duration::from_secs(2)).ok()
}

/// py `compact_log`: katlanan tick sayısı (0 = dosyaya dokunulmadı).
fn compact_log(store: &StoreWriter, date: &str) -> i64 {
    let _guard = log_guard(&log_path(store));
    let Ok(bytes) = std::fs::read(log_path(store)) else {
        return 0;
    };
    match report::compact_log(date, &bytes) {
        Some((text, n)) => {
            let _ = write_text(&log_path(store), &text);
            n
        }
        None => 0,
    }
}

/// py `rotate_log`: `log.jsonl` eşiği aşınca `log.jsonl.1`e devir (tek nesil).
fn rotate_log(store: &StoreWriter, max_bytes: u64) -> bool {
    let log = log_path(store);
    let _guard = log_guard(&log);
    match std::fs::metadata(&log) {
        Ok(m) if m.len() > max_bytes => {
            let mut to = log.clone().into_os_string();
            to.push(".1");
            std::fs::rename(&log, PathBuf::from(to)).is_ok()
        }
        _ => false,
    }
}

/// py `maybe_daily_summary`: dönen = yazılan son dosyanın yolu (yazılacak bir şey yoksa `None`).
pub fn maybe_daily_summary(
    store: &StoreWriter,
    cfg: &TailCfg<'_>,
    now: f64,
    orphans: Option<&Value>,
    notify: &mut dyn FnMut(&str) -> bool,
) -> Option<String> {
    let mut path: Option<String> = None;
    let bytes = std::fs::read(log_path(store)).unwrap_or_default();
    let missed = report::missed_summary_dates(
        now,
        SUMMARY_CATCHUP_DAYS,
        &|d| daily_file(store, d).is_file(),
        &|d| !report::log_entries_for_date(&bytes, d).is_empty(),
    )
    .unwrap_or_default();
    for date in missed {
        path = Some(write_summary(store, cfg, &date, true, now, orphans, notify));
    }
    let state = store.reader().state(cfg.sid).unwrap_or_default();
    let date = report::summary_due(&state, now, cfg.summary_hour);
    if date.is_empty() {
        return path;
    }
    path = Some(write_summary(
        store, cfg, &date, false, now, orphans, notify,
    ));
    let _ = store.set_state_str("summary_date", &date);
    path
}

/// py `maybe_pending_digest`: dilim başına bir kez; soru yoksa gönderilmez ama dilim işaretlenir. `true` = gönderildi.
pub fn maybe_pending_digest(
    store: &StoreWriter,
    cfg: &TailCfg<'_>,
    now: f64,
    notify: &mut dyn FnMut(&str) -> bool,
) -> bool {
    let slot = cops_steward_core::notify::pending_digest_slot(now, PENDING_DIGEST_HOURS);
    if slot.is_empty() {
        return false;
    }
    let state = store.reader().state(cfg.sid).unwrap_or_default();
    if state.get("pending_digest_slot").and_then(Value::as_str) == Some(slot.as_str()) {
        return false;
    }
    let questions = store.reader().questions(cfg.sid).unwrap_or_default();
    let text = cops_steward_core::notify::pending_digest_text(&questions, now, cfg.lang, cfg.sid);
    let sent = !text.is_empty() && notify(&head(&text, NTFY_SUMMARY_CHARS));
    let _ = store.set_state_str("pending_digest_slot", &slot);
    if !text.is_empty() {
        store.log(
            "pending_digest",
            vec![("slot", jstr(&slot)), ("notified", Json::from(sent))],
            now,
        );
    }
    sent
}

/// py `maybe_dry_ask` (TBD#138 a): bir ölçüm (dry) kipi `DRY_REPORT_HOURS` saattir olay üretiyorsa sahibe TEK "act?" sorusu (kip başına
/// bir kez, `state.dry_asked`). Kip hâlâ dry değilse sorulmaz. Dönen: açılan sorunun kimliği ya da `None`.
pub fn maybe_dry_ask(
    store: &StoreWriter,
    cfg: &TailCfg<'_>,
    now: f64,
    hex: crate::storewrite::Hex,
    notify: &mut dyn FnMut(&str) -> bool,
) -> Option<String> {
    use cops_steward_core::consts_gen::DRY_REPORT_HOURS;
    let state = store.reader().state(cfg.sid).unwrap_or_default();
    let cur = [
        ("wake_gate", cfg.wake_gate),
        ("keepwarm", cfg.keepwarm),
        ("idle_big_handover", "dry"),
    ];
    let mut p1 = log_path(store).into_os_string();
    p1.push(".1");
    let b1 = std::fs::read(PathBuf::from(p1)).ok();
    let b0 = std::fs::read(log_path(store)).ok();
    let logs = [b1.as_deref(), b0.as_deref()];
    let long_rep = report::dry_report(&logs, 7.0 * 24.0, now);
    let asked = state
        .get("dry_asked")
        .filter(|v| cops_steward_core::pyc::truthy(v))
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    let due: Vec<String> = report::dry_ask_due(&long_rep, &asked, now, DRY_REPORT_HOURS as f64)
        .unwrap_or_default()
        .into_iter()
        .filter(|k| cur.iter().any(|(n, v)| n == k && *v == "dry"))
        .collect();
    if due.is_empty() {
        return None;
    }
    let rep = report::dry_report(&logs, DRY_REPORT_HOURS as f64, now);
    let (en, hours) = (cfg.lang == "en", DRY_REPORT_HOURS);
    let kips = due.join(", ");
    let (headl, tail, options) = if en {
        (
            format!("Measurement (dry) modes have been running for {hours} hours, switch to act? Modes: {kips}.\n"),
            "Report: py/cops steward dry-report. Suggestion: act if the numbers look reasonable, otherwise keep dry.",
            serde_json::json!(["enable act", "keep dry"]),
        )
    } else {
        (
            format!("Ölçüm (dry) kipleri {hours} saattir çalışıyor, act'e geçelim mi? Kipler: {kips}.\n"),
            "Rapor: py/cops steward dry-report. Öneri: sayılar makulse act, değilse dry kalsın.",
            serde_json::json!(["act aç", "dry kalsın"]),
        )
    };
    let body = report::dry_report_text(&rep, hours as f64, cfg.lang).ok()?;
    let text = format!("{headl}{body}{tail}");
    let (q, how) = store
        .add_question_ex(
            cops_steward_core::store::Ask {
                project: "",
                text: &text,
                source: "dry-report",
                options: &options,
                routine: false,
                detail: "",
            },
            now,
            hex,
        )
        .ok()?;
    let _ = store.merge_state_set("dry_asked", &due);
    if matches!(
        how,
        cops_steward_core::store::AddKind::New | cops_steward_core::store::AddKind::Promoted
    ) {
        let msg = format!(
            "{} {}\n→ {}",
            cops_steward_core::notify::ask_prefix(&q.project, cfg.sid, ""),
            q.text,
            cops_steward_core::notify::ask_hint(&q.id, cfg.sid)
        );
        notify(&head(&msg, NTFY_SUMMARY_CHARS));
        let _ = store.mark_notified(&q.id, now);
    }
    store.log(
        "dry_ask",
        vec![(
            "kips",
            Json::Array(due.iter().map(|k| Json::from(k.as_str())).collect()),
        )],
        now,
    );
    Some(q.id)
}
