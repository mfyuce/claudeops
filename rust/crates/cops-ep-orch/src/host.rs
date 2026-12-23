//! Gerçek [`OrchHost`] (`web_orch._eligible_index`, `_send_prompt`, `_fetch_exchange`, `_remote_exchange`, `_remote_busy_now`,
//! yerel/uzak bekleme): yerel tmux + transkript (`Pane`, `Live`), uzak host `web_hosts` vekili ([`OrchEnv`]). Bağ yok.

use crate::remote_wait::{wait_for_reply_remote, RemoteIo};
use crate::runner::{Index, OrchHost, Target, WaitCall};
use cops_ep_term::lite::viewport_text;
use cops_ep_v1::real_host::{blocked_reason, V1Env};
use cops_ep_v1::real_turn::PaneTurnIo;
use cops_providers::bg_work::Clock;
use cops_providers::chat::Exchange;
use cops_providers::pyjson::Py;
use cops_providers::settings::Settings;
use cops_providers::tui::{strip_ansi, Pane};
use cops_providers::{Cli, Live, LiveProbe, LiveSnapshot, Paths};
use cops_state::{Json, Map};
use cops_turns::{wait_for_reply, TurnIo, WaitOpts};
use std::sync::atomic::AtomicBool;

/// `REMOTE_FATAL_STATUSES`.
pub const REMOTE_FATAL_STATUSES: [u16; 3] = [401, 403, 404];

/// Önbellekteki uzak host satırı (`web_hosts.get_cached(host)["sessions"]`).
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteRow {
    pub name: String,
    pub tmux: bool,
    pub cli: String,
    pub cwd: String,
}

/// Uzak host dünyası + süreç olguları (gerçek vekil/saat/WS çağıranda).
pub trait OrchEnv: Sync {
    fn wall(&self) -> f64;
    /// `hosts_mod.load_hosts()` sırasıyla `(host adı, get_cached(host))`; önbellek yok/`ok` değil = `None`.
    fn cached_hosts(&self) -> Vec<(String, Option<Vec<RemoteRow>>)>;
    /// `web_hosts.proxy_get(path, host, params)` -> `(gövde, durum)`.
    fn proxy_get(&self, path: &str, host: &str, params: &[(&str, &str)]) -> (Json, u16);
    /// `web_hosts.proxy_action(path, host, body)`.
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> (Json, u16);
    fn notify(&self);
    fn diag(&self, event: &str, fields: Vec<(&str, Json)>);
}

pub struct RealOrchHost<'a, P: Pane> {
    pub env: &'a dyn OrchEnv,
    pub v1: &'a dyn V1Env,
    pub pane: &'a P,
    /// `Live` çağrı başına kurulur: `Live` içindeki `&dyn LiveProbe` `Sync` değildir, `OrchHost: Sync` ise koşucu iş
    /// parçacıklarına paylaşılır. Bu dört alan `Sync`tir.
    pub settings: &'a Settings,
    pub paths: &'a Paths,
    pub probe: &'a (dyn LiveProbe + Sync),
    /// Taze `Clock` (`time.time()` + dilim).
    pub clock: &'a (dyn Fn() -> Clock + Sync),
}

impl<P: Pane> RealOrchHost<'_, P> {
    fn live(&self) -> Live<'_> {
        Live {
            settings: self.settings,
            paths: self.paths,
            probe: self.probe,
            clock: (self.clock)(),
        }
    }
}

pub(crate) fn to_json(v: &Py) -> Json {
    match v {
        Py::Null => Json::Null,
        Py::Bool(b) => Json::Bool(*b),
        Py::Int(i) => Json::Int(*i),
        Py::BigInt(s) => Json::BigInt(s.clone()),
        Py::Float(f) => Json::Float(*f),
        Py::Str(s) => Json::Str(s.clone()),
        Py::Array(a) => Json::Array(a.iter().map(to_json).collect()),
        Py::Object(o) => {
            let mut m = Map::new();
            for (k, v) in o {
                m.insert(k.clone(), to_json(v));
            }
            Json::Object(m)
        }
    }
}

