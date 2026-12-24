//! B3 (docs/rs-stew.md): [`RemoteIo`]'nun GERÇEK uygulaması [`RealRemoteIo`] (py `web_steward._RemoteIO` + `_RemoteTick` + `_HOST_HEALTH`) ve
//! `Sources::host_status()` için taze `hosts[]` satırları ([`RealRemoteIo::host_rows`]).
//!
//! Dış dünya `cops-hosts` üzerinden: durum önbelleği `Federation::book` (poller/push sahibi `Federation`dır; stewardd kendi örneğini başlatabilir,
//! copsd kendininkini verir), okuma/eylem vekili `Federation::client` (`HostClient::proxy_get/proxy_action`), yoklama `Federation::probe_host`,
//! devre kesici `cops_hosts::health::Breaker` (py `_HOST_HEALTH`; süreç geneli, kimlikler arası ORTAK). Loopback'e kimlik bilgisi (host token'ı)
//! giden her bağlantı `cops_hosts::net::Connector` -> `cops_proxy::upstream_guard::Guard::connect` üzerinden kurulur: portu başka hesap
//! dinliyorsa tek bayt gitmez (burada AYRI bir bağlantı kurucu YOK).
//!
//! Eşzamanlı motor <-> async istemci: her çağrı verilen tokio [`Handle`] ile `block_on` edilir. Tokio çalışma zamanı İÇİNDEN çağrılırsa
//! (copsd) `block_in_place` kullanılır (çok iş parçacıklı çalışma zamanı ister); `spawn_blocking`/ayrı iş parçacığından çağrı en güvenlisidir.
//!
//! Python ile farklar (bilinçli): (1) taşıma hatası METNİ (`<host> unreachable: <ayrıntı>`) önekine kadar aynıdır, ayrıntı Rust/hyper iletisidir;
//! (2) Python `_remote_post`un `diag_log("remote_transport_error")` satırı burada YOK (`note_transport` host dışında yol taşımaz): çağıran
//! `remote_post` dönüşünden yazabilir; (3) `status_*` belgeleri `cops-hosts::HostStatus`un indirgenmiş alanlarıdır (`ok`, `error`, `sessions`,
//! `closed`, `retired`, `cli_list`, `cli_options`, `dups`, `disk_clean`, `orphan_watch`, `fwd`, `build_running`) + `last_ok_at`; Python önbelleği
//! ham durum yükünü taşır, motorun okuduğu alanlar (`ok`, `sessions`, `closed`, `last_ok_at`) aynıdır; (4) negatif ya da sonlu olmayan zaman
//! aşımı 1 ms'ye çekilir (Python `ValueError` fırlatırdı).
use crate::remotesess::{GetReq, RemoteIo};
use cops_hosts::federation::Federation;
use cops_hosts::health::{host_fresh, Breaker, Change, TickState};
use cops_hosts::proxy::GetOpts;
use cops_hosts::sign::Caller;
use cops_hosts::status::HostStatus;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::runtime::Handle;

type Doc = Map<String, Value>;

/// Saat kaynağı (py `time.time`); testte sabit.
pub type ClockFn = Arc<dyn Fn() -> f64 + Send + Sync>;

/// Gerçek saat.
pub fn system_clock() -> ClockFn {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    })
}

/// `cops-hosts` durumu -> py `_remote.status(host)` belgesi (`last_ok_at` eklenmiş). Hata satırında `error` metni, başarıda yok.
pub fn status_doc(st: &HostStatus, last_ok_at: f64) -> Doc {
    let mut d = Doc::new();
    d.insert("ok".into(), json!(st.ok));
    if let Some(e) = &st.error {
        d.insert("error".into(), json!(e));
    }
    d.insert("sessions".into(), Value::Array(st.sessions.clone()));
    d.insert("closed".into(), Value::Array(st.closed.clone()));
    d.insert("retired".into(), Value::Array(st.retired.clone()));
    d.insert("cli_list".into(), Value::Array(st.cli_list.clone()));
    d.insert("cli_options".into(), Value::Object(st.cli_options.clone()));
    d.insert("dups".into(), Value::Array(st.dups.clone()));
    d.insert("disk_clean".into(), st.disk_clean.clone());
    d.insert("orphan_watch".into(), st.orphan_watch.clone());
    d.insert("fwd".into(), st.fwd.clone());
    d.insert(
        "build_running".into(),
        st.build_running.clone().map_or(Value::Null, Value::String),
    );
    d.insert("last_ok_at".into(), json!(last_ok_at));
    d
}

