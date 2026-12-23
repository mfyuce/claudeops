//! C8d G8d: beyin oturumunun yaşam döngüsü (`web_steward.brain_start`, `brain_stop`, `brain_restart_for_stuck_input`; `http_brain` =
//! [`brain_control`]). KARAR mantığı burada, dış dünya (oturum tarama, spawn, `kill.py` durdurma, bildirim, günlük, bekleme) [`BrainPorts`]
//! arkasında: gerçek bağ copsd/engine tarafında (`SetPorts::brain_control`, `CtlPorts::brain_start`). DURDURMA YALNIZ `act_stop`
//! portu (`kill.py` yolu): bu crate süreç öldürmez. Anahtar KAPALI, canlı yok.
//!
//! Python istisnaları: `Err(metin)` = Python'da istisna yayılırdı (çağıran Python'a devreder / 500). `spawn_locked` `ValueError`ı yalnız
//! ucli dışında yayılır (`_apply_cli_opts` reddi ucli'ye özgü). Bilinçli fark: yok (çağrı SIRASI ve günlük alanları Python ile eşit;
//! `parity/brainlife_golden.py`).
use crate::brainws;
use cops_state::Json;
use serde_json::{json, Map, Value};

/// `brain_start` + `brain_stop` + restart'ın baktığı `Config` alanları.
#[derive(Debug, Clone)]
pub struct BrainCfg {
    pub sid: String,
    pub role: String,
    pub enabled: bool,
    pub brain_name: String,
    pub brain_cli: String,
    pub brain_model: String,
    pub brain_effort: String,
    pub brain_permission: String,
}

/// `spawn_session` reddi.
#[derive(Debug, Clone, PartialEq)]
pub enum SpawnErr {
    /// `TimeoutError` (guard kilidi ya da spawn): `{"ok": False, "error": str(e)}`.
    Timeout(String),
    /// `ValueError` (ucli `_apply_cli_opts` reddi).
    Value(String),
    /// Başka istisna: yayılır.
    Other(String),
}

/// Çözülmüş sağlayıcı (`cli = cfg.brain_cli if in PROVIDERS else DEFAULT_CLI`).
#[derive(Debug, Clone)]
pub struct Provider {
    pub cli: String,
    pub default_model: String,
    pub default_effort: String,
    pub permission_modes: Vec<String>,
}

pub struct SpawnReq<'a> {
    pub name: &'a str,
    pub cwd: &'a str,
    pub model: &'a str,
    pub mode: &'a str,
    pub effort: &'a str,
    pub fresh: bool,
    pub cli: &'a str,
    /// `Some(..)` yalnız ucli (`extra["cli_opts"] = opts or None`); iç `None` = boş seçenek.
    pub cli_opts: Option<Option<&'a Map<String, Value>>>,
}

/// Dış dünya.
pub trait BrainPorts {
    /// `_running(name) is not None`.
    fn running(&mut self, name: &str) -> bool;
    /// `_session_waiting(_running(name))` (çalışan oturum için; "" = beklemiyor).
    fn session_waiting(&mut self, name: &str) -> String;
    /// `ensure_workspace(cfg)`; `Err` = OSError (yayılır).
    fn ensure_workspace(&mut self) -> Result<(), String>;
    /// `sw.paths_for(sid).workspace`.
    fn workspace(&mut self) -> String;
    fn provider(&mut self, brain_cli: &str) -> Provider;
    /// `_brain_ucli_opts(cfg, provider, model, workspace)` -> `(opts, model, err)`.
    fn ucli_opts(&mut self, model: &str, workspace: &str) -> (Map<String, Value>, String, String);
    fn now(&mut self) -> f64;
    /// `inst_mod.record_instance(name, blueprint=None, cwd, cli, model, permission_mode, effort, origin="steward")`.
    fn record_instance(
        &mut self,
        name: &str,
        cwd: &str,
        cli: &str,
        model: &str,
        mode: &str,
        effort: &str,
    );
    /// `with guard_lock(timeout=60): _scan_invalidate(); spawn_session(.., mcp_server=brain_spec(sid), display=detect_display())`.
    fn spawn_locked(&mut self, req: &SpawnReq) -> Result<String, SpawnErr>;
    fn mark_started(&mut self, name: &str, cli: &str, model: &str, mode: &str, effort: &str);
    fn wait_ready(&mut self, name: &str, cli: &str) -> bool;
    fn scan_invalidate(&mut self);
    /// `sw.log_event(event, paths=sid, **fields)`.
    fn log_event(&mut self, event: &str, fields: Vec<(&str, Value)>);
    /// `_verify_brain_mcp(cfg, since)`.
    fn verify_mcp(&mut self, since: f64) -> bool;
    fn notify(&mut self, text: &str);
    /// `_brain_close_note(cfg)`.
    fn close_note(&mut self) -> bool;
    /// `_act("stop", name, lang=lang, exact=True)` (`kill.py` yolu): yalnız TAM ad; yoksa `error: "no_exact_match"`.
    fn act_stop(&mut self, name: &str) -> Value;
    fn sleep(&mut self, secs: f64);
}

