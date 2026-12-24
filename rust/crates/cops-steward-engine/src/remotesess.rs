//! C8d dilim 27: uzak oturum çözümü `_remote_session` (+ `_remote_key/_remote_named_rows/_remote_project_rows`), gönderim
//! normalleştirmesi `_remote_post` ve uzak `nudge` (`_remote_nudge`). Ağ YOK: satırlar ve gönderim [`RemoteIo`] ile verilir (sahte
//! kapı); gerçek HTTP bağı copsd host vekiline aittir. Anahtar KAPALI.
use crate::gate::dedup_ok;
use cops_steward_core::identity::{derived_of, normalize_host};
use cops_steward_core::types::World;
use serde_json::{json, Map, Value};

type Doc = Map<String, Value>;
/// `(olay adı, alanlar)`.
pub type Event = (String, Vec<(String, Value)>);

/// py `REMOTE_INPUT_TIMEOUT_SECONDS`.
pub const REMOTE_INPUT_TIMEOUT_SECONDS: f64 = 60.0;
/// py `steward.API_NUDGE_TEXT`.
pub const API_NUDGE_TEXT: &str = "devam";

/// [`RemoteIo::get_many`] isteği.
#[derive(Debug, Clone)]
pub struct GetReq {
    pub host: String,
    pub path: String,
    pub params: Value,
    pub timeout: f64,
}

/// Uzak host G/Ç portu.
pub trait RemoteIo {
    /// `_remote_rows(host, rt)`: host taze değilse `None`.
    fn rows(&mut self, host: &str) -> Option<Vec<Doc>>;
    /// `_remote.post(path, host, body, timeout)` ham sonucu: `(gövde, HTTP durumu)`; ağ hatası = `({ok:false,error:"<host> unreachable: ..."}, 0)`.
    fn post_raw(&mut self, host: &str, path: &str, body: &Value, timeout: f64) -> (Value, u16);
    /// `_remote.status(host)` (poller önbelleği): taze DEĞİLSE (`_host_fresh` ve geri çekilmede değil) `None`. Ağa gitmez.
    fn status_fresh(&mut self, _host: &str) -> Option<Doc> {
        None
    }
    /// `_remote.status(host)` HAM (tazelik denetimsiz; bayat satır dahil). Varsayılan: taze görüntü.
    fn status_any(&mut self, host: &str) -> Option<Doc> {
        self.status_fresh(host)
    }
    /// `_remote.get(path, host, params, timeout)` ham sonucu: `(gövde, HTTP durumu)`.
    fn get_raw(
        &mut self,
        _host: &str,
        _path: &str,
        _params: &Value,
        _timeout: f64,
    ) -> (Value, u16) {
        (Value::Null, 0)
    }
    /// Birden çok `GET`i en çok `max_par` eşzamanlı çalıştırır; sonuç girdi sırasında `(gövde, durum, geçen_saniye)`. Varsayılan SIRALI
    /// (sahte portlar ve paralel desteklemeyen gerçekler); gerçek uygulama `RealRemoteIo` üst sınırlı iş parçacığı kullanır.
    fn get_many(&mut self, reqs: &[GetReq], max_par: usize) -> Vec<(Value, u16, f64)> {
        let _ = max_par;
        reqs.iter()
            .map(|r| {
                let t = std::time::Instant::now();
                let (v, c) = self.get_raw(&r.host, &r.path, &r.params, r.timeout);
                (v, c, t.elapsed().as_secs_f64())
            })
            .collect()
    }
    /// `rt.blocked(host)`: bu tick'te host'a ilk taşıma hatasından sonra kalan eylemler DENENMEZ.
    fn blocked(&mut self, _host: &str) -> bool {
        false
    }
    /// `rt.failed/succeeded` kaydı (devre kesici).
    fn note_transport(&mut self, _host: &str, _failed: bool) {}
    /// `_remote_snapshot(hosts, now)`: tick başı görüntüsü; bundan önce `blocked`/`note_transport` SAYMAZ.
    fn tick_begin(&mut self, _hosts: &[String], _now: f64) {}
    /// `_remote_tick_done(rt)`: devre kesici sayacı; dönen: durum değişimi başına `remote_unreachable` olay alanları.
    fn tick_end(&mut self) -> Vec<Doc> {
        Vec::new()
    }
}

/// py `_is_transport_error`.
pub fn is_transport_error(host: &str, parsed: &Value, status: u16) -> bool {
    if matches!(status, 502..=504) {
        return true;
    }
    matches!(status, 0 | 200)
        && parsed.get("ok") == Some(&Value::Bool(false))
        && parsed
            .get("error")
            .and_then(Value::as_str)
            .is_some_and(|e| e.starts_with(&format!("{host} unreachable:")))
}

