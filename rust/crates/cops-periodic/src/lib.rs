//! Dalga 3 C7: periyodik işler (`docs/rs-periodic.md`). İlk dilim [`schedule`]: Python `periodic.py` zamanlama kuralları.
pub mod api;
pub mod api_balance;
pub mod chat_backup;
pub mod chat_backup_run;
pub mod chat_dump;
mod chat_dump_nonprint;
pub mod chat_index;
pub mod chat_ingest;
pub mod chat_pull;
pub mod config;
pub mod disk_clean;
pub mod exec;
pub mod handover;
pub mod host_probe;
pub mod memory_prv;
pub mod metrics_push;
pub mod model_freshness;
pub mod model_watch;
pub mod notify;
pub mod orphan;
pub mod schedule;
pub mod state;
pub mod usage_fresh;
pub mod usage_poll;
pub mod usage_refresh;
pub mod usage_state;
pub mod usage_tui;

use cops_state::json::{Json, Map};

/// Python `periodic_state.json` (`load_state`: sözlük değilse/bozuksa `{}`). Dosya var ama Rust ayrıştıramıyorsa `Unsupported`.
pub fn state_json(dir: &cops_state::StateDir) -> Result<Map, schedule::Unsupported> {
    match std::fs::read_to_string(dir.join("periodic_state.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(_) => Ok(Map::new()),
        Ok(t) => match Json::parse(&t) {
            Ok(Json::Object(m)) => Ok(m),
            Ok(_) => Ok(Map::new()),
            Err(_) if t.trim().is_empty() => Ok(Map::new()),
            Err(_) => Err(schedule::Unsupported),
        },
    }
}
