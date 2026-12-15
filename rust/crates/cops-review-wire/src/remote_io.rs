//! `RemoteReviewIo` gerçek uygulaması (docs/rs-c9.md bağlama listesi 4): `cops-hosts` vekili (`HostClient::proxy_action/proxy_get`),
//! poller durum defteri (`StatusBook`) ve geri çekilme (`Breaker`) üzerine. Python karşılıkları: `web_hosts.proxy_action/proxy_get`,
//! `_remote.status` (önbellek + `last_ok_at`), `hosts_mod.get_host`, `_backing_off`, `_remote_ref`.
//!
//! Koşucu iş parçacıkları senkrondur: asenkron vekil çağrıları verilen tokio `Handle` üzerinde `block_on` ile beklenir (çalışma
//! zamanı iş parçacığından çağrılırsa `block_in_place`, çok iş parçacıklı çalışma zamanı gerekir). İstekler imzasızdır
//! (`Caller::Unbound`, değnekçi/reviewer çağrısı). Token yalnız vekilde kalır; yanıta/olaya girmez.
use crate::tickhost::wall_now;
use crate::StewardOwnership;
use cops_hosts::health::Breaker;
use cops_hosts::status::HostStatus;
use cops_hosts::{Caller, Federation, GetOpts};
use cops_review_run::remote::ops::{owner_of, RemoteOwnership};
use cops_review_run::remote::{folder_of, host_fresh, named_rows, DeniedLog, RemoteReviewIo};
use cops_state::json::{Json, Map};
use cops_steward_engine::reader::Reader;
use serde_json::Value;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Handle;

pub struct RealRemoteReviewIo {
    fed: Arc<Federation>,
    breaker: Arc<Breaker>,
    rt: Handle,
    dir: PathBuf,
    denied: DeniedLog,
    start: Instant,
}

fn to_value(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap_or(Value::Null)
}

