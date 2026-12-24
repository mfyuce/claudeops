//! D2a-3: `GET /api/status`in yerel cevabı = Rust dilimleri + Python iç dilimi (`/api/_internal/status-slice`, TBD#477).
//!
//! Kanca YALNIZ cevabı eksiksiz kurabildiğinde üstlenir; aksi her durumda `None` döner ve vekil isteği aynen Python'a
//! aktarır ([`RouteHook::may_pass`]). Kimliği önce vekil denetler (`RouteTable::get`); kanca token'ı ikinci kez denetler.
use crate::cpu::CpuCache;
use crate::{
    file_slice, local_slice, root_disk_usage, root_slice, LocalSources, LocalState, ModelUsage,
    RootSources, StatusError,
};
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_state::pyjson;
use cops_procscan::{find_sessions_cached, CpuMode, Scan};
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::cost::CostRefusal;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::ledger::{file_cost_settings, CostLedger};
use cops_providers::real::modelio::RealModelIo;
use cops_providers::real::pathexec;
use cops_providers::real::probe::{CostGate, HomeProjects, SearchUrl};
use cops_providers::real::{Env as ProviderEnv, RealDeps, RealProbe};
use cops_providers::{Live, ModelSources, Paths, Settings as ProviderSettings};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::settings::{Settings, SettingsReader};
use cops_state::{pycompat, Json, Map, StateDir, StateDocs};
use cops_tmux::Tmux;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::OnceCell;

pub const STATUS_PATH: &str = "/api/status";
pub const SLICE_PATH: &str = "/api/_internal/status-slice";
/// Durum dizinindeki etkinleştirme dosyası: yoksa copsd rotayı KAYDETMEZ.
pub const ACTIVATION_FILE: &str = "front_status_local";
/// D2a-4: bu dosya da varsa (ve gölge yoklayıcı taze ise) uzak satırlar Rust önbelleğinden gelir.
pub const REMOTE_FILE: &str = "front_status_remote";
/// Python "ok: false" (yetki kancası, uzak kısım üretilemedi) dedikten sonra bu süre boyunca tarama bile yapılmadan aktarılır.
pub const REFUSAL_TTL: Duration = Duration::from_secs(30);
const REMOTE_ROWS: [&str; 3] = ["sessions", "closed", "retired"];
const SLICE_KEYS: [&str; 10] = [
    "ok",
    "server_started_at",
    "ext_routes",
    "extras",
    "build",
    "orch_active",
    "steward",
    "stewards",
    "diag",
    "remote",
];

/// Python iç diliminin getiricisi (`path_and_query` -> 200 gövdesi; her hata `None`).
pub trait SliceSource: Send + Sync {
    fn fetch(&self, path_and_query: String) -> BoxFut<'_, Option<Vec<u8>>>;
}

/// D2a-4: uzak host satırlarının Rust kaynağı (B3b-1 gölge yoklayıcısı). `None` = Python dilimindeki `remote` kullanılır
/// (poller henüz tam değil, kaynak kapalı ...). Dönüş `{sessions, closed, retired, hosts}` (Python `merge_status` boş yüke).
pub trait RemoteRows: Send + Sync {
    /// `open_mirrors` = `"host:ad"` kümesi (fleet taramasının aynı turu), `by_cwd` = `fleet_sort == "cwd"`.
    fn rows(&self, open_mirrors: &std::collections::HashSet<String>, by_cwd: bool) -> Option<Map>;
}

/// Kancanın sabit girdileri.
pub struct StatusConfig {
    /// Salt okuma kipinde.
    pub docs: Arc<StateDocs>,
    pub home: String,
    pub state_dir: PathBuf,
    /// `py/webui/dist` (depo kökü bundan türetilir).
    pub dist: PathBuf,
    pub procs: cops_procscan::Config,
    pub tmux: Tmux,
    pub token: cops_auth::Token,
    /// Sağlayıcıların ortamı (canlıda süreç ortamı).
    pub env: ProviderEnv,
    pub path_env: Option<OsString>,
    pub diag_log: PathBuf,
    pub slice: Arc<dyn SliceSource>,
    /// D2a-4: verilirse (ve `Some` dönerse) uzak satırlar Python diliminden değil buradan gelir.
    pub remote: Option<Arc<dyn RemoteRows>>,
}

