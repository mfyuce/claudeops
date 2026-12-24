//! C8d dilim 9: varaka iş kapıları (`_registered_job_kinds`, `_job_marker_gate`, `_job_fast_path`, `resolve_local_files`) için SALT
//! karar/G-Ç mantığı. Servise erişim [`Varaka`] kapısıdır (gerçek HTTP ayrı dilim, bu dilimde YOK): testler sahte depo verir,
//! gerçek varaka'ya istek GİTMEZ. Kapı verilmezse [`crate::realfx::RealEffects`] kapıları eski güvenli yola düşer (`None`).
use cops_steward_core::jobs::MAX_FILES;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// `_JOB_KINDS_CACHE` ömrü (py `JOB_KINDS_TTL_SECONDS`).
pub const JOB_KINDS_TTL_SECONDS: f64 = 600.0;

/// `http_job_submit`e giden istek (hızlı yolda `actor=engine`).
#[derive(Debug, Clone, PartialEq)]
pub struct JobSubmit {
    pub project: String,
    pub kind: String,
    pub params: Value,
    pub spec_text: String,
    pub files: Vec<String>,
    pub actor: String,
}

/// Paylaşımlı iş servisi (varaka) kapısı.
pub trait Varaka {
    /// `sj.load_services()` adları (boş = kayıtlı servis yok).
    fn services(&mut self) -> Vec<String>;
    /// `GET /api/jobs/kinds` tür adları; `None` = servise ulaşılamadı / yanıt anlaşılamadı.
    fn kinds(&mut self, svc: &str) -> Option<Vec<String>>;
    /// `http_job_submit` sonucu (`{ok, id, state}` ya da `{ok:false, error}`). Sahiplik, dosya yolu ve servis kapıları burada.
    fn submit(&mut self, req: &JobSubmit) -> Value;
}

/// Süreç içi tür kataloğu önbelleği.
#[derive(Default)]
pub struct KindsCache {
    hit: HashMap<String, (f64, Option<Vec<String>>)>,
}

impl KindsCache {
    /// py `_registered_job_kinds`: (servis kayıtlı mı, tüm servislerin türleri birleşimi | `None` = en az birine ulaşılamadı: eksik
    /// birleşim geçerli bir türü "yok" gösterirdi). Sıralı.
    pub fn registered(&mut self, port: &mut dyn Varaka, now: f64) -> (bool, Option<Vec<String>>) {
        let svcs = port.services();
        if svcs.is_empty() {
            return (false, None);
        }
        let mut union = BTreeSet::new();
        let mut missing = false;
        for n in svcs {
            let fresh = self
                .hit
                .get(&n)
                .is_some_and(|(t, _)| now - t <= JOB_KINDS_TTL_SECONDS);
            if !fresh {
                let kinds = port.kinds(&n).map(|mut k| {
                    k.sort();
                    k.dedup();
                    k
                });
                self.hit.insert(n.clone(), (now, kinds));
            }
            match self.hit.get(&n) {
                Some((_, Some(k))) => union.extend(k.iter().cloned()),
                _ => missing = true,
            }
        }
        (true, (!missing).then(|| union.into_iter().collect()))
    }
}

/// py `steward_jobs.resolve_local_files`: yollar PROJE DİZİNİNE kilitli (realpath, symlink dahil), düzenli dosya; ihlal `Err` (tümü reddedilir).
pub fn resolve_local_files(cwd: &str, files: &[String]) -> Result<Vec<String>, String> {
    if cwd.is_empty() || !Path::new(cwd).is_dir() {
        return Err("project directory unknown".into());
    }
    let root = std::fs::canonicalize(cwd).map_err(|_| "project directory unknown".to_string())?;
    let mut out: Vec<String> = vec![];
    for f in files {
        if f.is_empty() || f.contains('\0') {
            return Err("invalid file path".into());
        }
        let p = Path::new(f);
        let joined = if p.is_absolute() {
            p.to_path_buf()
        } else {
            root.join(p)
        };
        // realpath: var olmayan yol da normalize edilir (canonicalize hata verir -> dosya değil)
        let full = std::fs::canonicalize(&joined).unwrap_or(joined);
        if full != root && !full.starts_with(&root) {
            return Err(format!("path outside the project directory: {f}"));
        }
        if !full.is_file() {
            return Err(format!("not a regular file: {f}"));
        }
        let s = full.to_string_lossy().into_owned();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    if out.len() > MAX_FILES {
        return Err(format!("too many files (max {MAX_FILES})"));
    }
    Ok(out)
}

/// `f.read(70000)`: ilk 70000 KARAKTER (geçersiz bayt U+FFFD).
pub fn read_chars(path: &str, n: usize) -> std::io::Result<String> {
    let b = std::fs::read(path)?;
    Ok(String::from_utf8_lossy(&b).chars().take(n).collect())
}

pub fn obj(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}
