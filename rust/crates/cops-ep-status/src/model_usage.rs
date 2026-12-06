//! `model_usage.py`: son 60 dakikanın model bazlı token özeti (claude transkriptleri; yalnız izleme). 60 sn önbellekli,
//! arka plan iş parçacığında yenilenir; ilk çağrı `null`.
use crate::object;
use cops_providers::bg_work::{iso_epoch, Zone};
use cops_providers::pyjson::Py;
use cops_state::{Json, Map};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::UNIX_EPOCH;

const WINDOW_MINUTES: i64 = 60;
const CACHE_SECONDS: f64 = 60.0;
const BLOCK: u64 = 1 << 20;
/// `session_usage._MAX_LINE_BYTES`
const MAX_LINE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const META_MAX_BYTES: u64 = 1 << 20;
const FAMILIES: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];
const LABEL_CHARS: usize = 34;

#[derive(Default)]
struct State {
    at: f64,
    value: Option<Json>,
    running: bool,
    /// Dosya imzası (ino, boyut, mtime ns) değişmediyse önceki turlar yeniden kullanılır (girdi imzası önbelleği).
    files: Files,
}

/// Bir transkriptin önceki taramadaki turları (kimlik anahtarı birleştirilmiş, her turun en yeni satır zamanı `ts`).
struct Cached {
    sig: (u64, u64, i64, i64),
    turns: Vec<Turn>,
}

type Files = HashMap<PathBuf, Cached>;

/// Süreç başına tek örnek; klonlar aynı önbelleği paylaşır.
#[derive(Clone)]
pub struct ModelUsage {
    projects: PathBuf,
    zone: Zone,
    state: Arc<Mutex<State>>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ModelUsage {
    /// `projects`: `~/.claude/projects`.
    pub fn new(projects: impl Into<PathBuf>) -> ModelUsage {
        ModelUsage {
            projects: projects.into(),
            zone: Zone::Local,
            state: Arc::default(),
        }
    }

    /// Önbellekteki özet; bayatsa arka planda yenilemeyi başlatır ve eskiyi (ilk seferde `null`) hemen döner.
    pub fn summary(&self, now: f64) -> Json {
        let mut state = lock(&self.state);
        if now - state.at >= CACHE_SECONDS && !state.running {
            state.running = true;
            let this = self.clone();
            let mut files = std::mem::take(&mut state.files);
            let spawned = std::thread::Builder::new()
                .name("model-usage".into())
                .spawn(move || {
                    let value = scan(&this.projects, now, this.zone, &mut files);
                    let mut state = lock(&this.state);
                    (state.value, state.at, state.running, state.files) =
                        (Some(value), now, false, files);
                });
            if spawned.is_err() {
                state.running = false;
            }
        }
        state.value.clone().unwrap_or_default()
    }
}

/// `glob("**/*.jsonl", recursive=True)`: gizli adlar atlanır, bağlantılar izlenir, dizin okuma sırası; önce dizinin
/// dosyaları, sonra alt dizinler.
fn transcripts(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut dirs = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        if name.ends_with(".jsonl") {
            out.push(e.path());
        }
        if e.path().is_dir() {
            dirs.push(e.path());
        }
    }
    if depth < MAX_DEPTH {
        for d in dirs {
            transcripts(&d, depth + 1, out);
        }
    }
}

fn read_at(f: &mut File, start: u64, len: u64) -> std::io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.take(len).read_to_end(&mut buf)?;
    Ok(buf)
}

