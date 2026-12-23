//! C7 dilim 6: `host_probe` yürütücüsü (Python `host_probe.run_probe/record/candidates` + `periodic.run_host_probe`). Her host'un `base_url` + `extra_urls`
//! adreslerini yoklar (erişilebilirlik, gecikme ms, son N ortalaması, hata sayısı) ve `host_probe.json`a yazar. Ağ ve adres kuralı dışarıdan
//! ([`HostProbeHooks`]): bu crate HTTP/TLS bağımlılığı taşımaz, gerçek bağ copsd'de (`cops-hosts`).
//! Bilinen farklar: yazılan sözlüklerde HOST sırası Python'da iş parçacığı tamamlanma sırasıdır (rastgele), Rust'ta host listesi sırası.
//! Python `round` yarıdan çifte yuvarlar (`avg_ms`, `ms`); Rust aynısını yapar.
use cops_state::fsutil::atomic_write_json;
use cops_state::json::{Json, Map};
use cops_state::{StateDir, StateDocs};

pub const NAME: &str = "host_probe";
pub const SAMPLES: usize = 10;
pub const MAX_URLS: usize = 6;
pub const ATTEMPTS: usize = 4;
pub const WINDOW: usize = 40;

/// (süre sn | None, hata). Python `probe_url`.
pub type ProbeFn = Box<dyn Fn(&str, &str) -> (Option<f64>, String) + Send + Sync>;
/// (base_url, aday) -> aday yoklanabilir mi. Python `web_hosts._candidate_allowed`.
pub type AllowedFn = Box<dyn Fn(&str, &str) -> bool + Send + Sync>;

pub struct HostProbeHooks {
    pub probe: ProbeFn,
    pub allowed: AllowedFn,
}

/// Python `round(x)`: yarıdan ÇİFTE.
pub fn py_round(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 && (r as i64) % 2 != 0 {
        (r - x.signum()) as i64
    } else {
        r as i64
    }
}