/// Başlatma kapısı değildir: yalnız okuyan uç hiçbir başlatma payı ayırmaz.
struct NoSpawn;
impl CostGate for NoSpawn {
    fn check_and_reserve(&self, _: &str) -> Result<(), CostRefusal> {
        Err(CostRefusal::Unverifiable("salt okuma".into()))
    }
    fn release(&self, _: &str) {}
}
impl SearchUrl for NoSpawn {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

/// Süreç başına TEK örnekler (önbellekler onlardadır).
struct Shared {
    cfg: StatusConfig,
    settings: SettingsReader,
    paths: Paths,
    probe: RealProbe,
    models: ModelSources,
    cost: CostLedger,
    usage: ModelUsage,
    local: Mutex<LocalState>,
    cpu: CpuCache,
    /// Aday olmayan süreçlerin cmdline önbelleği (2 sn'lik yayın turlarında `/proc` okumasını azaltır).
    scan_cache: cops_procscan::ScanCache,
    /// Son görülen ayar nesnesi: değişince `cost` önbelleği düşer.
    seen_settings: Mutex<Option<Arc<Settings>>>,
    refused: Mutex<Option<Instant>>,
    start: Instant,
}

type Body = Option<Arc<Vec<u8>>>;

pub struct StatusHook {
    shared: Arc<Shared>,
    /// Süren hesap: eşzamanlı istekler aynı sonucu alır.
    inflight: Mutex<Option<Arc<OnceCell<Body>>>>,
}

/// `<kök>/py/webui/dist` -> `<kök>`.
fn repo_dir(dist: &Path) -> Option<&Path> {
    dist.ends_with("py/webui/dist")
        .then(|| dist.ancestors().nth(3))
        .flatten()
}

/// Yalnız `token`, `lang` ve yerel `host`; bilinmeyen/kaçışlı her parametre Python'a.
pub fn query_is_local(raw: &str) -> bool {
    raw.split('&').filter(|p| !p.is_empty()).all(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        match k {
            "token" | "lang" => true,
            "host" => v.is_empty() || v == "local",
            _ => false,
        }
    })
}

fn quote(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Python dilimi: `Ok(Err(()))` = Python bilerek reddetti, `Err` = alınamadı ya da şekli bozuk.
fn parse_slice(body: &[u8]) -> Result<Result<Map, ()>, &'static str> {
    let text = std::str::from_utf8(body).map_err(|_| "UTF-8 değil")?;
    let Ok(Json::Object(m)) = Json::parse(text) else {
        return Err("JSON nesnesi değil");
    };
    match m.get("ok") {
        Some(Json::Bool(false)) => return Ok(Err(())),
        Some(Json::Bool(true)) => {}
        _ => return Err("ok yok"),
    }
    if m.len() != SLICE_KEYS.len() || !SLICE_KEYS.iter().all(|k| m.contains_key(*k)) {
        return Err("anahtar kümesi");
    }
    let object = |k: &str| matches!(m.get(k), Some(Json::Object(_)));
    let array = |k: &str| matches!(m.get(k), Some(Json::Array(_)));
    let diag_ok = m.get("diag").and_then(Json::as_object).is_some_and(|d| {
        d.len() == 3
            && matches!(d.get("skipped"), Some(Json::Object(_)))
            && matches!(d.get("web_pid"), Some(Json::Int(_)))
            && matches!(d.get("web_uptime_seconds"), Some(Json::Int(_)))
    });
    let remote_ok = m.get("remote").and_then(Json::as_object).is_some_and(|r| {
        let rows = |k: &str| {
            matches!(r.get(k), Some(Json::Array(a)) if a.iter().all(|x| x.as_object().is_some()))
        };
        r.len() == 4 && REMOTE_ROWS.iter().all(|k| rows(k)) && rows("hosts")
    });
    let shape = matches!(
        m.get("server_started_at"),
        Some(Json::Float(_) | Json::Int(_))
    ) && array("ext_routes")
        && object("extras")
        && object("build")
        && (object("orch_active") || matches!(m.get("orch_active"), Some(Json::Null)))
        && object("steward")
        && array("stewards")
        && diag_ok
        && remote_ok;
    if shape {
        Ok(Ok(m))
    } else {
        Err("alan türü")
    }
}

fn take(m: &mut Map, key: &str) -> Result<Json, StatusError> {
    m.shift_remove(key)
        .ok_or_else(|| crate::err("assemble", "alan eksik"))
}