/// `Breaker::settle` değişimi -> py `sw.log_event("remote_unreachable", ...)` alanları (`paths` hariç): `host`, `state`, `down`da
/// `backoff_seconds` + `ticks`.
pub fn change_fields(c: &Change) -> Doc {
    let mut m = Doc::new();
    match c {
        Change::Down { host, ticks } => {
            m.insert("host".into(), json!(host));
            m.insert("state".into(), json!("down"));
            m.insert(
                "backoff_seconds".into(),
                json!(cops_hosts::health::BACKOFF_SECONDS),
            );
            m.insert("ticks".into(), json!(ticks));
        }
        Change::Up { host } => {
            m.insert("host".into(), json!(host));
            m.insert("state".into(), json!("up"));
        }
    }
    m
}

/// py `_RemoteTick` anlık görüntüsü: `statuses` (tick başında BİR KEZ okunan önbellek), `fresh` (taze ve geri çekilmede olmayanlar).
struct Snapshot {
    now: f64,
    statuses: BTreeMap<String, Option<Doc>>,
    fresh: BTreeSet<String>,
}

/// py `_RemoteIO` + tick durumu. Kurucu: [`RealRemoteIo::new`].
pub struct RealRemoteIo {
    fed: Arc<Federation>,
    rt: Handle,
    breaker: Arc<Breaker>,
    clock: ClockFn,
    tick: TickState,
    snap: Option<Snapshot>,
    recovered_down: BTreeSet<String>,
}

impl RealRemoteIo {
    /// `fed`: durum önbelleği + vekil + yoklama (host kayıtları `fed.source.load()` ile HER çağrıda taze okunur); `rt`: `block_on` için
    /// tokio çalışma zamanı; `breaker`: süreç geneli devre kesici (py `_HOST_HEALTH`).
    pub fn new(fed: Arc<Federation>, rt: Handle, breaker: Arc<Breaker>) -> RealRemoteIo {
        RealRemoteIo {
            fed,
            rt,
            breaker,
            clock: system_clock(),
            tick: TickState::default(),
            snap: None,
            recovered_down: BTreeSet::new(),
        }
    }

