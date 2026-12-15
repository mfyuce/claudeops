//! `RemoteReviewDriver` (Python `web_steward.py` 9244-9440): uzak host'ta projeden AYRI adlı (`rvw_<proje>`) NORMAL bir ucli oturumu açar
//! (salt-okunur, taze konuşma), istemi `term/input` ile gönderir, raporu `term/chat` ile okur. Anahtar taşınmaz, aynalama yok, uzak
//! ağaca yazma yalnız dışa aktarımda (`files/write`). Proje başına TEK canlı review oturumu. Tüm G/Ç [`RemoteReviewIo`] üzerinden.
use super::{
    derived_of, err_text, files_gate, folder_of, log_remote_denied, named_rows, read_full,
    remote_before, remote_denied, remote_post, running_row, wait_closed, RemoteReviewIo,
    READY_TIMEOUT_SECONDS, REMOTE_INPUT_TIMEOUT_SECONDS, REMOTE_READY_POLL_SECONDS,
    REMOTE_READ_BUDGET_SECONDS, REMOTE_START_TIMEOUT_SECONDS, REVIEW_SESSION_PREFIX,
};
use crate::http::obj;
use cops_review_core::py;
use cops_state::json::{Json, Map};
use std::sync::{Arc, Mutex, PoisonError};

/// `driver.poll()` sonucu (`{running, busy, user, assistant}`): `running` `None` = host bayat (bilinmiyor).
#[derive(Debug, Clone, PartialEq)]
pub struct PollState {
    pub running: Option<bool>,
    /// Satırın ham `busy` değeri (`None` = satır yok). `busy is False` denetimi için [`PollState::busy_false`].
    pub busy: Json,
    pub user: String,
    pub assistant: String,
}

impl PollState {
    /// Python `st.get("busy") is False`.
    pub fn busy_false(&self) -> bool {
        matches!(self.busy, Json::Bool(false))
    }
}

/// `build(metin) -> (yeni | None, yazılan_idler)`.
pub type BuildFn<'a> = dyn FnMut(&str) -> (Option<String>, Vec<String>) + 'a;

/// Uzak projede review sürücüsü.
pub struct RemoteReviewDriver {
    io: Arc<dyn RemoteReviewIo>,
    pub project: String,
    pub host: String,
    pub session: String,
    cwd: Mutex<String>,
}

impl RemoteReviewDriver {
    pub fn new(io: Arc<dyn RemoteReviewIo>, project: &str, host: &str) -> RemoteReviewDriver {
        let full = format!("{REVIEW_SESSION_PREFIX}{project}");
        RemoteReviewDriver {
            io,
            project: project.to_string(),
            host: host.to_string(),
            session: full.chars().take(48).collect(),
            cwd: Mutex::new(String::new()),
        }
    }

    pub fn io(&self) -> &Arc<dyn RemoteReviewIo> {
        &self.io
    }

    fn owner(&self) -> String {
        self.io.owner_of(&self.project)
    }

    fn rows(&self) -> Option<Vec<Map>> {
        self.io.cached_rows(&self.host)
    }

    /// `_project_cwd_remote(rows)`: tam adlı satırlar, yoksa projenin kendi oturumları (blueprint ya da `derived_of`).
    fn project_cwd_remote(&self, rows: &[Map]) -> String {
        let exact: Vec<&Map> = rows
            .iter()
            .filter(|r| py::is_str(r.get("name"), &self.project))
            .collect();
        if exact.iter().any(|r| {
            r.get("running").is_some_and(Json::truthy) || r.get("cwd").is_some_and(Json::truthy)
        }) {
            return folder_of(&exact);
        }
        let own: Vec<&Map> = rows
            .iter()
            .filter(|r| {
                py::is_str(r.get("blueprint"), &self.project)
                    || derived_of(&py::str_or_empty(r.get("name")), &self.project)
            })
            .collect();
        folder_of(&own)
    }

    /// `_ambiguous(rows)`: aynı adlı iki çalışan satır varsa red metni, yoksa "".
    fn ambiguous(&self, rows: Option<&[Map]>) -> String {
        let owned;
        let rows: &[Map] = match rows {
            Some(r) => r,
            None => {
                owned = self.rows();
                owned.as_deref().unwrap_or(&[])
            }
        };
        let n = named_rows(rows, &self.session).len();
        if n > 1 {
            format!(
                "ambiguous_sessions: {n} running sessions named {} on {}",
                py::repr(&Json::from(self.session.as_str())),
                self.host
            )
        } else {
            String::new()
        }
    }

