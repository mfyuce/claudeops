//! B3b-1 (`docs/rs-ep-status.md` §9, §13): GÖLGE yoklayıcı. copsd uzak hostları kendi `cops-hosts::Federation`ıyla yoklar
//! (REST + WS/gRPC push), Python poller SÜRER; iki önbellek karşılaştırılır. Rust HİÇBİR ŞEY YAZMAZ: `promote` boş,
//! `hosts.json` salt okuma, sonuç yalnız [`SHADOW_PATH`]ta görünür (panel kimlikli GET). Etkinleştirme: durum dizininde
//! [`SHADOW_FILE`] (açılışta bakılır; sonradan silinirse restart gerekir: görev düşürülemez, uç 404 verir).
use crate::HostsSource;
use cops_auth::authz::{BoxFut, RequestView};
use cops_hosts::events::Events;
use cops_hosts::federation::{Federation, HostSource, Running};
use cops_hosts::{HostClient, HostRecord};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const SHADOW_FILE: &str = "front_poller_shadow";
/// `api/front/*` vekile ayrılmıştır (kayıt panikler): yol o önekin DIŞINDA kalmalı.
pub const SHADOW_PATH: &str = "/api/poller-shadow";
/// Poller son turu bundan eskiyse uzak satırlar Rust'tan sunulmaz (Python poller 3 sn; takılma eşiği 90 sn, burada sıkı).
const FRESH: Duration = Duration::from_secs(20);

/// `hosts.json` salt okuma kaynağı; kayıt değişikliği (`promote`) bilerek YOK.
struct ReadOnlySource(Arc<dyn HostsSource>);

impl HostSource for ReadOnlySource {
    fn load(&self) -> Vec<HostRecord> {
        self.0.hosts().unwrap_or_default()
    }
    fn promote(&self, _name: &str, _new_base_url: &str) {}
}

struct StderrEvents;
impl Events for StderrEvents {
    fn log(&self, event: &str, fields: Value) {
        eprintln!("copsd: poller-shadow {event} {fields}");
    }
}

/// Gölge poller + görünüm. Düşürülünce poller durur.
pub struct Shadow {
    fed: Arc<Federation>,
    running: Running,
}

impl Shadow {
    /// Tokio çalışma zamanı içinde çağrılmalı (görevler yaratır).
    pub fn start(hosts: Arc<dyn HostsSource>) -> Shadow {
        let client = HostClient {
            events: Arc::new(StderrEvents),
            ..HostClient::default()
        };
        let fed = Federation::new(Arc::new(client), Arc::new(ReadOnlySource(hosts)));
        let running = fed.start();
        Shadow { fed, running }
    }

    /// D2a-4: Python `merge_status`ın boş yüke uygulanmışı (`{sessions, closed, retired, hosts}`), YALNIZ Rust önbelleğinden.
    /// `None` = güvenilmez: poller canlı değil / son tur [`FRESH`]ten eski / kayıtlı bir host henüz hiç yoklanmadı (Python
    /// cevaplasın). Böylece gölge bozulunca `/api/status` kendiliğinden Python verisine döner.
    pub fn remote_rows(&self, open_mirrors: &HashSet<String>, by_cwd: bool) -> Option<Value> {
        let h = self.fed.poller_health(&self.running);
        if !h.alive || h.age.is_none_or(|a| a > FRESH) {
            return None;
        }
        let hosts = self.fed.source.load();
        if hosts
            .iter()
            .any(|r| self.fed.book.cached(&r.name).is_none())
        {
            return None;
        }
        let mut payload = serde_json::Map::new();
        for k in ["sessions", "closed", "retired"] {
            payload.insert(k.into(), Value::Array(Vec::new()));
        }
        self.fed
            .book
            .merge_status(&mut payload, &hosts, Some(open_mirrors), by_cwd);
        Some(Value::Object(payload))
    }

    /// Kimlik bilgisiz özet (`full` = oturum/kapalı/emekli satırları da). `sessions_digest` karşılaştırma içindir.
    pub fn view(&self, full: bool) -> Value {
        let h = self.fed.poller_health(&self.running);
        let hosts: Vec<Value> = self
            .fed
            .source
            .load()
            .iter()
            .map(|r| {
                let name = &r.name;
                let c = self.fed.book.cached(name).unwrap_or_default();
                let mut row = json!({
                    "name": name,
                    "ok": c.ok,
                    "error": c.error,
                    "tier": self.fed.tiers.get(name).as_str(),
                    "fail_streak": self.fed.book.fail_streak(name),
                    "last_ok_at": self.fed.book.last_ok_at(name),
                    "last_try_at": self.fed.book.last_try_at(name),
                    "build_running": c.build_running,
                    "counts": {
                        "sessions": c.sessions.len(), "closed": c.closed.len(), "retired": c.retired.len(),
                        "cli_list": c.cli_list.len(), "dups": c.dups.len(),
                    },
                });
                if full {
                    row["sessions"] = Value::Array(c.sessions);
                    row["closed"] = Value::Array(c.closed);
                    row["retired"] = Value::Array(c.retired);
                    row["cli_list"] = Value::Array(c.cli_list);
                    row["cli_options"] = Value::Object(c.cli_options);
                    row["disk_clean"] = c.disk_clean;
                    row["orphan_watch"] = c.orphan_watch;
                    row["fwd"] = c.fwd;
                }
                row
            })
            .collect();
        json!({
            "ok": true,
            "poller": {
                "alive": h.alive,
                "age_secs": h.age.map(|a| a.as_secs_f64()),
                "restarts": h.restarts,
            },
            "hosts": hosts,
        })
    }
}