fn truthy(v: &Value, k: &str) -> bool {
    v.get(k).is_some_and(cops_steward_core::pyc::truthy)
}

/// `brain_start(cfg, fresh, _mcp_retry)`.
pub fn brain_start(
    cfg: &BrainCfg,
    p: &mut dyn BrainPorts,
    fresh: bool,
    mcp_retry: bool,
) -> Result<Value, String> {
    if cfg.role == "reviewer" {
        return Ok(
            json!({"ok": false, "error": format!("steward {} is a reviewer; it has no brain session", cfg.sid)}),
        );
    }
    if cfg.sid != "default" && !cfg.enabled {
        return Ok(
            json!({"ok": false, "error": format!("steward {} is disabled; its brain is not started", cfg.sid)}),
        );
    }
    if let Some(bad) = cops_state::steward_settings::brain_name_error(&cfg.sid, &cfg.brain_name) {
        p.log_event(
            "brain_start_refused",
            vec![("name", json!(cfg.brain_name)), ("error", json!(bad))],
        );
        return Ok(json!({"ok": false, "error": bad}));
    }
    if p.running(&cfg.brain_name) {
        return Ok(json!({"ok": true, "started": false, "name": cfg.brain_name}));
    }
    p.ensure_workspace()?;
    let workspace = p.workspace();
    let prov = p.provider(&cfg.brain_cli);
    let cli = prov.cli.clone();
    let mut model = if !cfg.brain_model.is_empty() {
        cfg.brain_model.clone()
    } else if cli == "ucli" {
        String::new()
    } else {
        prov.default_model.clone()
    };
    let effort = if cfg.brain_effort.is_empty() {
        prov.default_effort.clone()
    } else {
        cfg.brain_effort.clone()
    };
    let mut mode = prov
        .permission_modes
        .first()
        .cloned()
        .unwrap_or_else(|| "auto".to_string());
    if cli == "ucli" && prov.permission_modes.contains(&cfg.brain_permission) {
        mode = cfg.brain_permission.clone();
    }
    let mut cli_opts: Option<Option<Map<String, Value>>> = None;
    if cli == "ucli" {
        let (opts, m, err) = p.ucli_opts(&model, &workspace);
        model = m;
        if !err.is_empty() {
            p.log_event(
                "brain_start_refused",
                vec![("name", json!(cfg.brain_name)), ("error", json!(err))],
            );
            return Ok(json!({"ok": false, "error": err}));
        }
        cli_opts = Some(if opts.is_empty() { None } else { Some(opts) });
    }
    let t_spawn = p.now();
    p.record_instance(&cfg.brain_name, &workspace, &cli, &model, &mode, &effort);
    let req = SpawnReq {
        name: &cfg.brain_name,
        cwd: &workspace,
        model: &model,
        mode: &mode,
        effort: &effort,
        fresh,
        cli: &cli,
        cli_opts: cli_opts.as_ref().map(Option::as_ref),
    };
    let kind = match p.spawn_locked(&req) {
        Ok(k) => k,
        Err(SpawnErr::Timeout(e)) => return Ok(json!({"ok": false, "error": e})),
        Err(SpawnErr::Value(e)) => {
            if cli != "ucli" {
                return Err(format!("ValueError: {e}"));
            }
            p.log_event(
                "brain_start_refused",
                vec![("name", json!(cfg.brain_name)), ("error", json!(e))],
            );
            return Ok(json!({"ok": false, "error": e}));
        }
        Err(SpawnErr::Other(e)) => return Err(e),
    };
    p.mark_started(&cfg.brain_name, &cli, &model, &mode, &effort);
    let ready = p.wait_ready(&cfg.brain_name, &cli);
    p.log_event(
        "brain_start",
        vec![
            ("name", json!(cfg.brain_name)),
            ("kind", json!(kind)),
            ("ready", json!(ready)),
        ],
    );
    if !p.verify_mcp(t_spawn) {
        p.log_event(
            "brain_mcp_missing",
            vec![("name", json!(cfg.brain_name)), ("retry", json!(mcp_retry))],
        );
        p.scan_invalidate();
        let waiting = if p.running(&cfg.brain_name) {
            p.session_waiting(&cfg.brain_name)
        } else {
            String::new()
        };
        if !waiting.is_empty() {
            p.notify(&format!("[{}] Beyin açıldı ama cops-steward araçları bağlanmadı; bir kutuda bekliyor ({waiting}), yeniden açılmadı: terminalini açıp cevaplayın.", cfg.sid));
        } else if !mcp_retry {
            p.notify(&format!(
                "[{}] Beyin açıldı ama cops-steward araçları bağlanmadı; bir kez yeniden açılıyor.",
                cfg.sid
            ));
            brain_stop(cfg, p);
            p.sleep(3.0);
            let mut r = brain_start(cfg, p, fresh, true)?;
            if let Value::Object(m) = &mut r {
                m.insert("mcp_retried".into(), Value::Bool(true));
            }
            return Ok(r);
        } else {
            p.notify(&format!("[{}] Beyin yeniden açıldı ama cops-steward araçları hâlâ bağlanmadı; elle bakmak gerek.", cfg.sid));
        }
    }
    Ok(json!({"ok": true, "started": true, "name": cfg.brain_name, "kind": kind, "ready": ready}))
}