    /// Saati değiştirir (test).
    pub fn with_clock(mut self, clock: ClockFn) -> RealRemoteIo {
        self.clock = clock;
        self
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    fn run<F: Future>(&self, f: F) -> F::Output {
        if Handle::try_current().is_ok() {
            tokio::task::block_in_place(|| self.rt.block_on(f))
        } else {
            self.rt.block_on(f)
        }
    }

    /// py `_remote.status(host)`: poller önbelleği + `last_ok_at` (ağa gitmez; kayıt yoksa `None`).
    fn cached(&self, host: &str) -> Option<Doc> {
        let st = self.fed.book.cached(host)?;
        Some(status_doc(&st, self.fed.book.last_ok_at(host)))
    }

    /// py `_host_fresh(st, now) and not _backing_off(host, now)` kapısı (önbellek satırı üzerinde).
    fn fresh_gate(&self, host: &str, now: f64) -> bool {
        let st = self.fed.book.cached(host);
        host_fresh(st.as_ref(), self.fed.book.last_ok_at(host), now)
            && !self.breaker.backing_off(host, now)
    }

    /// py `_remote_snapshot(hosts, now)`: tick başlar (devre kesici sayacı `note_transport` ile birikir, `end_tick` ile kapanır).
    pub fn begin_tick<S: AsRef<str>>(&mut self, hosts: &[S], now: f64) {
        let names: BTreeSet<&str> = hosts
            .iter()
            .map(AsRef::as_ref)
            .filter(|h| !h.is_empty())
            .collect();
        let mut statuses = BTreeMap::new();
        let mut fresh = BTreeSet::new();
        for h in names {
            statuses.insert(h.to_string(), self.cached(h));
            if self.fresh_gate(h, now) {
                fresh.insert(h.to_string());
            }
        }
        self.tick = TickState::default();
        self.snap = Some(Snapshot {
            now,
            statuses,
            fresh,
        });
    }

    /// Tick'te mi (py `rt is not None`).
    pub fn in_tick(&self) -> bool {
        self.snap.is_some()
    }

    /// py `rt.fresh` (görüntü yoksa boş).
    pub fn fresh_hosts(&self) -> BTreeSet<String> {
        self.snap
            .as_ref()
            .map(|s| s.fresh.clone())
            .unwrap_or_default()
    }

    /// py `rt.refresh(host)`: host'u bu tick'te BİZ değiştirdik; görüntünün o host'luk kısmı önbellekten yenilenir (ağa gitmez).
    pub fn refresh(&mut self, host: &str) {
        let t = self.now();
        let st = self.cached(host);
        let ok = self.fresh_gate(host, t);
        if let Some(s) = self.snap.as_mut() {
            s.statuses.insert(host.to_string(), st);
            if ok {
                s.fresh.insert(host.to_string());
            } else {
                s.fresh.remove(host);
            }
        }
    }

    /// py `_probe_stale_hosts(rt)`: tick görüntüsünde taze OLMAYAN host'ları (sıralı, en çok [`cops_hosts::health::PROBES_PER_TICK`]) hafif
    /// `/api/status` ile yoklar (host başına hız sınırı `Federation::probe_host`ta; `None` = atlandı, sayılmaz). Toparlananlar döner;
    /// bildirilmiş `down` iken toparlananlar [`RealRemoteIo::take_recovered_down`]a düşer.
    pub fn probe_stale_hosts(&mut self) -> Vec<String> {
        let Some(snap) = self.snap.as_ref() else {
            return Vec::new();
        };
        let stale: Vec<String> = snap
            .statuses
            .keys()
            .filter(|h| !snap.fresh.contains(*h))
            .cloned()
            .collect();
        let mut recovered = Vec::new();
        let mut tried = 0;
        for h in stale {
            if tried >= cops_hosts::health::PROBES_PER_TICK {
                break;
            }
            let Some(ok) = self.run(self.fed.probe_host(&h)) else {
                continue;
            };
            tried += 1;
            if ok {
                recovered.push(h.clone());
                if self.breaker.clear(&h) {
                    self.recovered_down.insert(h.clone());
                }
                self.refresh(&h);
            }
        }
        recovered
    }

    /// py `_RECOVERED_DOWN` boşaltma: probe ile geri çekilmeden çıkan host'lar (çağıran `remote_unreachable state=up` olayını yazar).
    pub fn take_recovered_down(&mut self) -> Vec<String> {
        std::mem::take(&mut self.recovered_down)
            .into_iter()
            .collect()
    }

    /// py `_remote_tick_done(rt, paths)`: host başına geri çekilme sayacını işler, durum DEĞİŞİMLERİNİ (`remote_unreachable` olayı için
    /// [`change_fields`]) döner ve tick'i kapatır.
    pub fn end_tick(&mut self) -> Vec<Change> {
        let Some(snap) = self.snap.take() else {
            return Vec::new();
        };
        let out = self.breaker.settle(&self.tick, snap.now);
        self.tick = TickState::default();
        out
    }

    /// `Sources::host_status()` için `hosts[]` satırları (py: `_host_fresh` + `_backing_off` BİRLEŞİK): her istenen host için
    /// `{name, ok, polled_ok, error, last_ok_at, backoff}`; `ok` = taze VE geri çekilmede değil (`remote::fresh_hosts` doğrudan bunu kullanır;
    /// ham `hosts[]` `ok`undan farkı: bayat stale-while-error satırı ve geri çekilme artık taze görünmez), `polled_ok` poller'ın ham `ok`u.
    pub fn host_rows<S: AsRef<str>>(&self, hosts: &[S], now: f64) -> Vec<Doc> {
        let names: BTreeSet<&str> = hosts
            .iter()
            .map(AsRef::as_ref)
            .filter(|h| !h.is_empty())
            .collect();
        names
            .into_iter()
            .map(|h| {
                let st = self.fed.book.cached(h);
                let mut d = Doc::new();
                d.insert("name".into(), json!(h));
                d.insert("ok".into(), json!(self.fresh_gate(h, now)));
                d.insert("polled_ok".into(), json!(st.as_ref().is_some_and(|s| s.ok)));
                d.insert(
                    "error".into(),
                    st.as_ref()
                        .and_then(|s| s.error.clone())
                        .map_or(Value::Null, Value::String),
                );
                d.insert("last_ok_at".into(), json!(self.fed.book.last_ok_at(h)));
                d.insert("backoff".into(), json!(self.breaker.backing_off(h, now)));
                d
            })
            .collect()
    }
}

fn duration_of(timeout: f64) -> Duration {
    if timeout.is_finite() && timeout > 0.0 {
        Duration::try_from_secs_f64(timeout).unwrap_or(Duration::from_secs(3600))
    } else {
        Duration::from_millis(1)
    }
}

/// py `urllib.parse.urlencode(query)` girdisi: değerler `str(v)`.
fn query_pairs(params: &Value) -> Vec<(String, String)> {
    match params {
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| {
                let s = match v {
                    Value::String(s) => s.clone(),
                    other => cops_steward_core::pyc::str_of(other),
                };
                (k.clone(), s)
            })
            .collect(),
        _ => Vec::new(),
    }
}

