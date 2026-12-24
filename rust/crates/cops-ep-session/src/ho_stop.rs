//! "devir + kapat" arka plan işi (`POST /api/stop` `ho:true`, `GET /api/stop/status`): Python `web.py` `HO_STOP_*`, `_ho_stop_fail`,
//! `_remote_stop_row`, `_stop_with_handover`, `_remote_stop_with_handover`, `_HO_STOP_JOBS`, `_ho_stop_key/_begin/_run/_status`
//! (satır ~2343-2545) bire bir. Bu dilim YALNIZ kütüphane + parite: rota, etkinleştirme dosyası, gerçek `HoStopIo` yok (bağlama copsd).
//!
//! Tasarım: Python iş parçacığı (`threading.Thread`) yerine [`HoSpawn`] portu; `begin` iş tablosuna kaydı yazıp [`HoStopJob`]
//! tanımlayıcısını portuna verir, bağ o tanımlayıcıyı arka planda `HoStopJobs::run`a taşır (testte senkron kuyruk). Dış dünya (devir
//! mesajı gönderme, `human_stop_with_ho`, `_stop`, süreç/oturum çözümü, sağlayıcı olguları, uzak host vekili, saat/uyku, tanılama,
//! K5 olayı) [`HoStopIo`] portundadır; Rust'ta GERÇEĞİ YOK. Yerel bekleme döngüsü `cops_turns::wait_for_reply` (Python `turns.wait_for_reply`
//! ile adım adım aynı, kendi paritesi var); uzak bekleme (`cops-ep-orch::remote_wait`) `cops-ep-orch -> cops-ep-agents -> cops-ep-session`
//! bağımlılık döngüsü yüzünden port yöntemidir ([`HoStopIo::wait_remote`], bağda `remote_wait::wait_for_reply_remote`).
//!
//! Python istisnaları: her dış çağrı `Result<_, PyExc>` döner (`PyExc::repr()` = Python `repr(e)`); `_ho_stop_run` hepsini yakalar
//! (`ho_stop_job_error`), doğrudan çağrılarda (`stop_with_handover` vb.) `Err` yukarı çıkar (Python'da istisna çıkar).
//!
//! Bilinçli farklar (parite testi kapsar, bkz. docs/rs-ep-session.md §16): (1) yerel bekleme sırasında bir port hata verirse
//! döngü bir sonraki `cancelled()` denetiminde biter ve hata yukarı çıkar (Python istisnası anında çıkardı; arada yan etki YOK, sanal saat aynı).
//! (2) `_ho_stop_run` `authz.bind_principal`/`emit_event` ve `notify_status_changed` birer port çağrısıdır (kimlik tam bir dizge ya da yok).
use crate::{flag, obj, pyb};
use cops_providers::LiveSnapshot;
use cops_state::roster::DEFAULT_CLI;
use cops_state::{pycompat, Json, Map};
use cops_turns::{wait_for_reply, TurnIo, WaitOpts};
use std::cell::RefCell;
use std::sync::Mutex;

/// `HO_STOP_TIMEOUT_SECONDS`.
pub const HO_STOP_TIMEOUT_SECONDS: f64 = 900.0;
/// `HO_STOP_REASK_FRACTION` (2/3).
pub const HO_STOP_REASK_FRACTION: f64 = 2.0 / 3.0;
/// `HO_STOP_POLL_SECONDS`.
pub const HO_STOP_POLL_SECONDS: f64 = 2.0;
/// `HO_STOP_REPOLL_SECONDS`.
pub const HO_STOP_REPOLL_SECONDS: f64 = 15.0;
/// `_HO_STOP_KEEP_SECONDS`.
pub const HO_STOP_KEEP_SECONDS: f64 = 3600.0;
/// `require_marker`.
pub const READY_MARKER: &str = "READY FOR HANDOVER";
/// `LOCAL_HOST_NAME`.
pub const LOCAL_HOST_NAME: &str = "local";
/// K5 olay yolu (`authz.emit_event("/api/stop", ...)`).
pub const STOP_EVENT_PATH: &str = "/api/stop";

