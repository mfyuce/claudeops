//! B15: `POST /api/stop` `ho:true` ("devir + kapat" arka plan işi) ve `GET /api/stop/status` KANCA GÖVDESİ. Python `web.py`
//! `_do_post_inner` (`path == "/api/stop" and data.get("ho") is True`: `ho_force_conflict` 400, `_host_from_body`, `_ho_stop_begin`)
//! ve `do_GET` `/api/stop/status` (`_host_from_qs`, `_ho_stop_status`; yerel-only, host-routed DEĞİL).
//!
//! İş mantığı BURADA değil: iş tablosu/yürütücü `cops_ep_session::ho_stop::HoStopJobs` (rsprov, `docs/rs-ep-session.md` §16), motorun
//! kayıtlı-proje yolu `cops_steward_engine::directive_in::human_stop_with_ho` (rsstew). Bu crate (1) istek gövdesini/sorgusunu Python gibi
//! ayrıştırır, (2) [`HoStopHook`] ile işi başlatır/durumu okur, (3) [`compose::ComposedHoStopIo`] ile `HoStopIo` portunu o iki tarafın gerçek
//! işlevlerinden kurar. Rota satırı, etkinleştirme dosyasını okumak ve gerçek bağlayıcılar (`SessionBinder`, `EngineBinder`, ...) copsd-ent'te.
//!
//! Kural (CLAUDE.md "Route'lar" + rs/* kalıbı): Rust yalnız BAŞARI yolunu cevaplar; ön koşul yan etkiden ÖNCE denetlenir, sağlanmazsa `None`
//! döner ve çağıran isteği Python'a bırakır. Yan etki = iş tablosuna kayıt + arka plan iş parçacığı (`HoStopJobs::begin`).
pub mod compose;
pub mod real;

use cops_ep_session::ho_stop::{HoSpawn, HoStopIo, HoStopJob, HoStopJobs, HoStopReq};
use cops_state::{pycompat, Json, Map};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Etkinleştirme dosyası (durum dizininde; VARSAYILAN YOK = KAPALI). Kaydı/okuması copsd-ent'te.
pub const ACTIVATION_FILE: &str = "front_ho_stop_local";
/// `POST` yolu (yalnız `ho:true` gövdesi bu kancaya gelir).
pub const STOP_PATH: &str = "/api/stop";
/// `GET` yolu (yerel-only).
pub const STATUS_PATH: &str = "/api/stop/status";
/// `LOCAL_HOST_NAME`.
pub const LOCAL_HOST: &str = "local";

/// Kanca yanıtı: durum kodu + JSON gövde (Python `_json(obj, status=)`).
#[derive(Debug, Clone, PartialEq)]
pub struct HookReply {
    pub status: u16,
    pub body: Json,
}

/// Başlatma ÖNCESİ kapı (yan etki yok). `true` = isteği Python'a bırak. Bağda (copsd-ent) `session_hook::agent_related` kuralı:
/// hedef bir ucli üst oturumu/çocuk ajanıysa Python `web_agents.parent_closed` yolunu çalıştırmalı.
pub trait HoStopGate: Send + Sync {
    fn defer_to_python(&self, host: &str, name: &str, exact: bool) -> bool;
}

/// Hiçbir isteği ertelemez.
pub struct NeverDefer;

impl HoStopGate for NeverDefer {
    fn defer_to_python(&self, _host: &str, _name: &str, _exact: bool) -> bool {
        false
    }
}

/// `threading.Thread(target=_ho_stop_run, args=(...), daemon=True, name=f"ho-stop-{name}").start()` karşılığı: daemon olmayan ama
/// kimseyi beklemeyen `std::thread` (kimse `join` etmez; süreç kapanırsa yarım iş sessizce biter, kapatma HİÇ yapılmaz: Python ile aynı).
pub struct ThreadSpawn {
    jobs: Arc<HoStopJobs>,
    io: Arc<dyn HoStopIo + Send + Sync>,
    failed: Arc<AtomicBool>,
}

impl ThreadSpawn {
    pub fn new(
        jobs: Arc<HoStopJobs>,
        io: Arc<dyn HoStopIo + Send + Sync>,
        failed: Arc<AtomicBool>,
    ) -> ThreadSpawn {
        ThreadSpawn { jobs, io, failed }
    }
}

impl HoSpawn for ThreadSpawn {
    fn spawn(&self, job: &HoStopJob) {
        let (jobs, io, job) = (self.jobs.clone(), self.io.clone(), job.clone());
        let r = std::thread::Builder::new()
            .name(format!("ho-stop-{}", job.name))
            .spawn(move || jobs.run(&*io, &job));
        if r.is_err() {
            // Python `Thread.start()` RuntimeError("can't start new thread") fırlatır; kayıt `pending` kalır (aynı).
            self.failed.store(true, Ordering::SeqCst);
        }
    }
}

/// Kanca: iş tablosu + dış dünya portu + iş parçacığı portu + ön kapı.
pub struct HoStopHook {
    jobs: Arc<HoStopJobs>,
    io: Arc<dyn HoStopIo + Send + Sync>,
    spawn: Arc<dyn HoSpawn + Send + Sync>,
    gate: Arc<dyn HoStopGate>,
    spawn_failed: Arc<AtomicBool>,
}

