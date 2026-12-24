//! C6c dilim 6 (`docs/rs-c6c.md`): `/api/orch/*` Rust'ta: `GET runs|run`, `POST start|cancel|draft|result`.
//!
//! Çekirdek `cops-ep-orch`dadır (planlayıcı, koşucu, gerçek `RealOrchHost`); burası HTTP bağı, üretim [`OrchEnv`]i ve koşucu iş
//! parçacığıdır. Altı uç BİRLİKTE taşınır: etkin koşu, bekleyen turlar ve iptal bayrakları süreç belleğindedir. YALNIZ durum
//! dizininde [`ACTIVATION_FILE`] varsa (açılışta bakılır; varsayılan KAPALI), tek kullanıcıda, oturum çekirdeği kurulabiliyorsa
//! ve gölge yoklayıcı (`front_poller_shadow`) varken kaydedilir: uzak katılımcılar onun önbelleğinden seçilir, yoklayıcısız
//! sessizce "uygun değil" olurlardı. Geri dönüş: açık koşu yokken (`guards::open_runs`) dosyayı sil + restart.
//!
//! `/api/status` `orch.active` Python belleğinden gelirdi: açıkken `front_status` dilimi [`cops_ep_orch::active_summary`] ile
//! ezilir (`routes::register_status`), bu yüzden `front_status` de ön koşuldur. Status o an Python'a düşerse (`may_pass`)
//! `active` `null` görünür.
//!
//! Python'a bırakılanlar (kanca `None`): gövde okunamadı ya da JSON NESNESİ değil (Python 400; duruma dokunmaz; kalan uç durum:
//! tek başına vekil kod birimi ya da 512'den derin JSON'u Python kabul eder, `start` orada koşu açabilir),
//! imzalı iletim, bir de Python'da süren koşunun `cancel`/`result`ı ([`recover::runs_in_python`]). `force_proxy` sonrası burada
//! süren koşuyu Python diskten görür: ikinci `start`ı reddeder, iptali [`recover::CANCEL_FILE`] ile iletir. `host` vekillenmez (Python'da da yok): uzaklık yalnız `participants[].host`tadır.

use crate::routes::RouteCtx;
use crate::v1_hook::CopsdV1Env;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_agents::Reply;
use cops_ep_orch::host::{OrchEnv, RealOrchHost, RemoteRow};
use cops_ep_orch::recover;
use cops_ep_orch::runner::{run_thread, Index, OrchHost, RunSpec};
use cops_ep_orch::start::{http_start, Eligible, Plan};
use cops_ep_orch::{
    active_summary, http_cancel, http_draft, http_result, http_run, http_runs, OrchState, Out,
};
use cops_hosts::federation::Federation;
use cops_hosts::{Caller, GetOpts};
use cops_orch_store::OrchStore;
use cops_providers::real::pane::TmuxPane;
use cops_providers::settings::Settings;
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_proxy::routes::RouteTable;
use cops_state::pycompat::{str_or_empty, strip};
use cops_state::{Json, Map, StateDir};
use std::cell::{OnceCell, RefCell};
use std::path::Path;
use std::sync::Arc;
use tokio::runtime::Handle;

/// Etkinleştirme dosyası (durum dizininde).
pub const ACTIVATION_FILE: &str = "front_orch";
pub const RUNS_PATH: &str = "/api/orch/runs";
pub const RUN_PATH: &str = "/api/orch/run";
pub const START_PATH: &str = "/api/orch/start";
pub const CANCEL_PATH: &str = "/api/orch/cancel";
pub const DRAFT_PATH: &str = "/api/orch/draft";
pub const RESULT_PATH: &str = "/api/orch/result";

/// Python `MAX_JSON_BODY_BYTES`.
const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// Üretim [`OrchEnv`]i. Çağrılar YALNIZ engellenebilir iş parçacıklarından gelir (`spawn_blocking`, koşucu iş parçacığı).
struct CopsdOrchEnv {
    fed: Arc<Federation>,
    rt: Handle,
    wake: Arc<dyn WakeSink>,
    svc: Arc<cops_session_svc::SessionSvc>,
}