/// Python istisnası: tür adı + `str(e)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PyExc {
    pub ty: String,
    pub msg: String,
}

impl PyExc {
    pub fn new(ty: &str, msg: &str) -> PyExc {
        PyExc {
            ty: ty.into(),
            msg: msg.into(),
        }
    }
    /// `repr(e)` (tek dizge argümanlı istisna).
    pub fn repr(&self) -> String {
        format!("{}({})", self.ty, pycompat::repr_str(&self.msg))
    }
}

/// Dış çağrı sonucu.
pub type R<T> = Result<T, PyExc>;

/// `Session` alanlarının kullanılanı.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HoProc {
    pub name: String,
    pub pid: u32,
    pub cli: String,
    pub cwd: String,
    /// `Session.sid` (`None` = bilinmiyor).
    pub sid: Option<String>,
}

/// `_find_running_for_action` türü.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Exact,
    UniqueBase,
    Ambiguous,
    None,
}

/// `_ho_stop_fail` kodları.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    HandoverFailed,
    HandoverTimeout,
    HandoverUnreadable,
    AmbiguousSessions,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::HandoverFailed => "handover_failed",
            Code::HandoverTimeout => "handover_timeout",
            Code::HandoverUnreadable => "handover_unreadable",
            Code::AmbiguousSessions => "ambiguous_sessions",
        }
    }
}

/// Dış dünya (Python'da her biri tek çağrı). Gerçek uygulama copsd bağında; testte sahte (günlükleyen, sanal saatli).
pub trait HoStopIo {
    // ---- saat / günlük ----
    /// `time.monotonic()`.
    fn monotonic(&self) -> f64;
    /// `time.time()`.
    fn wall(&self) -> f64;
    /// `time.sleep(secs)`.
    fn sleep(&self, secs: f64);
    /// `diag_log(olay, **alanlar)` (değerler Python `str()` biçiminde).
    fn diag(&self, event: &str, fields: Vec<(&'static str, String)>);
    // ---- yerel ----
    /// `web_steward.human_stop_with_ho(name)`.
    fn human_stop_with_ho(&self, name: &str) -> R<Option<Json>>;
    /// `_find_running_for_action(name)`.
    fn find_running(&self, name: &str) -> R<(Kind, Vec<HoProc>)>;
    /// `get_provider(cli).has_conversation()`.
    fn has_conversation(&self, cli: &str) -> R<bool>;
    /// `is_tmux_backed(pid)`.
    fn is_tmux_backed(&self, pid: u32) -> R<bool>;
    /// `provider.last_exchange(cwd, sid)`; `None` = okunamadı.
    fn last_exchange(&self, p: &HoProc, sid: Option<&str>) -> R<Option<Json>>;
    /// `turns.reply_marker(provider, cwd, sid)`: son asistan mesajının işareti; `None` = desteklenmiyor/yok.
    fn reply_marker(&self, p: &HoProc, sid: Option<&str>) -> R<Option<String>>;
    /// `_handover(name, lang=, exact=)` (sonuç sözlüğü).
    fn handover(&self, name: &str, lang: &str, exact: bool) -> R<Json>;
    /// `provider.snapshot_for_live_sid(cwd)` (mesaj gönderilmeden ÖNCE).
    fn snapshot_for_live_sid(&self, cwd: &str, cli: &str) -> R<Option<LiveSnapshot>>;
    /// `provider.busy_status_pattern()`.
    fn busy_pattern(&self, cli: &str) -> R<Option<String>>;
    /// `provider.discover_live_sid(cwd, live_snapshot)`.
    fn discover_live_sid(&self, p: &HoProc, snapshot: &LiveSnapshot) -> R<Option<String>>;
    /// `turns.is_busy_now(name, pattern)`.
    fn busy_now(&self, name: &str, pattern: &str) -> R<bool>;
    /// `turns.wait_for_reply(s, provider, baseline, live_snapshot, timeout=, poll=, stable_polls=, require_marker=, cancel=None, baseline_marker=)`:
    /// uygulayıcı [`wait_local_via_turns`]i çağırır (bağ ve test sahtesi aynı döngüyü kullanır).
    #[allow(clippy::too_many_arguments)]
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
    ) -> R<Option<String>>;
    /// `_stop(name, lang=, exact=)` (bağda `plan_stop` + `apply_stop`).
    fn stop(&self, name: &str, lang: &str, exact: bool) -> R<Json>;
    // ---- uzak ----
    /// `web_steward._remote_running_row(host, name)`: `(durum biliniyor mu, çalışan satır)`.
    fn remote_running_row(&self, host: &str, name: &str) -> R<(bool, Option<Json>)>;
    /// `web_steward._remote_rows(host)`; `None` = host taze değil.
    fn remote_rows(&self, host: &str) -> R<Option<Vec<Json>>>;
    /// `web_orch._fetch_exchange(host, name, "", None, provider)`.
    fn fetch_exchange(&self, host: &str, name: &str, cli: &str) -> R<Option<Json>>;
    /// `web_hosts.proxy_action(path, host, body)` (`(sonuç, durum)`in sonucu).
    fn proxy_action(&self, path: &str, host: &str, body: Json) -> R<Json>;
    /// `web_orch._wait_for_reply_remote(host, name, provider, baseline, timeout=, poll=, stable_polls=, require_marker=, cancel=Event(), push_check=None)`.
    #[allow(clippy::too_many_arguments)]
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
    ) -> R<Option<String>>;
    // ---- iş (kimlik / olay / yayın) ----
    /// `authz.bind_principal(p)`.
    fn bind_principal(&self, principal: Option<&str>);
    /// `authz.emit_event(path, host, name, principal)` (K5).
    fn emit_event(&self, path: &str, host: &str, name: &str, principal: Option<&str>);
    /// `web_ws.notify_status_changed()` (hata yutulur).
    fn notify_status_changed(&self);
}

