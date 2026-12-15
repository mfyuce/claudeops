//! D9: uzak kol (Python `web_steward.RemoteReviewDriver` 9244-9440, `review_remote_run.py`, `review_remote.py` yerel olmayan kısımları,
//! `web_review.py` uzak satırları: `remote_driver`, `remote_ready`, `remote_copy_path`, `remote_block_reason`, `sweep_remote`,
//! `ask_remote_choice`, `RemoteVerifyIO`, `remote_verify`, `_export_remote`).
//!
//! Gerçek uzak G/Ç BU CRATE'TE YOK: dış dünya tek trait'te ([`RemoteReviewIo`], `cops-ep-orch` `OrchEnv::proxy_get/proxy_action` ile
//! AYNI şekil: `post` + `get`; ek olarak poller önbelleği `status`, kapı kancaları). Gerçek uygulayıcı (cops-hosts asenkron vekil)
//! copsdev'de; testte `Fake`. `_remote_denied`, `_remote_files_gate`, `_remote_rows`, `_remote_running_row`, `_remote_wait_closed`,
//! `_remote_post`, `_remote_read_full`, `_remote_before` buradaki saf işlevlerdir (kapı kararı Python ile bire bir); yalnız
//! `_remote_ref` (dünya/proje çözümü) ve sahiplik kancadır.
//!
//! Güvenlik: yerel oturum adlandırması korunur: `rvw_<proje>` ([`REVIEW_SESSION_PREFIX`]) proje adıyla BAŞLAMAZ, `derived_of` ile proje
//! oturumu sayılmaz (kayıtsız/ad hoc: değnekçi dokunmaz). Anahtar taşınmaz, uzak ağaca yazma yalnız `files/write` (dışa aktarım).
pub mod driver;
pub mod export;
pub mod ops;
pub mod proc;
pub mod verify;

pub use driver::{PollState, RemoteReviewDriver};
pub use export::{ExportCfg, ExportFlow};
pub use ops::{
    owner_of, remote_projects, session_name, OwnIndex, RemoteOps, RemoteOwnership, RemoteProject,
    RemoteQuestion, RemoteQuestions,
};
pub use proc::{CommOutcome, ProcTiming, RemoteReviewProc};
pub use verify::{ProxyVerifyIo, RemoteVerifyCfg, RemoteVerifyIo};

use cops_review_core::py;
use cops_state::json::{Json, Map};
use regex::Regex;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

pub const READY_TIMEOUT_SECONDS: f64 = 60.0;
pub const REMOTE_STALE_SECONDS: f64 = 60.0;
pub const REMOTE_READ_BUDGET_SECONDS: f64 = 10.0;
pub const REMOTE_INPUT_TIMEOUT_SECONDS: f64 = 60.0;
pub const REMOTE_START_TIMEOUT_SECONDS: f64 = 120.0;
pub const REMOTE_READY_POLL_SECONDS: f64 = 2.0;
pub const REMOTE_DENIED_DEDUP_SECONDS: f64 = 3600.0;
/// Uzak review oturumunun ön eki (`("rvw_" + project)[:48]`).
pub const REVIEW_SESSION_PREFIX: &str = "rvw_";
/// `_REMOTE_CREATABLE` (`files.CREATABLE_DOCS` ile aynı).
pub const REMOTE_CREATABLE: [&str; 3] = ["TODO.md", "TOBEDECIDED.md", "DONE.md"];