impl HoStopHook {
    /// Gerçek kurulum: iş parçacığı [`ThreadSpawn`].
    pub fn threaded(io: Arc<dyn HoStopIo + Send + Sync>, gate: Arc<dyn HoStopGate>) -> HoStopHook {
        let jobs = Arc::new(HoStopJobs::new());
        let failed = Arc::new(AtomicBool::new(false));
        let spawn = Arc::new(ThreadSpawn::new(jobs.clone(), io.clone(), failed.clone()));
        HoStopHook {
            jobs,
            io,
            spawn,
            gate,
            spawn_failed: failed,
        }
    }

    /// Enjekte edilmiş iş parçacığı portuyla (test: kuyruğa alan sahte). `spawn_failed` = portun "başlatılamadı" bayrağı.
    pub fn with_spawn(
        jobs: Arc<HoStopJobs>,
        io: Arc<dyn HoStopIo + Send + Sync>,
        spawn: Arc<dyn HoSpawn + Send + Sync>,
        gate: Arc<dyn HoStopGate>,
        spawn_failed: Arc<AtomicBool>,
    ) -> HoStopHook {
        HoStopHook {
            jobs,
            io,
            spawn,
            gate,
            spawn_failed,
        }
    }

    /// İş tablosu (`_HO_STOP_JOBS`).
    pub fn jobs(&self) -> &HoStopJobs {
        &self.jobs
    }

    /// `POST /api/stop`, ayrıştırılmış JSON nesne gövdesi (`principal`: istek yapanın kimliği, `None` = kimliksiz).
    /// `None` = bu kanca cevaplamaz (`ho` `true` değil, ya da Python'un `str()` ile yorumladığı alan türleri, ya da ön kapı reddetti):
    /// HİÇBİR yan etki yapılmadı, istek Python'a gider.
    pub fn post_stop(&self, body: &Json, principal: Option<&str>) -> Option<HookReply> {
        if body.get("ho") != Some(&Json::Bool(true)) {
            return None;
        }
        if body.get("force") == Some(&Json::Bool(true)) {
            return Some(HookReply {
                status: 400,
                body: obj(vec![
                    ("ok", Json::Bool(false)),
                    (
                        "error",
                        Json::from("ho:true and force:true contradict each other (handover vs. close without handover)"),
                    ),
                    ("code", Json::from("ho_force_conflict")),
                ]),
            });
        }
        let lang = if body.get("lang") == Some(&Json::from("en")) {
            "en"
        } else {
            "tr"
        };
        let host = str_field(body, "host", LOCAL_HOST)?;
        let name = str_field(body, "name", "")?;
        let exact = body.get("exact") == Some(&Json::Bool(true));
        // Ön kapı yan etkiden ÖNCE; ad boşsa `begin` hiçbir şey yapmadan `name required` döner.
        if !name.is_empty() && self.gate.defer_to_python(&host, &name, exact) {
            return None;
        }
        let out = self.jobs.begin(
            &*self.io,
            &*self.spawn,
            &HoStopReq {
                host: &host,
                name: &name,
                lang,
                exact,
                principal,
            },
        );
        if self.spawn_failed.swap(false, Ordering::SeqCst) {
            // Python: `Thread.start()` istisnası yakalanmaz (bağlantı düşer); kayıt `pending` kalır. Rust: 500, kayıt aynı.
            return Some(HookReply {
                status: 500,
                body: obj(vec![
                    ("ok", Json::Bool(false)),
                    ("error", Json::from("could not start the handover thread")),
                ]),
            });
        }
        Some(HookReply {
            status: 200,
            body: out,
        })
    }

    /// `GET /api/stop/status` (`query` = `?` sonrası ham sorgu dizesi). Yerel-only. İş yoksa `state: "none"`: rota katmanı
    /// (`copsd::ho_stop::HoStopGetHook`) bunu istemciye vermez, isteği Python'a bırakır.
    pub fn get_status(&self, query: &str) -> HookReply {
        let qs = cops_auth::parse_qs(query);
        let first = |k: &str| qs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        // `(qs.get("host") or [LOCAL_HOST_NAME])[0].strip() or LOCAL_HOST_NAME`
        let host = first("host").map_or("", cops_auth::py_strip);
        let host = if host.is_empty() { LOCAL_HOST } else { host };
        // `str((qs.get("name") or [""])[0]).strip()`
        let name = first("name").map_or("", cops_auth::py_strip);
        HookReply {
            status: 200,
            body: self.jobs.status(host, name),
        }
    }
}

/// `str(data.get(key) or default).strip() or default`. `None` = değer metin değil ama doğru (truthy): Python `str(x)` biçimi
/// bu kancada yeniden yazılmaz (istek Python'a gider).
fn str_field(body: &Json, key: &str, default: &str) -> Option<String> {
    let s = match body.get(key) {
        None => return Some(default.to_string()),
        Some(v) if !v.truthy() => return Some(default.to_string()),
        Some(Json::Str(s)) => pycompat::strip(s).to_string(),
        Some(_) => return None,
    };
    Some(if s.is_empty() { default.to_string() } else { s })
}

pub(crate) fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Json::Object(m)
}