/// py `_remote_post`: tek gönderim yolu (devre kesici + 404 + taşıma hatası eşlemesi). Gövdede `host` OLMAZ.
pub fn remote_post(
    io: &mut dyn RemoteIo,
    host: &str,
    path: &str,
    body: &Value,
    timeout: f64,
) -> Value {
    if body.get("host").is_some() {
        return json!({"ok": false, "error": "remote action body must not carry 'host'"});
    }
    if io.blocked(host) {
        return json!({"ok": false, "error": "host_down", "host": host});
    }
    let (parsed, status) = io.post_raw(host, path, body, timeout);
    let transport = is_transport_error(host, &parsed, status);
    io.note_transport(host, transport);
    if status == 404 {
        return json!({"ok": false, "error": format!("remote endpoint not found on {host}: {path}"), "code": "remote_not_found", "host": host});
    }
    let mut out = match &parsed {
        Value::Object(o) => o.clone(),
        _ => Map::from_iter([
            ("ok".to_string(), json!(false)),
            (
                "error".to_string(),
                json!(format!("bad response from {host}")),
            ),
        ]),
    };
    if transport {
        out.insert("ok".into(), json!(false));
        out.insert("code".into(), json!("host_down"));
        out.insert("host".into(), json!(host));
    }
    Value::Object(out)
}

fn s(r: &Doc, k: &str) -> String {
    match r.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(v) if cops_steward_core::pyc::truthy(v) => cops_steward_core::pyc::str_of(v),
        _ => String::new(),
    }
}

fn truthy(r: &Doc, k: &str) -> bool {
    r.get(k).is_some_and(cops_steward_core::pyc::truthy)
}

pub(crate) fn named_rows<'a>(rows: &'a [Doc], name: &str) -> Vec<&'a Doc> {
    rows.iter()
        .filter(|r| r.get("name").and_then(Value::as_str) == Some(name) && truthy(r, "running"))
        .collect()
}

pub(crate) fn key_of(name: &str, host: &str, world: &World) -> String {
    let (kind, key) = world.resolve(name);
    if kind == "project" && !key.is_empty() && world.host_of(&key) == host {
        key
    } else {
        String::new()
    }
}

pub(crate) fn project_rows<'a>(
    rows: &'a [Doc],
    host: &str,
    key: &str,
    world: &World,
) -> Vec<&'a Doc> {
    let running: Vec<&Doc> = rows
        .iter()
        .filter(|r| {
            let n = s(r, "name");
            truthy(r, "running")
                && world.resolve(&n) == ("project", key.to_string())
                && (derived_of(&n, key) || world.registered_project(&n, None) == key)
        })
        .collect();
    let with_host: Vec<Doc> = running
        .iter()
        .map(|r| {
            let mut d = (*r).clone();
            d.insert("host".into(), json!(host));
            d
        })
        .collect();
    let fresh: std::collections::BTreeSet<String> = [host.to_string()].into();
    let keep: std::collections::HashSet<String> =
        cops_steward_core::world::select_rows(&with_host, world, &fresh)
            .iter()
            .map(|r| s(r, "name"))
            .collect();
    running
        .into_iter()
        .filter(|r| keep.contains(&s(r, "name")))
        .collect()
}

/// Olay + sonuç (çağıran olayı yazar).
pub struct Resolved {
    /// host taze mi
    pub fresh: bool,
    pub row: Option<Doc>,
    pub err: Option<Value>,
    pub events: Vec<Event>,
}

