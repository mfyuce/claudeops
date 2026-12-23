//! `POST /api/orch/start` ön yarısı (C3a): istek doğrulama, `_preflight`, etkin koşu rezervasyonu, koşu kaydı. Koşucu iş
//! parçacığı (`_run_thread`) YOK: [`begin_run`] kaydı yazar ve [`Plan`]ı verir; iş parçacığını çağıran açar. Bağ yok.

use crate::{obj, ok_false, out, OrchState, Out};
use cops_orch_store::OrchStore;
use cops_state::pycompat::{parse_float, repr, str_of, strip};
use cops_state::{Json, Map};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub const DEFAULT_WORKER_TIMEOUT_SECONDS: f64 = 900.0;
const ROLES: [&str; 3] = ["worker", "controller", "decider"];

/// `_eligible_index()` değeri: `(host, name)` -> `(cli, cwd)`.
pub trait Eligible {
    fn lookup(&self, host: &str, name: &str) -> Option<(String, String)>;
}

/// `orch.Participant`.
#[derive(Debug, Clone, PartialEq)]
pub struct Participant {
    pub role: String,
    pub host: String,
    pub name: String,
    pub cli: String,
}

/// Doğrulanmış `http_start` isteği.
#[derive(Debug, Clone, PartialEq)]
pub struct StartReq {
    pub participants: Vec<Json>,
    pub task: String,
    pub verdict_hint: String,
    pub worker_timeout: f64,
}

/// `http_start` doğrulaması: `Err(Out)` = erken yanıt (`ok:false` ya da yakalanmayan Python istisnası = 500).
pub fn parse_start(data: &Json) -> Result<StartReq, Out> {
    let participants = match data.get("participants") {
        Some(Json::Array(a)) if !a.is_empty() => a.clone(),
        _ => {
            return Err(out(
                ok_false("participants must be a non-empty array"),
                false,
            ))
        }
    };
    let task = cops_state::pycompat::str_or_empty(data.get("task"));
    let verdict_hint = cops_state::pycompat::str_or_empty(data.get("verdict_hint"));
    let raw = data.get("worker_timeout").filter(|v| v.truthy());
    let parsed: Result<Option<f64>, ()> = match raw {
        None => Ok(None),
        Some(Json::Int(i)) => Ok(Some(*i as f64)),
        Some(Json::Bool(b)) => Ok(Some(f64::from(u8::from(*b)))),
        Some(Json::Float(f)) => Ok(Some(*f)),
        Some(Json::Str(s)) => Ok(parse_float(s)), // ValueError -> varsayılan (None)
        Some(Json::BigInt(t)) => match parse_float(t) {
            Some(f) if f.is_finite() => Ok(Some(f)),
            _ => Err(()), // `OverflowError` yakalanmaz
        },
        Some(_) => Ok(None), // TypeError -> varsayılan
    };
    let worker_timeout = match parsed {
        Err(()) => {
            let mut r = out(ok_false("internal error"), false);
            r.reply.status = 500;
            return Err(r);
        }
        Ok(Some(f)) if f.is_finite() && f > 0.0 => f,
        Ok(_) => DEFAULT_WORKER_TIMEOUT_SECONDS,
    };
    Ok(StartReq {
        participants,
        task,
        verdict_hint,
        worker_timeout,
    })
}

fn host_name(p: &Json) -> (String, String) {
    let host = match p.get("host").filter(|h| h.truthy()) {
        Some(h) => str_of(h),
        None => "local".into(),
    };
    let name = strip(&cops_state::pycompat::str_or_empty(p.get("name"))).to_string();
    (host, name)
}

fn role_of(p: &Json) -> Option<&str> {
    match p.get("role") {
        Some(Json::Str(s)) => Some(s),
        _ => None,
    }
}

/// `_preflight`: `Ok(())` = geçti, `Err(metin)` = hata. Katılımcı nesne değilse Python `AttributeError` (500): `Err(None)`.
pub fn preflight(participants: &[Json], index: &dyn Eligible) -> Result<(), Option<String>> {
    if participants.is_empty() {
        return Err(Some("no participants given".into()));
    }
    if participants.iter().any(|p| !matches!(p, Json::Object(_))) {
        return Err(None);
    }
    for p in participants {
        if !role_of(p).is_some_and(|r| ROLES.contains(&r)) {
            return Err(Some(format!(
                "unknown role: {}",
                repr(p.get("role").unwrap_or(&Json::Null))
            )));
        }
    }
    let of = |role: &str| -> Vec<&Json> {
        participants
            .iter()
            .filter(|p| role_of(p) == Some(role))
            .collect()
    };
    let (workers, controllers, deciders) = (of("worker"), of("controller"), of("decider"));
    if workers.is_empty() {
        return Err(Some("at least one worker is required".into()));
    }
    if controllers.len() > 1 {
        return Err(Some("at most one controller is allowed".into()));
    }
    if deciders.len() > 1 {
        return Err(Some("at most one decider is allowed".into()));
    }
    let mut seen: Vec<(String, String, String)> = Vec::new();
    for p in workers.iter().chain(&controllers).chain(&deciders) {
        let (host, name) = host_name(p);
        if name.is_empty() {
            return Err(Some("a participant is missing a name".into()));
        }
        let Some((cli, cwd)) = index.lookup(&host, &name) else {
            return Err(Some(format!("'{name}': not an eligible running session (must be running, tmux-backed, and hold a conversation)")));
        };
        let triple = (host, cli, cwd);
        if seen.contains(&triple) {
            return Err(Some(format!("'{name}': shares (host, cli, cwd) with another participant — their replies would be indistinguishable")));
        }
        seen.push(triple);
    }
    Ok(())
}

