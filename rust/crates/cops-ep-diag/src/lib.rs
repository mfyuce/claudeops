//! Tanı uçları: `POST /api/diag/spawn-test` (`web._diag_spawn_test`) ve `POST /api/diag/restart-gt` (`web._diag_restart_gt`).
//!
//! İkisi de YEREL-only (host-routed DEĞİL, `web_hosts` başlık notu): gövdedeki `host` yok sayılır. Rust gövde nesne değil/bozuk
//! ya da imzalı iletim başlığı varsa Python'a bırakır. Dış dünya ([`DiagGate`]): gnome-terminal çalıştırma (6 sn zaman aşımı),
//! `xdotool` araması, bekleme, `gnome-terminal-server` süreç taraması, `kill.py` ile kapatma (Python `kill_session(pid,
//! grace=5.0)`), tanı günlüğü ve `/ws` uyandırması. Üretim kapısı copsdev'in işidir (`kill/Spawn` kuralı: yalnız kill.py yolu).
//!
//! `spawn-test`: gerçek pencere açar; `ok = window_found && stderr == ""`. `restart-gt`: açık TÜM gnome-terminal pencerelerini
//! kapatır (tmux oturumları etkilenmez); sunucu yoksa `gt_not_found` hatası (HTTP 200, `ok:false`). Başarıda `/ws` uyandırması
//! (Python `_json_notify`), `spawn-test` uyandırmaz (`_json`).
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{pycompat::strip, Json, Map};
use std::sync::Arc;
use std::time::Duration;

pub const SPAWN_TEST_PATH: &str = "/api/diag/spawn-test";
pub const RESTART_GT_PATH: &str = "/api/diag/restart-gt";
/// Durum dizininde bu dosya varsa (açılışta) `spawn-test` Rust'ta; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_diag_local";
/// `restart-gt` AYRI anahtar (tüm terminal pencerelerini kapatır): `spawn-test`i açmak onu açmaz. VARSAYILAN KAPALI.
pub const RESTART_ACTIVATION_FILE: &str = "front_diag_restart_gt";
const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// `subprocess.run(..., timeout=6)`.
pub const GT_TIMEOUT: Duration = Duration::from_secs(6);
/// `subprocess.run(["xdotool", ...], timeout=5)`.
pub const XDOTOOL_TIMEOUT: Duration = Duration::from_secs(5);
/// `time.sleep(1.5)`: pencerenin xdotool'a görünmesi.
pub const SETTLE: Duration = Duration::from_millis(1500);
/// `kill_session(pid, grace=5.0)`.
pub const KILL_GRACE_SECS: f64 = 5.0;

/// Çalıştırılan komutun sonucu (`capture_output=True, text=True`).
#[derive(Debug, Clone, Default)]
pub struct Out {
    pub stdout: String,
    pub stderr: String,
}

/// `subprocess.run` istisnaları.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunErr {
    /// `FileNotFoundError`.
    NotFound,
    /// `subprocess.TimeoutExpired`.
    Timeout,
}