fn state_json(v: &serde_json::Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

fn serde_value(v: &Json) -> serde_json::Value {
    serde_json::from_str(&v.to_compact()).unwrap_or(serde_json::Value::Null)
}

/// Önbellek satırı -> [`RemoteRow`] (Python `_eligible_index`: `cli`/`cwd` yoksa `""`).
fn remote_row(v: &serde_json::Value) -> RemoteRow {
    let text = |k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    RemoteRow {
        name: text("name"),
        tmux: v.get("tmux").and_then(serde_json::Value::as_bool) == Some(true),
        cli: text("cli"),
        cwd: text("cwd"),
    }
}

impl OrchEnv for CopsdOrchEnv {
    fn wall(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
    fn cached_hosts(&self) -> Vec<(String, Option<Vec<RemoteRow>>)> {
        self.fed
            .source
            .load()
            .iter()
            .map(|h| {
                let rows = self
                    .fed
                    .book
                    .cached(&h.name)
                    .filter(|s| s.ok)
                    .map(|s| s.sessions.iter().map(remote_row).collect());
                (h.name.clone(), rows)
            })
            .collect()
    }
    fn proxy_get(&self, path: &str, host: &str, params: &[(&str, &str)]) -> (Json, u16) {
        let hosts = self.fed.source.load();
        let opts = GetOpts {
            dedup: true,
            timeout: None,
        };
        let (body, status) = self.rt.block_on(self.fed.client.proxy_get(
            &hosts,
            host,
            path,
            params,
            opts,
            Caller::Unbound,
        ));
        (state_json(&body), status)
    }
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> (Json, u16) {
        let hosts = self.fed.source.load();
        let serde_json::Value::Object(map) = serde_value(&body) else {
            let error = format!("{host} unreachable: request body must be an object");
            let body = serde_json::json!({"ok": false, "error": error});
            return (state_json(&body), 0);
        };
        let (body, status) = self.rt.block_on(self.fed.client.proxy_action(
            &hosts,
            host,
            path,
            map,
            None,
            Caller::Unbound,
        ));
        (state_json(&body), status)
    }
    fn notify(&self) {
        self.wake.wake();
    }
    fn diag(&self, event: &str, fields: Vec<(&str, Json)>) {
        let fields: Vec<(&str, serde_json::Value)> =
            fields.iter().map(|(k, v)| (*k, serde_value(v))).collect();
        self.svc.rt.diag.log(event, &fields);
    }
}

/// `start_run`ın gördüğü dizin: tarama YALNIZ ilk sorguda (boş `task` gibi erken redlerde Python da taramaz); tarama
/// hatası saklanır, yanıt 500'e çevrilir.
struct LazyIndex<'a> {
    load: &'a dyn Fn() -> Result<Index, String>,
    index: OnceCell<Index>,
    error: RefCell<Option<String>>,
}

impl Eligible for LazyIndex<'_> {
    fn lookup(&self, host: &str, name: &str) -> Option<(String, String)> {
        let index = self.index.get_or_init(|| {
            (self.load)().unwrap_or_else(|e| {
                *self.error.borrow_mut() = Some(e);
                Index::new()
            })
        });
        index
            .get(&(host.to_string(), name.to_string()))
            .map(|t| (t.cli.clone(), t.cwd.clone()))
    }
}

/// `_new_run_id`: `r` + yerel `%Y%m%d_%H%M%S` + `_` + 6 hex.
fn new_run_id() -> String {
    // SAFETY: `time` boş işaretçiyle yalnız değer döndürür; `localtime_r`a verilen iki işaretçi bu çağrıya özel.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    unsafe { libc::localtime_r(&now, &mut tm) };
    let hex = crate::v1_hook::token_hex12();
    format!(
        "r{:04}{:02}{:02}_{:02}{:02}{:02}_{}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
        hex.get(..6).unwrap_or_default()
    )
}

/// Koşucu iş parçacığı nasıl biterse bitsin (panik dahil) etkin koşu rezervasyonu bırakılır.
struct Release<'a>(&'a OrchState, &'a str);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.release(self.1);
    }
}

struct Inner {
    env: CopsdOrchEnv,
    v1: CopsdV1Env,
    state: Arc<OrchState>,
    paths: cops_providers::Paths,
    svc: Arc<cops_session_svc::SessionSvc>,
    state_dir: StateDir,
}

type Host<'a> = RealOrchHost<'a, TmuxPane>;