/// `_iter_recent_lines`: dosyayı sondan blok blok okur; bloğun en eski satırı pencere dışındaysa durur.
fn recent_lines(
    path: &Path,
    cutoff: f64,
    zone: Zone,
    row: &mut dyn FnMut(&[u8]),
) -> std::io::Result<()> {
    let mut f = File::open(path)?;
    let mut end = f.seek(SeekFrom::End(0))?;
    let mut pos = end;
    while pos > 0 {
        let step = BLOCK.min(pos);
        pos -= step;
        let block = read_at(&mut f, pos, step)?;
        let mut cut = block.len();
        let mut oldest: Option<Vec<u8>> = None;
        loop {
            let nl = block[..cut].iter().rposition(|b| *b == b'\n');
            if nl.is_none() && pos > 0 {
                break;
            }
            let start = nl.map_or(pos, |n| pos + n as u64 + 1);
            if end.saturating_sub(start) <= MAX_LINE_BYTES {
                let raw = if end <= pos + block.len() as u64 {
                    block
                        .get((start - pos) as usize..end.saturating_sub(pos) as usize)
                        .unwrap_or_default()
                        .to_vec()
                } else {
                    read_at(&mut f, start, end - start)?
                };
                if raw.iter().any(|b| !b.is_ascii_whitespace()) {
                    row(&raw);
                }
                oldest = Some(raw);
            }
            let Some(nl) = nl else { break };
            (end, cut) = (pos + nl as u64, nl);
        }
        let stale = oldest
            .as_deref()
            .and_then(|raw| std::str::from_utf8(raw).ok())
            .and_then(Py::parse)
            .and_then(|r| iso_epoch(r.get("timestamp")?, zone))
            .is_some_and(|ts| ts < cutoff);
        if stale {
            break;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Turn {
    /// Turun en yeni satırının zamanı (epoch sn); kayan pencere için yeniden süzmede kullanılır.
    ts: f64,
    family: &'static str,
    fresh: i64,
    read: i64,
    out: i64,
}

/// `int(u.get(key, 0))`; `None` = satır atlanır.
fn count(u: &Py, key: &str) -> Option<i64> {
    match u.get(key) {
        None => Some(0),
        Some(Py::Int(i)) => Some(*i),
        Some(Py::Bool(b)) => Some(i64::from(*b)),
        Some(Py::Float(f)) if f.is_finite() => Some(*f as i64),
        Some(Py::Str(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// `_row_turn`: (kimlik anahtarı, tur); sayılmayan ya da bozuk satır `None`.
fn row_turn(raw: &[u8], cutoff: f64, zone: Zone) -> Option<(Option<String>, Turn)> {
    let r = Py::parse(std::str::from_utf8(raw).ok()?)?;
    let m = r.get("message").filter(|m| m.truthy());
    let u = m?.get("usage").filter(|u| u.is_object())?;
    if r.get("type").and_then(Py::as_str) != Some("assistant") {
        return None;
    }
    let ts = iso_epoch(r.get("timestamp")?, zone)?;
    if ts < cutoff {
        return None;
    }
    let model = match m?.get("model") {
        Some(Py::Str(s)) => s.as_str(),
        Some(v) if v.truthy() => return None,
        _ => "",
    };
    let lowered = cops_state::pycompat::lower(model);
    let family = FAMILIES
        .into_iter()
        .find(|f| lowered.contains(f))
        .unwrap_or("other");
    if family == "other" && !m?.get("model").is_some_and(Py::truthy) {
        return None;
    }
    let fresh = count(u, "input_tokens")?.saturating_add(count(u, "cache_creation_input_tokens")?);
    let (read, out) = (
        count(u, "cache_read_input_tokens")?,
        count(u, "output_tokens")?,
    );
    let id = |v: Option<&Py>| match v {
        Some(Py::Array(_) | Py::Object(_)) => None,
        v => Some(format!("{v:?}")),
    };
    let mid = m?.get("id");
    let (mid_key, rid_key) = (id(mid)?, id(r.get("requestId"))?);
    let key = mid
        .is_some_and(Py::truthy)
        .then(|| format!("{mid_key}\0{rid_key}"));
    Some((
        key,
        Turn {
            ts,
            family,
            fresh,
            read,
            out,
        },
    ))
}

fn sub_effort(path: &Path) -> String {
    let meta = path.with_extension("meta.json");
    if !meta.is_file() {
        return String::new();
    }
    File::open(meta)
        .ok()
        .and_then(|mut f| read_at(&mut f, 0, META_MAX_BYTES).ok())
        .and_then(|raw| Py::parse(std::str::from_utf8(&raw).ok()?))
        .and_then(|v| v.get("effort").filter(|e| e.truthy()).map(Py::py_str))
        .map(|e| cops_state::pycompat::lower(&e))
        .unwrap_or_default()
}

#[derive(Default, Clone, Copy)]
struct Sum {
    calls: i64,
    fresh: i64,
    read: i64,
    out: i64,
}

impl Sum {
    fn add(&mut self, t: &Turn) {
        self.calls += 1;
        self.fresh = self.fresh.saturating_add(t.fresh);
        self.read = self.read.saturating_add(t.read);
        self.out = self.out.saturating_add(t.out);
    }
    fn pairs(&self, out: bool) -> Map {
        let mut m = Map::new();
        for (k, v) in [
            ("calls", self.calls),
            ("fresh", self.fresh),
            ("read", self.read),
            ("out", self.out),
        ] {
            if out || k != "out" {
                m.insert(k.into(), Json::Int(v));
            }
        }
        m
    }
}

/// `scan(now=now)`.
/// `model_usage.label_noise`: proje dizin adındaki ev dizini öneki (`~/.claude/projects`ten türer).
fn label_noise(projects: &Path) -> String {
    let home = projects.parent().and_then(Path::parent).unwrap_or(projects);
    let encoded: String = home
        .to_string_lossy()
        .trim_end_matches('/')
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("{encoded}-work-")
}

fn scan(projects: &Path, now: f64, zone: Zone, cache: &mut Files) -> Json {
    let cutoff = now - (WINDOW_MINUTES * 60) as f64;
    let mut families: IndexMap<&str, Sum> = IndexMap::new();
    let mut efforts: IndexMap<String, Sum> = IndexMap::new();
    let mut fable: IndexMap<String, Sum> = IndexMap::new();
    let mut agents: HashSet<PathBuf> = HashSet::new();
    let noise = label_noise(projects);
    let mut paths = Vec::new();
    transcripts(projects, 0, &mut paths);
    let mut kept: Files = HashMap::new();
    for path in paths {
        let meta = std::fs::metadata(&path).ok();
        let fresh_enough = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|m| m.as_secs_f64() >= cutoff);
        if !fresh_enough || !path.is_file() {
            continue;
        }
        let sig = meta
            .as_ref()
            .map(|m| (m.ino(), m.len(), m.mtime(), m.mtime_nsec()));
        let is_sub = path.to_string_lossy().contains("/subagents/");
        let project = path
            .strip_prefix(projects)
            .ok()
            .and_then(|p| p.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .unwrap_or_default();
        let effort = if is_sub {
            sub_effort(&path)
        } else {
            String::new()
        };
        // İmza aynıysa dosya yeniden okunmaz: önceki turlar kayan pencereye göre süzülür (cutoff yalnız ileri gider).
        let reuse = match (cache.remove(&path), sig) {
            (Some(c), Some(sig)) if c.sig == sig => Some(c),
            _ => None,
        };
        let turn_list: Vec<Turn> = if let Some(c) = reuse {
            let live: Vec<Turn> = c.turns.iter().copied().filter(|t| t.ts >= cutoff).collect();
            kept.insert(
                path.clone(),
                Cached {
                    sig: c.sig,
                    turns: c.turns,
                },
            );
            live
        } else {
            let mut turns: IndexMap<String, Turn> = IndexMap::new();
            let read = recent_lines(&path, cutoff, zone, &mut |raw| {
                if !raw.windows(7).any(|w| w == b"\"usage\"") {
                    return;
                }
                let Some((key, turn)) = row_turn(raw, cutoff, zone) else {
                    return;
                };
                let key = key.unwrap_or_else(|| format!("row\0{}", turns.len()));
                turns
                    .entry(key)
                    .and_modify(|p| {
                        p.ts = p.ts.max(turn.ts);
                        p.fresh = p.fresh.max(turn.fresh);
                        p.read = p.read.max(turn.read);
                        p.out = p.out.max(turn.out);
                    })
                    .or_insert(turn);
            });
            if read.is_err() {
                continue;
            }
            let list: Vec<Turn> = turns.into_values().collect();
            if let Some(sig) = sig {
                kept.insert(
                    path.clone(),
                    Cached {
                        sig,
                        turns: list.clone(),
                    },
                );
            }
            list
        };
        for t in &turn_list {
            families.entry(t.family).or_default().add(t);
            if !effort.is_empty() {
                efforts
                    .entry(format!("{}/{effort}", t.family))
                    .or_default()
                    .add(t);
            }
            if t.family == "fable" {
                if is_sub {
                    agents.insert(path.clone());
                }
                let mut label = project.replace(&noise, "");
                let skip = label.chars().count().saturating_sub(LABEL_CHARS);
                label = label.chars().skip(skip).collect();
                if is_sub {
                    label.push_str(" (alt ajan)");
                }
                fable.entry(label).or_default().add(t);
            }
        }
    }
    *cache = kept;
    let weight = |s: &Sum| s.read.saturating_add(s.fresh.saturating_mul(12));
    let mut top: Vec<(String, Sum)> = fable.into_iter().collect();
    top.sort_by_key(|(_, s)| std::cmp::Reverse(weight(s)));
    top.truncate(5);
    let top = top
        .into_iter()
        .map(|(label, s)| {
            let mut m: Map = [("label".to_string(), Json::from(label))]
                .into_iter()
                .collect();
            m.extend(s.pairs(false));
            Json::Object(m)
        })
        .collect();
    object([
        ("window_minutes", Json::Int(WINDOW_MINUTES)),
        ("at", Json::Float(now)),
        (
            "families",
            Json::Object(
                families
                    .iter()
                    .map(|(f, s)| (f.to_string(), Json::Object(s.pairs(true))))
                    .collect(),
            ),
        ),
        ("fable_top", Json::Array(top)),
        (
            "efforts",
            Json::Object(
                efforts
                    .iter()
                    .map(|(f, s)| (f.clone(), Json::Object(s.pairs(false))))
                    .collect(),
            ),
        ),
        ("fable_agents", Json::Int(agents.len() as i64)),
    ])
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use std::io::Write as _;

    fn line(ts: &str, id: &str, out: i64) -> String {
        format!(
            "{{\"type\":\"assistant\",\"timestamp\":\"{ts}\",\"requestId\":\"r-{id}\",\"message\":{{\"id\":\"m-{id}\",\"model\":\"claude-sonnet-5-5\",\"usage\":{{\"input_tokens\":1,\"output_tokens\":{out}}}}}}}\n"
        )
    }

    fn out_tokens(v: &Json) -> i64 {
        v.get("families")
            .and_then(|f| f.get("sonnet"))
            .and_then(|s| s.get("out"))
            .and_then(Json::as_i64)
            .unwrap_or(-1)
    }

    /// Önbellekli tarama, her seferinde sıfırdan taramayla AYNI sonucu verir; imza aynıysa dosya yeniden okunmaz.
    #[test]
    fn cached_scan_equals_fresh_scan_and_skips_unchanged_files() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("p");
        std::fs::create_dir_all(&proj).unwrap();
        let f = proj.join("a.jsonl");
        let (t_old, t_new) = ("2026-12-06T10:00:00", "2026-12-06T10:50:00");
        std::fs::write(
            &f,
            format!("{}{}", line(t_old, "1", 5), line(t_new, "2", 7)),
        )
        .unwrap();
        let ts_new = iso_epoch(&Py::Str(t_new.into()), Zone::Local).unwrap();
        let fresh = |now: f64| scan(d.path(), now, Zone::Local, &mut Files::new());
        let mut cache = Files::new();

        let now1 = ts_new + 60.0; // ikisi de pencerede
        let a = scan(d.path(), now1, Zone::Local, &mut cache);
        assert_eq!((out_tokens(&a), cache.len()), (12, 1));

        // Aynı imza: yeniden okunmadığının kanıtı = dosya içeriği imza bozulmadan DEĞİŞİNCE sonuç değişmez.
        let meta = std::fs::metadata(&f).unwrap();
        let (mt, len) = (meta.modified().unwrap(), meta.len());
        std::fs::write(&f, "x".repeat(len as usize)).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(mt)
            .unwrap();
        // inode aynı kaldı (aynı dosya yeniden yazıldı), boyut ve mtime aynı => imza aynı
        let b = scan(d.path(), now1, Zone::Local, &mut cache);
        assert_eq!(out_tokens(&b), 12, "imza aynıyken dosya yeniden okunmamalı");

        // Pencere kayar: cutoff 10:05'e gelir, 10:00 turu düşer; önbellek yolu, sıfırdan taramayla aynı sonucu verir.
        // (Gerçek dosya sıfırdan taramada artık bozuk: karşılaştırma için içeriği geri yaz, imzayı koru.)
        std::fs::write(
            &f,
            format!("{}{}", line(t_old, "1", 5), line(t_new, "2", 7)),
        )
        .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(mt)
            .unwrap();
        let now2 = ts_new + 15.0 * 60.0;
        let c = scan(d.path(), now2, Zone::Local, &mut cache);
        assert_eq!(out_tokens(&c), 7);
        assert_eq!(format!("{c:?}"), format!("{:?}", fresh(now2)));

        // Büyüyen dosya (imza değişir) yeniden okunur.
        let mut fh = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        fh.write_all(line(t_new, "3", 100).as_bytes()).unwrap();
        drop(fh);
        let e = scan(d.path(), now1, Zone::Local, &mut cache);
        assert_eq!(out_tokens(&e), 112);
        assert_eq!(format!("{e:?}"), format!("{:?}", fresh(now1)));
    }
}
