//! C8d dilim 19: `jobs_tick` (`web_steward.jobs_tick` + `steward_jobs.poll_jobs` + `_notify_approvals`): açık varaka işlerini
//! `GET /api/jobs/{id}` ile yokla, kayıtları güncelle, onay bekleyen işi sahibine TEK telefon bildirimi. Ağ `Fetch` ile enjekte edilir
//! (gerçeği `HttpVaraka::get_json`); servis erişilemezse süreç içi geri çekilme (30 sn..600 sn, `service_unreachable` bir kez).
//! Python iş parçacığında koşar; burada tick'in çağıran iş parçacığında EŞZAMANLI (5 sn zaman aşımı, servis başına ilk hatada kesilir).
use crate::storewrite::{py_str, StoreWriter};
use cops_state::Json;
use cops_steward_core::jobs as sj;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

type Doc = Map<String, Value>;
/// (tür, ileti): Python `ServiceError(kind, msg)`.
pub type SvcErr = (&'static str, String);

/// `GET <servis><yol>` -> (durum, gövde). Test sahtesi ya da `HttpVaraka`.
pub trait Fetch {
    fn get(&mut self, service: &str, path: &str) -> Result<(u16, Value), SvcErr>;
}

impl Fetch for crate::varaka_http::HttpVaraka {
    fn get(&mut self, service: &str, path: &str) -> Result<(u16, Value), SvcErr> {
        self.get_json(service, path)
    }
}

#[derive(Debug, Clone, Default)]
struct Bo {
    fails: u32,
    next: f64,
    logged: bool,
}

/// py `_BACKOFF` (süreç içi): `(kimlik, servis)` -> geri çekilme.
#[derive(Debug, Default)]
pub struct Backoff(HashMap<(String, String), Bo>);

/// Tick'lerin ortak geri çekilme tablosu.
pub fn process_backoff() -> &'static Mutex<Backoff> {
    static M: OnceLock<Mutex<Backoff>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Backoff::default()))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollRes {
    pub polled: usize,
    pub changed: usize,
    pub errors: usize,
    pub skipped: usize,
    pub finished: usize,
}

fn jstr(s: &str) -> Json {
    Json::from(s)
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// py `urllib.parse.quote(s, safe="")`.
fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// py `load_services()` adları: geçerli ad + nesne kaydı.
pub fn service_names(services_file: &std::path::Path) -> HashSet<String> {
    let Ok(t) = std::fs::read_to_string(services_file) else {
        return HashSet::new();
    };
    let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&t) else {
        return HashSet::new();
    };
    m.into_iter()
        .filter(|(n, r)| r.is_object() && cops_steward_core::identity::valid_name(n))
        .map(|(n, _)| n)
        .collect()
}