/// web_hosts.py `merge_status` sırası: yerel satırların ARDINA uzak satırlar, sonra kararlı sıralama. Metin olmayan
/// ya da eksik `cwd`/`name` boş sayılır.
fn merge_rows(local: Json, remote: Json, by_cwd: bool) -> Result<Json, StatusError> {
    let (Json::Array(mut rows), Json::Array(more)) = (local, remote) else {
        return Err(crate::err("remote", "dizi değil"));
    };
    rows.extend(more);
    rows.sort_by_cached_key(|r| {
        let text = |k| {
            r.get(k)
                .and_then(Json::as_str)
                .map(pycompat::lower)
                .unwrap_or_default()
        };
        let (cwd, name) = (text("cwd"), text("name"));
        if by_cwd {
            (cwd, name)
        } else {
            (name, cwd)
        }
    });
    Ok(Json::Array(rows))
}

/// Kök anahtar sırası web.py `_status_payload` + `merge_status`.
fn assemble(
    mut file: Map,
    mut local: Map,
    mut root: Map,
    mut py: Map,
    by_cwd: bool,
) -> Result<Json, StatusError> {
    let mut out = Map::new();
    macro_rules! from {
        ($src:ident, $($key:literal),+) => {
            $( let v = take(&mut $src, $key)?; out.insert($key.to_string(), v); )+
        };
    }
    from!(
        local,
        "config_ok",
        "config_code",
        "config_detail",
        "dups",
        "sessions"
    );
    from!(
        file,
        "closed",
        "retired",
        "label_defs",
        "label_assign",
        "cli_list"
    );
    from!(root, "cli_options");
    from!(local, "layout_missing_deps");

    let Json::Object(mut mine) = take(&mut local, "diag")? else {
        return Err(crate::err("diag", "nesne değil"));
    };
    let Json::Object(mut theirs) = take(&mut py, "diag")? else {
        return Err(crate::err("diag", "nesne değil"));
    };
    let mut diag = Map::new();
    diag.insert("orphans".into(), take(&mut mine, "orphans")?);
    for k in crate::MISSING_DIAG_KEYS {
        diag.insert(k.to_string(), take(&mut theirs, k)?);
    }
    diag.extend(mine);
    out.insert("diag".into(), Json::Object(diag));

    from!(py, "server_started_at");
    from!(file, "tunnel", "handover_msg", "settings");
    from!(root, "remote_desktop");
    from!(py, "ext_routes");
    from!(root, "ucli_cost");
    from!(file, "orphan_watch");
    if let Json::Object(extras) = take(&mut py, "extras")? {
        for (k, v) in extras {
            out.insert(k, v);
        }
    }
    from!(file, "disk_clean");
    from!(py, "build");
    let Json::Object(mut orch) = take(&mut file, "orch")? else {
        return Err(crate::err("orch", "nesne değil"));
    };
    out.insert(
        "orch".into(),
        crate::object([
            ("draft", take(&mut orch, "draft")?),
            ("active", take(&mut py, "orch_active")?),
            ("recent", take(&mut orch, "recent")?),
        ]),
    );
    from!(py, "steward", "stewards");
    from!(root, "model_usage");
    from!(file, "usage_state", "snapshot");
    let Json::Object(mut remote) = take(&mut py, "remote")? else {
        return Err(crate::err("remote", "nesne değil"));
    };
    for key in REMOTE_ROWS {
        // yerinde: kök anahtar sırası bozulmasın
        let slot = out
            .get_mut(key)
            .ok_or_else(|| crate::err("assemble", "alan eksik"))?;
        *slot = merge_rows(std::mem::take(slot), take(&mut remote, key)?, by_cwd)?;
    }
    out.insert("hosts".into(), take(&mut remote, "hosts")?);
    Ok(Json::Object(out))
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Rust dilimleri. Engeller (alt süreç/dosya/ağ): `spawn_blocking` içinde.
    fn build(&self, scan: &Scan, py: Map) -> Result<Vec<u8>, StatusError> {
        let cfg = &self.cfg;
        let now = unix_now();
        let settings = self.settings.load();
        {
            let mut seen = lock(&self.seen_settings);
            if !seen.as_ref().is_some_and(|s| Arc::ptr_eq(s, &settings)) {
                self.cost.invalidate();
                *seen = Some(settings.clone());
            }
        }
        let provider_settings = ProviderSettings::from_json(
            &std::fs::read_to_string(self.paths.settings_json()).unwrap_or_default(),
        );
        let file = file_slice(&cfg.docs, &self.settings, now, root_disk_usage())?;
        let live = Live {
            settings: &provider_settings,
            paths: &self.paths,
            probe: &self.probe,
            clock: Clock {
                now,
                zone: Zone::Local,
            },
        };
        let claude_config = Path::new(&cfg.home).join(".claude.json");
        let local = local_slice(
            &LocalSources {
                docs: &cfg.docs,
                settings: &settings,
                procs: &cfg.procs,
                tmux: &cfg.tmux,
                live: &live,
                claude_config: &claude_config,
                path_env: cfg.path_env.as_ref(),
                dist: &cfg.dist,
                diag_log: &cfg.diag_log,
            },
            scan,
            &mut lock(&self.local),
            now,
            self.start.elapsed().as_secs_f64(),
        )?;
        let root = root_slice(
            &RootSources {
                settings: &provider_settings,
                paths: &self.paths,
                probe: &self.probe,
                models: &self.models,
                cost: &self.cost,
                usage: &self.usage,
                procs: &cfg.procs,
                state_dir: &cfg.state_dir,
            },
            now,
        )?;
        let by_cwd = settings.get("fleet_sort").and_then(Json::as_str) == Some("cwd");
        Ok(pyjson::dumps(&assemble(file, local, root, py, by_cwd)?).into_bytes())
    }

    /// Tek hesap turu; `None` = Python cevaplasın.
    async fn compute(self: Arc<Self>) -> Body {
        let me = self.clone();
        let scan = tokio::task::spawn_blocking(move || {
            let mut scan = find_sessions_cached(&me.cfg.procs, CpuMode::Skip, Some(&me.scan_cache));
            me.cpu.apply(&me.cfg.procs, &mut scan.sessions);
            scan
        })
        .await
        .ok()?;
        let query: Vec<String> = scan
            .sessions
            .iter()
            .map(|s| format!("running={}", quote(&s.name)))
            .chain(scan.mirrors.keys().map(|k| format!("mirror={}", quote(k))))
            .collect();
        let path = match query.is_empty() {
            true => SLICE_PATH.to_string(),
            false => format!("{SLICE_PATH}?{}", query.join("&")),
        };
        let Some(body) = self.cfg.slice.fetch(path).await else {
            eprintln!("copsd: /api/status Python'a: iç dilim alınamadı");
            return None;
        };
        let mut py = match parse_slice(&body) {
            Ok(Ok(m)) => m,
            Ok(Err(())) => {
                *lock(&self.refused) = Some(Instant::now());
                return None;
            }
            Err(why) => {
                eprintln!("copsd: /api/status Python'a: iç dilim bozuk: {why}");
                return None;
            }
        };
        if let Some(remote) = &self.cfg.remote {
            let by_cwd = self
                .settings
                .load()
                .get("fleet_sort")
                .and_then(Json::as_str)
                == Some("cwd");
            let open: std::collections::HashSet<String> = scan.mirrors.keys().cloned().collect();
            if let Some(rows) = remote.rows(&open, by_cwd) {
                py.insert("remote".into(), Json::Object(rows));
            }
        }
        let me = self.clone();
        match tokio::task::spawn_blocking(move || me.build(&scan, py)).await {
            Ok(Ok(v)) => Some(Arc::new(v)),
            Ok(Err(e)) => {
                eprintln!("copsd: /api/status Python'a: {e}");
                None
            }
            Err(e) => {
                eprintln!("copsd: /api/status Python'a: görev düştü: {e}");
                None
            }
        }
    }
}