impl RemoteIo for RealRemoteIo {
    /// py `_remote_rows(host, rt)`: tick görüntüsünde host varsa onun taze satırı, yoksa ŞİMDİ önbellekten (taze ve geri çekilmede değil).
    fn rows(&mut self, host: &str) -> Option<Vec<Doc>> {
        let st = match self.snap.as_ref().filter(|s| s.statuses.contains_key(host)) {
            Some(s) => {
                if s.fresh.contains(host) {
                    s.statuses.get(host).cloned().flatten()
                } else {
                    None
                }
            }
            None => self.status_fresh(host),
        };
        let st = st.filter(|d| !d.is_empty())?;
        Some(
            st.get("sessions")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|r| r.as_object().cloned()).collect())
                .unwrap_or_default(),
        )
    }

    /// py `_remote.post(path, host, body, timeout)` = `web_hosts.proxy_action` (gövdeye `host: "local"` yazılır, imza yok).
    fn post_raw(&mut self, host: &str, path: &str, body: &Value, timeout: f64) -> (Value, u16) {
        let Some(map) = body.as_object() else {
            return (
                json!({"ok": false, "error": format!("{host} unreachable: request body must be an object")}),
                0,
            );
        };
        let hosts = self.fed.source.load();
        self.run(self.fed.client.proxy_action(
            &hosts,
            host,
            path,
            map.clone(),
            Some(duration_of(timeout)),
            Caller::Unbound,
        ))
    }

    /// py `_remote_post` öncesi `_remote.status(host)` kapısı: taze ve geri çekilmede değil.
    fn status_fresh(&mut self, host: &str) -> Option<Doc> {
        let now = self.now();
        if !self.fresh_gate(host, now) {
            return None;
        }
        self.cached(host)
    }

    fn status_any(&mut self, host: &str) -> Option<Doc> {
        self.cached(host)
    }

    /// py `_remote.get(path, host, query, timeout)` = `web_hosts.proxy_get` (dedup AÇIK, yani py ile aynı: üst üste binen aynı-URL isteği
    /// son başarılı yanıtla geri çevrilir).
    fn get_raw(&mut self, host: &str, path: &str, params: &Value, timeout: f64) -> (Value, u16) {
        let hosts = self.fed.source.load();
        let pairs = query_pairs(params);
        let q: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let opts = GetOpts {
            dedup: true,
            timeout: Some(duration_of(timeout)),
        };
        self.run(
            self.fed
                .client
                .proxy_get(&hosts, host, path, &q, opts, Caller::Unbound),
        )
    }

    /// Üst sınırlı paralel `GET` (py: host/oturum başına iş parçacığı; burada en çok `max_par`). Her iş parçacığı kendi `block_on`unu koşar
    /// (çok iş parçacıklı çalışma zamanı); sonuç girdi sırasında.
    fn get_many(&mut self, reqs: &[GetReq], max_par: usize) -> Vec<(Value, u16, f64)> {
        let hosts = self.fed.source.load();
        let one = |r: &GetReq| -> (Value, u16, f64) {
            let t = std::time::Instant::now();
            let pairs = query_pairs(&r.params);
            let q: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let opts = GetOpts {
                dedup: true,
                timeout: Some(duration_of(r.timeout)),
            };
            let (v, c) = self.rt.block_on(self.fed.client.proxy_get(
                &hosts,
                &r.host,
                &r.path,
                &q,
                opts,
                Caller::Unbound,
            ));
            (v, c, t.elapsed().as_secs_f64())
        };
        let work = || {
            let mut out: Vec<Option<(Value, u16, f64)>> = vec![None; reqs.len()];
            for (ci, chunk) in reqs.chunks(max_par.clamp(1, 16)).enumerate() {
                let base = ci * max_par.clamp(1, 16);
                std::thread::scope(|sc| {
                    let hs: Vec<_> = chunk.iter().map(|r| sc.spawn(|| one(r))).collect();
                    for (i, h) in hs.into_iter().enumerate() {
                        out[base + i] = h.join().ok();
                    }
                });
            }
            out.into_iter()
                .map(|o| {
                    o.unwrap_or((
                        json!({"ok": false, "error": "unreachable: worker panicked"}),
                        0,
                        0.0,
                    ))
                })
                .collect()
        };
        if Handle::try_current().is_ok() {
            tokio::task::block_in_place(work)
        } else {
            work()
        }
    }

    fn tick_begin(&mut self, hosts: &[String], now: f64) {
        self.begin_tick(hosts, now);
    }

    fn tick_end(&mut self) -> Vec<Doc> {
        self.end_tick().iter().map(change_fields).collect()
    }

    /// py `rt.blocked(host)`; tick dışında (`rt is None`) hiç engellenmez.
    fn blocked(&mut self, host: &str) -> bool {
        self.snap.is_some() && self.tick.blocked(host)
    }

    /// py `(rt.failed if transport else rt.succeeded).add(host)`; tick dışında kayıt yok.
    fn note_transport(&mut self, host: &str, failed: bool) {
        if self.snap.is_none() {
            return;
        }
        if failed {
            self.tick.failed.insert(host.to_string());
        } else {
            self.tick.succeeded.insert(host.to_string());
        }
    }
}
