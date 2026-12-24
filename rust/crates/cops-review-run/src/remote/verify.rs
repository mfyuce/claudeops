//! Uzak proje doğrulaması (Python `web_review.py` 3085-3230: `RemoteVerifyIO`, `_remote_project_sessions`, `_remote_verify_run`,
//! `remote_verify`): proje hangi host'taysa ORADAKİ kendi oturumunda (Sonnet alt ajan): aç -> sor -> oku -> kapat. Kararları
//! `_remote_verify_run` uygular (`process_verdicts` değil). Proje başına tek canlı doğrulama (`_SELF_VERIFY` kaydı self ile ORTAK).
use super::{derived_of, RemoteReviewIo};
use crate::http::obj;
use crate::runner::{lock, Runner};
use crate::selfverify::{runtime_repr, Finish, REMOTE_VERIFY_SESSION};
use crate::text::tail;
use cops_review_core::flow::{apply_verdicts, build_verify_message, text_hash};
use cops_review_core::parse::scan_verdicts;
use cops_review_core::py;
use cops_state::json::{Json, Map};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::thread::JoinHandle;

/// Karar gelmezse bulgular yeniden denenir (sn).
pub const REMOTE_VERIFY_TIMEOUT: f64 = 2400.0;
/// Uzak sohbetin son asistan mesajı bu aralıkla okunur (sn).
pub const REMOTE_VERIFY_POLL: f64 = 45.0;
/// Açılan oturumun `running` görünmesi için en çok bu kadar beklenir (sn).
pub const REMOTE_VERIFY_START_WAIT: f64 = 300.0;
pub const REMOTE_VERIFY_MODEL: (&str, &str) = ("claude-sonnet-5-5", "medium");

/// Uzak host G/Ç'si (`RemoteVerifyIO`). `Err(repr)` = Python istisnası (`repr(e)`).
pub trait RemoteVerifyIo: Send + Sync {
    fn sessions(&self, host: &str) -> Result<Vec<Map>, String>;
    fn start(&self, host: &str, name: &str) -> Result<Json, String>;
    fn send(&self, host: &str, name: &str, text: &str) -> Result<Json, String>;
    fn last_assistant(&self, host: &str, name: &str) -> Result<Option<String>, String>;
    fn stop(&self, host: &str, name: &str) -> Result<Json, String>;
    fn now(&self) -> f64;
    fn sleep(&self, secs: f64);
}

/// `RemoteVerifyIO`: `web_hosts.proxy_get/proxy_action` (burada [`RemoteReviewIo`]) üzerinden, Python'la aynı gövde ve zaman aşımları.
pub struct ProxyVerifyIo {
    io: Arc<dyn RemoteReviewIo>,
}

impl ProxyVerifyIo {
    pub fn new(io: Arc<dyn RemoteReviewIo>) -> ProxyVerifyIo {
        ProxyVerifyIo { io }
    }
}

/// `res if isinstance(res, dict) else {"ok": False}`.
fn dict_or_fail(res: Json) -> Json {
    if res.as_object().is_some() {
        res
    } else {
        obj(vec![("ok", false.into())])
    }
}

impl RemoteVerifyIo for ProxyVerifyIo {
    fn sessions(&self, host: &str) -> Result<Vec<Map>, String> {
        let (body, _) = self.io.get(host, "/api/status", &[], 90.0);
        Ok(match body.get("sessions") {
            Some(Json::Array(a)) => a.iter().filter_map(|r| r.as_object().cloned()).collect(),
            _ => Vec::new(),
        })
    }

    fn start(&self, host: &str, name: &str) -> Result<Json, String> {
        let (model, effort) = REMOTE_VERIFY_MODEL;
        let (res, _) = self.io.post(
            host,
            "/api/start",
            obj(vec![
                ("name", name.into()),
                ("model", model.into()),
                ("effort", effort.into()),
                ("fresh", true.into()),
            ]),
            120.0,
        );
        Ok(dict_or_fail(res))
    }

