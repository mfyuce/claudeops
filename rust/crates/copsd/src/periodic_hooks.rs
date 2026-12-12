//! C7: devredilmiş periyodik işlerin gerçek bağları (`cops_periodic::exec::Hooks`). `cops-periodic` sağlayıcı/HTTP bağımlılığı taşımaz;
//! bağları copsd kurar. `model_watch`: Python `provider.model_choices()` ile aynı kaynak (`cops-providers` `ModelSources` + `Providers`).
use cops_hosts::{guard, Caller, GetOpts, HostClient, HostRecord};
use cops_periodic::exec::Hooks;
use cops_periodic::host_probe::HostProbeHooks;
use cops_providers::cost::CostRefusal;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::modelio::RealModelIo;
use cops_providers::real::probe::{CostGate, HomeProjects, SearchUrl};
use cops_providers::real::{Env, RealDeps, RealProbe};
use cops_providers::{Cli, ModelSources, Paths, Providers, Settings};
use cops_state::{StateDir, StateDocs};
use std::path::Path;
use std::sync::Arc;

/// Başlatma kapısı değildir: model listesi okuması hiçbir başlatma payı ayırmaz.
pub(crate) struct NoSpawn;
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

/// `dist` = `<depo>/py/webui/dist`; depo kökü bundan türetilir (yoksa `None`: model_watch bağı kurulmaz, iş koşmaz).
fn repo_dir(dist: &Path) -> Option<&Path> {
    dist.ends_with("py/webui/dist")
        .then(|| dist.ancestors().nth(3))
        .flatten()
}

/// `model_watch` için `fetch`: sağlayıcı adı -> model kimlikleri (yanıt yoksa boş). Süreç başına tek `ModelSources` (önbellek onda).
fn model_fetch(
    state_dir: &Path,
    home: &str,
    repo: &Path,
) -> Option<cops_periodic::exec::ModelFetch> {
    let paths = Paths {
        claudeops_dir: state_dir.to_str()?.to_string(),
        home: home.to_string(),
        repo_dir: repo.to_str()?.to_string(),
    };
    let env = Env::process();
    let docs = Arc::new(StateDocStore::new(Arc::new(StateDocs::new(StateDir::at(
        state_dir,
    )))));
    let models = ModelSources::new(Arc::new(RealModelIo::new(
        &paths,
        env.clone(),
        docs.clone(),
    )));
    let deps = RealDeps {
        docs,
        projects: Arc::new(HomeProjects::new(&paths.home)),
        cost: Arc::new(NoSpawn),
        search: Arc::new(NoSpawn),
        help: Arc::new(HelpCache::default()),
        panel_port: None,
    };
    let probe = RealProbe::new(paths.clone(), env, deps);
    Some(Box::new(move |name: &str| {
        let cli = Cli::parse(name);
        // Ayar her taramada taze okunur (Python `load_settings`).
        let settings = Settings::from_json(
            &std::fs::read_to_string(paths.settings_json()).unwrap_or_default(),
        );
        let catalog = models.catalog(cli, &settings, &paths, &probe);
        Providers {
            settings: &settings,
            catalog: &catalog,
            paths: &paths,
            probe: &probe,
        }
        .model_choices(cli)
    }))
}

/// `host_probe` bağı: Python `probe_url` (önce `/api/session/facts?names=`, eski host 404 verirse `/api/status`). Süreç başına tek `HostClient`,
/// kendi küçük çalışma zamanında (yoklama iş parçacıkları tokio bağlamında değildir). Kayıtlı host yok = hiç ağ yok.
fn host_probe_hooks(state_dir: &Path) -> Option<HostProbeHooks> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("copsd-hostprobe")
        .build()
        .ok()?;
    let client = HostClient::default(); // kurulum eşzamansız bağlam GEREKTİRMEZ (burada zaten tokio bağlamındayız: block_on yasak)
    let (rt, client) = (Arc::new(rt), Arc::new(client));
    let settings_file = state_dir.join("settings.json");
    let ports = move || {
        let setting = std::fs::read_to_string(&settings_file)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("host_loopback_ports")?.as_str().map(str::to_string));
        guard::reach_loopback_ports(setting.as_deref())
    };
    let get = move |url: &str, token: &str, path: &str, query: &[(&str, &str)]| {
        let rec = HostRecord::from_value(&serde_json::json!({
            "name": "probe", "base_url": url, "token": token,
        }));
        let (rt, client) = (rt.clone(), client.clone());
        let (path, query): (String, Vec<(String, String)>) = (
            path.to_string(),
            query
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
        rt.block_on(async move {
            let Some(rec) = rec else {
                return (serde_json::json!({"error": "bad url"}), 0u16);
            };
            let q: Vec<(&str, &str)> = query
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            client
                .proxy_get(
                    std::slice::from_ref(&rec),
                    "probe",
                    &path,
                    &q,
                    GetOpts {
                        dedup: false,
                        timeout: Some(std::time::Duration::from_secs_f64(PROBE_TIMEOUT_S)),
                    },
                    Caller::Unbound,
                )
                .await
        })
    };
    let probe = move |url: &str, token: &str| -> (Option<f64>, String) {
        let t0 = std::time::Instant::now();
        let (body, status) = get(url, token, "/api/session/facts", &[("names", "")]);
        if status == 200 && body.get("sessions").is_some() {
            return (Some(t0.elapsed().as_secs_f64()), String::new());
        }
        if status == 404 {
            let t1 = std::time::Instant::now();
            let (body, status) = get(url, token, "/api/status", &[]);
            if (200..300).contains(&status) && body.get("sessions").is_some_and(|s| s.is_array()) {
                return (Some(t1.elapsed().as_secs_f64()), String::new());
            }
            return (
                None,
                body.get("error")
                    .and_then(|e| e.as_str())
                    .map_or_else(|| "no status".to_string(), str::to_string),
            );
        }
        let err = body
            .get("error")
            .and_then(|e| e.as_str())
            .map(str::to_string);
        (
            None,
            err.unwrap_or_else(|| {
                if status != 0 {
                    format!("http {status}")
                } else {
                    "unreachable".to_string()
                }
            }),
        )
    };
    Some(HostProbeHooks {
        probe: Box::new(probe),
        allowed: Box::new(move |base, cand| guard::candidate_allowed(base, cand, &ports())),
    })
}