/// Dış dünya. Üretim uygulaması gerçek terminal açar ve süreç kapatır; test sahtesi hiçbirini yapmaz.
pub trait DiagGate: Send + Sync {
    /// `subprocess.run(argv, capture_output=True, text=True, timeout=timeout)`.
    fn run(&self, argv: &[String], timeout: Duration) -> Result<Out, RunErr>;
    /// `time.sleep`.
    fn sleep(&self, d: Duration);
    /// `secrets.token_hex(4)` (8 küçük onaltılık hane).
    fn token_hex4(&self) -> String;
    /// `_find_gnome_terminal_server()` -> pid (bu kullanıcının, komut satırında `gnome-terminal-server` geçen süreç).
    fn find_gnome_terminal_server(&self) -> Option<u32>;
    /// `kill_session(pid, grace=5.0)` (yalnız kill.py yolu); sonuç aynen yanıta girer.
    fn kill_session(&self, pid: u32, grace_secs: f64) -> Json;
    /// `diag_log(event, **fields)`.
    fn diag_log(&self, event: &str, fields: Vec<(&'static str, Json)>);
    /// `web_ws.notify_status_changed()` (yalnız `restart-gt` başarısında).
    fn wake(&self) {}
}

/// Python'daki komut satırı (`title` rastgele).
pub fn gnome_terminal_argv(title: &str) -> Vec<String> {
    ["gnome-terminal", "--window"]
        .iter()
        .map(|s| s.to_string())
        .chain([format!("--title={title}")])
        .chain(
            ["--", "bash", "-c", "sleep 2"]
                .iter()
                .map(|s| s.to_string()),
        )
        .collect()
}

pub fn xdotool_argv(title: &str) -> Vec<String> {
    ["xdotool", "search", "--name", title]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

fn detail(en: bool, tr: &str, enm: &str) -> Json {
    Json::Str(if en { enm } else { tr }.into())
}

/// `web._diag_spawn_test(lang)`.
pub fn do_spawn_test(g: &dyn DiagGate, en: bool) -> Json {
    let title = format!("cops-diag-{}", g.token_hex4());
    let proc = match g.run(&gnome_terminal_argv(&title), GT_TIMEOUT) {
        Ok(p) => p,
        Err(RunErr::NotFound) => {
            g.diag_log(
                "spawn_test",
                vec![
                    ("ok", Json::Bool(false)),
                    ("detail", Json::Str("gnome-terminal not installed".into())),
                ],
            );
            return obj(vec![
                ("ok", Json::Bool(false)),
                ("stderr", Json::Str(String::new())),
                ("window_found", Json::Bool(false)),
                (
                    "detail",
                    detail(
                        en,
                        "gnome-terminal kurulu değil",
                        "gnome-terminal is not installed",
                    ),
                ),
            ]);
        }
        Err(RunErr::Timeout) => {
            g.diag_log(
                "spawn_test",
                vec![
                    ("ok", Json::Bool(false)),
                    ("detail", Json::Str("gnome-terminal hung >6s".into())),
                ],
            );
            return obj(vec![
                ("ok", Json::Bool(false)),
                ("stderr", Json::Str(String::new())),
                ("window_found", Json::Bool(false)),
                (
                    "detail",
                    detail(
                        en,
                        "gnome-terminal 6s içinde dönmedi (hang)",
                        "gnome-terminal didn't return within 6s (hung)",
                    ),
                ),
            ]);
        }
    };
    let stderr = strip(&proc.stderr).to_string();
    g.sleep(SETTLE);
    let found = match g.run(&xdotool_argv(&title), XDOTOOL_TIMEOUT) {
        Ok(r) => !strip(&r.stdout).is_empty(),
        Err(_) => false,
    };
    let ok = found && stderr.is_empty();
    let cut: String = stderr.chars().take(500).collect();
    g.diag_log(
        "spawn_test",
        vec![
            ("ok", Json::Bool(ok)),
            ("window_found", Json::Bool(found)),
            ("stderr", Json::Str(cut)),
        ],
    );
    obj(vec![
        ("ok", Json::Bool(ok)),
        ("stderr", Json::Str(stderr)),
        ("window_found", Json::Bool(found)),
    ])
}

/// `web._diag_restart_gt(lang)`.
pub fn do_restart_gt(g: &dyn DiagGate, en: bool) -> Json {
    let Some(pid) = g.find_gnome_terminal_server() else {
        return obj(vec![
            ("ok", Json::Bool(false)),
            (
                "error",
                detail(
                    en,
                    "gnome-terminal-server çalışmıyor (zaten kapalı) — bir sonraki spawn otomatik açacak",
                    "gnome-terminal-server isn't running (already down) — the next spawn will start it automatically",
                ),
            ),
            ("code", Json::Str("gt_not_found".into())),
        ]);
    };
    let result = g.kill_session(pid, KILL_GRACE_SECS);
    g.diag_log(
        "gt_restart",
        vec![("pid", Json::Int(pid as i64)), ("result", result.clone())],
    );
    obj(vec![
        ("ok", Json::Bool(true)),
        ("result", result),
        ("pid", Json::Int(pid as i64)),
    ])
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    SpawnTest,
    RestartGt,
}

/// İki uçtan biri.
pub struct DiagHook {
    gate: Arc<dyn DiagGate>,
    which: Which,
}

impl DiagHook {
    pub fn spawn_test(gate: Arc<dyn DiagGate>) -> DiagHook {
        DiagHook {
            gate,
            which: Which::SpawnTest,
        }
    }
    pub fn restart_gt(gate: Arc<dyn DiagGate>) -> DiagHook {
        DiagHook {
            gate,
            which: Which::RestartGt,
        }
    }
}

fn signed_forward(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

impl RouteHook for DiagHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        let want = match self.which {
            Which::SpawnTest => SPAWN_TEST_PATH,
            Which::RestartGt => RESTART_GT_PATH,
        };
        (view.method == "POST" && view.path == want).then_some(BODY_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass_body: çağrılmaz
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let (gate, which) = (self.gate.clone(), self.which);
        Box::pin(async move {
            if signed_forward(&req.view) {
                return None;
            }
            let body = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) | Err(BodyError::Read) => return None,
            };
            let text = std::str::from_utf8(&body).ok()?;
            let data = Json::parse(if text.is_empty() { "{}" } else { text }).ok()?;
            let en = data.as_object()?.get("lang").and_then(Json::as_str) == Some("en");
            let out = tokio::task::spawn_blocking(move || match which {
                Which::SpawnTest => do_spawn_test(&*gate, en),
                Which::RestartGt => {
                    let r = do_restart_gt(&*gate, en);
                    if r.get("ok").and_then(Json::as_bool) == Some(true) {
                        gate.wake();
                    }
                    r
                }
            })
            .await
            .ok()?;
            Some(cops_ep_state::json_response(&out))
        })
    }
}
