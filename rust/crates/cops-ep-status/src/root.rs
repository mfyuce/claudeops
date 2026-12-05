//! Kökün sağlayıcı/izleme alanları (D2a-2b): `cli_options`, `ucli_cost`, `model_usage`, `remote_desktop`.
//!
//! SALT OKUMA: `remote_desktop`ta Python'un yetim temizliği (pid/token dosyası silme, süreç öldürme) YOK.
use crate::model_usage::ModelUsage;
use crate::{object, StatusError};
use cops_procscan::procfs::ProcFs;
use cops_procscan::Config;
use cops_providers::provider::Providers;
use cops_providers::real::ledger::CostLedger;
use cops_providers::{Cli, ModelSources, Paths, Probe, Settings};
use cops_state::roster::PROVIDERS;
use cops_state::{Json, Map};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

const DAEMON_NAMES: [&str; 2] = ["uzakgoz", "screenshare"];
const PORT_TIMEOUT: Duration = Duration::from_millis(300);
/// `ucli_cost.state` anahtar sırası.
const COST_KEYS: [&str; 15] = [
    "today_usd",
    "cap_usd",
    "pct",
    "cache_ttl",
    "by_session",
    "rate_1h_usd",
    "rate_15m_usd",
    "credit_total_usd",
    "spent_total_usd",
    "credit_left_usd",
    "credit_since",
    "credit_until",
    "days_left",
    "daily_budget_usd",
    // by_session öğesi
    "session",
];

/// Kök alanların kaynakları. `models`, `cost`, `usage` süreç başına TEK örnek (önbellekleri onlardadır).
pub struct RootSources<'a> {
    pub settings: &'a Settings,
    pub paths: &'a Paths,
    pub probe: &'a dyn Probe,
    pub models: &'a ModelSources,
    pub cost: &'a CostLedger,
    pub usage: &'a ModelUsage,
    pub procs: &'a Config,
    /// `CLAUDEOPS_DIR`
    pub state_dir: &'a Path,
}

fn strings<S: AsRef<str>>(items: &[S]) -> Json {
    Json::Array(items.iter().map(|s| s.as_ref().into()).collect())
}

/// `cli_options`. Model listeleri `models`ın TTL önbelleklerinden; soğukta bloklayabilir (agy alt süreci, ucli ağ).
fn cli_options(src: &RootSources<'_>) -> Json {
    let mut out = Map::new();
    for name in PROVIDERS {
        let cli = Cli::parse(name);
        let catalog = src.models.catalog(cli, src.settings, src.paths, src.probe);
        let p = Providers {
            settings: src.settings,
            catalog: &catalog,
            paths: src.paths,
            probe: src.probe,
        };
        out.insert(
            name.to_string(),
            object([
                ("models", strings(&p.model_choices(cli))),
                ("permission_modes", strings(cli.permission_modes())),
                ("effort_levels", strings(cli.effort_levels())),
                ("default_model", p.default_model_for(cli).into()),
                ("default_effort", p.default_effort_for(cli).into()),
                (
                    "default_permission_mode",
                    cli.default_permission_mode().into(),
                ),
                ("cyclable_modes", strings(cli.cyclable_modes())),
            ]),
        );
    }
    Json::Object(out)
}

/// `serde_json` (anahtarları sıralı) -> Python anahtar sırası.
fn ordered(v: &serde_json::Value) -> Result<Json, StatusError> {
    use serde_json::Value;
    Ok(match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by_key(|k| COST_KEYS.iter().position(|c| c == k).unwrap_or(usize::MAX));
            let mut m = Map::new();
            for k in keys {
                m.insert(k.clone(), ordered(&o[k.as_str()])?);
            }
            Json::Object(m)
        }
        Value::Array(a) => Json::Array(a.iter().map(ordered).collect::<Result<_, _>>()?),
        other => Json::parse(&other.to_string())
            .map_err(|_| crate::err("ucli_cost", "değer çevrilemedi"))?,
    })
}

/// `remote_desktop.status` (yalnız PID dosyasından): süreç yaşıyor, bizim ikili, port açık ve token var.
fn remote_desktop(src: &RootSources<'_>) -> Json {
    let running_port = || -> Option<u16> {
        let pid_file = std::fs::read_to_string(src.state_dir.join("remote_desktop.pid")).ok()?;
        let mut parts = pid_file.split_whitespace();
        let (pid, port) = (parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let (pid, port): (u32, u16) = (pid.parse().ok()?, port.parse().ok()?);
        let argv0 = ProcFs::new(&src.procs.proc_root, src.procs.uid)
            .own(pid)?
            .cmdline()
            .into_iter()
            .next()?;
        let base = argv0.rsplit('/').next()?;
        if !DAEMON_NAMES.contains(&base) {
            return None;
        }
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        TcpStream::connect_timeout(&addr, PORT_TIMEOUT).ok()?;
        let token = std::fs::read_to_string(src.state_dir.join("remote_desktop.token")).ok()?;
        (!cops_state::pycompat::strip(&token).is_empty()).then_some(port)
    };
    let port = running_port();
    object([
        ("running", port.is_some().into()),
        ("port", port.map_or(Json::Null, |p| Json::Int(i64::from(p)))),
    ])
}

/// `now` = `time.time()`. Bloklar (alt süreç/ağ/dosya taraması): async bağlamda `spawn_blocking`.
pub fn root_slice(src: &RootSources<'_>, now: f64) -> Result<Map, StatusError> {
    let fields = [
        ("cli_options", cli_options(src)),
        ("ucli_cost", ordered(&src.cost.state(now, true))?),
        ("model_usage", src.usage.summary(now)),
        ("remote_desktop", remote_desktop(src)),
    ];
    Ok(fields
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect())
}