/// Arka plan iş parçacığı portu: `threading.Thread(target=_ho_stop_run, ..., daemon=True, name="ho-stop-<ad>").start()`.
pub trait HoSpawn {
    fn spawn(&self, job: &HoStopJob);
}

/// `_ho_stop_run(key, host, name, lang, exact, principal)` argümanları.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoStopJob {
    pub key: String,
    pub host: String,
    pub name: String,
    pub lang: String,
    pub exact: bool,
    pub principal: Option<String>,
}

/// `_ho_stop_begin` isteği.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoStopReq<'a> {
    pub host: &'a str,
    pub name: &'a str,
    pub lang: &'a str,
    pub exact: bool,
    pub principal: Option<&'a str>,
}

/// `_ho_stop_fail(lang, why, code)`.
pub fn ho_stop_fail(lang: &str, why: &str, code: Code) -> Json {
    let en = lang == "en";
    let msg = match (code, en) {
        (Code::HandoverFailed, false) => "Devir mesajı gönderilemedi; oturum KAPATILMADI. Devirsiz kapatmak için \"kapat\" düğmesini kullanın.",
        (Code::HandoverTimeout, false) => "Devir zamanında tamamlanmadı (READY FOR HANDOVER görünmedi); oturum KAPATILMADI. Devirsiz kapatmak için \"kapat\" düğmesini kullanın.",
        (Code::HandoverUnreadable, false) => "Oturumun son yanıtı okunamadı, devir doğrulanamaz; oturum KAPATILMADI. Devirsiz kapatmak için \"kapat\" düğmesini kullanın.",
        (Code::AmbiguousSessions, false) => "Uzak makinede aynı adlı birden çok çalışan oturum var, hedef belirsiz; oturum KAPATILMADI. Önce adaş oturumlardan birini o makinede kapatın.",
        (Code::HandoverFailed, true) => "Could not send the handover message; session NOT closed. Use the \"close\" button to close without a handover.",
        (Code::HandoverTimeout, true) => "Handover did not finish in time (no READY FOR HANDOVER); session NOT closed. Use the \"close\" button to close without a handover.",
        (Code::HandoverUnreadable, true) => "The session's last reply could not be read, so the handover cannot be verified; session NOT closed. Use the \"close\" button to close without a handover.",
        (Code::AmbiguousSessions, true) => "More than one running session has this name on the remote host, so the target is ambiguous; session NOT closed. Close one of the twins on that host first.",
    };
    let error = if why.is_empty() {
        msg.to_string()
    } else {
        format!("{msg} ({why})")
    };
    let mut pairs = vec![
        ("ok", Json::Bool(false)),
        ("error", Json::from(error)),
        ("code", Json::from(code.as_str())),
    ];
    if code != Code::AmbiguousSessions {
        // adaşta devirsiz kapatma önerilmez: hedef yine belirsiz
        pairs.push(("suggest", Json::from("force")));
    }
    obj(pairs)
}

