//! C8a quota paritesi: `fixtures/c8a/steward_quota.*.jsonl.gz` (`parity/c8a_quota.py` GERÇEK Python'dan üretir: elle
//! kenar durumları, `test_steward_quota*`/`test_quota_*` sahneleri, yaz saati geçişli haftalar, uç zamanlar, tohumlu
//! rastgele sahneler). Saat dilimleri üreticinin yazdığı geçiş tablosundan (`steward_quota.zones.json.gz`): `zi:<ad>`
//! Python `ZoneInfo`, `tz:<ad>` `tz=None` + `TZ=<ad>` (glibc). `_parse_reset`in `ZoneInfo(ad)` çağrıları kayıtlıdır;
//! Rust'ın kayıtsız bir çağrı yapması test hatasıdır.
use crate::harness::{run_c8a, Case};
use crate::nowork::outcome;
use chrono::{Datelike, Timelike};
use cops_steward_core::quota::*;
use flate2::read::GzDecoder;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::LazyLock;

type Doc = Map<String, Value>;

/// Kaydedilmiş dilim: ilk ofset + (UTC anı, o andan itibaren ofset) geçişleri.
struct TableZone {
    initial: i64,
    trans: Vec<(i64, i64)>,
}

impl Zone for TableZone {
    fn utcoffset(&self, ts: i64) -> i64 {
        match self.trans.partition_point(|&(at, _)| at <= ts) {
            0 => self.initial,
            i => self.trans[i - 1].1,
        }
    }
}

static ZONES: LazyLock<HashMap<String, TableZone>> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/c8a/steward_quota.zones.json.gz");
    let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut text = String::new();
    GzDecoder::new(file).read_to_string(&mut text).expect("dilim tablosu");
    let all: HashMap<String, (i64, Vec<(i64, i64)>)> = serde_json::from_str(&text).expect("dilim JSON");
    all.into_iter().map(|(k, (initial, trans))| (k, TableZone { initial, trans })).collect()
});

fn zone(key: &str) -> &'static TableZone {
    ZONES.get(key).unwrap_or_else(|| panic!("dilim tablosu yok: {key}"))
}

/// Vektördeki `tz`: dilim adı (`ZoneInfo`) ya da `null` + `local` (Python `tz=None`, süreç `TZ`si).
fn tz_of(c: &Case) -> Tz<'static> {
    match c.opt::<String>("tz") {
        Some(name) => Tz { zone: zone(&format!("zi:{name}")), naive: false },
        None => Tz { zone: zone(&format!("tz:{}", c.str("local"))), naive: true },
    }
}