/// Uzak host G/Ç ve kapı kancaları. `Send + Sync`: koşu/doğrulama iş parçacığına giren her şey (docs/rs-c9.md §4 Sync dersi).
pub trait RemoteReviewIo: Send + Sync {
    /// `_remote.post(path, host, body, timeout)` = `web_hosts.proxy_action`: `(gövde, durum)`. Ağ hatası/zaman aşımı
    /// `{"ok": false, "error": "<host> unreachable: ..."}` + durum 0 ile bildirilir (Python `except Exception` kolu).
    fn post(&self, host: &str, path: &str, body: Json, timeout: f64) -> (Json, u16);
    /// `_remote.get(path, host, query, timeout)` = `web_hosts.proxy_get`.
    fn get(&self, host: &str, path: &str, params: &[(&str, &str)], timeout: f64) -> (Json, u16);
    /// `_remote.status(host)`: poller önbelleği (`last_ok_at` eklenmiş); ağa GİTMEZ; kayıt yoksa `None`.
    fn status(&self, host: &str) -> Option<Json>;
    /// `hosts_mod.get_host(host) is not None`.
    fn host_known(&self, host: &str) -> bool;
    /// `steward_config(sid).remote_actions`.
    fn remote_actions(&self, sid: &str) -> bool;
    /// `_backing_off(host, now)`.
    fn backing_off(&self, host: &str, now: f64) -> bool;
    /// `_remote_ref(host, name)`: (oturumun GERÇEK adı, klasörü), bulunamazsa ("", ""). Dünya/proje çözümü gerektirir: kanca.
    fn remote_ref(&self, host: &str, name: &str) -> (String, String);
    /// `web_review.remote_projects().get(project)[0]` (yoksa `default`): sahibin kimliği.
    fn owner_of(&self, project: &str) -> String;
    /// `time.time()`.
    fn now(&self) -> f64;
    /// `time.monotonic()`.
    fn clock(&self) -> f64;
    /// `time.sleep` (testte sanal saati ilerletir).
    fn sleep(&self, secs: f64);
    /// `sw.log_event(event, paths=<kimlik>, **alanlar)`; `sid` = kimlik (kök çözümü uygulayıcıda).
    fn log_event(&self, sid: &str, event: &str, fields: Vec<(String, Json)>);
    /// `diag_log(event, **alanlar)`.
    fn diag(&self, _event: &str, _fields: Vec<(String, Json)>) {}
    /// Tekrarsız uzak red günlüğü durumu (`_DENIED_LOGGED`): uygulayıcı bir [`DeniedLog`] taşır.
    fn denied_log(&self) -> &DeniedLog;
    /// Uzak yoklama/bekleme zamanlamaları (testte küçültülür).
    fn proc_timing(&self) -> ProcTiming {
        ProcTiming::default()
    }
    /// `_remote_rows(host)`: host TAZE değilse `None`; satırlar yalnız nesneler.
    fn cached_rows(&self, host: &str) -> Option<Vec<Map>> {
        rows_of(self, host)
    }
}

/// `_DENIED_LOGGED`: aynı (kimlik, aktör, ad, sebep) uzak reddi `REMOTE_DENIED_DEDUP_SECONDS`te bir kez loglanır.
#[derive(Default)]
pub struct DeniedLog {
    seen: Mutex<HashMap<(String, String, String, String), f64>>,
}

impl DeniedLog {
    pub fn new() -> DeniedLog {
        DeniedLog::default()
    }

    /// Testte senaryolar arası sıfırlama.
    pub fn clear(&self) {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn should_log(&self, key: (String, String, String, String), now: f64) -> bool {
        let mut g = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if now - g.get(&key).copied().unwrap_or(0.0) < REMOTE_DENIED_DEDUP_SECONDS {
            return false;
        }
        g.insert(key, now);
        true
    }
}

/// `_log_remote_denied(sid, actor, kind, name, host, code, event=)`.
#[allow(clippy::too_many_arguments)]
pub fn log_remote_denied(
    io: &dyn RemoteReviewIo,
    sid: &str,
    actor: &str,
    kind: &str,
    name: &str,
    host: &str,
    code: &str,
    event: &str,
) {
    let actor = if actor.is_empty() { "human" } else { actor };
    let key = (
        sid.to_string(),
        actor.to_string(),
        name.to_string(),
        code.to_string(),
    );
    if !io.denied_log().should_log(key, io.now()) {
        return;
    }
    io.log_event(
        sid,
        event,
        vec![
            ("actor".into(), actor.into()),
            ("kind".into(), kind.into()),
            ("name".into(), name.into()),
            ("host".into(), host.into()),
            ("code".into(), code.into()),
        ],
    );
}

/// `_host_fresh(st, now)`: `ok` ve son başarılı poll `REMOTE_STALE_SECONDS` içinde.
pub fn host_fresh(st: Option<&Json>, now: f64) -> bool {
    let Some(st) = st else {
        return false;
    };
    if !st.truthy() || !st.get("ok").is_some_and(Json::truthy) {
        return false;
    }
    let last = py::num(st.get("last_ok_at"));
    last != 0.0 && (now - last) <= REMOTE_STALE_SECONDS
}

/// `_remote_rows(host)` (rt yok): host taze değilse (ya da geri çekilmedeyse) `None`.
pub fn rows_of<I: RemoteReviewIo + ?Sized>(io: &I, host: &str) -> Option<Vec<Map>> {
    let st = io.status(host);
    let now = io.now();
    if !host_fresh(st.as_ref(), now) || io.backing_off(host, io.now()) {
        return None;
    }
    let st = st?;
    Some(
        match st.get("sessions") {
            Some(Json::Array(a)) => a.as_slice(),
            _ => &[],
        }
        .iter()
        .filter_map(|r| r.as_object().cloned())
        .collect(),
    )
}

/// `_remote_named_rows(rows, name)`: adı TAM `name` olan ÇALIŞAN satırlar.
pub fn named_rows<'a>(rows: &'a [Map], name: &str) -> Vec<&'a Map> {
    rows.iter()
        .filter(|r| py::is_str(r.get("name"), name) && r.get("running").is_some_and(Json::truthy))
        .collect()
}