/// py `poll_jobs`: açık işleri yokla, kayıtları güncelle. Hata yutulur ve loglanır.
pub fn poll_jobs(
    store: &StoreWriter,
    sid: &str,
    services: &HashSet<String>,
    fetch: &mut dyn Fetch,
    backoff: &mut Backoff,
    now: f64,
    force: bool,
) -> PollRes {
    let mut res = PollRes::default();
    let jobs = store.reader().jobs(sid).unwrap_or_default();
    let Ok(todo) = sj::due_jobs(&jobs, now, None, force) else {
        return res;
    };
    if todo.is_empty() {
        return res;
    }
    // Sınır yalnız gerçekten denenen işleri sayar: servisi olmayan/geri çekilmedeki/düşmüş işin `last_polled`ı ilerlemez, 20 tanesi
    // ötekileri durdururdu (P5-12). Python önce hazır olmayanları eler (hepsi `skipped`), sonra sınıra dek dener.
    let service_of = |j: &Doc| {
        j.get("service")
            .map(py_str)
            .filter(|s| s != "None")
            .unwrap_or_default()
    };
    let (ready, waiting): (Vec<Doc>, Vec<Doc>) = todo.into_iter().partition(|j| {
        let name = service_of(j);
        let next = backoff
            .0
            .get(&(sid.to_string(), name.clone()))
            .map_or(0.0, |b| b.next);
        services.contains(&name) && (force || now >= next)
    });
    res.skipped = waiting.len();
    let mut tried = 0;
    let mut updates: Vec<crate::storewrite::JobUpdate> = vec![];
    let mut down: HashSet<String> = HashSet::new();
    for j in &ready {
        if tried >= sj::POLL_MAX_PER_RUN {
            break;
        }
        let name = service_of(j);
        let key = (sid.to_string(), name.clone());
        if down.contains(&name) {
            res.skipped += 1;
            continue;
        }
        tried += 1;
        let bo = backoff.0.get(&key).cloned();
        let id = py_str(j.get("id").unwrap_or(&Value::Null));
        let project = j.get("project").cloned().unwrap_or(Value::Null);
        let frm = j.get("state").cloned().unwrap_or(Value::Null);
        let fetched = fetch.get(&name, &format!("/api/jobs/{}", quote(&id)));
        let (status, body) = match fetched {
            Ok(x) => x,
            Err((kind, msg)) => {
                res.errors += 1;
                down.insert(name.clone());
                let fails = bo.as_ref().map_or(0, |b| b.fails) + 1;
                let logged = bo.as_ref().is_some_and(|b| b.logged);
                let wait = (sj::BACKOFF_BASE * 2f64.powi(fails as i32 - 1)).min(sj::BACKOFF_MAX);
                backoff.0.insert(
                    key,
                    Bo {
                        fails,
                        next: now + wait,
                        logged: true,
                    },
                );
                if !logged {
                    store.log(
                        "service_unreachable",
                        vec![
                            ("service", jstr(&name)),
                            ("kind", jstr(kind)),
                            ("detail", jstr(&head(&msg, 160))),
                        ],
                        now,
                    );
                }
                continue;
            }
        };
        if let Some(old) = backoff.0.remove(&key) {
            if old.logged {
                store.log("service_recovered", vec![("service", jstr(&name))], now);
            }
        }
        res.polled += 1;
        let k = (name.clone(), id.clone());
        if status == 404 {
            let mut u = Doc::new();
            u.insert("state".into(), Value::from("lost"));
            u.insert("last_polled".into(), Value::from(now));
            u.insert("updated_at".into(), Value::from(now));
            u.insert("error_code".into(), Value::from("not_found"));
            updates.push((k, u));
            if frm.as_str() != Some("lost") {
                store.log(
                    "job_state",
                    vec![
                        ("service", jstr(&name)),
                        ("id", jv(j.get("id").unwrap_or(&Value::Null))),
                        ("project", jv(&project)),
                        ("frm", jv(&frm)),
                        ("to", jstr("lost")),
                    ],
                    now,
                );
            }
            res.changed += 1;
            res.finished += 1;
            continue;
        }
        let Some(body) = (status == 200).then(|| body.as_object().cloned()).flatten() else {
            updates.push((k, one("last_polled", Value::from(now))));
            res.errors += 1;
            continue;
        };
        if sj::requester_mismatch(j, &body) {
            store.log(
                "job_requester_mismatch",
                vec![
                    ("service", jstr(&name)),
                    ("id", jv(j.get("id").unwrap_or(&Value::Null))),
                ],
                now,
            );
            updates.push((k, one("last_polled", Value::from(now))));
            res.errors += 1;
            continue;
        }
        let upd = sj::apply_remote(j, &body, now);
        let new_state = upd.get("state").cloned().unwrap_or_else(|| frm.clone());
        if new_state != frm {
            res.changed += 1;
            let ns = new_state.as_str().unwrap_or("");
            if sj::TERMINAL_STATES.contains(&ns) || ns == "awaiting_approval" {
                res.finished += 1;
            }
            if !sj::is_known_state(&new_state) {
                store.log(
                    "job_unknown_state",
                    vec![
                        ("service", jstr(&name)),
                        ("id", jv(j.get("id").unwrap_or(&Value::Null))),
                        ("project", jv(&project)),
                        ("state", jstr(&head(&py_str(&new_state), 40))),
                    ],
                    now,
                );
            }
            store.log(
                "job_state",
                vec![
                    ("service", jstr(&name)),
                    ("id", jv(j.get("id").unwrap_or(&Value::Null))),
                    ("project", jv(&project)),
                    ("frm", jv(&frm)),
                    ("to", jv(&new_state)),
                ],
                now,
            );
        }
        updates.push((k, upd));
    }
    let _ = store.update_jobs(&updates);
    res
}

fn one(k: &str, v: Value) -> Doc {
    let mut d = Doc::new();
    d.insert(k.into(), v);
    d
}

