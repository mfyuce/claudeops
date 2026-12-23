//! `GET /api/cli/status` YEREL dalı (rsremote, TODO "Rust dalga 4"; anahtar `front_cli_status_local`, varsayılan KAPALI): Python
//! `web.py` + `cli_install.all_cli_status`. `claude`/`codex`/`copilot`/`agy` için PATH'te/`provider_bin` geçersiz kılmasında var mı,
//! claudeops mu kurdu. Salt okuma (`settings.json`); kurulum ayrı modülde ([`crate::cli_install`], ayrı anahtar). Uzak `host` isteği
//! B3a vekilinin (`get_also` ikinci aday) işidir; bu kanca yalnız yerel istekleri üstlenir.
//!
//! `shutil.which` birebir taklit edilir (Python 3.10 sözleşmesi): yol ayırıcılı ad doğrudan denetlenir; aksi halde `PATH` (yoksa
//! `/bin:/usr/bin`, boşsa hiçbiri) sırayla, boş öğe bulunulan dizin; ölçüt: var + `access(X_OK)` + dizin DEĞİL. NOT: `PATH`
//! copsd sürecinin ortamıdır (Python panel süreciyle aynı kullanıcı oturum ortamı olmalı; farklıysa sonuç farklıdır).
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::pycompat;
use cops_state::Json;
use serde_json::{json, Map, Value};
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const PATH: &str = "/api/cli/status";
pub const ACTIVATION_FILE: &str = "front_cli_status_local";
/// Python `cli_install.ALL_CLIS`.
pub const ALL_CLIS: [&str; 4] = ["claude", "codex", "copilot", "agy"];
const INSTALLABLE: [&str; 4] = ["claude", "codex", "copilot", "agy"];

pub fn enabled(state_dir: &Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

fn access_check(p: &str) -> bool {
    let path = Path::new(p);
    if !path.exists() || path.is_dir() {
        return false;
    }
    let Ok(c) = CString::new(p) else {
        return false;
    };
    // SAFETY: `c` geçerli NUL sonlu dizgidir; `access` yalnız okur.
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

/// `shutil.which(cmd)` (Python 3.10, POSIX).
pub fn which(cmd: &str, path_env: Option<&str>) -> Option<String> {
    if cmd.contains('/') {
        return access_check(cmd).then(|| cmd.to_string());
    }
    let path = path_env.unwrap_or("/bin:/usr/bin");
    if path.is_empty() {
        return None;
    }
    let mut seen: Vec<&str> = Vec::new();
    for dir in path.split(':') {
        if seen.contains(&dir) {
            continue;
        }
        seen.push(dir);
        let name = if dir.is_empty() {
            cmd.to_string()
        } else {
            PathBuf::from(dir).join(cmd).to_string_lossy().into_owned()
        };
        if access_check(&name) {
            return Some(name);
        }
    }
    None
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Saf çekirdek. `settings`: `settings.json` içeriği (okunamayan/nesne değil = `{}`). `None` = Python'a bırak
/// (`cli_managed` nesne olmayan doğru değer: Python `AttributeError` verirdi).
pub fn all_status(settings: &Value, path_env: Option<&str>, home: Option<&str>) -> Option<Value> {
    let bins = settings.get("provider_bin").and_then(Value::as_object);
    let managed_doc = match settings.get("cli_managed") {
        Some(v) if truthy(v) => Some(v.as_object()?),
        _ => None,
    };
    let mut clis = Map::new();
    for name in ALL_CLIS {
        let override_raw = bins
            .and_then(|b| b.get(name))
            .and_then(Value::as_str)
            .map_or("", pycompat::strip);
        let on_path = which(name, path_env);
        let managed = managed_doc.and_then(|m| m.get(name)).is_some_and(truthy);
        let override_path = (!override_raw.is_empty())
            .then(|| {
                which(
                    &cops_state::paths::expanduser_with(override_raw, home),
                    path_env,
                )
            })
            .flatten();
        let found = override_path.clone().or(on_path);
        clis.insert(
            name.to_string(),
            json!({
                "cli": name,
                "found": found.is_some(),
                "path": found,
                "override_invalid": !override_raw.is_empty() && override_path.is_none(),
                "managed_by_claudeops": managed,
                "installable": INSTALLABLE.contains(&name),
                "manual_url": null,
            }),
        );
    }
    Some(json!({"ok": true, "clis": Value::Object(clis)}))
}

/// `settings.json` oku (`load_settings`: yok/bozuk/nesne değil = varsayılanlar, bu uçta ilgili anahtar yok).
pub fn read_settings(state_dir: &Path) -> Value {
    std::fs::read_to_string(state_dir.join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

pub struct CliStatusHook {
    pub state_dir: PathBuf,
    pub home: Option<String>,
}

impl CliStatusHook {
    pub fn new(state_dir: PathBuf, home: Option<String>) -> CliStatusHook {
        CliStatusHook { state_dir, home }
    }
}

impl RouteHook for CliStatusHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET"
            && view.path == PATH
            && cops_ep_state::local_host(&view.raw_query)
            && !crate::has_fwd_header(view))
        .then_some(64 * 1024)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(503, "cli status unavailable") })
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, _view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let (dir, home) = (self.state_dir.clone(), self.home.clone());
        Box::pin(async move {
            let v = tokio::task::spawn_blocking(move || {
                let path = std::env::var("PATH").ok();
                all_status(&read_settings(&dir), path.as_deref(), home.as_deref())
            })
            .await
            .ok()??;
            let j = Json::parse(&v.to_string()).ok()?;
            Some(crate::respond(200, &j))
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(15)
    }
}

pub type Shared = Arc<CliStatusHook>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_rules() {
        assert_eq!(which("sh", Some("")), None);
        assert!(which("sh", Some("/nonexistent:/bin:/usr/bin")).is_some());
        assert!(which("/bin/sh", Some("")).is_some());
        assert_eq!(which("/bin", None), None); // dizin
        assert_eq!(which("yok-boyle-bir-arac", None), None);
    }

    #[test]
    fn managed_non_object_goes_to_python() {
        assert!(all_status(&json!({"cli_managed": [1]}), Some(""), None).is_none());
        assert!(all_status(&json!({"cli_managed": []}), Some(""), None).is_some());
        assert!(all_status(&json!({"cli_managed": "x"}), Some(""), None).is_none());
    }
}