/// `_stop_brain_session` sonucu: `no_exact_match` = beyin zaten kapalı (tarama önbelleği onu çalışıyor sanıyordu).
pub fn brain_stop_result(res: Value) -> Value {
    if res.get("error").and_then(Value::as_str) == Some("no_exact_match") {
        return json!({"ok": true, "stopped": false});
    }
    res
}

/// `brain_stop(cfg)`.
pub fn brain_stop(cfg: &BrainCfg, p: &mut dyn BrainPorts) -> Value {
    if let Some(bad) = cops_state::steward_settings::brain_name_error(&cfg.sid, &cfg.brain_name) {
        return json!({"ok": false, "error": bad});
    }
    if !p.running(&cfg.brain_name) {
        return json!({"ok": true, "stopped": false});
    }
    let note = p.close_note();
    let res = brain_stop_result(p.act_stop(&cfg.brain_name));
    p.log_event(
        "brain_stop",
        vec![
            ("name", json!(cfg.brain_name)),
            ("ok", json!(truthy(&res, "ok"))),
            ("note", json!(note)),
        ],
    );
    res
}

/// `brain_restart_for_stuck_input(cfg)`: kutuda bekleyen beyne dokunulmaz (`_waiting_refusal`).
pub fn brain_restart_for_stuck_input(
    cfg: &BrainCfg,
    p: &mut dyn BrainPorts,
) -> Result<Value, String> {
    if let Some(bad) = cops_state::steward_settings::brain_name_error(&cfg.sid, &cfg.brain_name) {
        return Ok(json!({"ok": false, "error": bad}));
    }
    if p.running(&cfg.brain_name) {
        let waiting = p.session_waiting(&cfg.brain_name);
        if !waiting.is_empty() {
            p.log_event(
                "close_refused_waiting",
                vec![
                    ("name", json!(cfg.brain_name)),
                    ("reason", json!(waiting)),
                    ("kind", json!("brain_restart")),
                ],
            );
            return Ok(
                json!({"ok": false, "code": "waiting_for", "name": cfg.brain_name, "waiting_for": waiting,
                "error": format!("waiting_for: {} is waiting on a dialog ({waiting}); not closed or restarted. The owner has to answer it in the session's terminal.", cfg.brain_name)}),
            );
        }
    }
    let stop = brain_stop_result(p.act_stop(&cfg.brain_name));
    if !truthy(&stop, "ok") {
        return Ok(stop);
    }
    p.sleep(3.0);
    brain_start(cfg, p, true, false)
}

/// `http_brain` gövdesi (kilit çağıranda): `action` boş/`start` = başlat, aksi durdur. `SetPorts::brain_control` /
/// `CtlPorts::brain_start` gerçek uygulaması bunu çağırır; Python istisnası (`Err`) = `None` (Python'a devir).
pub fn brain_control(start: bool, cfg: &BrainCfg, p: &mut dyn BrainPorts) -> Option<Json> {
    let v = if start {
        brain_start(cfg, p, true, false).ok()?
    } else {
        brain_stop(cfg, p)
    };
    Json::parse(&cops_steward_core::pyc::json_dumps(&v)).ok()
}

/// `_brain_close_note` için hazır sarmalayıcı: `brainws::brain_close_note` portu (`sw.load_questions` açık sayısı + `ho_pending`
/// anahtarlarını çağıran verir).
pub fn close_note_with(
    workspace: &std::path::Path,
    open_questions: usize,
    ho_pending: &[String],
    now: f64,
) -> bool {
    brainws::brain_close_note(workspace, open_questions, ho_pending, now)
}