/// `web_steward._remote_named_rows(rows, name)`: adı TAM `name` olan ÇALIŞAN satırlar.
pub fn remote_named_rows<'a>(rows: &'a [Json], name: &str) -> Vec<&'a Json> {
    rows.iter()
        .filter(|r| {
            r.get("name") == Some(&Json::from(name)) && r.get("running").is_some_and(Json::truthy)
        })
        .collect()
}

/// `_remote_stop_row`: `(hata kodu | None, satır | None)`.
pub fn remote_stop_row(
    io: &dyn HoStopIo,
    host: &str,
    name: &str,
) -> R<(Option<Code>, Option<Json>)> {
    let deadline = io.monotonic() + HO_STOP_REPOLL_SECONDS;
    loop {
        let (fresh, row) = io.remote_running_row(host, name)?;
        if fresh {
            return Ok((None, row));
        }
        if let Some(rows) = io.remote_rows(host)? {
            if remote_named_rows(&rows, name).len() > 1 {
                return Ok((Some(Code::AmbiguousSessions), None));
            }
        }
        let left = deadline - io.monotonic();
        if left <= 0.0 {
            return Ok((Some(Code::HandoverUnreadable), None));
        }
        io.sleep(HO_STOP_POLL_SECONDS.min(left));
    }
}

/// `turns.wait_for_reply` için [`TurnIo`] bağdaştırıcısı: hata ilk görüldüğünde saklanır, döngü bir sonraki `cancelled()`de çıkar.
struct LocalTurns<'a> {
    io: &'a dyn HoStopIo,
    p: &'a HoProc,
    live: Option<&'a LiveSnapshot>,
    err: RefCell<Option<PyExc>>,
}

impl LocalTurns<'_> {
    fn keep<T>(&self, r: R<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                let mut slot = self.err.borrow_mut();
                if slot.is_none() {
                    *slot = Some(e);
                }
                None
            }
        }
    }
}

impl TurnIo for LocalTurns<'_> {
    type Exchange = Json;
    fn now(&self) -> f64 {
        self.io.monotonic()
    }
    fn sleep(&self, secs: f64) {
        self.io.sleep(secs);
    }
    fn cancelled(&self) -> bool {
        self.err.borrow().is_some()
    }
    fn push_check(&self) -> Option<String> {
        None
    }
    fn discover_live_sid(&self) -> Option<String> {
        self.keep(self.io.discover_live_sid(self.p, self.live?))
            .flatten()
    }
    fn last_exchange(&self, sid: Option<&str>) -> Option<Json> {
        self.keep(self.io.last_exchange(self.p, sid)).flatten()
    }
    fn reply_marker(&self, sid: Option<&str>) -> Option<String> {
        self.keep(self.io.reply_marker(self.p, sid)).flatten()
    }
    fn busy_now(&self, pattern: &str) -> bool {
        self.keep(self.io.busy_now(&self.p.name, pattern))
            .unwrap_or(false)
    }
    fn assistant(ex: &Json) -> String {
        match ex.get("assistant") {
            Some(Json::Str(s)) => s.clone(),
            _ => String::new(),
        }
    }
    fn live_sid_discovered(&self, sid: &str) {
        self.io.diag(
            "live_sid_discovered",
            vec![("name", self.p.name.clone()), ("sid", sid.to_string())],
        );
    }
    fn live_sid_unknown(&self, shared: bool) {
        self.io.diag(
            "live_sid_unknown",
            vec![
                ("name", self.p.name.clone()),
                ("cli", self.p.cli.clone()),
                ("shared", if shared { "True" } else { "False" }.to_string()),
            ],
        );
    }
}