pub struct ShadowHook(Arc<Shadow>);

impl ShadowHook {
    pub fn new(shadow: Arc<Shadow>) -> ShadowHook {
        ShadowHook(shadow)
    }
}

impl RouteHook for ShadowHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == SHADOW_PATH).then_some(4096)
    }

    fn handle(&self, req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async move {
            let full = req.view.raw_query.split('&').any(|p| p == "full=1");
            RouteResponse {
                status: 200,
                headers: vec![
                    (
                        "Content-Type".into(),
                        "application/json; charset=utf-8".into(),
                    ),
                    ("Cache-Control".into(), "no-store".into()),
                ],
                body: self.0.view(full).to_string().into_bytes(),
            }
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(5)
    }
}

/// Etkinleştirme dosyası var mı (açılışta).
pub fn enabled(state_dir: &Path) -> bool {
    state_dir.join(SHADOW_FILE).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixedHosts;
    use cops_hosts::status::HostStatus;
    use std::collections::HashSet;

    #[tokio::test]
    async fn view_has_no_secrets_and_never_writes() {
        let rec = HostRecord::from_value(&json!({
            "name": "h1", "base_url": "http://127.0.0.1:9", "token": "SEKRET-TOKEN"
        }))
        .unwrap();
        let shadow = Shadow::start(Arc::new(FixedHosts(vec![rec])));
        let ok = HostStatus {
            ok: true,
            sessions: vec![json!({"name": "a", "host": "h1"})],
            build_running: Some("abc".into()),
            ..HostStatus::default()
        };
        shadow.fed.book.record("h1", ok, 100.0);
        let compact = shadow.view(false);
        let full = shadow.view(true);
        assert_eq!(compact["hosts"][0]["counts"]["sessions"], 1);
        assert_eq!(compact["hosts"][0]["tier"], "rest");
        assert!(compact["hosts"][0].get("sessions").is_none());
        assert_eq!(full["hosts"][0]["sessions"][0]["name"], "a");
        for v in [&compact, &full] {
            assert!(!v.to_string().contains("SEKRET-TOKEN"));
            assert!(!v.to_string().contains("127.0.0.1:9"));
        }
        // promote hiçbir şey yapmaz
        ReadOnlySource(Arc::new(FixedHosts(vec![]))).promote("h1", "http://x");
    }

    #[tokio::test]
    async fn remote_rows_only_when_fresh_and_complete() {
        let rec = |n: &str| {
            HostRecord::from_value(
                &json!({"name": n, "base_url": "http://127.0.0.1:9", "token": "T"}),
            )
            .unwrap()
        };
        let shadow = Shadow::start(Arc::new(FixedHosts(vec![rec("h1"), rec("h2")])));
        let open: HashSet<String> = ["h1:a".to_string()].into();
        // poller turu bitene dek (age yok) ve h1/h2 önbelleği yokken Python'a bırakılır
        assert!(shadow.remote_rows(&open, false).is_none());
        for _ in 0..50 {
            if shadow.fed.poller_health(&shadow.running).age.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let ok = |name: &str, host: &str| HostStatus {
            ok: true,
            sessions: vec![json!({"name": name, "cwd": "/w", "host": host})],
            closed: vec![json!({"name": "c", "host": host})],
            cli_list: vec![json!("claude")],
            build_running: Some("abc".into()),
            ..HostStatus::default()
        };
        shadow.fed.book.record("h1", ok("a", "h1"), 100.0);
        // h2 hiç yoklanmadı/başarısız önbellekte olabilir: yalnız h1 tam olsa da h2 satırı "not polled yet" ya da hata gösterir;
        // kaynak YALNIZ tüm kayıtlı hostların önbelleği varsa verilir.
        if shadow.fed.book.cached("h2").is_none() {
            assert!(shadow.remote_rows(&open, false).is_none());
        }
        shadow.fed.book.record("h2", ok("b", "h2"), 100.0);
        let v = shadow.remote_rows(&open, false).expect("tam ve taze");
        let rows = v["sessions"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "a");
        assert_eq!(rows[0]["mirror_open"], true);
        assert_eq!(rows[1]["mirror_open"], false);
        assert_eq!(v["closed"].as_array().unwrap().len(), 2);
        let hosts = v["hosts"].as_array().unwrap();
        assert_eq!(hosts[0]["name"], "h1");
        assert_eq!(hosts[0]["build_running"], "abc");
        assert!(!v.to_string().contains("\"T\""));
    }
}