/// `_remote_running_row(host, name)`: (durum biliniyor mu, adı TAM `name` olan ÇALIŞAN satır).
pub fn running_row(io: &dyn RemoteReviewIo, host: &str, name: &str) -> (bool, Option<Map>) {
    let Some(rows) = io.cached_rows(host) else {
        return (false, None);
    };
    let hits = named_rows(&rows, name);
    if hits.len() > 1 {
        return (false, None);
    }
    (true, hits.first().map(|r| (*r).clone()))
}

/// `_remote_folder_of(rows)`: TEK çalışan satırın klasörü; çalışan yoksa kapalıların ortak klasörü; belirsizse "".
pub fn folder_of(rows: &[&Map]) -> String {
    let live: Vec<&&Map> = rows
        .iter()
        .filter(|r| r.get("running").is_some_and(Json::truthy))
        .collect();
    if !live.is_empty() {
        return if live.len() == 1 {
            py::str_or_empty(live[0].get("cwd"))
        } else {
            String::new()
        };
    }
    let mut folders: Vec<String> = Vec::new();
    for r in rows {
        if r.get("cwd").is_some_and(Json::truthy) {
            let f = py::str_or_empty(r.get("cwd"));
            if !folders.contains(&f) {
                folders.push(f);
            }
        }
    }
    if folders.len() == 1 {
        folders.remove(0)
    } else {
        String::new()
    }
}

/// `_remote_wait_closed(host, name, timeout)`: poller önbelleğine `REMOTE_READY_POLL_SECONDS`te bir bakar.
pub fn wait_closed(io: &dyn RemoteReviewIo, host: &str, name: &str, timeout: f64) -> bool {
    let n = ((timeout / REMOTE_READY_POLL_SECONDS) as i64).max(1);
    for i in 0..n {
        if i > 0 {
            io.sleep(REMOTE_READY_POLL_SECONDS);
        }
        let (fresh, r) = running_row(io, host, name);
        if fresh && r.is_none() {
            return true;
        }
    }
    false
}

/// `_remote_denied(name, actor, kind, sid, want, proj_host)`: uzak hedef kapıları; `None` = izinli.
pub fn remote_denied(
    io: &dyn RemoteReviewIo,
    name: &str,
    actor: &str,
    kind: &str,
    sid: &str,
    want: &str,
    proj_host: &str,
) -> Option<Json> {
    let host = if want.is_empty() { proj_host } else { want };
    let human = actor.is_empty() || actor == "human";
    let (code, err) = if !want.is_empty() && !io.host_known(want) {
        (
            "unknown_host",
            format!(
                "target denied: unknown host {} (not in hosts.json)",
                py::repr(&Json::from(want))
            ),
        )
    } else if want != proj_host {
        (
            "host_mismatch",
            format!(
                "target denied: {} belongs to a project on {}, not {}",
                py::repr(&Json::from(name)),
                py::repr(&Json::from(if proj_host.is_empty() {
                    "local"
                } else {
                    proj_host
                })),
                py::repr(&Json::from(if want.is_empty() { "local" } else { want })),
            ),
        )
    } else if !io.remote_actions(sid) {
        (
            "remote_disabled",
            "target denied: remote actions are disabled (steward.remote_actions is off)".into(),
        )
    } else {
        let st = io.status(host);
        let now = io.now();
        let fresh = host_fresh(st.as_ref(), now);
        let down = if human {
            !fresh
        } else {
            !(fresh && !io.backing_off(host, io.now()))
        };
        if !down {
            return None;
        }
        (
            "host_down",
            format!(
                "target denied: host {} is unreachable or stale right now",
                py::repr(&Json::from(host))
            ),
        )
    };
    log_remote_denied(io, sid, actor, kind, name, host, code, "target_denied");
    Some(crate::http::obj(vec![
        ("ok", false.into()),
        ("error", err.into()),
        ("code", code.into()),
        ("host", host.into()),
    ]))
}

/// `_remote_files_gate(host, sid)`: `remote_actions` açık, host kayıtlı + TAZE ve geri çekilmede değil.
pub fn files_gate(io: &dyn RemoteReviewIo, host: &str, sid: &str) -> bool {
    if host.is_empty() || !io.host_known(host) || !io.remote_actions(sid) {
        return false;
    }
    let st = io.status(host);
    host_fresh(st.as_ref(), io.now()) && !io.backing_off(host, io.now())
}