/// Python `turns.wait_for_reply(s, provider, baseline, live_snapshot, timeout=, poll=, stable_polls=, require_marker=, cancel=None)`.
#[allow(clippy::too_many_arguments)]
pub fn wait_local_via_turns(
    io: &dyn HoStopIo,
    p: &HoProc,
    baseline: &Json,
    live: Option<&LiveSnapshot>,
    timeout: f64,
    poll: f64,
    stable_polls: u32,
    marker: &str,
    baseline_marker: Option<&str>,
) -> R<Option<String>> {
    let pattern = io.busy_pattern(&p.cli)?;
    let turns = LocalTurns {
        io,
        p,
        live,
        err: RefCell::new(None),
    };
    let opts = WaitOpts {
        pattern,
        sid: p.sid.clone(),
        has_live_snapshot: live.is_some(),
        timeout,
        poll,
        stable_polls,
        require_marker: Some(marker.to_string()),
        baseline_marker: baseline_marker.map(String::from),
    };
    let out = wait_for_reply(&turns, baseline, &opts);
    if let Some(e) = turns.err.borrow_mut().take() {
        return Err(e);
    }
    Ok(out)
}

/// `dict(out, handover=True) if isinstance(out, dict) else out`.
fn with_handover(out: Json) -> Json {
    match out {
        Json::Object(mut m) => {
            m.insert("handover".into(), Json::Bool(true));
            Json::Object(m)
        }
        other => other,
    }
}

/// `str(res.get("error") or "")`.
fn error_text(res: &Json) -> String {
    pycompat::str_or_empty(res.get("error"))
}

/// `_stop_with_handover(name, lang, timeout, exact)`: YEREL oturum. `None` = devir uygulanamaz (çağıran düz `_stop`a düşer).
pub fn stop_with_handover(
    io: &dyn HoStopIo,
    name: &str,
    lang: &str,
    timeout: f64,
    exact: bool,
) -> R<Option<Json>> {
    let (kind, procs) = io.find_running(name)?;
    if !matches!(kind, Kind::Exact | Kind::UniqueBase) || procs.is_empty() {
        return Ok(None);
    }
    if exact && kind != Kind::Exact {
        return Ok(None); // tam ad istendi: ön ek eşleşmesi başka oturumu devrederdi
    }
    let s = &procs[0];
    if !io.has_conversation(&s.cli)? {
        return Ok(None);
    }
    if !io.is_tmux_backed(s.pid)? {
        return Ok(None);
    }
    let Some(baseline) = io.last_exchange(s, s.sid.as_deref())? else {
        return Ok(Some(ho_stop_fail(lang, "", Code::HandoverUnreadable)));
    };
    let baseline_marker = io.reply_marker(s, s.sid.as_deref())?;
    let live = if s.sid.is_none() {
        io.snapshot_for_live_sid(&s.cwd, &s.cli)?
    } else {
        None
    };
    let res = io.handover(&s.name, lang, true)?;
    if !flag(&res, "ok") {
        return Ok(Some(ho_stop_fail(
            lang,
            &error_text(&res),
            Code::HandoverFailed,
        )));
    }
    let first = timeout * HO_STOP_REASK_FRACTION;
    let mut reply = io.wait_local(
        s,
        &baseline,
        live.as_ref(),
        first,
        HO_STOP_POLL_SECONDS,
        2,
        READY_MARKER,
        baseline_marker.as_deref(),
    )?;
    if reply.is_none() {
        io.diag("ho_stop_reask", vec![("name", s.name.clone())]);
        let res2 = io.handover(&s.name, lang, true)?;
        if flag(&res2, "ok") {
            reply = io.wait_local(
                s,
                &baseline,
                live.as_ref(),
                (timeout - first).max(1.0),
                HO_STOP_POLL_SECONDS,
                2,
                READY_MARKER,
                baseline_marker.as_deref(),
            )?;
        }
    }
    if reply.is_none() {
        io.diag("ho_stop_timeout", vec![("name", s.name.clone())]);
        return Ok(Some(ho_stop_fail(lang, "", Code::HandoverTimeout)));
    }
    io.diag("ho_stop_ready", vec![("name", s.name.clone())]);
    let out = io.stop(&s.name, lang, true)?;
    Ok(Some(with_handover(out)))
}