impl Inner {
    fn store(&self) -> OrchStore<'_> {
        OrchStore {
            docs: &self.svc.docs,
            dir: &self.state_dir,
        }
    }

    /// `RealOrchHost`u (ödünç alan yapılarla) kurup `f`e verir.
    fn with_host<R>(&self, f: impl FnOnce(&Host<'_>) -> R) -> R {
        let settings = Settings::from_json(
            &std::fs::read_to_string(self.paths.settings_json()).unwrap_or_default(),
        );
        let probe = self.svc.rt.probe();
        let clock = || self.svc.rt.clock();
        let pane =
            TmuxPane::new(self.svc.tmux.clone()).with_diag(Arc::new(self.svc.rt.diag.clone()));
        f(&RealOrchHost {
            env: &self.env,
            v1: &self.v1,
            pane: &pane,
            settings: &settings,
            paths: &self.paths,
            probe: &probe,
            clock: &clock,
        })
    }

    fn run(&self, plan: &Plan) {
        let _release = Release(&self.state, &plan.run_id);
        let spec = RunSpec {
            run_id: &plan.run_id,
            workers: &plan.workers,
            controller: plan.controller.as_ref(),
            decider: plan.decider.as_ref(),
            task: &plan.task,
            verdict_hint: &plan.verdict_hint,
            worker_timeout: plan.worker_timeout,
            cancel: &plan.cancel,
        };
        recover::with_cancel_watch(
            &self.store(),
            &plan.run_id,
            &plan.cancel,
            recover::CANCEL_POLL,
            || self.with_host(|h| run_thread(h, &self.state, &self.store(), &spec)),
        );
    }
}

fn internal_error() -> Reply {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str("internal error".into()));
    Reply {
        body: Json::Object(m),
        status: 500,
    }
}

/// Katılımcı nesne değilse Python `AttributeError` -> `do_POST` 400 `bad request body` (çekirdek "istisna"yı 500 sayar).
fn as_do_post(data: &Json, out: Out) -> Out {
    let non_object = matches!(data.get("participants"),
        Some(Json::Array(a)) if a.iter().any(|p| !matches!(p, Json::Object(_))));
    if out.reply.status != 500 || !non_object {
        return out;
    }
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str("bad request body".into()));
    Out {
        reply: Reply {
            body: Json::Object(m),
            status: 400,
        },
        notify: false,
    }
}

fn start(inner: &Arc<Inner>, data: &Json) -> Out {
    let (out, plan, scan_error) = inner.with_host(|h| {
        let load = || h.eligible_index();
        let index = LazyIndex {
            load: &load,
            index: OnceCell::new(),
            error: RefCell::new(None),
        };
        let (out, plan) = http_start(
            &inner.state,
            &inner.store(),
            &index,
            data,
            &new_run_id,
            inner.env.wall(),
        );
        (out, plan, index.error.into_inner())
    });
    if let Some(e) = scan_error {
        inner
            .env
            .diag("orch_index_failed", vec![("error", Json::Str(e))]);
        // Boş dizinle preflight geçemez: plan yoktur, rezervasyon alınmamıştır.
        return Out {
            reply: internal_error(),
            notify: false,
        };
    }
    if let Some(plan) = plan {
        let run_id = plan.run_id.clone();
        // İşaretsiz koşu yalnız restart sonrası kapatılamaz: koşu yine de başlar.
        if let Err(e) = recover::mark_owned(&inner.store(), &run_id) {
            inner
                .env
                .diag("orch_owner_mark_failed", vec![("error", Json::Str(e))]);
        }
        let worker = inner.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("orch-{run_id}"))
            .spawn(move || worker.run(&plan));
        if let Err(e) = spawned {
            inner.state.release(&run_id);
            inner.env.diag(
                "orch_thread_failed",
                vec![("error", Json::Str(e.to_string()))],
            );
            return Out {
                reply: internal_error(),
                notify: false,
            };
        }
    }
    out
}

/// Python `do_POST`: aşırı büyük gövde 400 (vekile bırakılsa 413 olurdu).
pub(crate) fn too_large() -> RouteResponse {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert(
        "error".into(),
        Json::Str("geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body".into()),
    );
    let mut r = cops_ep_state::json_response(&Json::Object(m));
    r.status = 400;
    r
}

