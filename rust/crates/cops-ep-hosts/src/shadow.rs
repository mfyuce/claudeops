//! B3b-1 (`docs/rs-ep-status.md` §9, §13): GÖLGE yoklayıcı. copsd uzak hostları kendi `cops-hosts::Federation`ıyla yoklar
//! (REST + WS/gRPC push), Python poller SÜRER; iki önbellek karşılaştırılır. Rust HİÇBİR ŞEY YAZMAZ: `promote` boş,
//! `hosts.json` salt okuma, sonuç yalnız [`SHADOW_PATH`]ta görünür (panel kimlikli GET). Etkinleştirme: durum dizininde
//! [`SHADOW_FILE`] (açılışta bakılır; sonradan silinirse restart gerekir: görev düşürülemez, uç 404 verir).
use crate::HostsSource;
use cops_auth::authz::{BoxFut, RequestView};
use cops_hosts::events::Events;
use cops_hosts::federation::{Federation, HostSource, Running};
use cops_hosts::{guard, probe_choice, HostClient, HostRecord};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::fsutil::FileLock;
use cops_state::statedocs::Read;
use cops_state::{Json, StateDocs};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SHADOW_FILE: &str = "front_poller_shadow";
/// B3b-2: yazıcı kipi. `front_poller_shadow` ile BİRLİKTE varsa copsd adres terfisini (`promote_base_url`) `hosts.json`a kendisi
/// yazar. Python poller bu dosyayı bilmez: Python tarafı (poller kapanışı, `get_cached`) Python-istisnası TBD'sine bağlı,
/// o gelene dek anahtar KAPALI kalır; açılırsa iki yazar olur (aynı `hosts.json.lock` altında, terfi idempotent).
pub const OWNER_FILE: &str = "front_poller_owner";
/// B3b-2: Python `web_hosts.get_cached` / `last_ok_at` / `last_try_at` bu iç uçtan okur (loopback + ön kapı gizlisi + uid denetimi:
/// `cops_proxy::Proxy::with_internal_get`). Dışarıdan 404.
pub const INTERNAL_PATH: &str = "/api/_internal/hosts-cache";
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

/// B3b-2 yazıcı: `promote` Python `hosts.promote_base_url` eşi. `hosts.json.lock` `flock` altında oku, [`promote_base_url`],
/// atomik yaz (0600, DB'li kipte `docs.write`). Bozuk/düzensiz/kayıtsız/`Lossy` belge = sessiz no-op (Python gibi).
///
/// [`promote_base_url`]: cops_hosts::record::promote_base_url
pub struct WritingSource {
    pub docs: Arc<StateDocs>,
    pub path: PathBuf,
}

impl WritingSource {
    fn read(&self) -> Option<Json> {
        match self.docs.read("hosts", &self.path) {
            Read::Value(j) => Some(j),
            Read::Missing => Some(Json::Array(Vec::new())),
            _ => None,
        }
    }

    /// `true` = yazıldı.
    fn promote_inner(&self, name: &str, new_base_url: &str) -> bool {
        let Ok(_lock) = FileLock::acquire(&self.path) else {
            return false;
        };
        let Some(cur) = self.read() else { return false };
        let Ok(v) = serde_json::to_value(&cur) else {
            return false;
        };
        let parsed = cops_hosts::record::parse_value(&v);
        if parsed.irregular {
            return false;
        }
        let Some(next) = cops_hosts::record::promote_base_url(&parsed, name, new_base_url) else {
            return false;
        };
        let Some(target) = next.iter().find(|h| h.name == name) else {
            return false;
        };
        // Ham belgede yalnız hedef kaydın iki alanı değişir: modelden yeniden kurmak ÖTEKİ kayıtların tanınmayan
        // tipteki alanlarını silerdi.
        let Json::Array(mut list) = cur else {
            return false;
        };
        for h in list.iter_mut() {
            let Json::Object(o) = h else { continue };
            if !matches!(o.get("name"), Some(Json::Str(s)) if s == name) {
                continue;
            }
            o.insert("base_url".into(), Json::Str(target.base_url.clone()));
            if target.extra_urls.is_empty() {
                o.shift_remove("extra_urls");
            } else {
                let urls = target.extra_urls.iter().cloned().map(Json::Str).collect();
                o.insert("extra_urls".into(), Json::Array(urls));
            }
            break;
        }
        let obj = Json::Array(list);
        self.docs
            .write("hosts", &self.path, &obj, Some(0o600))
            .is_ok()
    }
}