pub(crate) fn to_py(v: &Json) -> Py {
    match v {
        Json::Null => Py::Null,
        Json::Bool(b) => Py::Bool(*b),
        Json::Int(i) => Py::Int(*i),
        Json::BigInt(s) => Py::BigInt(s.clone()),
        Json::Float(f) => Py::Float(*f),
        Json::Str(s) => Py::Str(s.clone()),
        Json::Array(a) => Py::Array(a.iter().map(to_py).collect()),
        Json::Object(m) => Py::Object(m.iter().map(|(k, v)| (k.clone(), to_py(v))).collect()),
    }
}

/// `{"user","assistant"}` (yerel `last_exchange` şekli, uzak `/api/term/chat` ile birebir aynı).
pub fn exchange_json(ex: &Exchange) -> Json {
    let mut m = Map::new();
    m.insert("user".into(), to_json(&ex.user));
    m.insert("assistant".into(), to_json(&ex.assistant));
    Json::Object(m)
}

fn exchange_of(j: &Json) -> Exchange {
    let get = |k: &str| match j {
        Json::Object(m) => m.get(k).map(to_py).unwrap_or(Py::Null),
        _ => Py::Null,
    };
    Exchange {
        user: get("user"),
        assistant: get("assistant"),
    }
}

fn truthy(v: Option<&Json>) -> bool {
    match v {
        None | Some(Json::Null) | Some(Json::Bool(false)) => false,
        Some(Json::Int(0)) => false,
        Some(Json::Str(s)) => !s.is_empty(),
        Some(Json::Float(f)) => *f != 0.0,
        Some(Json::Array(a)) => !a.is_empty(),
        Some(Json::Object(m)) => m.iter().next().is_some(),
        _ => true,
    }
}

/// `_remote_exchange`: `(son çift, kalıcı hata mı)`.
pub fn remote_exchange(env: &dyn OrchEnv, host: &str, name: &str) -> (Option<Json>, bool) {
    let (res, status) = env.proxy_get("/api/term/chat", host, &[("name", name), ("mode", "last")]);
    if !truthy(res.get("ok")) || !truthy(res.get("supported")) {
        return (None, REMOTE_FATAL_STATUSES.contains(&status));
    }
    let text = |k: &str| {
        res.get(k)
            .cloned()
            .unwrap_or_else(|| Json::Str(String::new()))
    };
    let mut m = Map::new();
    m.insert("user".into(), text("user"));
    m.insert("assistant".into(), text("assistant"));
    (Some(Json::Object(m)), false)
}

/// `_remote_busy_now`: proxy başarısızsa MEŞGUL (`true`).
pub fn remote_busy_now(env: &dyn OrchEnv, host: &str, name: &str, pattern: &str) -> bool {
    let (res, _) = env.proxy_get("/api/term/output", host, &[("name", name)]);
    if !truthy(res.get("ok")) {
        return true;
    }
    let mut text = match res.get("text") {
        Some(Json::Str(s)) if !s.is_empty() => s.clone(),
        _ => String::new(),
    };
    if let Some(Json::Int(rows)) = res.get("rows") {
        if *rows >= 1 {
            text = viewport_text(&text, (*rows + 8) as u64);
        }
    }
    match cops_providers::py_re::compile(pattern, |t| t.to_string()) {
        Ok(re) => re.is_match(&strip_ansi(&text)).unwrap_or(false),
        Err(_) => false,
    }
}

/// `_remote_dialog_open`: uzak oturum izin/soru kutusunda mı. Host'a ulaşılamazsa `true` (sonraki yoklamayı bekle); ucu
/// tanımayan eski host'ta bilinmez, `false`.
pub fn remote_dialog_open(env: &dyn OrchEnv, host: &str, name: &str) -> bool {
    let (res, _) = env.proxy_get("/api/session/facts", host, &[("names", name)]);
    if !truthy(res.get("ok")) {
        return res.get("code").and_then(Json::as_str) == Some("host_unreachable");
    }
    res.get("sessions")
        .and_then(|s| s.get(name))
        .is_some_and(|f| truthy(f.get("question_open")) || truthy(f.get("waiting_for")))
}