/// Koşucu iş parçacığının girdisi.
pub struct Plan {
    pub run_id: String,
    pub workers: Vec<Participant>,
    pub controller: Option<Participant>,
    pub decider: Option<Participant>,
    pub task: String,
    pub verdict_hint: String,
    pub worker_timeout: f64,
    pub cancel: Arc<AtomicBool>,
}

/// `start_run`'ın doğrulama + rezervasyon + kayıt kısmı. `new_id`/`now` çağıranda (rastgelelik/saat). `Err` = kullanıcıya
/// gösterilen hata metni (`ok:false`); kurulum istisnasında rezervasyon geri alınır ve `Err` döner.
pub fn begin_run(
    state: &OrchState,
    store: &OrchStore<'_>,
    index: &dyn Eligible,
    req: &StartReq,
    new_id: &dyn Fn() -> String,
    now: f64,
) -> Result<Plan, String> {
    let task = strip(&req.task).to_string();
    if task.is_empty() {
        return Err("task is required".into());
    }
    match preflight(&req.participants, index) {
        Ok(()) => {}
        Err(Some(e)) => return Err(e),
        Err(None) => return Err("internal error".into()),
    }
    let run_id = state.reserve(store, new_id, now)?;
    let build = |role: &str| -> Vec<Participant> {
        req.participants
            .iter()
            .filter(|p| role_of(p) == Some(role))
            .map(|p| {
                let (host, name) = host_name(p);
                let cli = index
                    .lookup(&host, &name)
                    .map(|(c, _)| c)
                    .unwrap_or_default();
                Participant {
                    role: role.into(),
                    host,
                    name,
                    cli,
                }
            })
            .collect()
    };
    let workers = build("worker");
    let controllers = build("controller");
    let deciders = build("decider");
    let all: Vec<&Participant> = workers
        .iter()
        .chain(&controllers)
        .chain(&deciders)
        .collect();
    let status = if controllers.is_empty() {
        "working"
    } else {
        "briefing"
    };
    let mut m = Map::new();
    m.insert("id".into(), Json::from(run_id.as_str()));
    m.insert("created_at".into(), Json::Float(now));
    m.insert("updated_at".into(), Json::Float(now));
    m.insert("status".into(), Json::from(status));
    m.insert("lang".into(), Json::from("tr"));
    m.insert("task".into(), Json::from(task.as_str()));
    m.insert("verdict_hint".into(), Json::from(req.verdict_hint.as_str()));
    m.insert("worker_timeout".into(), Json::Float(req.worker_timeout));
    m.insert(
        "participants".into(),
        Json::Array(
            all.iter()
                .map(|p| {
                    obj(vec![
                        ("role", Json::from(p.role.as_str())),
                        ("host", Json::from(p.host.as_str())),
                        ("name", Json::from(p.name.as_str())),
                        ("cli", Json::from(p.cli.as_str())),
                    ])
                })
                .collect(),
        ),
    );
    m.insert("results".into(), Json::Array(vec![]));
    m.insert("outcome".into(), Json::Null);
    m.insert("error".into(), Json::Null);
    m.insert("brief".into(), Json::from(""));
    if let Err(e) = store.save_run(&Json::Object(m)) {
        state.release(&run_id);
        return Err(e);
    }
    let cancel = state.cancel_flag(&run_id).unwrap_or_default();
    Ok(Plan {
        run_id,
        controller: controllers.first().cloned(),
        decider: deciders.first().cloned(),
        workers,
        task,
        verdict_hint: req.verdict_hint.clone(),
        worker_timeout: req.worker_timeout,
        cancel,
    })
}

/// `http_start` yanıtı.
pub fn start_reply(result: Result<&str, &str>) -> Out {
    match result {
        Ok(id) => out(
            obj(vec![("ok", Json::Bool(true)), ("run_id", Json::from(id))]),
            true,
        ),
        Err(e) => out(ok_false(e), true),
    }
}

/// `http_start`: yanıt + (kabul edildiyse) koşucu planı. Plan geldiğinde çağıran iş parçacığını AÇMALI.
pub fn http_start(
    state: &OrchState,
    store: &OrchStore<'_>,
    index: &dyn Eligible,
    data: &Json,
    new_id: &dyn Fn() -> String,
    now: f64,
) -> (Out, Option<Plan>) {
    let req = match parse_start(data) {
        Ok(r) => r,
        Err(o) => return (o, None),
    };
    // katılımcı nesne değilse Python `AttributeError` (500), `start_run` içinde ve `task` denetiminden SONRA
    if !strip(&req.task).is_empty()
        && req
            .participants
            .iter()
            .any(|p| !matches!(p, Json::Object(_)))
    {
        let mut r = out(ok_false("internal error"), false);
        r.reply.status = 500;
        return (r, None);
    }
    match begin_run(state, store, index, &req, new_id, now) {
        Ok(plan) => (start_reply(Ok(&plan.run_id)), Some(plan)),
        Err(e) => (start_reply(Err(&e)), None),
    }
}