    fn send(&self, host: &str, name: &str, text: &str) -> Result<Json, String> {
        let (res, _) = self.io.post(
            host,
            "/api/term/input",
            obj(vec![
                ("name", name.into()),
                ("text", text.into()),
                ("exact", true.into()),
                ("auto", true.into()),
            ]),
            60.0,
        );
        Ok(dict_or_fail(res))
    }

    fn last_assistant(&self, host: &str, name: &str) -> Result<Option<String>, String> {
        let (body, _) = self.io.get(
            host,
            "/api/term/chat",
            &[("name", name), ("mode", "last")],
            90.0,
        );
        let supported = body.get("supported").is_none_or(Json::truthy);
        if body.get("ok").is_some_and(Json::truthy) && supported {
            return Ok(Some(py::str_or_empty(body.get("assistant"))));
        }
        Ok(None)
    }

    fn stop(&self, host: &str, name: &str) -> Result<Json, String> {
        let (res, _) = self.io.post(
            host,
            "/api/stop",
            obj(vec![("name", name.into()), ("exact", true.into())]),
            120.0,
        );
        Ok(dict_or_fail(res))
    }

    fn now(&self) -> f64 {
        self.io.now()
    }

    fn sleep(&self, secs: f64) {
        self.io.sleep(secs);
    }
}

/// `cfg.sid` + `getattr(cfg, "lang", "tr")`.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteVerifyCfg {
    pub sid: String,
    pub lang: String,
}

/// `remote_verify` dönüşü: yanıt sözlüğü (+ arka plan iş parçacığı).
pub struct RemoteVerifyOut {
    pub json: Json,
    pub handle: Option<JoinHandle<()>>,
    /// Eşzamanlı kipte uygulanan karar kimlikleri.
    pub done: Vec<String>,
}

impl Default for RemoteVerifyOut {
    fn default() -> Self {
        RemoteVerifyOut {
            json: Json::Null,
            handle: None,
            done: Vec::new(),
        }
    }
}

/// `_remote_project_sessions(rows, project, host)`: host'ta projeye çözülen çalışan oturum satırları.
pub fn remote_project_sessions(rows: &[Map], project: &str, host: &str) -> Vec<Map> {
    rows.iter()
        .filter(|r| {
            r.get("running").is_some_and(Json::truthy)
                && {
                    let h = py::str_or_empty(r.get("host"));
                    h.is_empty() || h == "local" || h == host
                }
                && derived_of(&py::str_or_empty(r.get("name")), project)
        })
        .cloned()
        .collect()
}

fn fail(code: Option<&str>, error: String) -> Json {
    let mut v = vec![("ok", Json::from(false))];
    if let Some(c) = code {
        v.push(("code", c.into()));
    }
    v.push(("error", error.into()));
    obj(v)
}

fn str_list(v: &[String]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect())
}