fn handover_body(name: &str, lang: &str) -> Json {
    obj(vec![
        ("name", Json::from(name)),
        ("exact", Json::Bool(true)),
        ("lang", Json::from(lang)),
    ])
}

/// `_remote_stop_with_handover(host, name, lang, timeout)`: UZAK oturum. `None` = devir uygulanamaz.
pub fn remote_stop_with_handover(
    io: &dyn HoStopIo,
    host: &str,
    name: &str,
    lang: &str,
    timeout: f64,
) -> R<Option<Json>> {
    let d = |event: &str, extra: Vec<(&'static str, String)>| {
        let mut f = vec![("name", name.to_string()), ("host", host.to_string())];
        f.extend(extra);
        io.diag(event, f);
    };
    let (code, row) = remote_stop_row(io, host, name)?;
    if let Some(code) = code {
        d(
            "ho_stop_remote_unreadable",
            vec![("step", "status".into()), ("code", code.as_str().into())],
        );
        return Ok(Some(ho_stop_fail(lang, "", code)));
    }
    let cli = row.as_ref().map(|r| {
        let c = pycompat::str_or_empty(r.get("cli"));
        if c.is_empty() {
            DEFAULT_CLI.to_string()
        } else {
            c
        }
    });
    let cli = match cli {
        Some(c) if io.has_conversation(&c)? => c,
        other => {
            d(
                "ho_stop_remote_skip",
                vec![(
                    "reason",
                    if other.is_none() {
                        "no_running_row"
                    } else {
                        "no_conversation"
                    }
                    .into(),
                )],
            );
            return Ok(None);
        }
    };
    let Some(baseline) = io.fetch_exchange(host, name, &cli)? else {
        d(
            "ho_stop_remote_unreadable",
            vec![("step", "exchange".into())],
        );
        return Ok(Some(ho_stop_fail(lang, "", Code::HandoverUnreadable)));
    };
    let res = io.proxy_action("/api/handover", host, handover_body(name, lang))?;
    if !flag(&res, "ok") {
        d("ho_stop_send_failed", vec![("error", error_text(&res))]);
        return Ok(Some(ho_stop_fail(
            lang,
            &error_text(&res),
            Code::HandoverFailed,
        )));
    }
    d("ho_stop_sent", vec![]);
    let first = timeout * HO_STOP_REASK_FRACTION;
    let mut reply = io.wait_remote(
        host,
        name,
        &cli,
        &baseline,
        first,
        HO_STOP_POLL_SECONDS,
        2,
        READY_MARKER,
    )?;
    // Bekleme uzundur: sonradan ikinci adaş çıktıysa ya da host okunamıyorsa istek de `/api/stop` da GİTMEZ (TBD#372).
    if reply.is_none() {
        if let Some(code) = remote_stop_row(io, host, name)?.0 {
            d(
                "ho_stop_remote_unreadable",
                vec![("step", "reask".into()), ("code", code.as_str().into())],
            );
            return Ok(Some(ho_stop_fail(lang, "", code)));
        }
        d("ho_stop_reask", vec![]);
        let res2 = io.proxy_action("/api/handover", host, handover_body(name, lang))?;
        if flag(&res2, "ok") {
            reply = io.wait_remote(
                host,
                name,
                &cli,
                &baseline,
                (timeout - first).max(1.0),
                HO_STOP_POLL_SECONDS,
                2,
                READY_MARKER,
            )?;
        }
    }
    if reply.is_none() {
        d("ho_stop_timeout", vec![]);
        return Ok(Some(ho_stop_fail(lang, "", Code::HandoverTimeout)));
    }
    if let Some(code) = remote_stop_row(io, host, name)?.0 {
        d(
            "ho_stop_remote_unreadable",
            vec![("step", "stop".into()), ("code", code.as_str().into())],
        );
        return Ok(Some(ho_stop_fail(lang, "", code)));
    }
    let out = io.proxy_action(
        "/api/stop",
        host,
        obj(vec![
            ("name", Json::from(name)),
            ("lang", Json::from(lang)),
            ("force", Json::Bool(true)),
            ("exact", Json::Bool(true)),
        ]),
    )?;
    Ok(Some(with_handover(out)))
}

