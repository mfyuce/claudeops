//! C6c A2: `POST /api/agents/start` saf planlayıcısı (`web_agents._start`; `docs/rs-ep-agents.md` §1.1-§1.3, V10-V16).
//! Doğrulama sırası Python ile bayt bayt aynıdır (model, mode, task, bilinmeyen model, effort, üst çözümü, kayıt ayırma).
//! Yan etkiler [`StartOps`] üzerinden, KAYIT yazımı (`reserve_child`/`update_child`/`mark_stopped`) planlayıcıda (Python
//! `ag.*` ile aynı yer). Gerçek oturum açma [`crate::real_ops::RealAgentOps`] içinde `cops_ep_session::apply_start` ile
//! (TEK oturum açma yolu; kopya yok).
//!
//! Çağrı günlüğü (V14): `reserve` (iç: `name_taken`) -> `emit_child` -> `register` -> `start` -> `update_child(running,
//! last_input_at)` -> `send(görev)`; çağıran başarıda `notify_status_changed`. Başarısızlık (V15): açılış hatası/istisna
//! 502 + `_discard` (`start_failed` + `forget`); görev gitmezse 502 `task_not_delivered` + `stop` + `mark_stopped`.
//!
//! Kilitler: `reserve_child` kendi `ucli_agents.json.lock`unu DÖNMEDEN bırakır; spawn `GuardLock`ı ([`StartOps::start`]
//! içinde) SONRA alınır. İç içe tutma yok.
//!
//! Güvenlik: çocuk adı `<üst>_aj<N>`; ajan token'ı bu modülde HİÇ geçmez (çağıranın kimliği [`Caller`] yalnız üst adıdır);
//! hata/günlük metinlerine girdi gövdesi sızdırılmaz.

use crate::write::{fold_text, stop_failure, AgentOps};
use crate::{catalog, enabled, err, obj, raised, AgentsEnv, Caller, Ctx, Raised, Reply, DISABLED};
use cops_providers::pyfmt::{parse_float, str_of};
use cops_providers::pyjson::Py;
use cops_providers::settings::Settings;
use cops_providers::ucli;
use cops_state::pycompat::strip;
use cops_state::Json;
use std::collections::HashSet;

/// `web_agents._MODES`: istek kipi -> sağlayıcı izin kipi.
const MODES: [(&str, &str); 2] = [("read", "read-only"), ("edit", "allow-edit")];
/// `ucli_agents.DEFAULT_MAX_COST_USD`.
const DEFAULT_MAX_COST_USD: f64 = 2.0;

/// Üst oturumun `ops.sessions()` kaydı (`getattr(psess, ...)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentSession {
    pub cli: String,
    /// `permission_mode` (yoksa/bilinmiyorsa None).
    pub permission_mode: Option<String>,
    pub cwd: String,
    pub pid: Option<u32>,
}

/// `ops.start` başarısızlığı.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartFail {
    /// `{"ok": false, "error": ...}` (boş metin = `start failed`).
    Error(String),
    /// Python istisnası (sınıf adı): yanıt `start failed: <Sınıf>`.
    Raised(String),
}