/// Host başına son adres geçişi (epoch sn): histerezis. Python `host_probe._last_switch` gibi süreç belleğinde.
static LAST_SWITCH: Mutex<BTreeMap<String, f64>> = Mutex::new(BTreeMap::new());

fn epoch_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl HostSource for WritingSource {
    fn load(&self) -> Vec<HostRecord> {
        let Some(j) = self.read() else {
            return Vec::new();
        };
        serde_json::to_value(&j)
            .map(|v| cops_hosts::record::parse_value(&v).hosts)
            .unwrap_or_default()
    }
    /// Ayar `host_loopback_ports` (`settings.json`, `hosts.json`ın yanında). Okunamazsa istisna YOK.
    fn reach_ports(&self) -> BTreeSet<u16> {
        self.path
            .parent()
            .and_then(crate::hosts_save::reach_ports)
            .unwrap_or_default()
    }
    /// Python `host_probe.choose_for`: Python poller kapalıyken seçimi yapan TEK yer burası.
    fn probe_choice(&self, host: &HostRecord) -> Option<String> {
        if host.extra_urls.is_empty() {
            return None;
        }
        let path = self.path.parent()?.join("host_probe.json");
        let store: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let ports = self.reach_ports();
        let base = guard::downgrade_base(&host.base_url, &host.extra_urls);
        let last = LAST_SWITCH
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&host.name)
            .copied();
        probe_choice::choose_for(
            &store,
            &host.name,
            &host.base_url,
            epoch_now(),
            last,
            &|u| guard::candidate_allowed(base, u, &ports),
        )
    }
    fn note_switch(&self, name: &str) {
        LAST_SWITCH
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_string(), epoch_now());
    }
    fn promote(&self, name: &str, new_base_url: &str) {
        if self.promote_inner(name, new_base_url) {
            eprintln!("copsd: poller-owner promote {name}");
        }
    }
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
    owner: bool,
}

impl Shadow {
    /// `/api/hosts` okuyucusu için önbellek/tier sahibi.
    pub fn federation(&self) -> &Federation {
        &self.fed
    }

    /// Aynı önbelleği paylaşan tutamaç (`/api/orch` uzak katılımcıları).
    pub fn shared_federation(&self) -> Arc<Federation> {
        self.fed.clone()
    }

    /// Tokio çalışma zamanı içinde çağrılmalı (görevler yaratır).
    pub fn start(hosts: Arc<dyn HostsSource>) -> Shadow {
        Self::start_with(Arc::new(ReadOnlySource(hosts)), false)
    }

    /// B3b-2: `owner` = kaynak yazıcıdır ([`WritingSource`]); yalnız görünümde `owner` alanını belirler.
    pub fn start_with(source: Arc<dyn HostSource>, owner: bool) -> Shadow {
        let client = HostClient {
            events: Arc::new(StderrEvents),
            ..HostClient::default()
        };
        let fed = Federation::new(Arc::new(client), source);
        let running = fed.start();
        Shadow {
            fed,
            running,
            owner,
        }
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

    /// `POST /api/term/mirror-window`: bir host'un SON bilinen oturum satırları (ağ yok). `None` = güvenilmez (poller canlı
    /// değil / son tur [`FRESH`]ten eski / host henüz hiç yoklanmadı): çağıran Python'a bırakır.
    pub fn cached_sessions(&self, host: &str) -> Option<Vec<Value>> {
        let h = self.fed.poller_health(&self.running);
        if !h.alive || h.age.is_none_or(|a| a > FRESH) {
            return None;
        }
        Some(self.fed.book.cached(host)?.sessions)
    }

    pub fn is_owner(&self) -> bool {
        self.owner
    }

    /// Python `web_hosts._cache` biçimi (`_finalize_remote_result` anahtarları) + `last_ok_at`/`last_try_at`, host adına göre.
    /// `None` = güvenilmez (poller canlı değil / son tur [`FRESH`]ten eski): Python önbelleği boş kalır (host "bilinmiyor").
    /// Token ve adres içermez.
    pub fn cache_json(&self) -> Option<Value> {
        let h = self.fed.poller_health(&self.running);
        if !h.alive || h.age.is_none_or(|a| a > FRESH) {
            return None;
        }
        let mut hosts = serde_json::Map::new();
        for r in self.fed.source.load() {
            let Some(c) = self.fed.book.cached(&r.name) else {
                continue;
            };
            hosts.insert(
                r.name.clone(),
                json!({
                    "status": {
                        "ok": c.ok, "error": c.error,
                        "sessions": c.sessions, "closed": c.closed, "retired": c.retired,
                        "cli_list": c.cli_list, "cli_options": c.cli_options, "dups": c.dups,
                        "disk_clean": c.disk_clean, "orphan_watch": c.orphan_watch, "fwd": c.fwd,
                        "build_running": c.build_running,
                    },
                    "last_ok_at": self.fed.book.last_ok_at(&r.name),
                    "last_try_at": self.fed.book.last_try_at(&r.name),
                }),
            );
        }
        Some(json!({"ok": true, "hosts": hosts}))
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
            "owner": if self.owner { "rust" } else { "shadow" },
            "poller": {
                "alive": h.alive,
                "age_secs": h.age.map(|a| a.as_secs_f64()),
                "restarts": h.restarts,
            },
            "hosts": hosts,
        })
    }
}

