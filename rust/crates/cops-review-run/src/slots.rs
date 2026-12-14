//! Yuva tablosu (Python `web_review.py` `_ACTIVE`/`_SWEEPING`, `_take_slot`, `_release_slot`, `active_slots`, `busy_keys`,
//! `_slots_for`). Mutex arkasında `Sync`. Bilinçli fark: claude yuvası açık `claude=N` (N>0) yoksa 0 sayılır (docs/rs-c9.md Karar 1).
use crate::evren_scale::{model_cap, EvrenScale, QuotaFetch, MAX_DEFAULT};
use cops_review_core::py;
use cops_review_core::targets::parse_slots;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// `review_slots` çözümü: boş `slots` = tek iş kipi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotConfig {
    pub slots: Vec<(&'static str, u64)>,
    /// Ayarda açık `claude=N` (N>0) var mı (son yazım geçerli, Python `parse_slots` gibi).
    pub claude_open: bool,
}

fn is_digits(v: &str) -> bool {
    !v.is_empty() && v.chars().all(|c| c.is_ascii_digit())
}

impl SlotConfig {
    pub fn from_spec(spec: &str) -> Self {
        let mut claude_open = false;
        let t = py::strip(spec).to_lowercase();
        for part in t.split(',') {
            if let Some((k, v)) = part.split_once('=') {
                let (k, v) = (py::strip(k), py::strip(v));
                if k == "claude" && is_digits(v) {
                    claude_open = !v.trim_start_matches('0').is_empty();
                }
            }
        }
        SlotConfig {
            slots: parse_slots(spec),
            claude_open,
        }
    }

    /// Python `slots.get(mode, 1)`.
    pub fn cap(&self, mode: &str) -> u64 {
        self.slots
            .iter()
            .find(|(m, _)| *m == mode)
            .map_or(1, |(_, n)| *n)
    }

    pub fn evren(&self) -> Option<u64> {
        self.slots.iter().find(|(m, _)| *m == "evren").map(|x| x.1)
    }

    pub fn as_map(&self) -> BTreeMap<String, u64> {
        self.slots
            .iter()
            .map(|(m, n)| (m.to_string(), *n))
            .collect()
    }

    fn set_evren(&mut self, n: u64) {
        if let Some(s) = self.slots.iter_mut().find(|(m, _)| *m == "evren") {
            s.1 = n;
        }
    }
}

/// `proje|evren/<slug>@effort~lens` anahtarından model adı.
pub fn evren_model_slug(key: &str) -> String {
    let tail = key.split_once('|').map_or(key, |x| x.1);
    let tail = tail.split_once('/').map_or(tail, |x| x.1);
    let end = tail.find(['@', '~']).unwrap_or(tail.len());
    tail[..end].to_string()
}

/// `proje|mod/...` anahtarından mod ("" = `|` yok).
pub fn key_mode(key: &str) -> String {
    match key.split_once('|') {
        Some((_, r)) => r.split('/').next().unwrap_or("").to_string(),
        None => String::new(),
    }
}

fn key_project(key: &str) -> &str {
    key.split('|').next().unwrap_or("")
}