    /// `ready()`: kapılar + host tazeliği + uzak klasör.
    pub fn ready(&self) -> (bool, String) {
        if let Some(d) = remote_denied(
            &*self.io,
            &self.project,
            "review",
            "review",
            &self.owner(),
            &self.host,
            &self.host,
        ) {
            let msg = ["error", "code"]
                .iter()
                .find(|k| d.get(k).is_some_and(Json::truthy))
                .map_or_else(|| "denied".to_string(), |k| py::str_or_empty(d.get(k)));
            return (false, msg);
        }
        let Some(rows) = self.rows() else {
            return (false, format!("host {} is stale", self.host));
        };
        let cwd = self.project_cwd_remote(&rows);
        *self.cwd.lock().unwrap_or_else(PoisonError::into_inner) = cwd.clone();
        if cwd.is_empty() {
            return (
                false,
                format!("remote folder of {} unknown on {}", self.project, self.host),
            );
        }
        (true, String::new())
    }

    /// `cwd()`: `Err(ileti)` = Python `RuntimeError(ileti)`.
    pub fn cwd(&self) -> Result<String, String> {
        let cur = self
            .cwd
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if !cur.is_empty() {
            return Ok(cur);
        }
        let (ok, msg) = self.ready();
        if !ok {
            return Err(msg);
        }
        Ok(self
            .cwd
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn wait_closed(&self) -> bool {
        wait_closed(&*self.io, &self.host, &self.session, READY_TIMEOUT_SECONDS)
    }

    fn fail(msg: String) -> Json {
        obj(vec![("ok", false.into()), ("error", msg.into())])
    }

    /// `start(model, effort)`: oturumu açar (taze konuşma, salt-okunur); artık oturumu önce kapatır.
    pub fn start(&self, model: &str, effort: &str) -> Json {
        let (ok, msg) = self.ready();
        if !ok {
            return Self::fail(msg);
        }
        let rows = self.rows().unwrap_or_default();
        let why = self.ambiguous(Some(&rows));
        if !why.is_empty() {
            return Self::fail(why);
        }
        let running = rows.iter().any(|r| {
            py::is_str(r.get("name"), &self.session) && r.get("running").is_some_and(Json::truthy)
        });
        if running {
            // tek canlı review oturumu: artığı kapat
            self.stop();
            if !self.wait_closed() {
                return Self::fail("previous review session did not close".into());
            }
        }
        let cwd = self
            .cwd
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if !rows
            .iter()
            .any(|r| py::is_str(r.get("name"), &self.session))
        {
            let reg = remote_post(
                &*self.io,
                &self.host,
                "/api/register",
                obj(vec![
                    ("name", self.session.as_str().into()),
                    ("cwd", cwd.as_str().into()),
                    ("model", model.into()),
                    ("cli", "ucli".into()),
                ]),
                REMOTE_START_TIMEOUT_SECONDS,
            );
            let e = py::str_or_empty(reg.get("error"));
            if !reg.get("ok").is_some_and(Json::truthy)
                && !e.contains("already")
                && !e.contains("in_use")
            {
                return Self::fail(format!("register: {}", err_text(&reg, "failed")));
            }
        }
        let eff = if ["low", "medium", "high"].contains(&effort) {
            effort
        } else {
            "medium"
        };
        let res = remote_post(
            &*self.io,
            &self.host,
            "/api/start",
            obj(vec![
                ("name", self.session.as_str().into()),
                ("model", model.into()),
                ("effort", eff.into()),
                ("fresh", true.into()),
                ("cli", "ucli".into()),
                ("permission_mode", "read-only".into()),
            ]),
            REMOTE_START_TIMEOUT_SECONDS,
        );
        if !res.get("ok").is_some_and(Json::truthy) {
            return Self::fail(format!("start: {}", err_text(&res, "failed")));
        }
        let n = ((READY_TIMEOUT_SECONDS / REMOTE_READY_POLL_SECONDS) as i64).max(1);
        for i in 0..n {
            if i > 0 {
                self.io.sleep(REMOTE_READY_POLL_SECONDS);
            }
            let (_fresh, r) = running_row(&*self.io, &self.host, &self.session);
            if r.is_some_and(|r| matches!(r.get("busy"), Some(Json::Bool(false)))) {
                // ucli önceki koşunun konuşmasını diskten DEVRALIR: `/clear` bellek içi geçmişi VE oturum dosyasını siler
                let clr = remote_post(
                    &*self.io,
                    &self.host,
                    "/api/term/input",
                    obj(vec![
                        ("name", self.session.as_str().into()),
                        ("text", "/clear".into()),
                        ("exact", true.into()),
                        ("auto", true.into()),
                    ]),
                    REMOTE_INPUT_TIMEOUT_SECONDS,
                );
                if !clr.get("ok").is_some_and(Json::truthy) {
                    return Self::fail(format!("clear: {}", err_text(&clr, "failed")));
                }
                self.io.sleep(REMOTE_READY_POLL_SECONDS);
                self.io.log_event(
                    &self.owner(),
                    "review_remote_started",
                    vec![
                        ("project".into(), self.project.as_str().into()),
                        ("host".into(), self.host.as_str().into()),
                        ("session".into(), self.session.as_str().into()),
                    ],
                );
                return obj(vec![("ok", true.into())]);
            }
        }
        Self::fail("review session did not become ready".into())
    }

    /// `send(text)`: tek satıra indirilir (ucli REPL her satırı AYRI tur sayar).
    pub fn send(&self, text: &str) -> Json {
        let text = format!(
            "{} (Her bulgu başlığı cevapta AYRI bir satırda olmalı.)",
            py::collapse_ws(text)
        );
        let why = self.ambiguous(None);
        if !why.is_empty() {
            return Self::fail(why);
        }
        let res = remote_post(
            &*self.io,
            &self.host,
            "/api/term/input",
            obj(vec![
                ("name", self.session.as_str().into()),
                ("text", text.into()),
                ("exact", true.into()),
                ("auto", true.into()),
            ]),
            REMOTE_INPUT_TIMEOUT_SECONDS,
        );
        let err = if res.get("error").is_some_and(Json::truthy) {
            py::str_or_empty(res.get("error"))
        } else {
            py::str_or_empty(res.get("code"))
        };
        obj(vec![
            ("ok", Json::Bool(res.get("ok").is_some_and(Json::truthy))),
            ("error", err.into()),
        ])
    }

    /// `poll()`: `term/chat?mode=last` (sondan okuma).
    pub fn poll(&self) -> PollState {
        let (fresh_host, row) = running_row(&*self.io, &self.host, &self.session);
        let mut out = PollState {
            running: fresh_host.then_some(row.is_some()),
            busy: row
                .as_ref()
                .map_or(Json::Null, |r| r.get("busy").cloned().unwrap_or(Json::Null)),
            user: String::new(),
            assistant: String::new(),
        };
        if row.is_none() {
            return out;
        }
        let (parsed, _status) = self.io.get(
            &self.host,
            "/api/term/chat",
            &[("name", &self.session), ("mode", "last")],
            REMOTE_READ_BUDGET_SECONDS,
        );
        if parsed.get("ok").is_some_and(Json::truthy)
            && parsed.get("supported").is_some_and(Json::truthy)
        {
            out.user = py::str_or_empty(parsed.get("user"));
            out.assistant = py::str_or_empty(parsed.get("assistant"));
        }
        out
    }

    /// `read_rel(rel)`: uzak projenin göreli bir dosyasının metni (eskimiş-bulgu denetimi); `None` = okunamadı/izin yok.
    pub fn read_rel(&self, rel: &str) -> Option<String> {
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.split('/').any(|p| p == "..")
            || rel.contains('\0')
        {
            return None;
        }
        if !files_gate(&*self.io, &self.host, &self.owner()) {
            return None;
        }
        let (real, cwd) = self.io.remote_ref(&self.host, &self.project);
        if cwd.is_empty() {
            return None;
        }
        let name = if real.is_empty() {
            &self.project
        } else {
            &real
        };
        read_full(
            &*self.io,
            &self.host,
            name,
            &format!("{}/{rel}", cwd.trim_end_matches('/')),
            REMOTE_READ_BUDGET_SECONDS,
        )
    }

    /// `export_file(fname, build, notify)`: bulgu dışa aktarımı (uzak proje). `build(metin) -> (yeni | None, yazılan_idler)`.
    pub fn export_file(&self, fname: &str, build: &mut BuildFn<'_>, notify: &str) -> Json {
        if fname.contains('/') || fname.contains("..") || fname.contains('\0') || fname.is_empty() {
            return Self::fail("invalid target file".into());
        }
        let (ok, msg) = self.ready();
        if !ok {
            return Self::fail(msg);
        }
        if !files_gate(&*self.io, &self.host, &self.owner()) {
            return Self::fail(format!("remote files denied for host {}", self.host));
        }
        let (real, cwd) = self.io.remote_ref(&self.host, &self.project);
        if cwd.is_empty() {
            return Self::fail(format!(
                "remote folder of {} unknown on {}",
                self.project, self.host
            ));
        }
        let name = if real.is_empty() {
            self.project.clone()
        } else {
            real.clone()
        };
        let path = format!("{}/{fname}", cwd.trim_end_matches('/'));
        let (mut new, mut written, mut create) = (None, Vec::new(), false);
        let mut verified = false;
        for attempt in 0..2 {
            // dosya okuma ile yazma arasında değişirse TEK otomatik yeniden deneme
            let (before, c) = remote_before(&*self.io, &self.host, &name, &path, fname);
            create = c;
            let Some(before) = before else {
                return obj(vec![
                    ("ok", false.into()),
                    (
                        "error",
                        format!(
                            "{fname} missing or unreadable on {}: not created",
                            self.host
                        )
                        .into(),
                    ),
                    ("path", path.as_str().into()),
                ]);
            };
            let (n, w) = build(&before);
            new = n;
            written = w;
            if new.is_none() {
                return export_out(&path, &written, &self.host, &name);
            }
            let cur = read_full(
                &*self.io,
                &self.host,
                &name,
                &path,
                REMOTE_READ_BUDGET_SECONDS,
            );
            let expect = if create { None } else { Some(before) };
            if cur == expect {
                verified = true;
                break;
            }
            if attempt == 1 {
                return obj(vec![
                    ("ok", false.into()),
                    (
                        "error",
                        "remote_conflict: file changed while exporting".into(),
                    ),
                    ("path", path.as_str().into()),
                ]);
            }
        }
        debug_assert!(verified);
        let new = new.unwrap_or_default();
        if self.io.remote_ref(&self.host, &self.project) != (real, cwd) {
            return obj(vec![
                ("ok", false.into()),
                (
                    "error",
                    format!("target changed on {}: not written", self.host).into(),
                ),
                ("path", path.as_str().into()),
            ]);
        }
        let mut body = vec![
            ("name", Json::from(name.as_str())),
            ("path", path.as_str().into()),
            ("content", new.as_str().into()),
        ];
        if create {
            body.push(("create", true.into()));
        }
        let res = remote_post(
            &*self.io,
            &self.host,
            "/api/files/write",
            obj(body),
            REMOTE_INPUT_TIMEOUT_SECONDS,
        );
        if !res.get("ok").is_some_and(Json::truthy) {
            return obj(vec![
                ("ok", false.into()),
                (
                    "error",
                    format!("write_failed: {}", err_text(&res, "failed")).into(),
                ),
                ("path", path.as_str().into()),
            ]);
        }
        if read_full(
            &*self.io,
            &self.host,
            &name,
            &path,
            REMOTE_READ_BUDGET_SECONDS,
        )
        .as_deref()
            != Some(new.as_str())
        {
            return obj(vec![
                ("ok", false.into()),
                ("error", "write_unverified: read-back differs".into()),
                ("path", path.as_str().into()),
            ]);
        }
        let (_fresh, row) = running_row(&*self.io, &self.host, &name);
        let mut out = export_out(&path, &written, &self.host, &name);
        let mut notified = false;
        if let Some(m) = out.as_object_mut() {
            m.insert("session_open".into(), Json::Bool(row.is_some()));
        }
        if !notify.is_empty()
            && row
                .as_ref()
                .is_some_and(|r| matches!(r.get("busy"), Some(Json::Bool(false))))
        {
            let r = remote_post(
                &*self.io,
                &self.host,
                "/api/term/input",
                obj(vec![
                    ("name", name.as_str().into()),
                    ("text", py::collapse_ws(notify).into()),
                    ("exact", true.into()),
                    ("auto", true.into()),
                ]),
                REMOTE_INPUT_TIMEOUT_SECONDS,
            );
            notified = r.get("ok").is_some_and(Json::truthy);
        }
        if let Some(m) = out.as_object_mut() {
            m.insert("notified".into(), Json::Bool(notified));
        }
        out
    }

    /// `sweep()`: yetim review oturumu süpürücüsü. Kapılar kapalı / host bayat ise dokunmaz. Dönen: kapatıldı mı.
    pub fn sweep(&self) -> bool {
        if !self.ready().0 {
            return false;
        }
        let (fresh_host, row) = running_row(&*self.io, &self.host, &self.session);
        if !fresh_host || row.is_none() {
            return false;
        }
        self.stop();
        self.io.log_event(
            &self.owner(),
            "review_remote_swept",
            vec![
                ("project".into(), self.project.as_str().into()),
                ("host".into(), self.host.as_str().into()),
                ("session".into(), self.session.as_str().into()),
            ],
        );
        true
    }

    /// `stop()`: en iyi çaba; aynı adlı iki çalışan satır varsa HİÇBİR eylem gitmez.
    pub fn stop(&self) {
        if !self.ambiguous(None).is_empty() {
            log_remote_denied(
                &*self.io,
                &self.owner(),
                "engine",
                "review",
                &self.session,
                &self.host,
                "ambiguous_sessions",
                "remote_ambiguous",
            );
            return;
        }
        remote_post(
            &*self.io,
            &self.host,
            "/api/stop",
            obj(vec![
                ("name", self.session.as_str().into()),
                ("exact", true.into()),
            ]),
            REMOTE_START_TIMEOUT_SECONDS,
        );
    }
}

fn export_out(path: &str, written: &[String], host: &str, session: &str) -> Json {
    obj(vec![
        ("ok", true.into()),
        ("path", path.into()),
        (
            "written",
            Json::Array(written.iter().map(|w| Json::from(w.as_str())).collect()),
        ),
        ("host", host.into()),
        ("session", session.into()),
    ])
}