impl cops_proxy::gate::InternalGet for Shadow {
    fn get(&self) -> Option<Vec<u8>> {
        self.cache_json().map(|v| v.to_string().into_bytes())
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

/// B3b-2 yazıcı anahtarı (açılışta; gölge de açık olmalı).
pub fn owner_enabled(state_dir: &Path) -> bool {
    enabled(state_dir) && state_dir.join(OWNER_FILE).is_file()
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
    async fn writing_source_promotes_under_lock_and_skips_bad_docs() {
        use cops_state::{StateDir, StateDocs};
        let dir = std::env::temp_dir().join(format!(
            "shw-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hosts.json");
        std::fs::write(
            &path,
            r#"[{"name":"h1","base_url":"http://a","extra_urls":["http://b"],"token":"T"}]"#,
        )
        .unwrap();
        let docs = Arc::new(StateDocs::new(StateDir::at(&dir)));
        let src = WritingSource {
            docs,
            path: path.clone(),
        };
        src.promote("h1", "http://b");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v[0]["base_url"], "http://b");
        assert_eq!(v[0]["extra_urls"][0], "http://a");
        assert_eq!(v[0]["token"], "T");
        // aynı adres, kayıtsız host: yazım yok
        let before = std::fs::read(&path).unwrap();
        src.promote("h1", "http://b");
        src.promote("yok", "http://x");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        // bozuk belge: dokunulmaz
        std::fs::write(&path, "{bozuk").unwrap();
        src.promote("h1", "http://a");
        assert_eq!(std::fs::read(&path).unwrap(), b"{bozuk");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cache_json_has_python_cache_shape_and_no_secrets() {
        use cops_proxy::gate::InternalGet;
        let rec = HostRecord::from_value(&json!({
            "name": "h1", "base_url": "http://127.0.0.1:9", "token": "SEKRET-TOKEN"
        }))
        .unwrap();
        let shadow = Shadow::start(Arc::new(FixedHosts(vec![rec])));
        for _ in 0..50 {
            if shadow.fed.poller_health(&shadow.running).age.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let ok = HostStatus {
            ok: true,
            sessions: vec![json!({"name": "a", "host": "h1"})],
            build_running: Some("abc".into()),
            ..HostStatus::default()
        };
        shadow.fed.book.record("h1", ok, 100.0);
        let v: Value = serde_json::from_slice(&shadow.get().expect("taze")).unwrap();
        let st = &v["hosts"]["h1"]["status"];
        assert_eq!(st["ok"], true);
        assert_eq!(st["sessions"][0]["name"], "a");
        assert_eq!(st["build_running"], "abc");
        assert!(v["hosts"]["h1"]["last_ok_at"].is_number());
        for k in [
            "closed",
            "retired",
            "cli_list",
            "cli_options",
            "dups",
            "disk_clean",
            "orphan_watch",
            "fwd",
            "error",
        ] {
            assert!(st.get(k).is_some(), "{k}");
        }
        assert!(!v.to_string().contains("SEKRET-TOKEN"));
        assert!(!v.to_string().contains("127.0.0.1:9"));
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