/// `turns._dialog_open` (yerel), [`V1Env::open_dialog`] üzerinden: turda keşfedilen `sid` taramadakinin yerine geçer. Tarama
/// olmazsa `true` (sonraki yoklamayı bekle); kapanmış oturumda yalnız transkripte bakılır.
fn local_dialog_open(env: &dyn V1Env, cli: Cli, name: &str, cwd: &str, sid: Option<&str>) -> bool {
    if cli != Cli::Claude {
        return false;
    }
    let Ok(all) = env.scan() else {
        return true;
    };
    let mut s =
        all.into_iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| cops_procscan::Session {
                name: name.to_string(),
                cwd: cwd.to_string(),
                cli: cli.name().to_string(),
                ..Default::default()
            });
    s.sid = sid.map(String::from);
    !env.open_dialog(&s).is_empty()
}

struct RemoteWait<'a, P: Pane> {
    env: &'a dyn OrchEnv,
    pane: &'a P,
    host: &'a str,
    name: &'a str,
    push: &'a dyn Fn() -> Option<String>,
}

impl<P: Pane> RemoteIo for RemoteWait<'_, P> {
    fn monotonic(&self) -> f64 {
        self.pane.monotonic()
    }
    fn sleep(&self, secs: f64) {
        self.pane.sleep(secs);
    }
    fn exchange(&self) -> (Option<Json>, bool) {
        remote_exchange(self.env, self.host, self.name)
    }
    fn busy_now(&self, pattern: &str) -> bool {
        remote_busy_now(self.env, self.host, self.name, pattern)
    }
    fn dialog_open(&self) -> bool {
        remote_dialog_open(self.env, self.host, self.name)
    }
    fn push_check(&self) -> Option<String> {
        (self.push)()
    }
}

/// `PaneTurnIo` + `push_check` bağı (orch'ta itme kuyruğu `OrchState::pop_pushed`).
struct PushIo<'a, P: Pane> {
    inner: PaneTurnIo<'a, P>,
    push: &'a dyn Fn() -> Option<String>,
}

impl<P: Pane> TurnIo for PushIo<'_, P> {
    type Exchange = Exchange;
    fn now(&self) -> f64 {
        self.inner.now()
    }
    fn sleep(&self, secs: f64) {
        self.inner.sleep(secs);
    }
    fn cancelled(&self) -> bool {
        self.inner.cancelled()
    }
    fn push_check(&self) -> Option<String> {
        (self.push)()
    }
    fn discover_live_sid(&self) -> Option<String> {
        self.inner.discover_live_sid()
    }
    fn reply_marker(&self, sid: Option<&str>) -> Option<String> {
        self.inner.reply_marker(sid)
    }
    fn live_sid_discovered(&self, sid: &str) {
        self.inner.live_sid_discovered(sid);
    }
    fn live_sid_unknown(&self) {
        self.inner.live_sid_unknown();
    }
    fn remember_live_sid(&self, sid: &str) {
        self.inner.remember_live_sid(sid);
    }
    fn last_exchange(&self, sid: Option<&str>) -> Option<Exchange> {
        self.inner.last_exchange(sid)
    }
    fn busy_now(&self, pattern: &str) -> bool {
        self.inner.busy_now(pattern)
    }
    fn dialog_open(&self, sid: Option<&str>) -> bool {
        let i = &self.inner;
        i.env
            .is_some_and(|e| local_dialog_open(e, i.cli, i.name, i.cwd, sid))
    }
    fn assistant(ex: &Exchange) -> String {
        PaneTurnIo::<P>::assistant(ex)
    }
}