const PROBE_TIMEOUT_S: f64 = 3.0;

/// Çalışma kancaları. Bağ kurulamayan iş koşmaz (`NotReady`).
pub fn hooks(state_dir: &Path, home: &str, dist: Option<&Path>) -> Hooks {
    Hooks {
        model_fetch: dist
            .and_then(repo_dir)
            .and_then(|r| model_fetch(state_dir, home, r)),
        host_probe: host_probe_hooks(state_dir),
        usage: crate::periodic_usage::Config::system(state_dir, home).hooks(),
        // `memory_prv` + `disk_clean`: gerçek ev, `/tmp`, `/proc`, `statvfs("/")`. Devir kaydı yoksa hiçbir şey koşmaz.
        heavy: Path::new(home)
            .is_absolute()
            .then(|| cops_periodic::exec::HeavyHooks::system(Path::new(home))),
        // `chat_backup`: READY'de DEĞİL (`exec::WIRED_NOT_READY`); bağ kurulur, `NoHooks` `dump_db` açıkken `Unsupported` verir.
        chat_backup: dist
            .and_then(repo_dir)
            .and_then(|r| r.to_str())
            .map(|r| chat_hooks(state_dir, home, r)),
    }
}

/// Yerel panelin dinlediği adres (`copsd` dış adresi; ön sunucu kapalıyken Python aynı adreste): `PanelTransport` buraya konuşur, `host=` ile uzağa vekiller.
const PANEL_ADDR: &str = "127.0.0.1:8765";

/// `chat_backup` bağı: yerel döküm + rclone (`RealSys`) + panel aktarımı. Token `<durum dizini>/web.token`dan istek anında okunur; dosya yoksa
/// `remote_pull` hata olarak raporlanır (iş yine Python'a devredilmez). READY'ye alma kararı ayrı (`exec::WIRED_NOT_READY`).
pub fn chat_hooks(state_dir: &Path, home: &str, repo: &str) -> cops_periodic::exec::ChatHooks {
    let mut c = cops_periodic::exec::ChatHooks::system(home, repo);
    let token = state_dir.join("web.token");
    let dump = cops_periodic::chat_dump::LocalDump::for_home(home)
        .with_claudeops_dir(&state_dir.to_string_lossy())
        .with_rclone(
            Box::new(cops_periodic::chat_backup_run::RealSys::default()),
            &c.hostname,
        )
        .with_transport(Box::new(move |host, session| {
            let addr: std::net::SocketAddr = PANEL_ADDR.parse().expect("sabit adres");
            Box::new(cops_loopback::PanelTransport {
                client: cops_loopback::Client::new(addr, token.clone()),
                host: host.to_string(),
                session: session.to_string(),
            })
        }));
    c.hooks = Box::new(dump);
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dilim 11 bağları: ağır işler yalnız mutlak evle, `chat_backup` yalnız `<depo>/py/webui/dist` ile kurulur; hiçbiri iş koşturmaz
    /// (devir kaydı yoksa `tick` hiçbir şey yapmaz). Gerçek ev/`/tmp`'ye dokunulmaz: yalnız kurucu denenir.
    #[test]
    fn heavy_and_chat_hooks_wiring() {
        let td = tempfile::tempdir().unwrap();
        let sd = td.path().join("state");
        std::fs::create_dir_all(&sd).unwrap();
        let home = td.path().join("home");
        let dist = td.path().join("repo/py/webui/dist");
        let h = hooks(&sd, home.to_str().unwrap(), Some(&dist));
        let heavy = h.heavy.as_ref().expect("mutlak ev: ağır bağ kurulur");
        assert_eq!(heavy.home, home);
        assert_eq!(heavy.tmp_root, Path::new("/tmp"));
        assert_eq!(heavy.proc_root, Path::new("/proc"));
        let chat = h
            .chat_backup
            .as_ref()
            .expect("dist var: chat_backup bağı kurulur");
        assert_eq!(chat.home, home.to_str().unwrap());
        assert_eq!(chat.repo_dir, td.path().join("repo").to_str().unwrap());
        // fabrikalı bağ: aktarım var (token dosyası yok: istek anında Token hatası, bağlantı bile kurulmaz), rclone kapısı var
        let r = chat.hooks.remote_pull(
            "yuhem",
            "shell_yuhem",
            "20261212",
            td.path().join("o.tgz").to_str().unwrap(),
        );
        assert!(
            r.is_ok_and(|p| !p.ok && !p.skipped),
            "Unsupported değil, token yok hatası"
        );
        assert!(!cops_periodic::exec::READY.contains(&"chat_backup"));
        // göreli ev ve dist yok: bağ kurulmaz (iş NotReady)
        let h = hooks(&sd, "home", None);
        assert!(h.heavy.is_none() && h.chat_backup.is_none());
        // devir kaydı yok: tick hiçbir iş koşturmaz
        let st = cops_periodic::state::State::open(&sd.join("periodic.db")).unwrap();
        let ran = cops_periodic::exec::tick_with(
            &cops_state::StateDir::at(&sd),
            &st,
            1.7e9,
            &hooks(&sd, home.to_str().unwrap(), Some(&dist)),
        );
        assert!(ran.is_empty());
    }
}