fn signed_forward(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

fn respond(inner: &Inner, out: Out) -> RouteResponse {
    // Python `_json_notify`: yalnız `ok` yanıtta bildirim.
    if out.notify && matches!(out.reply.body.get("ok"), Some(Json::Bool(true))) {
        inner.env.wake.wake();
    }
    let mut r = cops_ep_state::json_response(&out.reply.body);
    r.status = out.reply.status;
    r
}

struct OrchHook {
    inner: Arc<Inner>,
}

impl RouteHook for OrchHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        if signed_forward(view) {
            return None;
        }
        match (view.method.as_str(), view.path.as_str()) {
            ("GET", RUNS_PATH | RUN_PATH) => Some(0),
            ("POST", START_PATH | CANCEL_PATH | DRAFT_PATH | RESULT_PATH) => Some(BODY_LIMIT),
            _ => None,
        }
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass*: çağrılmaz
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let inner = self.inner.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let out = match view.path.as_str() {
                    RUNS_PATH => http_runs(&inner.store()),
                    RUN_PATH => {
                        let id = cops_auth::query_param(&view.raw_query, "id").unwrap_or_default();
                        http_run(&inner.store(), strip(&id))
                    }
                    _ => return None,
                };
                Some(respond(&inner, out))
            })
            .await
            .ok()
            .flatten()
        })
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let inner = self.inner.clone();
        Box::pin(async move {
            let body = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) => return Some(too_large()),
                Err(BodyError::Read) => return None,
            };
            let path = req.view.path;
            tokio::task::spawn_blocking(move || {
                let text = std::str::from_utf8(&body).ok()?;
                let data = Json::parse(if text.is_empty() { "{}" } else { text }).ok()?;
                if !matches!(data, Json::Object(_)) {
                    return None;
                }
                let out = match path.as_str() {
                    START_PATH => as_do_post(&data, start(&inner, &data)),
                    CANCEL_PATH | RESULT_PATH
                        if recover::runs_in_python(
                            &inner.store(),
                            &inner.state,
                            &str_or_empty(data.get("run_id")),
                        ) =>
                    {
                        return None
                    }
                    CANCEL_PATH => http_cancel(&inner.state, &data),
                    DRAFT_PATH => http_draft(&inner.store(), &data),
                    RESULT_PATH => http_result(&inner.state, &data),
                    _ => return None,
                };
                Some(respond(&inner, out))
            })
            .await
            // panik: istek Python'a YENİDEN oynatılmaz (`start` ikinci bir koşu açabilirdi)
            .unwrap_or_else(|_| Some(RouteResponse::error(500, "internal error")))
        })
    }
}

/// Etkin mi (dosya var).
pub fn enabled(state_dir: &Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

/// Ön koşullar tek yerde: rota kaydı ve status katmanı AYNI cevabı görür. `Ok(None)` = kapalı (dosya yok).
type Ready = (
    cops_providers::Paths,
    Arc<cops_session_svc::SessionSvc>,
    Arc<cops_ep_hosts::shadow::Shadow>,
);

fn ready(ctx: &RouteCtx) -> Result<Option<Ready>, &'static str> {
    if !enabled(&ctx.state_dir) {
        return Ok(None);
    }
    if ctx.multi_user {
        return Err("yerel uç yetki kancası takılı");
    }
    if !ctx
        .state_dir
        .join(cops_ep_status::ACTIVATION_FILE)
        .is_file()
    {
        return Err("front_status yok (`orch.active` panelde görünmezdi)");
    }
    let paths = crate::session_hook::paths_of(ctx)?;
    let svc = ctx.shared_session_svc()?;
    let shadow =
        crate::routes::shadow_of(ctx).ok_or("gölge yoklayıcı (front_poller_shadow) yok")?;
    Ok(Some((paths, svc, shadow)))
}

/// Orch Rust'ta ise status'un `orch.active` kaynağı.
pub(crate) fn active_source(ctx: &RouteCtx) -> Option<ActiveSource> {
    let (paths, svc, _) = ready(ctx).ok().flatten()?;
    Some(ActiveSource {
        state: ctx.orch_state.clone(),
        svc,
        dir: StateDir::at(&paths.claudeops_dir),
    })
}

pub(crate) struct ActiveSource {
    state: Arc<OrchState>,
    svc: Arc<cops_session_svc::SessionSvc>,
    dir: StateDir,
}

impl ActiveSource {
    /// Python status diliminde `orch_active`ı Rust koşu durumuyla ezer ([`overlay_active`]). Belge okur (engelleyici iş
    /// parçacığından çağrılır).
    pub(crate) fn apply(&self, body: Vec<u8>) -> Vec<u8> {
        let store = OrchStore {
            docs: &self.svc.docs,
            dir: &self.dir,
        };
        overlay_active(body, active_summary(&self.state, &store))
    }
}