/// `repr(sorted(got.items()))`: `[('f1', ('f1', 'verified', 'gerekçe')), ...]`.
fn got_repr(got: &[(String, (String, String, String))]) -> String {
    let r = |s: &str| py::repr(&Json::from(s));
    let mut items: Vec<&(String, (String, String, String))> = got.iter().collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    format!(
        "[{}]",
        items
            .iter()
            .map(|(k, (a, b, c))| format!("({}, ({}, {}, {}))", r(k), r(a), r(b), r(c)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

impl Runner {
    fn rv_log(&self, event: &str, fields: Vec<(&str, Json)>) {
        self.env.settings().log_event(
            &self.store.paths.root.to_string_lossy(),
            event,
            fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        );
    }

    /// `_remote_verify_run`: uygulanan karar kimlikleri.
    fn remote_verify_run(
        &self,
        cfg: &RemoteVerifyCfg,
        project: &str,
        host: &str,
        rows: &[Map],
        io: &dyn RemoteVerifyIo,
    ) -> Vec<String> {
        let fids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.get("id").and_then(Json::as_str).map(str::to_string))
            .collect();
        let (mut name, mut opened, mut done) = (String::new(), false, Vec::<String>::new());
        let body = (|| -> Result<(), String> {
            let live = remote_project_sessions(&io.sessions(host)?, project, host);
            if live.len() > 1 {
                let names = Json::Array(
                    live.iter()
                        .map(|r| r.get("name").cloned().unwrap_or(Json::Null))
                        .collect(),
                );
                return Err(runtime_repr(&format!(
                    "ambiguous_sessions {}",
                    py::to_str(&names)
                )));
            }
            if let Some(first) = live.first() {
                name = py::str_or_empty(first.get("name"));
            } else {
                let res = io.start(host, project)?;
                if !res.get("ok").is_some_and(Json::truthy) {
                    let e = if res.get("error").is_some_and(Json::truthy) {
                        py::str_or_empty(res.get("error"))
                    } else {
                        py::to_str(&res)
                    };
                    return Err(runtime_repr(&format!("start failed: {}", tail(&e, &[]))));
                }
                name = project.to_string();
                opened = true;
                let t0 = io.now();
                while io.now() - t0 < REMOTE_VERIFY_START_WAIT {
                    io.sleep(10.0);
                    if !remote_project_sessions(&io.sessions(host)?, project, host).is_empty() {
                        break;
                    }
                }
                io.sleep(20.0); // TUI girdiye hazır olsun
            }
            let msg =
                build_verify_message(rows, &cfg.lang).map_err(|e| format!("KeyError({e})"))?;
            // gönderimden ÖNCEKİ son yanıt: aynı metin yeni karar sayılmaz
            let baseline = match io.last_assistant(host, &name)? {
                Some(t) => t,
                // yeni açılan oturumun henüz transkripti yok (`supported: false`): eski karar da yok
                None if opened => String::new(),
                None => {
                    return Err(runtime_repr("baseline unreadable: verification not sent"));
                }
            };
            let res = io.send(host, &name, &msg)?;
            if !res.get("ok").is_some_and(Json::truthy) {
                let e = if res.get("error").is_some_and(Json::truthy) {
                    py::str_or_empty(res.get("error"))
                } else {
                    py::to_str(&res)
                };
                return Err(runtime_repr(&format!("send failed: {}", tail(&e, &[]))));
            }
            self.rv_log(
                "review_remote_verify_sent",
                vec![
                    ("project", project.into()),
                    ("host", host.into()),
                    ("session", name.as_str().into()),
                    ("opened", Json::Bool(opened)),
                    ("findings", str_list(&fids)),
                ],
            );
            let mut got: Vec<(String, (String, String, String))> = Vec::new();
            let t0 = io.now();
            while io.now() - t0 < REMOTE_VERIFY_TIMEOUT
                && !fids.iter().all(|f| got.iter().any(|g| &g.0 == f))
            {
                io.sleep(REMOTE_VERIFY_POLL);
                let text = io.last_assistant(host, &name)?;
                if text.as_deref() == Some(baseline.as_str()) {
                    continue;
                }
                for v in scan_verdicts(&text.unwrap_or_default()) {
                    if fids.contains(&v.fid) {
                        let rec = (v.fid.clone(), v.verdict.clone(), v.reason.clone());
                        match got.iter_mut().find(|g| g.0 == v.fid) {
                            Some(slot) => slot.1 = rec,
                            None => got.push((v.fid.clone(), rec)),
                        }
                    }
                }
            }
            if !got.is_empty() {
                let vs: Vec<_> = got
                    .iter()
                    .map(|(_, (f, v, r))| cops_review_core::parse::Verdict {
                        fid: f.clone(),
                        verdict: v.clone(),
                        reason: r.clone(),
                    })
                    .collect();
                let hash = text_hash(&got_repr(&got));
                let _g = self.store.lock().map_err(|e| format!("{e:?}"))?;
                let mut cur = self.store.load_findings().map_err(|e| format!("{e:?}"))?;
                done = apply_verdicts(
                    &mut cur,
                    project,
                    &vs,
                    &hash,
                    &name,
                    io.now(),
                    "",
                    REMOTE_VERIFY_SESSION,
                );
                if !done.is_empty() {
                    let states: Map = done
                        .iter()
                        .map(|f| {
                            (
                                f.clone(),
                                cur.get(f)
                                    .and_then(|r| r.get("state"))
                                    .cloned()
                                    .unwrap_or(Json::Null),
                            )
                        })
                        .collect();
                    self.store
                        .save_findings(cur)
                        .map_err(|e| format!("{e:?}"))?;
                    self.rv_log(
                        "review_verdicts",
                        vec![
                            ("project", project.into()),
                            ("session", name.as_str().into()),
                            ("host", host.into()),
                            ("findings", str_list(&done)),
                            ("verdicts", Json::Object(states)),
                        ],
                    );
                }
            }
            let missing: Vec<String> = fids.iter().filter(|f| !done.contains(f)).cloned().collect();
            if !missing.is_empty() {
                self.self_verify_fail(
                    &missing,
                    "uzak oturum karar vermedi",
                    io.now(),
                    REMOTE_VERIFY_SESSION,
                );
            }
            Ok(())
        })();
        if let Err(e) = body {
            self.rv_log(
                "review_remote_verify_failed",
                vec![
                    ("project", project.into()),
                    ("host", host.into()),
                    ("error", tail(&e, &[]).into()),
                ],
            );
            self.self_verify_fail(
                &fids,
                "uzak doğrulama başarısız",
                io.now(),
                REMOTE_VERIFY_SESSION,
            );
        }
        if opened {
            // yalnız KENDİ açtığımızı kapatırız; projenin çalışan oturumu (değnekçinin/sahibin) kalır
            let waiting: Vec<String> = io
                .sessions(host)
                .map(|rows| {
                    remote_project_sessions(&rows, project, host)
                        .iter()
                        .filter(|r| r.get("waiting_for").is_some_and(Json::truthy))
                        .map(|r| py::str_or_empty(r.get("waiting_for")))
                        .collect()
                })
                .unwrap_or_default();
            if let Some(reason) = waiting.first() {
                // onay/girdi kutusunda bekliyor: kapatılmaz (sahibe bırakılır)
                self.rv_log(
                    "review_remote_verify_left_waiting",
                    vec![
                        ("project", project.into()),
                        ("host", host.into()),
                        ("session", name.as_str().into()),
                        ("reason", reason.as_str().into()),
                    ],
                );
            } else if let Err(e) = io.stop(host, &name) {
                self.rv_log(
                    "review_remote_verify_stop_failed",
                    vec![
                        ("project", project.into()),
                        ("host", host.into()),
                        ("error", tail(&e, &[]).into()),
                    ],
                );
            }
        }
        done
    }

    /// `remote_verify(cfg, project, host, rows)`: uzak (`host`lu) projenin `rows` bulgularını O HOST'taki proje oturumuna doğrulatır.
    pub fn remote_verify(
        self: &Arc<Self>,
        cfg: &RemoteVerifyCfg,
        project: &str,
        host: &str,
        rows: &[Map],
        io: Arc<dyn RemoteVerifyIo>,
        background: bool,
    ) -> RemoteVerifyOut {
        let (project, host) = (py::strip(project).to_string(), py::strip(host).to_string());
        let out = |json: Json| RemoteVerifyOut {
            json,
            ..Default::default()
        };
        if rows.is_empty() {
            return out(fail(None, "no findings to verify".into()));
        }
        if host.is_empty() {
            return out(fail(None, "remote_verify needs a host".into()));
        }
        {
            let mut g = lock(&self.sv);
            let alive = g
                .threads
                .get(&project)
                .is_some_and(|f| !f.load(std::sync::atomic::Ordering::SeqCst));
            if g.reserved.contains(&project) || alive {
                return out(fail(
                    Some("already_running"),
                    format!(
                        "a verification for {} is already running",
                        py::repr(&Json::from(project.as_str()))
                    ),
                ));
            }
            g.reserved.insert(project.clone());
        }
        let res = self.remote_verify_reserved(cfg, &project, &host, rows, io, background);
        lock(&self.sv).reserved.remove(&project);
        res
    }

    fn remote_verify_reserved(
        self: &Arc<Self>,
        cfg: &RemoteVerifyCfg,
        project: &str,
        host: &str,
        rows: &[Map],
        io: Arc<dyn RemoteVerifyIo>,
        background: bool,
    ) -> RemoteVerifyOut {
        let out = |json: Json| RemoteVerifyOut {
            json,
            ..Default::default()
        };
        let live = match io.sessions(host) {
            Ok(r) => remote_project_sessions(&r, project, host),
            Err(e) => {
                return out(fail(
                    Some("host_unreachable"),
                    format!("{host}: {}", tail(&e, &[])),
                ))
            }
        };
        if live.len() > 1 {
            return out(obj(vec![
                ("ok", false.into()),
                ("code", "ambiguous_sessions".into()),
                ("error", "ambiguous_sessions".into()),
                (
                    "sessions",
                    Json::Array(
                        live.iter()
                            .map(|r| r.get("name").cloned().unwrap_or(Json::Null))
                            .collect(),
                    ),
                ),
            ]));
        }
        if let Some(s) = live
            .first()
            .filter(|s| s.get("busy").is_some_and(Json::truthy))
        {
            return out(fail(
                Some("session_busy"),
                format!(
                    "session_busy: {} is working",
                    s.get("name").map_or_else(|| "None".to_string(), py::to_str)
                ),
            ));
        }
        let want: Vec<String> = rows
            .iter()
            .filter_map(|r| r.get("id").and_then(Json::as_str).map(str::to_string))
            .collect();
        let marked = match self
            .store
            .mark_verify_sent(&want, REMOTE_VERIFY_SESSION, "", io.now())
        {
            Ok(m) => m,
            Err(e) => return out(fail(None, format!("{e:?}"))),
        };
        if marked.is_empty() {
            return out(fail(None, "no findings in a verifiable state".into()));
        }
        let rows: Vec<Map> = rows
            .iter()
            .filter(|r| {
                r.get("id")
                    .and_then(Json::as_str)
                    .is_some_and(|i| marked.iter().any(|m| m == i))
            })
            .cloned()
            .collect();
        self.rv_log(
            "review_verify",
            vec![
                ("project", project.into()),
                ("session", REMOTE_VERIFY_SESSION.into()),
                ("host", host.into()),
                ("findings", str_list(&marked)),
                ("source", "remote".into()),
            ],
        );
        let mut res = RemoteVerifyOut::default();
        if background {
            let fin = Arc::new(AtomicBool::new(false));
            lock(&self.sv)
                .threads
                .insert(project.to_string(), fin.clone());
            let (me, cfg2, p2, h2) = (
                Arc::clone(self),
                cfg.clone(),
                project.to_string(),
                host.to_string(),
            );
            let spawned = std::thread::Builder::new()
                .name(format!("remote-verify-{project}"))
                .spawn(move || {
                    let _f = Finish(fin);
                    me.remote_verify_run(&cfg2, &p2, &h2, &rows, &*io);
                });
            match spawned {
                Ok(h) => res.handle = Some(h),
                Err(e) => {
                    lock(&self.sv).threads.remove(project);
                    return out(fail(None, e.to_string()));
                }
            }
        } else {
            res.done = self.remote_verify_run(cfg, project, host, &rows, &*io);
        }
        res.json = obj(vec![
            ("ok", true.into()),
            ("project", project.into()),
            ("host", host.into()),
            ("session", REMOTE_VERIFY_SESSION.into()),
            ("findings", str_list(&marked)),
        ]);
        res
    }
}