/// py `_notify_approvals`: onay bekleyen + sahibine bildirilmemiş iş başına TEK telefon bildirimi (başarısızsa işaretlenmez).
pub fn notify_approvals(
    store: &StoreWriter,
    sid: &str,
    host_of: &dyn Fn(&str) -> String,
    notify: &mut dyn FnMut(&str) -> bool,
) -> usize {
    let mut n = 0;
    for j in store.reader().jobs(sid).unwrap_or_default() {
        let truthy = |k: &str| j.get(k).is_some_and(cops_steward_core::pyc::truthy);
        if j.get("state").and_then(Value::as_str) != Some("awaiting_approval")
            || truthy("approval_phone")
        {
            continue;
        }
        let g = |k: &str| match j.get(k) {
            Some(v) if cops_steward_core::pyc::truthy(v) => py_str(v),
            _ => String::new(),
        };
        let project = g("project");
        let text = format!(
            "{} {} işi #{} ({}) ONAY BEKLİYOR: varaka'da insan yönetici onaylamalı",
            cops_steward_core::notify::ask_prefix(&project, sid, &host_of(&project)),
            py_str(j.get("service").unwrap_or(&Value::Null)),
            py_str(j.get("id").unwrap_or(&Value::Null)),
            py_str(j.get("kind").unwrap_or(&Value::Null)),
        );
        if notify(&text) {
            n += 1;
            let k = (
                py_str(j.get("service").unwrap_or(&Value::Null)),
                py_str(j.get("id").unwrap_or(&Value::Null)),
            );
            let _ = store.update_jobs(&[(k, one("approval_phone", Value::Bool(true)))]);
        }
    }
    n
}

/// py `jobs_tick`: yoklanacak açık iş ya da bildirilmemiş onay varsa bir poll + onay bildirimi. `true` = çalıştı.
#[allow(clippy::too_many_arguments)]
pub fn jobs_tick(
    store: &StoreWriter,
    sid: &str,
    services: &HashSet<String>,
    fetch: &mut dyn Fetch,
    backoff: &mut Backoff,
    now: f64,
    force: bool,
    host_of: &dyn Fn(&str) -> String,
    notify: &mut dyn FnMut(&str) -> bool,
) -> bool {
    let jobs = store.reader().jobs(sid).unwrap_or_default();
    if jobs.is_empty() {
        return false;
    }
    let due = sj::due_jobs(&jobs, now, None, force).is_ok_and(|d| !d.is_empty());
    let approvals = jobs.iter().any(|j| {
        j.get("state").and_then(Value::as_str) == Some("awaiting_approval")
            && !j
                .get("approval_phone")
                .is_some_and(cops_steward_core::pyc::truthy)
    });
    if !(due || approvals) {
        return false;
    }
    poll_jobs(store, sid, services, fetch, backoff, now, force);
    notify_approvals(store, sid, host_of, notify);
    true
}

/// py `_KICKS`: kimlik -> (son ara tick zamanı, iş-aşama anahtarı -> ara tick sayısı).
#[derive(Debug, Default)]
pub struct Kicks(HashMap<String, (f64, HashMap<String, u32>)>);

/// Tick'lerin ortak ara-tick tablosu.
pub fn process_kicks() -> &'static Mutex<Kicks> {
    static M: OnceLock<Mutex<Kicks>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Kicks::default()))
}

const KICK_MIN_GAP: f64 = 15.0;
const KICK_MAX_PER_JOB: u32 = 6;

/// py `_kick_delivery` KARARI: iletilecek (bitmiş / onay bekleyen) iş varken zamanlı tick'i beklemeden tek ara tick gerekli mi.
/// `true` ise çağıran ara tick'i koşturur (Python `tick_once("jobs")`). observe kipinde / kapalıyken hiçbir şey yapmaz.
pub fn kick_delivery(
    store: &StoreWriter,
    sid: &str,
    mode: &str,
    enabled: bool,
    kicks: &mut Kicks,
    now: f64,
) -> bool {
    if mode == "observe" || !enabled {
        return false;
    }
    let keys: Vec<String> = store
        .reader()
        .jobs(sid)
        .unwrap_or_default()
        .iter()
        .filter_map(|j| {
            let stage = sj::pending_stage(j).ok().filter(|s| !s.is_empty())?;
            Some(format!(
                "{}#{}:{stage}",
                py_str(j.get("service").unwrap_or(&Value::Null)),
                py_str(j.get("id").unwrap_or(&Value::Null))
            ))
        })
        .collect();
    if keys.is_empty() {
        kicks.0.remove(sid);
        return false;
    }
    let st = kicks
        .0
        .entry(sid.to_string())
        .or_insert_with(|| (0.0, HashMap::new()));
    if now - st.0 < KICK_MIN_GAP
        || keys
            .iter()
            .all(|k| st.1.get(k).copied().unwrap_or(0) >= KICK_MAX_PER_JOB)
    {
        return false;
    }
    st.0 = now;
    for k in keys {
        *st.1.entry(k).or_insert(0) += 1;
    }
    true
}
