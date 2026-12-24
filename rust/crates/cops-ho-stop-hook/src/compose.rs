//! `HoStopIo` (rsprov, `cops_ep_session::ho_stop`) portunun GERÇEK bileşimi: yöntemlerin her biri ya iki tarafın gerçek işlevine ya da
//! kendi küçük portuna gider. Kuralın özü (Python `_ho_stop_run`ın çağırdıkları):
//!
//! | `HoStopIo` yöntemi | Bağ |
//! |---|---|
//! | `human_stop_with_ho` | motor `directive_in::human_stop_with_ho` ([`EngineBinder`]) |
//! | `handover` | `handover_apply::apply_handover` ([`SessionBinder`]) |
//! | `stop` | `plan_stop` + `apply_stop` ([`SessionBinder`]; süreç öldürme BURADA YOK: `Host::kill` = mevcut `kill.py` karşılığı) |
//! | `find_running`, `has_conversation`, ... (8) | [`LocalFacts`] |
//! | `remote_running_row`, `remote_rows` | [`RemoteWorld::rows`] + `ho_stop::remote_named_rows` |
//! | `fetch_exchange`, `wait_remote` | `cops_ep_orch::{host::remote_exchange, remote_wait::wait_for_reply_remote}` ([`RemoteWorld`] vekili) |
//! | `proxy_action` | [`RemoteWorld::proxy_action`] |
//! | saat, `diag`, kimlik, K5 olayı, bildirim | [`HoRuntime`] |
use cops_ep_orch::host::{
    remote_busy_now, remote_dialog_open, remote_exchange, OrchEnv, RemoteRow,
};
use cops_ep_orch::remote_wait::{wait_for_reply_remote, RemoteIo};
use cops_ep_session::handover_apply::{apply_handover, HandoverIo};
use cops_ep_session::ho_stop::{
    remote_named_rows, wait_local_via_turns, HoProc, HoStopIo, Kind, PyExc, R,
};
use cops_ep_session::{apply_stop, plan_stop, Ctx, Host};
use cops_providers::{Cli, LiveSnapshot};
use cops_state::{Json, Map};
use cops_steward_engine::directive_in::{human_stop_with_ho, DirCtx, DirPorts};
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Saat + günlük + kimlik + olay + yayın (Python: `time`, `diag_log`, `authz.bind_principal/emit_event`, `web_ws.notify_status_changed`).
/// Saat yöntemlerinin varsayılanı gerçek saattir; test sanal saatle geçersiz kılar.
pub trait HoRuntime: Send + Sync {
    /// `time.monotonic()`.
    fn monotonic(&self) -> f64 {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_secs_f64()
    }
    /// `time.time()`.
    fn wall(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
    /// `time.sleep(secs)`.
    fn sleep(&self, secs: f64) {
        if secs > 0.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
        }
    }
    /// `diag_log(olay, **alanlar)`.
    fn diag(&self, event: &str, fields: Vec<(&'static str, String)>);
    /// `authz.bind_principal(p)` (`None` = çöz).
    fn bind_principal(&self, principal: Option<&str>);
    /// `authz.emit_event(path, host, name, principal)` (K5 sahiplik kapatma olayı).
    fn emit_event(&self, path: &str, host: &str, name: &str, principal: Option<&str>);
    /// `web_ws.notify_status_changed()` (hata yutulur).
    fn notify_status_changed(&self);
}

/// Yerel oturum/sağlayıcı olguları (bağda: `cops-ep-term::resolve::find_for_action_with`, `Cli`, `Tmux::is_tmux_backed`, `Live`).
pub trait LocalFacts: Send + Sync {
    /// `_find_running_for_action(name)`.
    fn find_running(&self, name: &str) -> R<(Kind, Vec<HoProc>)>;
    /// `get_provider(cli).has_conversation()`.
    fn has_conversation(&self, cli: &str) -> R<bool>;
    /// `is_tmux_backed(pid)`.
    fn is_tmux_backed(&self, pid: u32) -> R<bool>;
    /// `provider.last_exchange(cwd, sid)`; `None` = okunamadı.
    fn last_exchange(&self, p: &HoProc, sid: Option<&str>) -> R<Option<Json>>;
    /// `turns.reply_marker(provider, cwd, sid)`.
    fn reply_marker(&self, p: &HoProc, sid: Option<&str>) -> R<Option<String>>;
    /// `provider.snapshot_for_live_sid(cwd)`.
    fn snapshot_for_live_sid(&self, cwd: &str, cli: &str) -> R<Option<LiveSnapshot>>;
    /// `provider.busy_status_pattern()`.
    fn busy_pattern(&self, cli: &str) -> R<Option<String>>;
    /// `provider.discover_live_sid(cwd, live_snapshot)`.
    fn discover_live_sid(&self, p: &HoProc, snapshot: &LiveSnapshot) -> R<Option<String>>;
    /// `turns.is_busy_now(name, pattern)`.
    fn busy_now(&self, name: &str, pattern: &str) -> R<bool>;
}

/// Tek oturum çağrısının dünyası: `Ctx` (`running` taraması dahil, çağrı başına taze) + `Host` (kilit, tarama, `kill`) + `HandoverIo`.
pub struct SessionWorld<'a> {
    pub ctx: &'a Ctx<'a>,
    pub host: &'a dyn Host,
    pub handover: &'a dyn HandoverIo,
}

/// `Ctx`/`Host`/`HandoverIo` kurucusu (bağda copsd-ent'in `session_hook` kalıbı). `lang` ctx'in hata metni dilidir; `f` tam bir kez çağrılır.
pub trait SessionBinder: Send + Sync {
    fn with_session(&self, lang: &str, f: &mut dyn FnMut(&SessionWorld<'_>));
}

/// Motor çağrısının dünyası: `DirCtx` (kimliğin kapı girdisi, `now`, uygulama dizini) + `DirPorts` (gerçek `act_stop`/`act_handover` ...).
pub trait EngineBinder: Send + Sync {
    /// `f` tam bir kez çağrılır (`default` kimlik, çağrı başına taze kapı anlık görüntüsü).
    fn with_engine(&self, f: &mut dyn FnMut(&DirCtx<'_>, &mut dyn DirPorts));
}

/// Uzak host dünyası (bağda: `cops-hosts` vekili, `RealRemoteIo` önbelleği). Giden istekler İSTEĞİ YAPANIN kimliğiyle imzalanmalı
/// (Python `proxy_action` iş parçacığına bağlı `bind_principal` kimliğini okur: `HoRuntime::bind_principal` sırası bunun içindir).
pub trait RemoteWorld: Send + Sync {
    /// `web_steward._remote_rows(host)`: host oturum satırları; host taze değilse `None` (bayat satırla karar verilmez).
    fn rows(&self, host: &str) -> Option<Vec<Json>>;
    /// `web_hosts.proxy_get(path, host, params)` -> `(gövde, durum)`.
    fn proxy_get(&self, path: &str, host: &str, params: &[(&str, &str)]) -> (Json, u16);
    /// `web_hosts.proxy_action(path, host, body)` -> `(gövde, durum)`.
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> (Json, u16);
}

/// Motor `RemoteIo::rows` çıktısını (`Doc` listesi) `RemoteWorld::rows` biçimine çevirir (bağ yardımcısı).
pub fn rows_to_json(rows: Option<Vec<serde_json::Map<String, Value>>>) -> Option<Vec<Json>> {
    rows.map(|r| {
        r.into_iter()
            .map(|d| value_to_json(&Value::Object(d)))
            .collect()
    })
}

/// `serde_json::Value` -> `cops_state::Json` (sıra korunur).
pub fn value_to_json(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// `cops_state::Json` -> `serde_json::Value`.
pub fn json_to_value(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap_or(Value::Null)
}

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Json::Object(m)
}

/// `OrchEnv` uyarlayıcısı: `ep-orch`ün `remote_exchange`/`remote_busy_now`u yalnız `proxy_get` ister.
struct Via<'a>(&'a dyn RemoteWorld);

impl OrchEnv for Via<'_> {
    fn wall(&self) -> f64 {
        0.0
    }
    fn cached_hosts(&self) -> Vec<(String, Option<Vec<RemoteRow>>)> {
        Vec::new()
    }
    fn proxy_get(&self, path: &str, host: &str, params: &[(&str, &str)]) -> (Json, u16) {
        self.0.proxy_get(path, host, params)
    }
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> (Json, u16) {
        self.0.proxy_action(path, host, body)
    }
    fn notify(&self) {}
    fn diag(&self, _event: &str, _fields: Vec<(&str, Json)>) {}
}

/// `web_orch._wait_for_reply_remote` için `RemoteIo` (saat `HoRuntime`dan).
struct WaitIo<'a> {
    rt: &'a dyn HoRuntime,
    via: &'a Via<'a>,
    host: &'a str,
    name: &'a str,
}

impl RemoteIo for WaitIo<'_> {
    fn monotonic(&self) -> f64 {
        self.rt.monotonic()
    }
    fn sleep(&self, secs: f64) {
        self.rt.sleep(secs);
    }
    fn exchange(&self) -> (Option<Json>, bool) {
        remote_exchange(self.via, self.host, self.name)
    }
    fn busy_now(&self, pattern: &str) -> bool {
        remote_busy_now(self.via, self.host, self.name, pattern)
    }
    fn dialog_open(&self) -> bool {
        remote_dialog_open(self.via, self.host, self.name)
    }
}

/// Gerçek `HoStopIo`: yukarıdaki beş portun bileşimi.
pub struct ComposedHoStopIo {
    pub runtime: Arc<dyn HoRuntime>,
    pub facts: Arc<dyn LocalFacts>,
    pub session: Arc<dyn SessionBinder>,
    pub engine: Arc<dyn EngineBinder>,
    pub remote: Arc<dyn RemoteWorld>,
}

fn no_run(what: &str) -> PyExc {
    PyExc::new("RuntimeError", &format!("{what}: binder did not run"))
}

impl HoStopIo for ComposedHoStopIo {
    fn monotonic(&self) -> f64 {
        self.runtime.monotonic()
    }
    fn wall(&self) -> f64 {
        self.runtime.wall()
    }
    fn sleep(&self, secs: f64) {
        self.runtime.sleep(secs);
    }
    fn diag(&self, event: &str, fields: Vec<(&'static str, String)>) {
        self.runtime.diag(event, fields);
    }

    fn human_stop_with_ho(&self, name: &str) -> R<Option<Json>> {
        let mut out: Option<Option<Json>> = None;
        self.engine.with_engine(&mut |c, p| {
            out = Some(human_stop_with_ho(c, p, name).map(|v| value_to_json(&v)));
        });
        out.ok_or_else(|| no_run("human_stop_with_ho"))
    }
    fn find_running(&self, name: &str) -> R<(Kind, Vec<HoProc>)> {
        self.facts.find_running(name)
    }
    fn has_conversation(&self, cli: &str) -> R<bool> {
        self.facts.has_conversation(cli)
    }
    fn is_tmux_backed(&self, pid: u32) -> R<bool> {
        self.facts.is_tmux_backed(pid)
    }
    fn last_exchange(&self, p: &HoProc, sid: Option<&str>) -> R<Option<Json>> {
        self.facts.last_exchange(p, sid)
    }
    fn reply_marker(&self, p: &HoProc, sid: Option<&str>) -> R<Option<String>> {
        self.facts.reply_marker(p, sid)
    }
    fn handover(&self, name: &str, lang: &str, exact: bool) -> R<Json> {
        // Python `_handover(name, lang=, exact=)`; `extra` boş.
        let body = obj(vec![
            ("name", Json::from(name)),
            ("exact", Json::Bool(exact)),
            ("lang", Json::from(lang)),
        ]);
        let mut out: Option<R<Json>> = None;
        self.session.with_session(lang, &mut |w| {
            out = Some(apply_handover(w.ctx, w.handover, &body, ""));
        });
        out.unwrap_or_else(|| Err(no_run("handover")))
    }
    fn snapshot_for_live_sid(&self, cwd: &str, cli: &str) -> R<Option<LiveSnapshot>> {
        self.facts.snapshot_for_live_sid(cwd, cli)
    }
    fn busy_pattern(&self, cli: &str) -> R<Option<String>> {
        self.facts.busy_pattern(cli)
    }
    fn discover_live_sid(&self, p: &HoProc, snapshot: &LiveSnapshot) -> R<Option<String>> {
        self.facts.discover_live_sid(p, snapshot)
    }
    fn busy_now(&self, name: &str, pattern: &str) -> R<bool> {
        self.facts.busy_now(name, pattern)
    }
    fn wait_local(
        &self,
        p: &HoProc,
        baseline: &Json,
        live: Option<&LiveSnapshot>,
        timeout: f64,
        poll: f64,
        stable_polls: u32,
        marker: &str,
        baseline_marker: Option<&str>,
    ) -> R<Option<String>> {
        wait_local_via_turns(
            self,
            p,
            baseline,
            live,
            timeout,
            poll,
            stable_polls,
            marker,
            baseline_marker,
        )
    }
    fn stop(&self, name: &str, lang: &str, exact: bool) -> R<Json> {
        // Python `_stop(name, lang=, exact=)` = `plan_stop` (kilit öncesi çözüm) + `apply_stop` (kilit içi yeniden çözüm + `kill.py` yolu).
        let body = obj(vec![
            ("name", Json::from(name)),
            ("exact", Json::Bool(exact)),
            ("lang", Json::from(lang)),
        ]);
        let mut out: Option<Json> = None;
        self.session.with_session(lang, &mut |w| {
            let plan = plan_stop(w.ctx, &body);
            out = Some(if plan.calls.is_empty() {
                plan.reply
            } else {
                apply_stop(w.host, lang, &plan, name, exact).reply
            });
        });
        out.ok_or_else(|| no_run("stop"))
    }

    fn remote_running_row(&self, host: &str, name: &str) -> R<(bool, Option<Json>)> {
        let Some(rows) = self.remote.rows(host) else {
            return Ok((false, None));
        };
        let hits = remote_named_rows(&rows, name);
        if hits.len() > 1 {
            return Ok((false, None));
        }
        Ok((true, hits.first().map(|r| (*r).clone())))
    }
    fn remote_rows(&self, host: &str) -> R<Option<Vec<Json>>> {
        Ok(self.remote.rows(host))
    }
    fn fetch_exchange(&self, host: &str, name: &str, _cli: &str) -> R<Option<Json>> {
        // `_fetch_exchange(host, name, "", None, provider)`: host yerel değil -> `_remote_exchange(host, name)[0]`.
        Ok(remote_exchange(&Via(&*self.remote), host, name).0)
    }
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> R<Json> {
        Ok(self.remote.proxy_action(path, host, body).0)
    }
    fn wait_remote(
        &self,
        host: &str,
        name: &str,
        cli: &str,
        baseline: &Json,
        timeout: f64,
        poll: f64,
        stable_polls: u32,
        marker: &str,
    ) -> R<Option<String>> {
        let via = Via(&*self.remote);
        let io = WaitIo {
            rt: &*self.runtime,
            via: &via,
            host,
            name,
        };
        let pattern = Cli::parse(cli).busy_status_pattern();
        // `cancel=threading.Event()` (hiç kurulmaz), `push_check=None`.
        Ok(wait_for_reply_remote(
            &io,
            pattern,
            baseline,
            timeout,
            poll,
            stable_polls,
            Some(marker),
            &AtomicBool::new(false),
        ))
    }

    fn bind_principal(&self, principal: Option<&str>) {
        self.runtime.bind_principal(principal);
    }
    fn emit_event(&self, path: &str, host: &str, name: &str, principal: Option<&str>) {
        self.runtime.emit_event(path, host, name, principal);
    }
    fn notify_status_changed(&self) {
        self.runtime.notify_status_changed();
    }
}