impl StatusHook {
    /// `Err` = rota kaydedilmemeli (neden).
    pub fn new(cfg: StatusConfig) -> Result<StatusHook, &'static str> {
        if !cfg.docs.is_read_only() {
            return Err("durum okuyucusu salt okuma kipinde değil");
        }
        if cfg.home.is_empty() {
            return Err("HOME yok");
        }
        let text = |p: &Path| p.to_str().map(str::to_string).ok_or("yol UTF-8 değil");
        let dist = std::path::absolute(&cfg.dist).map_err(|_| "--dist çözülemedi")?;
        let repo = repo_dir(&dist).ok_or("--dist `py/webui/dist` değil")?;
        let paths = Paths {
            claudeops_dir: text(&cfg.state_dir)?,
            home: cfg.home.clone(),
            repo_dir: text(repo)?,
        };
        let docs = Arc::new(StateDocStore::new(cfg.docs.clone()));
        let probe = RealProbe::new(
            paths.clone(),
            cfg.env.clone(),
            RealDeps {
                docs: docs.clone(),
                projects: Arc::new(HomeProjects::new(&paths.home)),
                cost: Arc::new(NoSpawn),
                search: Arc::new(NoSpawn),
                help: Arc::new(HelpCache::default()),
                panel_port: None,
            },
        );
        let models = ModelSources::new(Arc::new(RealModelIo::new(&paths, cfg.env.clone(), docs)));
        let cwd = std::env::current_dir()
            .map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned());
        let usage_dir = paths.ucli_usage_dir();
        let own = paths.usage_write_dir(&usage_dir, &|p| pathexec::realpath(p, &cwd));
        let cost = CostLedger::new(usage_dir, file_cost_settings(paths.settings_json()))
            .with_write_dir(own);
        let shared = Shared {
            settings: SettingsReader::new(StateDir::at(&cfg.state_dir)),
            usage: ModelUsage::new(Path::new(&cfg.home).join(".claude/projects")),
            paths,
            probe,
            models,
            cost,
            local: Mutex::default(),
            cpu: CpuCache::default(),
            scan_cache: cops_procscan::ScanCache::default(),
            seen_settings: Mutex::default(),
            refused: Mutex::default(),
            start: Instant::now(),
            cfg,
        };
        Ok(StatusHook {
            shared: Arc::new(shared),
            inflight: Mutex::default(),
        })
    }

    pub(crate) async fn body(&self) -> Body {
        if lock(&self.shared.refused).is_some_and(|at| at.elapsed() < REFUSAL_TTL) {
            return None;
        }
        let cell = lock(&self.inflight)
            .get_or_insert_with(Default::default)
            .clone();
        let body = cell
            .get_or_init(|| self.shared.clone().compute())
            .await
            .clone();
        let mut slot = lock(&self.inflight);
        if slot.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cell)) {
            *slot = None;
        }
        body
    }
}