fn str_of(v: Option<&Json>) -> String {
    match v {
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Python `candidates`: base_url + extra_urls (tekrarsız, izinli, en çok [`MAX_URLS`]).
pub fn candidates(rec: &Map, allowed: &dyn Fn(&str, &str) -> bool) -> Vec<String> {
    let base = str_of(rec.get("base_url"))
        .trim_end_matches('/')
        .to_string();
    let mut out: Vec<String> = Vec::new();
    if !base.is_empty() {
        out.push(base.clone());
    }
    if let Some(Json::Array(extra)) = rec.get("extra_urls") {
        // `base_url` LAN adresine terfi edince https adresi `extra_urls`e taşınır: kural o adresi de taban sayar
        // (Python `_candidate_allowed(..., extras)`, `cops_hosts::guard::downgrade_base` eşi).
        let https = |u: &str| {
            u.get(..8)
                .is_some_and(|h| h.eq_ignore_ascii_case("https://"))
        };
        let guard_base = std::iter::once(base.as_str())
            .chain(extra.iter().filter_map(Json::as_str))
            .find(|u| https(u))
            .unwrap_or(&base);
        for u in extra {
            let u = match u {
                Json::Str(s) => s.trim_end_matches('/').to_string(),
                _ => continue,
            };
            if !u.is_empty() && !out.contains(&u) && allowed(guard_base, &u) {
                out.push(u);
            }
        }
    }
    out.truncate(MAX_URLS);
    out
}

fn int_of(v: Option<&Json>) -> i64 {
    match v {
        Some(Json::Int(i)) => *i,
        Some(Json::Float(f)) => *f as i64,
        Some(Json::Bool(b)) => i64::from(*b),
        _ => 0,
    }
}

/// Python `record` (saf): tek yoklama sonucunu adres kaydına işler. `ms_s`: saniye, None = başarısız.
pub fn record(rec: Option<&Json>, ms_s: Option<f64>, err: &str, now: f64) -> Json {
    let mut r: Map = rec.and_then(Json::as_object).cloned().unwrap_or_default();
    let mut win: Vec<Json> = match r.get("window") {
        Some(Json::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    win.push(match ms_s {
        Some(s) => Json::Int(py_round(s * 1000.0)),
        None => Json::Null,
    });
    let from = win.len().saturating_sub(WINDOW);
    r.insert("window".into(), Json::Array(win[from..].to_vec()));
    let mut samples: Vec<Json> = match r.get("samples") {
        Some(Json::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let total = int_of(r.get("total")) + 1;
    r.insert("total".into(), Json::Int(total));
    r.insert("at".into(), Json::Float(now));
    match ms_s {
        Some(s) => {
            let ms = py_round(s * 1000.0);
            r.insert("ok".into(), Json::Bool(true));
            r.insert("ms".into(), Json::Int(ms));
            r.insert("err".into(), Json::Str(String::new()));
            r.insert("fails".into(), Json::Int(0));
            samples.push(Json::Int(ms));
            let from = samples.len().saturating_sub(SAMPLES);
            samples = samples[from..].to_vec();
        }
        None => {
            r.insert("ok".into(), Json::Bool(false));
            r.insert("ms".into(), Json::Null);
            r.insert("err".into(), Json::Str(err.chars().take(120).collect()));
            let fails = int_of(r.get("fails")) + 1;
            r.insert("fails".into(), Json::Int(fails));
            let tf = int_of(r.get("total_fail")) + 1;
            r.insert("total_fail".into(), Json::Int(tf));
        }
    }
    if !r.contains_key("total_fail") {
        r.insert("total_fail".into(), Json::Int(0));
    }
    let nums: Vec<i64> = samples.iter().filter_map(Json::as_i64).collect();
    let avg = if nums.is_empty() {
        Json::Null
    } else {
        Json::Int(py_round(
            nums.iter().sum::<i64>() as f64 / nums.len() as f64,
        ))
    };
    r.insert("samples".into(), Json::Array(samples));
    r.insert("avg_ms".into(), avg);
    Json::Object(r)
}

/// Host kayıtları (Python `hosts.load_hosts`: liste, yalnız `name` anahtarlı sözlükler). Liste değil / okunamıyor = boş.
fn load_hosts(dir: &StateDir) -> Vec<Map> {
    match StateDocs::new(dir.clone())
        .read("hosts", &dir.join("hosts.json"))
        .into_option()
    {
        Some(Json::Array(a)) => a
            .into_iter()
            .filter_map(|h| match h {
                Json::Object(m) if m.contains_key("name") => Some(m),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[derive(Debug, PartialEq)]
pub struct Summary {
    pub hosts: usize,
    pub urls: usize,
    pub ok: usize,
}

fn name_of(h: &Map) -> String {
    str_of(h.get("name"))
}

/// Python `run_probe`: host'lar paralel (en çok 8), bir host'un adresleri SIRALI, adres başına [`ATTEMPTS`] deneme; depoyu günceller.
pub fn run_probe(
    dir: &StateDir,
    hooks: &HostProbeHooks,
    hosts: Option<Vec<Map>>,
    now: f64,
    write: bool,
) -> Result<Summary, String> {
    let recs = hosts.unwrap_or_else(|| load_hosts(dir));
    // (host, [(url, token)])
    let mut by_host: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut cands: Vec<(String, Vec<String>)> = Vec::new();
    for h in &recs {
        let urls = candidates(h, &*hooks.allowed);
        cands.push((name_of(h), urls.clone()));
        if urls.len() >= 2 {
            let token = match h.get("token") {
                Some(Json::Str(t)) => t.clone(),
                _ => return Err("token yok (KeyError)".into()),
            };
            by_host.push((
                name_of(h),
                urls.into_iter().map(|u| (u, token.clone())).collect(),
            ));
        }
    }
    let njobs: usize = by_host.iter().map(|(_, u)| u.len()).sum();
    type Outs = Vec<(Option<f64>, String)>;
    let results: Vec<std::sync::Mutex<Vec<(String, Outs)>>> = by_host
        .iter()
        .map(|_| std::sync::Mutex::new(Vec::new()))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = by_host.len().min(8);
    std::thread::scope(|sc| {
        for _ in 0..workers {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some((_, urls)) = by_host.get(i) else {
                    return;
                };
                for (u, t) in urls {
                    let outs: Outs = (0..ATTEMPTS).map(|_| (hooks.probe)(u, t)).collect();
                    results[i]
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((u.clone(), outs));
                }
            });
        }
    });
    let prev = std::fs::read_to_string(dir.join("host_probe.json"))
        .ok()
        .and_then(|t| Json::parse(&t).ok());
    let mut store_hosts: Map = match prev.as_ref().and_then(|p| p.get("hosts")) {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let names: std::collections::HashSet<String> = recs.iter().map(name_of).collect();
    store_hosts.retain(|n, _| names.contains(n));
    let mut ok = 0;
    for (i, (name, _)) in by_host.iter().enumerate() {
        let mut ent: Map = match store_hosts.get(name) {
            Some(Json::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let mut urls: Map = match ent.get("urls") {
            Some(Json::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let res = results[i]
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (u, outs) in res.iter() {
            let mut cur: Option<Json> = urls.get(u).cloned();
            for (ms, err) in outs {
                cur = Some(record(cur.as_ref(), *ms, err, now));
            }
            if let Some(c) = cur {
                urls.insert(u.clone(), c);
            }
            if outs.iter().any(|(ms, _)| ms.is_some()) {
                ok += 1;
            }
        }
        ent.insert("urls".into(), Json::Object(urls));
        store_hosts.insert(name.clone(), Json::Object(ent));
    }
    // artık aday olmayan adresleri depodan düş
    for (name, urls) in &cands {
        if let Some(Json::Object(ent)) = store_hosts.get_mut(name) {
            if let Some(Json::Object(u)) = ent.get_mut("urls") {
                u.retain(|k, _| urls.contains(k));
            }
        }
    }
    if write {
        let mut store = Map::new();
        store.insert("hosts".into(), Json::Object(store_hosts));
        store.insert("updated_at".into(), Json::Float(now));
        atomic_write_json(&dir.join("host_probe.json"), &Json::Object(store), None)
            .map_err(|e| e.to_string())?;
    }
    let distinct: std::collections::HashSet<&String> = by_host.iter().map(|(n, _)| n).collect();
    Ok(Summary {
        hosts: distinct.len(),
        urls: njobs,
        ok,
    })
}

/// Python `run_host_probe`.
pub fn exec(
    dir: &StateDir,
    hooks: &HostProbeHooks,
    apply: bool,
    now: f64,
) -> crate::exec::JobResult {
    if !apply {
        return crate::exec::JobResult {
            ok: true,
            msg: "plan: extra_urls olan host'ların adresleri yoklanır, host_probe.json'a yazılır"
                .into(),
            applied: false,
        };
    }
    match run_probe(dir, hooks, None, now, true) {
        Ok(s) => crate::exec::JobResult {
            ok: true,
            msg: format!("{} host, {} adres, {} erişilebilir", s.hosts, s.urls, s.ok),
            applied: true,
        },
        Err(e) => crate::exec::JobResult {
            ok: false,
            msg: format!("hata: {e}"),
            applied: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_among_extras_is_the_rule_base() {
        let rec = Json::parse(
            r#"{"base_url": "http://192.168.1.5:8765", "extra_urls": ["https://t.example", "http://public.example"]}"#,
        )
        .unwrap();
        let seen = std::cell::RefCell::new(Vec::new());
        candidates(rec.as_object().unwrap(), &|base, _| {
            seen.borrow_mut().push(base.to_string());
            true
        });
        assert_eq!(*seen.borrow(), vec!["https://t.example"; 2]);
    }
}