/// py `_remote_session(host, name, rt, world, sid=, actor=, kind=)`.
#[allow(clippy::too_many_arguments)]
pub fn remote_session(
    io: &mut dyn RemoteIo,
    world: &World,
    sid: &str,
    actor: &str,
    kind: &str,
    host: &str,
    name: &str,
    now: f64,
) -> Resolved {
    let none = |fresh| Resolved {
        fresh,
        row: None,
        err: None,
        events: vec![],
    };
    let Some(rows) = io.rows(host) else {
        return none(false);
    };
    let who = if actor.is_empty() { "human" } else { actor };
    let denied = |code: &str,
                  event: &str,
                  extra: Vec<(&str, Value)>|
     -> Option<(String, Vec<(String, Value)>)> {
        dedup_ok(sid, who, name, code, now).then(|| {
            let mut f: Vec<(String, Value)> = vec![
                ("actor".into(), json!(who)),
                ("kind".into(), json!(kind)),
                ("name".into(), json!(name)),
                ("host".into(), json!(host)),
                ("code".into(), json!(code)),
            ];
            f.extend(extra.into_iter().map(|(k, v)| (k.to_string(), v)));
            (event.to_string(), f)
        })
    };
    let key = key_of(name, host, world);
    if key.is_empty() {
        let hits = named_rows(&rows, name);
        if hits.len() > 1 {
            let names: Vec<Value> = hits.iter().map(|_| json!(name)).collect();
            return Resolved {
                fresh: true,
                row: None,
                err: Some(
                    json!({"ok": false, "code": "ambiguous_sessions", "host": host, "sessions": names,
                    "error": format!("target denied: {} running sessions named '{name}' on {host}; refusing to guess", hits.len())}),
                ),
                events: denied(
                    "ambiguous_sessions",
                    "remote_ambiguous",
                    vec![("sessions", Value::Array(names))],
                )
                .into_iter()
                .collect(),
            };
        }
        return Resolved {
            fresh: true,
            row: hits.first().map(|r| (*r).clone()),
            err: None,
            events: vec![],
        };
    }
    let mine = project_rows(&rows, host, &key, world);
    let manual: Vec<String> = mine
        .iter()
        .filter(|r| {
            let bp = if truthy(r, "instance") {
                r.get("blueprint").and_then(Value::as_str)
            } else {
                None
            };
            world.session_class(&s(r, "name"), bp) == "manual"
        })
        .map(|r| s(r, "name"))
        .collect();
    let mine: Vec<&Doc> = mine
        .into_iter()
        .filter(|r| !manual.contains(&s(r, "name")))
        .collect();
    if !manual.is_empty() && mine.is_empty() {
        let ms: Vec<Value> = manual.iter().map(|m| json!(m)).collect();
        return Resolved {
            fresh: true,
            row: None,
            err: Some(
                json!({"ok": false, "code": "manual_session_running", "host": host, "sessions": ms,
                "error": format!("project '{key}' runs in the owner's own session on {host} ({})", manual.join(", ")), "project": key}),
            ),
            events: denied(
                "manual_session_running",
                "manual_hold",
                vec![("project", json!(key)), ("sessions", Value::Array(ms))],
            )
            .into_iter()
            .collect(),
        };
    }
    let names: Vec<String> = mine.iter().map(|r| s(r, "name")).collect();
    if mine.len() >= 2 {
        let ns: Vec<Value> = names.iter().map(|n| json!(n)).collect();
        return Resolved {
            fresh: true,
            row: None,
            err: Some(
                json!({"ok": false, "code": "ambiguous_sessions", "host": host, "sessions": ns,
                "error": format!("target denied: project '{key}' has {} running sessions on {host} ({}); refusing to guess", mine.len(), names.join(", ")),
                "project": key}),
            ),
            events: denied(
                "ambiguous_sessions",
                "remote_ambiguous",
                vec![("project", json!(key)), ("sessions", Value::Array(ns))],
            )
            .into_iter()
            .collect(),
        };
    }
    let Some(row) = mine.first() else {
        return none(true);
    };
    if name != key && name != names[0] {
        let ns: Vec<Value> = names.iter().map(|n| json!(n)).collect();
        return Resolved {
            fresh: true,
            row: None,
            err: Some(
                json!({"ok": false, "code": "other_session_running", "host": host, "sessions": ns,
                "error": format!("'{name}' is not running on {host}; project '{key}' runs as '{}'", names[0]), "project": key}),
            ),
            events: vec![],
        };
    }
    Resolved {
        fresh: true,
        row: Some((*row).clone()),
        err: None,
        events: vec![],
    }
}

/// py `_remote_nudge`: sonuç + yazılacak olaylar.
#[allow(clippy::too_many_arguments)]
pub fn remote_nudge(
    io: &mut dyn RemoteIo,
    world: &World,
    sid: &str,
    name: &str,
    host: &str,
    text: Option<&str>,
    confirm: bool,
    n: &Value,
    reason: &str,
    now: f64,
) -> (Value, Vec<Event>) {
    let r = remote_session(io, world, sid, "engine", "nudge", host, name, now);
    let mut events = r.events;
    if !r.fresh {
        return (
            json!({"ok": false, "error": "host_down", "code": "host_down", "host": host}),
            events,
        );
    }
    if let Some(e) = r.err {
        return (e, events);
    }
    let Some(row) = r.row else {
        return (
            json!({"ok": false, "error": "not running", "host": host}),
            events,
        );
    };
    if !truthy(&row, "tmux") {
        return (
            json!({"ok": false, "error": "not tmux-backed (cannot inject)", "host": host}),
            events,
        );
    }
    let sname = if truthy(&row, "name") {
        s(&row, "name")
    } else {
        name.to_string()
    };
    let body = json!({"name": sname, "text": text.filter(|t| !t.is_empty()).unwrap_or(API_NUDGE_TEXT), "exact": true, "auto": true});
    let sent = remote_post(
        io,
        host,
        "/api/term/input",
        &body,
        REMOTE_INPUT_TIMEOUT_SECONDS,
    );
    let ok = sent.get("ok").is_some_and(cops_steward_core::pyc::truthy);
    events.push((
        if confirm {
            "done_confirm_asked"
        } else {
            "api_nudge"
        }
        .to_string(),
        vec![
            ("name".into(), json!(sname)),
            ("host".into(), json!(host)),
            ("n".into(), n.clone()),
            ("reason".into(), json!(reason)),
            ("ok".into(), json!(ok)),
        ],
    ));
    let res = if ok {
        json!({"ok": true, "host": host})
    } else {
        let mut o = sent.as_object().cloned().unwrap_or_default();
        let err = o
            .get("error")
            .filter(|v| cops_steward_core::pyc::truthy(v))
            .map(cops_steward_core::pyc::str_of)
            .unwrap_or_else(|| "send failed".into());
        o.insert("ok".into(), json!(false));
        o.insert("error".into(), json!(err));
        o.insert("host".into(), json!(host));
        Value::Object(o)
    };
    let _ = normalize_host;
    (res, events)
}