/// `_is_transport_error(host, parsed, status)`.
pub fn is_transport_error(host: &str, parsed: &Json, status: u16) -> bool {
    if matches!(status, 502..=504) {
        return true;
    }
    matches!(status, 0 | 200)
        && parsed
            .get("ok")
            .is_some_and(|v| matches!(v, Json::Bool(false)))
        && py::str_or_empty(parsed.get("error")).starts_with(&format!("{host} unreachable:"))
}

/// `_remote_post(host, path, body, timeout)` (rt yok): Python `ValueError` gövdede `host` varsa; burada çağıran vermez.
pub fn remote_post(
    io: &dyn RemoteReviewIo,
    host: &str,
    path: &str,
    body: Json,
    timeout: f64,
) -> Json {
    debug_assert!(
        body.get("host").is_none(),
        "uzak eylem gövdesi `host` taşımaz"
    );
    let (parsed, status) = io.post(host, path, body, timeout);
    let transport = is_transport_error(host, &parsed, status);
    if transport {
        io.diag(
            "remote_transport_error",
            vec![
                ("host".into(), host.into()),
                ("path".into(), path.into()),
                ("status".into(), Json::Int(i64::from(status))),
                (
                    "error".into(),
                    // Python: `str((parsed or {}).get("error") if isinstance(parsed, dict) else parsed)[:200]`
                    // (`error` yoksa "None", sözlük değilse gövdenin `str`i)
                    py::head(
                        &match &parsed {
                            Json::Object(_) => {
                                py::to_str(parsed.get("error").unwrap_or(&Json::Null))
                            }
                            other => py::to_str(other),
                        },
                        200,
                    )
                    .to_string()
                    .into(),
                ),
            ],
        );
    }
    if status == 404 {
        return crate::http::obj(vec![
            ("ok", false.into()),
            (
                "error",
                format!("remote endpoint not found on {host}: {path}").into(),
            ),
            ("code", "remote_not_found".into()),
            ("host", host.into()),
        ]);
    }
    let mut out = match &parsed {
        Json::Object(m) => m.clone(),
        _ => {
            let mut m = Map::new();
            m.insert("ok".into(), false.into());
            m.insert("error".into(), format!("bad response from {host}").into());
            m
        }
    };
    if transport {
        out.insert("ok".into(), false.into());
        out.insert("code".into(), "host_down".into());
        out.insert("host".into(), host.into());
    }
    Json::Object(out)
}

/// `_remote_read_full(host, name, path, budget)`: dosyanın TAMAMI; `None` = okunamadı.
pub fn read_full(
    io: &dyn RemoteReviewIo,
    host: &str,
    name: &str,
    path: &str,
    budget: f64,
) -> Option<String> {
    let (parsed, _status) = io.get(
        host,
        "/api/files/read",
        &[("name", name), ("path", path)],
        budget,
    );
    if !parsed.get("ok").is_some_and(Json::truthy) {
        return None;
    }
    match parsed.get("text") {
        Some(Json::Str(t)) => Some(t.clone()),
        _ => None,
    }
}

/// `_remote_before(host, name, path, fname)`: (içerik, `create` mı).
pub fn remote_before(
    io: &dyn RemoteReviewIo,
    host: &str,
    name: &str,
    path: &str,
    fname: &str,
) -> (Option<String>, bool) {
    let before = read_full(io, host, name, path, REMOTE_READ_BUDGET_SECONDS);
    if before.is_none() && REMOTE_CREATABLE.contains(&fname) {
        let (parsed, status) = io.get(
            host,
            "/api/files/read",
            &[("name", name), ("path", path)],
            REMOTE_READ_BUDGET_SECONDS,
        );
        if parsed.as_object().is_some()
            && matches!(parsed.get("ok"), Some(Json::Bool(false)))
            && (py::is_str(parsed.get("code"), "files_not_found")
                || (status == 404 && !parsed.get("code").is_some_and(Json::truthy)))
        {
            return (Some(String::new()), true);
        }
        return (None, false);
    }
    (before, false)
}

static DERIVED_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(?:20\d\d(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01]))?(?:_\d+)?\z")
        .expect("sabit kalıp")
});

/// `steward.derived_of(name, key)`: oturum adı `key` projesinin oturumu mu (tam ad ya da `key` + [tarih] + [`_N`]).
pub fn derived_of(name: &str, key: &str) -> bool {
    !key.is_empty()
        && name
            .strip_prefix(key)
            .is_some_and(|t| DERIVED_TAIL.is_match(t))
}

/// `first truthy of (error, code)` ya da `default` (Python `a or b or 'failed'`, `str()` ile).
pub(crate) fn err_text(res: &Json, default: &str) -> String {
    for k in ["error", "code"] {
        if res.get(k).is_some_and(Json::truthy) {
            return py::str_or_empty(res.get(k));
        }
    }
    default.to_string()
}