/// `web._AgentOps`un `start` için gereken yarısı. Çocuk ajanlar HER ZAMAN tam adla ve penceresiz açılır
/// (`_start(fresh=True, hidden=True)`).
pub trait StartOps: AgentOps {
    /// `ops.sessions()` içinden üst oturumun kaydı (çalışmıyorsa None).
    fn parent_session(&self, name: &str) -> Option<ParentSession>;
    /// `ag.read_cmdline(pid)`: üst sürecin argv'si (okunamazsa boş: hiçbir yetki sayılmaz).
    fn read_cmdline(&self, pid: Option<u32>) -> Vec<String> {
        proc_cmdline(pid)
    }
    /// `ops.name_taken(name)`: ad filoda ya da instance kayıtlarında kullanımda mı.
    fn name_taken(&self, name: &str) -> bool;
    /// `authz.emit_child("", parent, name)`: sahiplik üst oturumdan çocuğa. `Err(sınıf adı)`.
    fn emit_child(&self, parent: &str, name: &str) -> Result<(), String>;
    /// `ops.register(name, cwd, model, permission_mode, effort)` (instance kaydı, `origin=agent`). `Err(sınıf adı)`.
    fn register(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        permission_mode: &str,
        effort: &str,
    ) -> Result<(), String>;
    /// `ops.forget(name)` (hata çağıranca yutulur).
    fn forget(&self, name: &str) -> Result<(), String>;
    /// `ops.start(name, model=, permission_mode=, effort=, cli_opts=)` = `_start(fresh=True, hidden=True, cli="ucli")`.
    /// `cwd` = üst oturumun çalışma dizini (Python kayıttan okur: `register` ile aynı değer).
    fn start(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        permission_mode: &str,
        effort: &str,
        cli_opts: &[(String, Py)],
    ) -> Result<(), StartFail>;
    /// `diag_log(event, **fields)` (varsayılan: yok).
    fn diag(&self, _event: &str, _fields: &[(&str, String)]) {}
}