impl<P: Pane + Sync> OrchHost for RealOrchHost<'_, P>
where
    Self: Sync,
{
    type Snap = LiveSnapshot;

    fn wall(&self) -> f64 {
        self.env.wall()
    }
    fn monotonic(&self) -> f64 {
        self.pane.monotonic()
    }

    fn eligible_index(&self) -> Result<Index, String> {
        let mut out = Index::new();
        for s in self.v1.scan()? {
            if !self.v1.tmux_backed(s.pid) || !Cli::parse(&s.cli).has_conversation() {
                continue;
            }
            out.insert(
                ("local".to_string(), s.name.clone()),
                Target {
                    cli: s.cli.clone(),
                    cwd: s.cwd.clone(),
                    sid: s.sid.clone(),
                },
            );
        }
        for (host, rows) in self.env.cached_hosts() {
            let Some(rows) = rows else { continue };
            for r in rows {
                if r.name.is_empty() || !r.tmux {
                    continue;
                }
                out.insert(
                    (host.clone(), r.name),
                    Target {
                        cli: r.cli,
                        cwd: r.cwd,
                        sid: None,
                    },
                );
            }
        }
        Ok(out)
    }

    fn fetch_exchange(&self, host: &str, name: &str, t: &Target) -> Result<Option<Json>, String> {
        if host == "local" {
            return Ok(self
                .live()
                .last_exchange(Cli::parse(&t.cli), &t.cwd, t.sid.as_deref())
                .map(|e| exchange_json(&e)));
        }
        Ok(remote_exchange(self.env, host, name).0)
    }

    fn live_snapshot(&self, t: &Target) -> Option<Self::Snap> {
        self.live()
            .snapshot_for_live_sid(Cli::parse(&t.cli), &t.cwd, &|| self.v1.scan().ok())
    }

    fn reply_marker(&self, t: &Target) -> Option<String> {
        self.live()
            .reply_marker_text(Cli::parse(&t.cli), &t.cwd, t.sid.as_deref())
    }

    fn send_prompt(&self, host: &str, name: &str, cli: &str, prompt: &str) -> Result<bool, String> {
        if host == "local" {
            // açık diyaloğa tuş gitmesin (uzak yol `/api/term/input` `auto` ile aynı kural)
            let blocked = blocked_reason(self.v1, name);
            if !blocked.is_empty() {
                self.env.diag(
                    "send_refused_dialog",
                    vec![
                        ("name", Json::from(name)),
                        ("reason", Json::from(blocked.as_str())),
                        ("via", Json::from("orch")),
                    ],
                );
                return Ok(false);
            }
            let c = Cli::parse(cli);
            return Ok(self
                .pane
                .send_text(name, &c.prepare_input(prompt), c.input_settle_delay())
                .is_ok());
        }
        let mut body = Map::new();
        body.insert("name".into(), Json::from(name));
        body.insert("text".into(), Json::from(prompt));
        body.insert("auto".into(), Json::Bool(true));
        let (res, _) = self
            .env
            .proxy_action("/api/term/input", host, Json::Object(body));
        Ok(truthy(res.get("ok")))
    }

    fn wait_reply(
        &self,
        host: &str,
        name: &str,
        t: &Target,
        baseline: &Json,
        snap: Option<&Self::Snap>,
        call: &WaitCall,
        cancel: &AtomicBool,
        push: &dyn Fn() -> Option<String>,
    ) -> Result<Option<String>, String> {
        let cli = Cli::parse(&t.cli);
        let pattern = cli.busy_status_pattern().map(String::from);
        let marker = (!call.require_marker.is_empty()).then(|| call.require_marker.clone());
        if host != "local" {
            let io = RemoteWait {
                env: self.env,
                pane: self.pane,
                host,
                name,
                push,
            };
            return Ok(wait_for_reply_remote(
                &io,
                pattern.as_deref(),
                baseline,
                call.timeout,
                call.poll,
                call.stable_polls,
                marker.as_deref(),
                cancel,
            ));
        }
        let live = self.live();
        let mut inner = PaneTurnIo::new(self.pane, &live, cli, name, &t.cwd, snap, Some(cancel));
        inner.env = Some(self.v1);
        let io = PushIo { inner, push };
        let opts = WaitOpts {
            pattern,
            sid: t.sid.clone(),
            has_live_snapshot: snap.is_some(),
            timeout: call.timeout,
            poll: call.poll,
            stable_polls: call.stable_polls,
            require_marker: marker,
            baseline_marker: call.baseline_marker.clone(),
        };
        Ok(wait_for_reply(&io, &exchange_of(baseline), &opts))
    }

    fn notify(&self) {
        self.env.notify();
    }
    fn diag(&self, event: &str, fields: Vec<(&str, Json)>) {
        self.env.diag(event, fields);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    struct Env {
        gets: RefCell<VecDeque<(Json, u16)>>,
        calls: RefCell<Vec<String>>,
    }
    // SAFETY: testler tek iş parçacığında koşar.
    unsafe impl Sync for Env {}
    impl OrchEnv for Env {
        fn wall(&self) -> f64 {
            0.0
        }
        fn cached_hosts(&self) -> Vec<(String, Option<Vec<RemoteRow>>)> {
            vec![]
        }
        fn proxy_get(&self, path: &str, host: &str, _p: &[(&str, &str)]) -> (Json, u16) {
            self.calls.borrow_mut().push(format!("{host}{path}"));
            self.gets
                .borrow_mut()
                .pop_front()
                .unwrap_or((Json::Null, 500))
        }
        fn proxy_action(&self, _: &str, _: &str, _: Json) -> (Json, u16) {
            (Json::Null, 200)
        }
        fn notify(&self) {}
        fn diag(&self, _: &str, _: Vec<(&str, Json)>) {}
    }

    fn obj(pairs: &[(&str, Json)]) -> Json {
        let mut m = Map::new();
        for (k, v) in pairs {
            m.insert((*k).into(), v.clone());
        }
        Json::Object(m)
    }

    fn env(g: Vec<(Json, u16)>) -> Env {
        Env {
            gets: RefCell::new(g.into()),
            calls: RefCell::new(vec![]),
        }
    }

    #[test]
    fn remote_exchange_shapes_and_fatal() {
        let ok = obj(&[
            ("ok", Json::Bool(true)),
            ("supported", Json::Bool(true)),
            ("assistant", Json::from("hi")),
        ]);
        let e = env(vec![(ok, 200)]);
        let (ex, fatal) = remote_exchange(&e, "h", "n");
        assert!(!fatal);
        assert_eq!(
            ex,
            Some(obj(&[
                ("user", Json::from("")),
                ("assistant", Json::from("hi"))
            ]))
        );
        let e = env(vec![(obj(&[("ok", Json::Bool(false))]), 403)]);
        assert_eq!(remote_exchange(&e, "h", "n"), (None, true));
        let e = env(vec![(obj(&[("ok", Json::Bool(true))]), 200)]);
        assert_eq!(remote_exchange(&e, "h", "n"), (None, false));
        let e = env(vec![(Json::Null, 502)]);
        assert_eq!(remote_exchange(&e, "h", "n"), (None, false));
    }

    #[test]
    fn remote_busy_failure_is_busy_and_pattern_on_text() {
        let e = env(vec![(obj(&[("ok", Json::Bool(false))]), 502)]);
        assert!(remote_busy_now(&e, "h", "n", "x"));
        let out = obj(&[
            ("ok", Json::Bool(true)),
            ("text", Json::from("\x1b[1mesc to\x1b[0m interrupt")),
        ]);
        let e = env(vec![(out.clone(), 200)]);
        assert!(remote_busy_now(&e, "h", "n", "esc to interrupt"));
        let e = env(vec![(out, 200)]);
        assert!(!remote_busy_now(&e, "h", "n", "never"));
    }

    #[test]
    fn remote_dialog_from_facts() {
        let facts = |f: Json| {
            let sessions = obj(&[("n", f)]);
            obj(&[("ok", Json::Bool(true)), ("sessions", sessions)])
        };
        let calm = [
            ("question_open", Json::Bool(false)),
            ("waiting_for", Json::from("")),
        ];
        let unreachable = [
            ("ok", Json::Bool(false)),
            ("code", Json::from("host_unreachable")),
        ];
        let old_host = [
            ("ok", Json::Bool(false)),
            ("error", Json::from("not found")),
        ];
        for (body, want) in [
            (facts(obj(&calm)), false),
            (facts(obj(&[("question_open", Json::Bool(true))])), true),
            (
                facts(obj(&[("waiting_for", Json::from("permission prompt"))])),
                true,
            ),
            (facts(Json::Null), false),
            (obj(&[("ok", Json::Bool(true))]), false),
            (obj(&unreachable), true),
            (obj(&old_host), false),
        ] {
            let text = body.to_compact();
            let e = env(vec![(body, 200)]);
            assert_eq!(remote_dialog_open(&e, "h", "n"), want, "{text}");
            assert_eq!(*e.calls.borrow(), ["h/api/session/facts"]);
        }
    }

    /// Tarama sonucu + `open_dialog`a verilen `(pid, cwd, sid)`; yalnız `asked` sid'li oturumda diyalog açık.
    struct Dialogs {
        scan: Result<Vec<cops_procscan::Session>, String>,
        asked: std::sync::Mutex<Vec<(u32, String, Option<String>)>>,
    }
    impl V1Env for Dialogs {
        fn scan(&self) -> Result<Vec<cops_procscan::Session>, String> {
            self.scan.clone()
        }
        fn registered(&self, _: &str) -> bool {
            true
        }
        fn tmux_backed(&self, _: u32) -> bool {
            true
        }
        fn has_session(&self, _: &str) -> bool {
            true
        }
        fn open_dialog(&self, s: &cops_procscan::Session) -> String {
            let mut asked = self.asked.lock().unwrap();
            asked.push((s.pid, s.cwd.clone(), s.sid.clone()));
            if s.sid.as_deref() == Some("live") {
                "transcript".into()
            } else {
                String::new()
            }
        }
    }

    #[test]
    fn local_dialog_uses_the_live_sid() {
        let row = cops_procscan::Session {
            name: "n".into(),
            pid: 7,
            cwd: "/w".into(),
            cli: "claude".into(),
            ..Default::default()
        };
        let world = |scan| Dialogs {
            scan,
            asked: Default::default(),
        };
        let live = Some("live".to_string());
        let e = world(Ok(vec![row]));
        assert!(local_dialog_open(&e, Cli::Claude, "n", "/w", Some("live")));
        assert!(!local_dialog_open(&e, Cli::Claude, "n", "/w", Some("s")));
        assert!(!local_dialog_open(&e, Cli::Codex, "n", "/w", Some("live")));
        let asked = e.asked.lock().unwrap().clone();
        assert_eq!(
            asked,
            [
                (7, "/w".to_string(), live.clone()),
                (7, "/w".to_string(), Some("s".to_string()))
            ]
        );
        // kapanmış oturum: yalnız transkript
        let e = world(Ok(vec![]));
        assert!(local_dialog_open(&e, Cli::Claude, "n", "/w", Some("live")));
        assert_eq!(*e.asked.lock().unwrap(), [(0, "/w".to_string(), live)]);
        // tarama yok: bilinmiyor, bekle
        let e = world(Err("proc".into()));
        assert!(local_dialog_open(&e, Cli::Claude, "n", "/w", Some("s")));
    }

    #[test]
    fn exchange_roundtrip() {
        let j = obj(&[("user", Json::from("a")), ("assistant", Json::Null)]);
        assert_eq!(exchange_json(&exchange_of(&j)), j);
    }
}