/// `_ho_stop_key(host, name)`.
pub fn ho_stop_key(host: &str, name: &str) -> String {
    format!("{host}:{name}")
}

/// `_ho_stop_run` gövdesi (`try` bloğu): `Err` = yakalanan istisna.
fn run_body(io: &dyn HoStopIo, job: &HoStopJob) -> R<Json> {
    let (host, name, lang) = (&job.host, &job.name, &job.lang);
    if host == LOCAL_HOST_NAME {
        // kayıtlı proje + değnekçi act: motor kendi devir/kapatma yolu (ad/proje çözer: exact'ta atlanır)
        let mut res = if job.exact {
            None
        } else {
            io.human_stop_with_ho(name)?
        };
        if res.is_none() {
            res = stop_with_handover(io, name, lang, HO_STOP_TIMEOUT_SECONDS, job.exact)?;
        }
        match res {
            Some(r) => Ok(r), // devredilecek konuşma yok / çalışmıyor ise None: düz kapat
            None => io.stop(name, lang, job.exact),
        }
    } else {
        match remote_stop_with_handover(io, host, name, lang, HO_STOP_TIMEOUT_SECONDS)? {
            Some(r) => Ok(r),
            // devirsiz düz durdurma YALNIZ tam adla: uzak unique_base başka bir oturumu devirsiz kapatmasın
            None => io.proxy_action(
                "/api/stop",
                host,
                obj(vec![
                    ("name", Json::from(name.as_str())),
                    ("lang", Json::from(lang.as_str())),
                    ("exact", Json::Bool(true)),
                ]),
            ),
        }
    }
}

/// `_HO_STOP_JOBS` + `_HO_STOP_LOCK`.
#[derive(Default)]
pub struct HoStopJobs {
    jobs: Mutex<Map>,
}

impl HoStopJobs {
    pub fn new() -> HoStopJobs {
        HoStopJobs::default()
    }

    /// Tablonun görüntüsü (`dict(_HO_STOP_JOBS)`; parite için).
    pub fn dump(&self) -> Json {
        Json::Object(self.jobs.lock().unwrap().clone())
    }

    /// `_ho_stop_begin(host, name, lang, exact, principal)`.
    pub fn begin(&self, io: &dyn HoStopIo, sp: &dyn HoSpawn, req: &HoStopReq) -> Json {
        if req.name.is_empty() {
            return obj(vec![
                ("ok", Json::Bool(false)),
                ("error", Json::from("name required")),
            ]);
        }
        let key = ho_stop_key(req.host, req.name);
        let now = io.wall();
        {
            let mut jobs = self.jobs.lock().unwrap();
            let stale: Vec<String> = jobs
                .iter()
                .filter(|(_, j)| {
                    j.get("state").and_then(Json::as_str) != Some("pending")
                        && now - finished_of(j) > HO_STOP_KEEP_SECONDS
                })
                .map(|(k, _)| k.clone())
                .collect();
            for k in stale {
                jobs.shift_remove(&k);
            }
            if jobs
                .get(&key)
                .is_some_and(|c| c.get("state").and_then(Json::as_str) == Some("pending"))
            {
                // aynı oturuma ikinci devir gitmez
                return obj(vec![
                    ("ok", Json::Bool(true)),
                    ("pending", Json::Bool(true)),
                    ("name", Json::from(req.name)),
                    ("host", Json::from(req.host)),
                    ("already", Json::Bool(true)),
                ]);
            }
            jobs.insert(
                key.clone(),
                obj(vec![
                    ("state", Json::from("pending")),
                    ("started", Json::Float(now)),
                ]),
            );
        }
        sp.spawn(&HoStopJob {
            key,
            host: req.host.into(),
            name: req.name.into(),
            lang: req.lang.into(),
            exact: req.exact,
            principal: req.principal.map(String::from),
        });
        obj(vec![
            ("ok", Json::Bool(true)),
            ("pending", Json::Bool(true)),
            ("name", Json::from(req.name)),
            ("host", Json::from(req.host)),
        ])
    }