/// `ag.read_cmdline`: `/proc/<pid>/cmdline` (okunamazsa boş).
pub fn proc_cmdline(pid: Option<u32>) -> Vec<String> {
    let Some(pid) = pid.filter(|p| *p > 0) else {
        return Vec::new();
    };
    match std::fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(raw) => raw
            .split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// `ag.parent_caps(argv)`: üst argv'sindeki web/betik yetkileri (`{search, fetch_domains, script}`).
pub fn parent_caps(argv: &[String]) -> Py {
    let (mut search, mut fetch) = (false, false);
    let mut domains: Vec<String> = Vec::new();
    let mut script = String::new();
    for (i, tok) in argv.iter().enumerate() {
        let (flag, eq, inline) = match tok.split_once('=') {
            Some((f, v)) => (f, true, v),
            None => (tok.as_str(), false, ""),
        };
        let val = if eq {
            inline
        } else {
            argv.get(i + 1).map_or("", String::as_str)
        };
        match flag {
            "--search-url" => search = true,
            "--allow-fetch" => fetch = true,
            "--allow-fetch-domain" if !val.is_empty() => domains.push(val.to_string()),
            "--allow-script" => {
                script = if eq {
                    inline.to_string()
                } else {
                    "read".into()
                }
            }
            _ => {}
        }
    }
    let script = if ["", "read", "full"].contains(&script.as_str()) {
        script
    } else {
        "read".into()
    };
    Py::Object(vec![
        ("search".into(), Py::Bool(search)),
        (
            "fetch_domains".into(),
            Py::Array(if fetch {
                domains.into_iter().map(Py::Str).collect()
            } else {
                Vec::new()
            }),
        ),
        ("script".into(), Py::Str(script)),
    ])
}

fn setting_text(settings: &Settings, key: &str) -> String {
    let v = settings.get(key);
    strip(&cops_providers::pyfmt::str_or_empty(v)).to_lowercase()
}

/// `ag.ask_edit_enabled`.
fn ask_edit_enabled(settings: &Settings) -> bool {
    ["on", "1", "true", "yes"].contains(&setting_text(settings, "ucli_agents_ask_edit").as_str())
}

/// `ag.ask_enabled`.
fn ask_enabled(settings: &Settings) -> bool {
    ["on", "1", "true", "yes"].contains(&setting_text(settings, "ucli_agents_ask").as_str())
        || ask_edit_enabled(settings)
}

/// `ag.max_cost_usd`: çocuk başına USD tavanı (varsayılan 2; 0 = yok; bozuk değer varsayılana; en çok 100).
fn max_cost_usd(settings: &Settings) -> f64 {
    let raw = match settings.get("ucli_agents_max_cost_usd") {
        None | Some(serde_json::Value::Null) => return DEFAULT_MAX_COST_USD,
        Some(serde_json::Value::String(s)) if s.is_empty() => return DEFAULT_MAX_COST_USD,
        Some(v) => v,
    };
    match parse_float(&strip(&str_of(raw)).replace(',', ".")) {
        Some(v) if v.is_finite() && v >= 0.0 => v.min(100.0),
        _ => DEFAULT_MAX_COST_USD,
    }
}

/// `str(data.get(key) or "")`.
fn text_of(body: &Py, key: &str) -> String {
    match body.get(key) {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    }
}

/// `POST /api/agents/start {model, effort, task, mode[, parent]}` -> `{ok, name[, effort_ignored, warning]}`.
pub fn plan_start(ctx: &Ctx<'_>, ops: &dyn StartOps, caller: &Caller, body: &Py) -> Reply {
    if !enabled(ctx.env) {
        return err(DISABLED, 403);
    }
    start_inner(ctx.env, ops, caller, body).unwrap_or_else(raised)
}

fn start_inner(
    env: &dyn AgentsEnv,
    ops: &dyn StartOps,
    caller: &Caller,
    body: &Py,
) -> Result<Reply, Raised> {
    let model = strip(&text_of(body, "model")).to_string();
    let asked = strip(&text_of(body, "effort")).to_lowercase();
    let mode = strip(&text_of(body, "mode")).to_lowercase();
    let task = fold_text(body.get("task"));
    if model.is_empty() {
        return Ok(err("model required", 400));
    }
    let Some(permission_mode) = MODES.iter().find(|(k, _)| *k == mode).map(|(_, v)| *v) else {
        return Ok(err("mode must be read or edit", 400));
    };
    if task.is_empty() {
        return Ok(err("task required", 400));
    }
    let settings = env.settings();
    let Some(entry) = catalog(env, &settings).into_iter().find(|e| e.id == model) else {
        return Ok(err(&format!("unknown model: {model}"), 400));
    };
    let mut effort = if asked.is_empty() {
        "medium".to_string()
    } else {
        asked.clone()
    };
    let mut notice: Vec<(&str, Json)> = Vec::new();
    if !entry.efforts.contains(&effort) {
        // hata değil: verilmemiş sayılır (= medium; boş geçerse panel en yüksek ön ayarı uygular)
        effort = if entry.efforts.iter().any(|e| e == "medium") {
            "medium".into()
        } else {
            String::new()
        };
        if !asked.is_empty() {
            let shown: String = asked.chars().take(20).collect();
            ops.diag(
                "ucli_agent_effort_ignored",
                &[("model", model.clone()), ("effort", shown.clone())],
            );
            notice.push(("effort_ignored", Json::from(shown.clone())));
            notice.push((
                "warning",
                Json::from(format!(
                    "effort {} not supported by {model} (supported: {}); ignored, using {}",
                    cops_providers::pyfmt::py_str_repr(&shown),
                    entry.efforts.join(", "),
                    if effort.is_empty() {
                        "the panel default"
                    } else {
                        effort.as_str()
                    }
                )),
            ));
        }
    }
    let parent = match caller {
        Caller::Agent(parent) => parent.clone(),
        Caller::Human => {
            let p = strip(&text_of(body, "parent")).to_string();
            if p.is_empty() {
                return Ok(err(
                    "parent required (panel token callers must name the parent ucli session)",
                    400,
                ));
            }
            p
        }
    };
    if ucli::is_child_name(&parent) {
        return Ok(err("an agent cannot start agents (depth limit 1)", 403));
    }
    let running: HashSet<String> = env.running();
    let psess = if running.contains(&parent) {
        ops.parent_session(&parent)
    } else {
        None
    };
    let Some(psess) = psess.filter(|p| p.cli == "ucli") else {
        return Ok(err("parent session is not running", 409));
    };
    if mode == "edit" && psess.permission_mode.as_deref() != Some("allow-edit") {
        return Ok(err(
            "mode edit requires a parent started with allow-edit",
            403,
        ));
    }
    let cwd = psess.cwd.clone();
    if cwd.is_empty() {
        return Ok(err("parent working directory unknown", 409));
    }

    let cap = max_cost_usd(&settings);
    let mut cli_opts: Vec<(String, Py)> = vec![("service".into(), Py::Str(entry.service.clone()))];
    if ask_enabled(&settings) {
        cli_opts.push(("ask_dir".into(), Py::Bool(true)));
    }
    let parent_argv = ops.read_cmdline(psess.pid);
    // üst `--ask-edit` ile açıldıysa çocuk da onaysız düzenleyemez (genel ayar kapalı olsa bile)
    if mode == "edit"
        && (ask_edit_enabled(&settings) || parent_argv.iter().any(|a| a == "--ask-edit"))
    {
        if !cli_opts.iter().any(|(k, _)| k == "ask_dir") {
            cli_opts.push(("ask_dir".into(), Py::Bool(true)));
        }
        cli_opts.push(("ask_edit".into(), Py::Bool(true)));
        cli_opts.push(("permission_mode".into(), Py::Str("allow-edit".into())));
    }
    if cap > 0.0 {
        cli_opts.push(("max_cost_usd".into(), Py::Float(cap)));
    }
    let caps = parent_caps(&parent_argv);
    let fields = vec![
        ("cwd".to_string(), Py::Str(cwd.clone())),
        ("model".to_string(), Py::Str(model.clone())),
        ("service".to_string(), Py::Str(entry.service.clone())),
        ("effort".to_string(), Py::Str(effort.clone())),
        ("mode".to_string(), Py::Str(mode.clone())),
        ("max_cost_usd".to_string(), Py::Float(cap)),
        ("parent_caps".to_string(), caps),
    ];
    // Kayıt kilidi `reserve_child` dönmeden bırakılır; spawn kilidi (`ops.start` içinde) SONRA alınır.
    let name = match env
        .registry()
        .reserve_child(&parent, &running, &|n| ops.name_taken(n), fields)
    {
        Ok(name) => name,
        Err(e) if e.is_limit() => return Ok(err(&e.message(), 429)),
        Err(e) => return Err(Raised(e.message())),
    };
    let opened: Result<(), String> = (|| {
        let failed = |class: String| format!("start failed: {class}");
        ops.emit_child(&parent, &name).map_err(failed)?;
        ops.register(&name, &cwd, &model, permission_mode, &effort)
            .map_err(failed)?;
        match ops.start(&name, &cwd, &model, permission_mode, &effort, &cli_opts) {
            Ok(()) => Ok(()),
            Err(StartFail::Raised(class)) => Err(failed(class)),
            Err(StartFail::Error(e)) if e.is_empty() => Err("start failed".to_string()),
            Err(StartFail::Error(e)) => Err(e),
        }
    })();
    if let Err(msg) = opened {
        // `_discard`: kayıt `start_failed`, instance unutulur (hata yutulur)
        env.registry()
            .mark_stopped(&name, "start_failed")
            .map_err(Raised)?;
        let _ = ops.forget(&name);
        return Ok(err(&msg, 502));
    }
    env.registry()
        .update_child(
            &name,
            vec![
                ("status".to_string(), Py::Str("running".into())),
                ("last_input_at".to_string(), Py::Float(env.now())),
            ],
        )
        .map_err(Raised)?;
    if ops.send(&name, &task).is_err() {
        match stop_failure(ops.stop(&name), || Ok(env.running().contains(&name))) {
            // çocuk hâlâ canlı olabilir: "running" kalsın ki sınır, tavan ve üst kapanışı onu görsün
            Some(why) => ops.diag(
                "ucli_agent_stop_failed",
                &[
                    ("name", name.clone()),
                    ("error", why.chars().take(80).collect()),
                ],
            ),
            None => env
                .registry()
                .mark_stopped(&name, "task_not_delivered")
                .map_err(Raised)?,
        }
        return Ok(err(
            "agent started but the task could not be delivered",
            502,
        ));
    }
    ops.diag(
        "ucli_agent_started",
        &[
            ("name", name.clone()),
            ("parent", parent),
            ("model", model),
            ("mode", mode),
        ],
    );
    let mut pairs = vec![("ok", Json::Bool(true)), ("name", Json::from(name))];
    pairs.extend(notice);
    Ok(Reply {
        body: obj(pairs),
        status: 200,
    })
}