#[derive(Debug, Default)]
struct Inner {
    /// Ekleme sırası korunur (Python sözlüğü). (anahtar, mod, yuva no)
    active: Vec<(String, String, usize)>,
    sweeping: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub struct SlotTable {
    inner: Mutex<Inner>,
}

fn lowest_free(used: &BTreeSet<usize>, bound: usize) -> usize {
    (0..=bound).find(|i| !used.contains(i)).unwrap_or(bound)
}

impl SlotTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Ok(yuva no)` ya da `Err(neden)` (Python `(-1, neden)`).
    pub fn take(
        &self,
        key: &str,
        project: &str,
        mode: &str,
        cfg: &SlotConfig,
    ) -> Result<usize, String> {
        let mut g = self.inner.lock().unwrap();
        if g.active.iter().any(|a| a.0 == key) || g.sweeping.contains(project) {
            return Err("bu proje için review çalışıyor".into());
        }
        if mode == "claude" && !cfg.claude_open {
            return Err("claude kapalı (0 yuva)".into());
        }
        if cfg.slots.is_empty() {
            if !g.active.is_empty() {
                return Err("başka bir review çalışıyor".into());
            }
        } else {
            let cap = cfg.cap(mode);
            if cap == 0 {
                return Err(format!("{mode} kapalı (0 yuva)"));
            }
            if g.active.iter().any(|a| key_project(&a.0) == project) {
                return Err("bu proje için review çalışıyor".into());
            }
            let used = g
                .active
                .iter()
                .filter(|a| a.1 == mode)
                .map(|a| a.2)
                .collect::<BTreeSet<_>>();
            if used.len() as u64 >= cap {
                return Err(format!("{mode} yuvaları dolu ({cap})"));
            }
            if mode == "evren" {
                let mslug = evren_model_slug(key);
                let n = g
                    .active
                    .iter()
                    .filter(|a| a.1 == "evren" && evren_model_slug(&a.0) == mslug)
                    .count() as u64;
                if n >= model_cap(&mslug) {
                    return Err(format!(
                        "evren modeli {mslug} adil pay dolu ({})",
                        model_cap(&mslug)
                    ));
                }
            }
        }
        let used = g
            .active
            .iter()
            .filter(|a| a.1 == mode)
            .map(|a| a.2)
            .collect::<BTreeSet<_>>();
        let idx = lowest_free(&used, g.active.len());
        g.active.push((key.to_string(), mode.to_string(), idx));
        Ok(idx)
    }

    pub fn release(&self, key: &str) {
        self.inner.lock().unwrap().active.retain(|a| a.0 != key);
    }

    /// Restart sahiplenmesi: yuva sınırı aşılsa bile kaydedilir (süreç zaten çalışıyor). Aynı anahtar yeniden yazılır.
    pub fn adopt(&self, key: &str, mode: &str) -> usize {
        let mut g = self.inner.lock().unwrap();
        let used = g
            .active
            .iter()
            .filter(|a| a.1 == mode)
            .map(|a| a.2)
            .collect::<BTreeSet<_>>();
        let idx = lowest_free(&used, used.len());
        if let Some(a) = g.active.iter_mut().find(|a| a.0 == key) {
            a.1 = mode.to_string();
            a.2 = idx;
        } else {
            g.active.push((key.to_string(), mode.to_string(), idx));
        }
        idx
    }

    /// `{mod: [çalışan anahtarlar]}` (anahtarlar sıralı).
    pub fn active_slots(&self) -> BTreeMap<String, Vec<String>> {
        let g = self.inner.lock().unwrap();
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (k, m, _) in &g.active {
            out.entry(m.clone()).or_default().push(k.clone());
        }
        for v in out.values_mut() {
            v.sort();
        }
        out
    }

    /// Çalışan ya da başlamakta olan tüm işler: yuva kayıtları + `running` (Python `_JOBS` anahtarları); sıralı, tekrarsız.
    pub fn busy_keys(&self, running: &[String]) -> Vec<String> {
        let g = self.inner.lock().unwrap();
        let mut s: BTreeSet<String> = g.active.iter().map(|a| a.0.clone()).collect();
        s.extend(running.iter().cloned());
        s.into_iter().collect()
    }

    pub fn running_evren(&self) -> i64 {
        let g = self.inner.lock().unwrap();
        g.active.iter().filter(|a| a.1 == "evren").count() as i64
    }

    pub fn begin_sweep(&self, project: &str) {
        self.inner.lock().unwrap().sweeping.insert(project.into());
    }

    /// `_sweep_remote_locked` içindeki `_SLOT_LOCK` bloğu: projenin hiçbir işi yuva kayıtlarında (`_ACTIVE`) ya da çalışan işlerde
    /// (`running` = `running_keys()`) yoksa süpürülüyor işaretler ve `true` döner; aksi hâlde `false` (süpürülmez).
    pub fn begin_sweep_if_idle(&self, project: &str, running: &[String]) -> bool {
        let mut g = self.inner.lock().unwrap();
        let busy = g.active.iter().any(|a| key_project(&a.0) == project)
            || running.iter().any(|k| key_project(k) == project);
        if busy {
            return false;
        }
        g.sweeping.insert(project.into());
        true
    }

    pub fn end_sweep(&self, project: &str) {
        self.inner.lock().unwrap().sweeping.remove(project);
    }

    pub fn slot_of(&self, key: &str) -> Option<(String, usize)> {
        let g = self.inner.lock().unwrap();
        g.active
            .iter()
            .find(|a| a.0 == key)
            .map(|a| (a.1.clone(), a.2))
    }

    pub fn clear(&self) {
        let mut g = self.inner.lock().unwrap();
        g.active.clear();
        g.sweeping.clear();
    }
}

/// `review_slots` + Evren otomatik ölçekleme (`_slots_for`). Yuva kipi kapalıysa, `autoscale` "off" ise ya da `evren` 0 ise elle ayar AYNEN.
pub fn slots_for(
    table: &SlotTable,
    scale: &EvrenScale,
    spec: &str,
    autoscale: &str,
    now: f64,
    fetch: &dyn QuotaFetch,
) -> SlotConfig {
    let mut cfg = SlotConfig::from_spec(spec);
    let auto = py::strip(if autoscale.is_empty() {
        "off"
    } else {
        autoscale
    })
    .to_lowercase();
    let manual = cfg.evren().unwrap_or(1);
    if cfg.slots.is_empty() || auto == "off" || manual == 0 {
        return cfg;
    }
    let running = table.running_evren();
    let snap = scale.snapshot(now, fetch);
    let (n, _why) = scale.compute_slots(
        snap.as_ref(),
        i64::try_from(manual).unwrap_or(i64::MAX),
        running,
        MAX_DEFAULT,
        now,
    );
    cfg.set_evren(n.max(0) as u64);
    cfg
}
