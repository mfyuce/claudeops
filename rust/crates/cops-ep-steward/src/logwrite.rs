//! `steward.log_event` (günlük satırı yazımı) ve `_log_dedup` eşi. Python ile aynı dosya (`log.jsonl`), aynı kilit
//! (`log.jsonl.lock`, en çok 2 sn, alınamazsa kilitsiz sürer: günlük best-effort), aynı satır biçimi
//! (`json.dumps(entry, ensure_ascii=False)`), dual/db kipinde DB `log` akışına da eklenir.
//!
//! Tekilleştirme (B0/C4 kararı bölüm 14a): süreç başına bellek içi küme; Python `_LOG_SEEN` ile aynı anahtar
//! `(log yolu, olay, ad|proje)`, pencere [`LOG_DEDUP_SECONDS`], `LOG_DEDUP_EXEMPT` ve `*denied` olayları hep yazılır, 4000
//! kayıt sınırı. İçerik özeti Python'da sha1 ilk 16 hane; burada aynı kanonik dizgenin (anahtarlar sıralı) 64 bit özeti:
//! yalnız süreç içi eşitlik için kullanılır, dışarıya çıkmaz. Python ve `copsd` AYRI süreç: süreçler arası tekrar satır
//! olabilir (kabul: tekilleştirme günlük gürültüsü içindir, denetim izi değildir).
use cops_state::fsutil::FileLock;
use cops_state::{pycompat, Json, Map, StateDocs};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const LOG_DEDUP_SECONDS: f64 = 900.0;
const SEEN_MAX: usize = 4000;

/// Python `_LOG_SEEN` değeri: `[içerik özeti, son yazım, bastırılan]`.
#[derive(Debug, Clone)]
struct Seen {
    hash: u64,
    at: f64,
    suppressed: i64,
}

/// `_LOG_SEEN` + `_log_dedup`. Testler kendi örneğini kullanır; üretim yolu süreç geneli örnek ([`global`]).
#[derive(Debug, Default)]
pub struct LogDedup {
    seen: HashMap<(String, String, String), Seen>,
}

/// Anahtarları sıralı kopya (`json.dumps(sort_keys=True)`).
fn sorted(v: &Json) -> Json {
    match v {
        Json::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), sorted(&m[k]));
            }
            Json::Object(out)
        }
        Json::Array(a) => Json::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

fn digest(data: &Map) -> u64 {
    let text = sorted(&Json::Object(data.clone())).to_compact();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

impl LogDedup {
    /// `None` = yazma; `Some(ek)` = yaz, `ek` eklenecek sayaç alanları (`repeated` / `repeated_prev`).
    pub fn check(
        &mut self,
        log: &str,
        event: &str,
        data: &Map,
        now: f64,
    ) -> Option<Vec<(&'static str, i64)>> {
        if event == "tick" || event == "ticks" || event.ends_with("denied") {
            return Some(vec![]);
        }
        let h = digest(data);
        let subject = pycompat::str_or_empty(data.get("name"));
        let subject = if subject.is_empty() {
            pycompat::str_or_empty(data.get("project"))
        } else {
            subject
        };
        let key = (log.to_string(), event.to_string(), subject);
        let mut extra = Vec::new();
        if let Some(rec) = self.seen.get_mut(&key) {
            if rec.hash == h && now - rec.at < LOG_DEDUP_SECONDS {
                rec.suppressed += 1;
                return None;
            }
            if rec.suppressed != 0 {
                extra.push((
                    if rec.hash == h {
                        "repeated"
                    } else {
                        "repeated_prev"
                    },
                    rec.suppressed,
                ));
            }
        }
        self.seen.insert(
            key,
            Seen {
                hash: h,
                at: now,
                suppressed: 0,
            },
        );
        if self.seen.len() > SEEN_MAX {
            self.seen.retain(|_, v| now - v.at < LOG_DEDUP_SECONDS);
        }
        Some(extra)
    }
}

fn global() -> &'static Mutex<LogDedup> {
    static G: OnceLock<Mutex<LogDedup>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(LogDedup::default()))
}

/// `log_event(event, paths=<kimlik>, **fields)`. `root` = kimliğin `steward` kökü, `stamp` = `strftime` damgası, `now` =
/// `time.time()`. Hata yutulur (günlük best-effort).
pub fn log_event(
    docs: &StateDocs,
    root: &Path,
    event: &str,
    fields: Vec<(&str, Json)>,
    stamp: &str,
    now: f64,
) {
    let log = root.join("log.jsonl");
    let mut data = Map::new();
    for (k, v) in fields {
        data.insert(k.to_string(), v);
    }
    let extra = {
        let mut g = global().lock().unwrap_or_else(|e| e.into_inner());
        g.check(&log.to_string_lossy(), event, &data, now)
    };
    let Some(extra) = extra else { return };
    crate::post::mark_applied();
    let mut entry = Map::new();
    entry.insert("ts".into(), Json::from(stamp));
    entry.insert("event".into(), Json::from(event));
    for (k, v) in data {
        entry.insert(k, v);
    }
    for (k, n) in extra {
        entry.insert(k.into(), Json::Int(n));
    }
    let entry = Json::Object(entry);
    let _ = std::fs::create_dir_all(root);
    let mut lock_path = log.clone().into_os_string();
    lock_path.push(".lock");
    // alınamazsa kilitsiz sürer (Python `_log_guard`)
    let _guard = FileLock::exclusive_within(Path::new(&lock_path), Duration::from_secs(2)).ok();
    let line = format!("{}\n", entry.to_compact());
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .and_then(|mut f| f.write_all(line.as_bytes()));
    if written.is_ok() {
        docs.mirror_log(&docs.name_for(&log), &log, &entry);
    }
}