fn to_json(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

fn secs(t: f64) -> Duration {
    Duration::from_secs_f64(if t.is_finite() && t > 0.0 { t } else { 1.0 })
}

impl RealRemoteReviewIo {
    /// `dir` = durum dizini (`CLAUDEOPS_DIR`); `rt` = vekil görevlerinin koştuğu çalışma zamanı.
    pub fn new(
        fed: Arc<Federation>,
        breaker: Arc<Breaker>,
        rt: Handle,
        dir: &Path,
    ) -> RealRemoteReviewIo {
        RealRemoteReviewIo {
            fed,
            breaker,
            rt,
            dir: dir.to_path_buf(),
            denied: DeniedLog::new(),
            start: Instant::now(),
        }
    }

    fn block<F: Future>(&self, f: F) -> F::Output {
        if Handle::try_current().is_ok() {
            tokio::task::block_in_place(|| self.rt.block_on(f))
        } else {
            self.rt.block_on(f)
        }
    }

    fn reply(&self, (v, status): (Value, u16)) -> (Json, u16) {
        (to_json(&v), status)
    }

    fn status_json(&self, host: &str) -> Option<Json> {
        let st: HostStatus = self.fed.book.cached(host)?;
        let arr = |v: &[Value]| Json::Array(v.iter().map(to_json).collect());
        let mut m = Map::new();
        m.insert("ok".into(), st.ok.into());
        if let Some(e) = &st.error {
            m.insert("error".into(), e.as_str().into());
        }
        m.insert("sessions".into(), arr(&st.sessions));
        m.insert("closed".into(), arr(&st.closed));
        m.insert("retired".into(), arr(&st.retired));
        m.insert(
            "last_ok_at".into(),
            Json::Float(self.fed.book.last_ok_at(host)),
        );
        Some(Json::Object(m))
    }
}

impl RemoteReviewIo for RealRemoteReviewIo {
    fn post(&self, host: &str, path: &str, body: Json, timeout: f64) -> (Json, u16) {
        let hosts = self.fed.source.load();
        let Value::Object(map) = to_value(&body) else {
            return (
                to_json(&serde_json::json!({"ok": false, "error": "bad request body"})),
                400,
            );
        };
        let r = self.block(self.fed.client.proxy_action(
            &hosts,
            host,
            path,
            map,
            Some(secs(timeout)),
            Caller::Unbound,
        ));
        self.reply(r)
    }

    fn get(&self, host: &str, path: &str, params: &[(&str, &str)], timeout: f64) -> (Json, u16) {
        let hosts = self.fed.source.load();
        let r = self.block(self.fed.client.proxy_get(
            &hosts,
            host,
            path,
            params,
            GetOpts {
                dedup: false,
                timeout: Some(secs(timeout)),
            },
            Caller::Unbound,
        ));
        self.reply(r)
    }

    fn status(&self, host: &str) -> Option<Json> {
        self.status_json(host)
    }

    fn host_known(&self, host: &str) -> bool {
        self.fed.source.load().iter().any(|h| h.name == host)
    }

    fn remote_actions(&self, sid: &str) -> bool {
        let r = Reader::new(&self.dir);
        r.settings()
            .and_then(|s| r.config(&s, sid))
            .is_ok_and(|c| c.remote_actions)
    }

    fn backing_off(&self, host: &str, now: f64) -> bool {
        self.breaker.backing_off(host, now)
    }

    /// `_remote_ref` ADI TAM eşleşen kol: taze önbellek, ağa gitmez; adı tam `name` olan ÇALIŞAN satır birden çoksa belirsiz
    /// (`("","")`), çalışan ya da klasörlü satır varsa `(name, klasör)`.
    // TODO(copsdev): Python'un devamı (`state.owned` izlenen oturum, proje anahtarı çözümü `_remote_key`/`_remote_project_rows`,
    // `oiso` -> `oiso20261017`) dünya çözümü gerektirir; burada yok: ad tam eşleşmezse `("","")` (kapalı yön, dışa aktarım reddedilir).
    fn remote_ref(&self, host: &str, name: &str) -> (String, String) {
        let none = (String::new(), String::new());
        let st = self.status_json(host);
        if !host_fresh(st.as_ref(), wall_now()) || self.backing_off(host, wall_now()) {
            return none;
        }
        let Some(st) = st else { return none };
        let rows = |k: &str| -> Vec<Map> {
            match st.get(k) {
                Some(Json::Array(a)) => a.iter().filter_map(|r| r.as_object().cloned()).collect(),
                _ => Vec::new(),
            }
        };
        let (sessions, closed) = (rows("sessions"), rows("closed"));
        if named_rows(&sessions, name).len() > 1 {
            return none;
        }
        let exact: Vec<&Map> = sessions
            .iter()
            .chain(closed.iter())
            .filter(|r| r.get("name").and_then(Json::as_str) == Some(name))
            .collect();
        let live = exact.iter().any(|r| {
            r.get("running").is_some_and(Json::truthy) || r.get("cwd").is_some_and(Json::truthy)
        });
        if !live {
            return none;
        }
        let cwd = folder_of(&exact);
        if cwd.is_empty() {
            none
        } else {
            (name.to_string(), cwd)
        }
    }

    fn owner_of(&self, project: &str) -> String {
        owner_of(
            &StewardOwnership::new(&self.dir) as &dyn RemoteOwnership,
            project,
        )
    }

    fn now(&self) -> f64 {
        wall_now()
    }

    fn clock(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn sleep(&self, secs: f64) {
        std::thread::sleep(self::secs(secs));
    }

    fn log_event(&self, sid: &str, event: &str, fields: Vec<(String, Json)>) {
        let f: Vec<(&str, Json)> = fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        Reader::new(&self.dir).append_log(sid, event, f, wall_now());
    }

    fn denied_log(&self) -> &DeniedLog {
        &self.denied
    }
}

#[allow(dead_code)]
fn _assert_sync() {
    fn s<T: Send + Sync>() {}
    s::<RealRemoteReviewIo>();
}