    /// `_ho_stop_run(key, host, name, lang, exact, principal)` (arka plan gövdesi).
    pub fn run(&self, io: &dyn HoStopIo, job: &HoStopJob) {
        let principal = job.principal.as_deref();
        io.bind_principal(principal); // istek dışı iş parçacığı: giden kimlik imzası ve K5 olayı isteği yapanı taşısın
        let mut res = match run_body(io, job) {
            Ok(r) => r,
            Err(e) => {
                io.diag(
                    "ho_stop_job_error",
                    vec![
                        ("name", job.name.clone()),
                        ("host", job.host.clone()),
                        ("error", e.repr()),
                    ],
                );
                obj(vec![
                    ("ok", Json::Bool(false)),
                    ("error", Json::from(format!("{}: {}", e.ty, e.msg))),
                    ("code", Json::from("handover_failed")),
                    ("suggest", Json::from("force")),
                ])
            }
        };
        if !matches!(res, Json::Object(_)) {
            res = obj(vec![
                ("ok", Json::Bool(false)),
                ("error", Json::from("unexpected result")),
            ]);
        }
        let ok = flag(&res, "ok");
        io.diag(
            "ho_stop_done",
            vec![
                ("name", job.name.clone()),
                ("host", job.host.clone()),
                ("ok", pyb(ok)),
                ("handover", pyb(flag(&res, "handover"))),
                ("code", pycompat::str_or_empty(res.get("code"))),
            ],
        );
        {
            let mut jobs = self.jobs.lock().unwrap();
            if let Some(Json::Object(j)) = jobs.get_mut(&job.key) {
                j.insert("state".into(), Json::from(if ok { "ok" } else { "error" }));
                j.insert("result".into(), res);
                j.insert("finished".into(), Json::Float(io.wall()));
            }
        }
        if ok {
            // K5: düz /api/stop ile aynı sahiplik kapatma olayı
            io.emit_event(STOP_EVENT_PATH, &job.host, &job.name, principal);
        }
        io.bind_principal(None);
        io.notify_status_changed();
    }

    /// `_ho_stop_status(host, name)`.
    pub fn status(&self, host: &str, name: &str) -> Json {
        let job = self
            .jobs
            .lock()
            .unwrap()
            .get(&ho_stop_key(host, name))
            .cloned();
        let Some(job) = job else {
            // hiç başlamadı ya da servis yeniden başladı (iş kayboldu, kapatma yapılmadı)
            return obj(vec![
                ("ok", Json::Bool(true)),
                ("state", Json::from("none")),
            ]);
        };
        let mut pairs = vec![
            ("ok", Json::Bool(true)),
            ("state", job.get("state").cloned().unwrap_or(Json::Null)),
            ("started", job.get("started").cloned().unwrap_or(Json::Null)),
        ];
        if let Some(r) = job.get("result") {
            pairs.push(("result", r.clone()));
        }
        obj(pairs)
    }
}

/// `float(j.get("finished") or 0)`.
fn finished_of(j: &Json) -> f64 {
    match j.get("finished") {
        Some(Json::Float(f)) => *f,
        Some(Json::Int(i)) => *i as f64,
        _ => 0.0,
    }
}