/// Rust'ta etkin koşu yoksa Python'un değeri kalır (`force_proxy` ile orada başlatılan koşu panelde görünsün); anlaşılmayan
/// gövde aynen döner.
fn overlay_active(body: Vec<u8>, active: Json) -> Vec<u8> {
    if active == Json::Null {
        return body;
    }
    let parsed = std::str::from_utf8(&body)
        .ok()
        .and_then(|t| Json::parse(t).ok());
    let Some(Json::Object(mut m)) = parsed else {
        return body;
    };
    if m.get("orch_active").is_none() {
        return body;
    }
    m.insert("orch_active".into(), active);
    Json::Object(m).to_compact().into_bytes()
}

/// Önceki copsd sürecinde yarım kalan koşuları `failed` yapar (Python `web.run` -> `recover_at_boot`). Port ALINDIKTAN sonra ve
/// istek kabulünden önce çağrılır: başka canlı copsd'nin koşusu ezilmesin. Yalnız copsd'nin başlattığı koşulara dokunur
/// ([`recover`]) ve [`ACTIVATION_FILE`]a BAKMAZ: Python işaretli koşuyu atladığından, koşu sürerken ölüp anahtarı kapatılmış
/// copsd'nin koşusunu başka kapatan yoktur.
pub fn recover_at_boot(ctx: &RouteCtx) {
    let dir = StateDir::at(&ctx.state_dir);
    let docs = crate::session_hook::writable_docs(ctx);
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    if !recover::any_owned(&store) {
        return;
    }
    // Oturum çekirdeği yalnız yazacak olay varsa kurulur (hiçbir Rust ucu açık olmayabilir; `--dist` yoksa günlük stderr).
    let diag = |event: &str, key: &str, value: &str| match ctx.shared_session_svc() {
        Ok(svc) => {
            svc.rt
                .diag
                .log(event, &[(key, serde_json::Value::from(value))]);
        }
        Err(_) => eprintln!("copsd: {event}: {value}"),
    };
    let done = recover::recover_at_boot(
        &store,
        &ctx.orch_state,
        cops_state::now(),
        &|id| recover::is_owned(&store, id),
        &|id| diag("orch_run_interrupted", "run_id", id),
    );
    if let Err(e) = done {
        diag("orch_recover_failed", "error", &e);
    }
}

/// Rotaları kaydeder; ön koşul eksikse hiçbir şey kaydetmez (neden stderr'e).
pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    let (paths, svc, shadow) = match ready(ctx) {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(why) => {
            eprintln!("copsd: /api/orch Python'da: {why}");
            return;
        }
    };
    let Ok(rt) = Handle::try_current() else {
        eprintln!("copsd: /api/orch Python'da: tokio çalışma zamanı yok");
        return;
    };
    let scan = cops_procscan::Config::for_dirs(Path::new(&paths.home), &ctx.state_dir);
    let inner = Arc::new(Inner {
        env: CopsdOrchEnv {
            fed: shadow.shared_federation(),
            rt,
            wake: ctx.wake.clone(),
            svc: svc.clone(),
        },
        v1: CopsdV1Env {
            scan,
            docs: ctx.state.clone(),
            tmux: ctx.tmux.clone(),
            svc: svc.clone(),
        },
        state: ctx.orch_state.clone(),
        state_dir: StateDir::at(&paths.claudeops_dir),
        paths,
        svc,
    });
    let hook: Arc<dyn RouteHook> = Arc::new(OrchHook { inner });
    for path in [RUNS_PATH, RUN_PATH] {
        table.get(path, hook.clone());
    }
    for path in [START_PATH, CANCEL_PATH, DRAFT_PATH, RESULT_PATH] {
        table.post(path, hook.clone());
    }
    eprintln!("copsd: /api/orch/* (C6c dilim 6) Rust'ta");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_keeps_the_python_run_when_rust_has_none() {
        let slice = br#"{"ok": true, "orch_active": {"id": "py"}}"#.to_vec();
        assert_eq!(overlay_active(slice.clone(), Json::Null), slice);
        let ours = Json::parse(r#"{"id": "rs"}"#).unwrap();
        let got = String::from_utf8(overlay_active(slice, ours.clone())).unwrap();
        let got = Json::parse(&got).unwrap();
        assert_eq!(got.get("orch_active"), Some(&ours));
        for odd in ["[1]", "bozuk", r#"{"ok": true}"#] {
            let body = odd.as_bytes().to_vec();
            assert_eq!(overlay_active(body.clone(), ours.clone()), body, "{odd}");
        }
    }
}