impl StatusHook {
    /// `web._prewarm_status`: sunucu açılırken `/api/status` gövdesini bir kez hesaplatıp önbellekleri (model listeleri,
    /// `needs_ho`, bağlam) ısıtır. Sonuç atılır; hata/ret sessizce `false` (Python: `diag_log("status_prewarm_failed")`, sonuç
    /// gözlenemez). Süren hesapla birleşir (yarışta ikinci hesap açılmaz).
    pub async fn prewarm(&self) -> bool {
        self.body().await.is_some()
    }
}

impl RouteHook for StatusHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == STATUS_PATH && query_is_local(&view.raw_query))
            .then_some(0)
    }

    /// Vekil [`RouteHook::handle_or_pass`]i çağırır; buraya yalnız yanlış kayıtta gelinir.
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            if !self
                .shared
                .cfg
                .token
                .authorized(&view.raw_query, view.header("authorization"))
            {
                return None;
            }
            let body = self.body().await?;
            Some(RouteResponse {
                status: 200,
                headers: vec![(
                    "Content-Type".into(),
                    "application/json; charset=utf-8".into(),
                )],
                body: body.to_vec(),
            })
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_rules() {
        for ok in [
            "",
            "token=x",
            "token=x&lang=en",
            "host=local",
            "host=&lang=tr",
        ] {
            assert!(query_is_local(ok), "{ok}");
        }
        for no in [
            "host=node_b",
            "x=1",
            "token=a&host=local&host=u",
            "h%6Fst=u",
            "host=loc%61l",
        ] {
            assert!(!query_is_local(no), "{no}");
        }
    }

    #[test]
    fn repo_from_dist() {
        assert_eq!(
            repo_dir(Path::new("/r/py/webui/dist")),
            Some(Path::new("/r"))
        );
        assert_eq!(repo_dir(Path::new("/r/dist")), None);
    }

    #[test]
    fn remote_rows_merge_like_python() {
        let rows = |t: &str| Json::parse(t).unwrap();
        let local = rows(
            r#"[{"name": "b", "cwd": "/1", "host": "local"}, {"name": "D", "cwd": "/0", "host": "local"}]"#,
        );
        let remote = rows(
            r#"[{"name": null, "cwd": "/9"}, {"name": "B", "cwd": "/1", "host": "u"}, {"name": "c"}]"#,
        );
        let order = |by_cwd| {
            let Json::Array(a) = merge_rows(local.clone(), remote.clone(), by_cwd).unwrap() else {
                panic!("dizi değil")
            };
            a.iter()
                .map(|r| {
                    pyjson::dumps(r.get("name").unwrap())
                        + r.get("host").and_then(Json::as_str).unwrap_or("-")
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        // eşit anahtarda yerel önce (kararlı sıralama)
        assert_eq!(order(false), r#"null- "b"local "B"u "c"- "D"local"#);
        assert_eq!(order(true), r#""c"- "D"local "b"local "B"u null-"#);
    }
}