/// Kayıtlı `ZoneInfo(ad)` çağrıları: `[[ad], ad]` yüklendi, `[[ad], null]` istisna.
fn with_zone_of<R>(c: &Case, f: impl FnOnce(ZoneOf<'_>) -> R) -> R {
    let table = c.callback("zone_of").expect("zone_of kaydı");
    let lookup = move |name: &str| -> Option<Box<dyn Zone>> {
        let key = json!([name]).to_string();
        match table.get(&key).unwrap_or_else(|| panic!("kayıtsız çağrı: zone_of({key})")) {
            Value::String(k) => Some(Box::new(zone(&format!("zi:{k}")))),
            _ => None,
        }
    };
    f(&lookup)
}

/// py: steward_quota.decide
#[test]
fn decide_vectors() {
    run_c8a("steward_quota.decide", |c| {
        let (cfg, usage): (Doc, Option<Usage>) = (c.arg("cfg"), c.opt("usage"));
        outcome(c, decide(&cfg, usage.as_ref(), c.arg("now"), tz_of(c)), |d| json!(d))
    });
}

/// py: steward_quota.day_cap
#[test]
fn day_cap_vectors() {
    run_c8a("steward_quota.day_cap", |c| {
        let (cfg, usage): (Doc, Usage) = (c.arg("cfg"), c.arg("usage"));
        outcome(c, day_cap(&cfg, &usage, c.arg("now"), tz_of(c)), |x| json!(x))
    });
}

/// py: steward_quota.day_label
#[test]
fn day_label_vectors() {
    run_c8a("steward_quota.day_label", |c| {
        let usage: Usage = c.arg("usage");
        outcome(c, day_label(&usage, c.arg("now"), tz_of(c)), |x| json!(x))
    });
}

/// py: steward_quota._week_day_index
#[test]
fn week_day_index_vectors() {
    run_c8a("steward_quota._week_day_index", |c| {
        let usage: Usage = c.arg("usage");
        outcome(c, week_day_index(&usage, c.arg("now"), tz_of(c)), |(s, i)| {
            let wall = [s.year() as u32, s.month(), s.day(), s.hour(), s.minute(), s.second(), s.nanosecond() / 1000];
            json!([wall, i])
        })
    });
}

/// py: steward_quota._parse_reset
#[test]
fn parse_reset_vectors() {
    run_c8a("steward_quota._parse_reset", |c| {
        let (text, name, now): (String, String, f64) = (c.arg("text"), c.arg("tz_name"), c.arg("now"));
        with_zone_of(c, |zone_of| outcome(c, parse_reset(&text, &name, now, zone_of), |x| json!(x)))
    });
}

/// py: steward_quota.parse_usage
#[test]
fn parse_usage_vectors() {
    run_c8a("steward_quota.parse_usage", |c| {
        let (text, now): (Option<String>, f64) = (c.opt("text"), c.arg("now"));
        let text = text.unwrap_or_default(); // Python `text or ""`
        with_zone_of(c, |zone_of| outcome(c, parse_usage(&text, now, zone_of), |u| json!(u)))
    });
}

/// py: steward_quota.usage_from_entries
#[test]
fn usage_from_entries_vectors() {
    run_c8a("steward_quota.usage_from_entries", |c| {
        let (entries, now): (Value, f64) = (c.arg("entries"), c.arg("now"));
        with_zone_of(c, |zone_of| outcome(c, usage_from_entries(&entries, now, zone_of), |u| json!(u)))
    });
}

/// py: steward_quota._num
#[test]
fn num_vectors() {
    run_c8a("steward_quota._num", |c| {
        let cfg: Doc = c.arg("cfg");
        json!(num(&cfg, &c.str("key"), c.opt("default")))
    });
}

/// py: steward_quota.limits
#[test]
fn limits_vectors() {
    run_c8a("steward_quota.limits", |c| json!(limits(&c.arg::<Doc>("cfg"))));
}

/// py: steward_quota.enable_needs_confirm
#[test]
fn enable_needs_confirm_vectors() {
    run_c8a("steward_quota.enable_needs_confirm", |c| {
        json!(enable_needs_confirm(&c.arg::<Doc>("cfg"), &c.str("new_mode")))
    });
}

/// py: steward_quota.reopen_ready
#[test]
fn reopen_ready_vectors() {
    run_c8a("steward_quota.reopen_ready", |c| {
        let (closed_at, ok_polls, now): (f64, i64, f64) = (c.arg("closed_at"), c.arg("ok_polls"), c.arg("now"));
        json!(reopen_ready(closed_at, ok_polls, now))
    });
}

/// py: steward_quota.idle_capacity_alarm
#[test]
fn idle_capacity_alarm_vectors() {
    run_c8a("steward_quota.idle_capacity_alarm", |c| {
        json!(idle_capacity_alarm(
            c.opt("week_pct"),
            c.arg("enabled_stewards"),
            c.arg("running_sessions"),
            c.arg("open_projects"),
            c.arg("last_alarm_at"),
            c.arg("now"),
        ))
    });
}

/// py: steward_quota.MODES, steward_quota.DAYS, steward_quota.DEFAULT_FINAL, steward_quota.DEFAULT_POLL_MINUTES, steward_quota.ENABLE_CONFIRM_ABOVE, steward_quota.REOPEN_MIN_OK_POLLS, steward_quota.REOPEN_MIN_SECONDS, steward_quota.IDLE_ALARM_WEEK_PCT, steward_quota.IDLE_ALARM_EVERY_SECONDS, steward_quota._WEEK_RE, steward_quota._FABLE_RE, steward_quota._SESSION_RE
#[test]
fn quota_constants_match_python() {
    run_c8a("steward_quota.consts", |_| {
        json!({
            "MODES": MODES, "DAYS": DAYS, "DEFAULT_FINAL": DEFAULT_FINAL, "DEFAULT_POLL_MINUTES": DEFAULT_POLL_MINUTES,
            "ENABLE_CONFIRM_ABOVE": ENABLE_CONFIRM_ABOVE, "REOPEN_MIN_OK_POLLS": REOPEN_MIN_OK_POLLS,
            "REOPEN_MIN_SECONDS": REOPEN_MIN_SECONDS, "IDLE_ALARM_WEEK_PCT": IDLE_ALARM_WEEK_PCT,
            "IDLE_ALARM_EVERY_SECONDS": IDLE_ALARM_EVERY_SECONDS, "_WEEK_RE": WEEK_RE, "_FABLE_RE": FABLE_RE,
            "_SESSION_RE": SESSION_RE, "flags": [false, false, false], "reset_text": RESET_TEXT_RE,
            "resets_prefix": RESETS_PREFIX_RE, "months": MONTHS
        })
    });
}

/// `ZoneInfo(ad)` her `_parse_reset` çağrısında (desenden ÖNCE) yapılır; yüklenemeyen dilim tarih okumadan `None`.
#[test]
fn parse_reset_asks_zone_first_and_unknown_zone_is_none() {
    let asked = std::cell::RefCell::new(Vec::new());
    let lookup = |name: &str| -> Option<Box<dyn Zone>> {
        asked.borrow_mut().push(name.to_string());
        None
    };
    assert_eq!(parse_reset("Foo 26, 5pm", " UTC\u{a0}", 0.0, &lookup).ok(), Some(None));
    assert_eq!(parse_reset("Oct 26, 5pm", "Yok/Zone", 1e30, &lookup).ok(), Some(None)); // `now` okunmaz
    assert_eq!(*asked.borrow(), ["UTC", "Yok/Zone"]);
}
