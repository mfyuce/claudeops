//! [`AgentOps`]in GERÇEK uygulaması: `cops-ep-session` + `cops-tmux` üzerine (kopya yok).
//!
//! * `stop` = `Host::scan` ile TAM ad çözümü (`name == p.name`; ön ek/taban YOK) + `apply_stop(exact=true)`: kilit içinde
//!   yeniden çözüm (`_recheck_targets`), belirsiz/boş ise HİÇBİR kill; yalnız yeniden çözülen pid'ler `Host::kill`
//!   (`kill_session_and_parent`; `pkill`/süreç ağacı/`/proc` ağacı YOK); kilit sonrası `Host::parent_closed`.
//! * `send` = Python `_term_input(exact=True, auto=True)`: tam ad, tmux destekli, oturum var, (isteğe bağlı) açık diyalog
//!   reddi, `MaskGuard::RefuseMasked` ile `send_text` (maskeli/bilinmeyen pane'e GÖNDERME). Metin argv'ye girmez.

use crate::start::{ParentSession, StartFail, StartOps};
use crate::write::{AgentOps, StopErr};
use cops_ep_session::{apply_start, apply_stop, Call, Host, Plan, Proc};
use cops_providers::settings::Settings;
use cops_providers::ucli_opts;
use cops_state::instances::{Instances, Launch, NewInstance};
use cops_state::{Json, StateDocs};
use cops_tmux::{MaskGuard, Tmux, TmuxError};
use std::time::Duration;

type DialogFn<'a> = Box<dyn Fn(&Proc) -> String + 'a>;
type NotifyFn<'a> = Box<dyn Fn() + 'a>;
type ParentFn<'a> = Box<dyn Fn(&str) -> Option<ParentSession> + 'a>;
type EmitFn<'a> = Box<dyn Fn(&str, &str) -> Result<(), String> + 'a>;
type SettingsFn<'a> = Box<dyn Fn() -> Settings + 'a>;
type DiagFn<'a> = Box<dyn Fn(&str, &[(&str, String)]) + 'a>;

pub struct RealAgentOps<'a> {
    host: &'a dyn Host,
    tmux: Tmux,
    settle: Duration,
    open_dialog: Option<DialogFn<'a>>,
    notify: Option<NotifyFn<'a>>,
    // -- A2 (start) --
    parent_lookup: Option<ParentFn<'a>>,
    emit_child: Option<EmitFn<'a>>,
    settings: Option<SettingsFn<'a>>,
    diag: Option<DiagFn<'a>>,
    docs: Option<&'a StateDocs>,
    display: String,
}

impl<'a> RealAgentOps<'a> {
    /// `host`: gerçek uygulamada `RealHost` (`apply_stop` ile aynı kilit/kill yolu); `tmux`: `Tmux::cops()`.
    pub fn new(host: &'a dyn Host, tmux: Tmux) -> RealAgentOps<'a> {
        RealAgentOps {
            host,
            tmux,
            settle: Duration::ZERO,
            open_dialog: None,
            notify: None,
            parent_lookup: None,
            emit_child: None,
            settings: None,
            diag: None,
            docs: None,
            display: String::new(),
        }
    }

    /// `ops.sessions()` içinden üst oturum kaydı (`cli`, `permission_mode`, `cwd`, `pid`). `Proc` izin kipini taşımaz,
    /// bu yüzden çağıran (copsd bağı) verir; verilmezse HİÇBİR üst bulunmaz ve `start` 409 döner (kapalı yön).
    pub fn with_parent_lookup(mut self, f: impl Fn(&str) -> Option<ParentSession> + 'a) -> Self {
        self.parent_lookup = Some(Box::new(f));
        self
    }

    /// `authz.emit_child("", parent, child)` (sahiplik üst -> çocuk; çok kullanıcıda kimliksiz spawn reddi burada).
    /// Verilmezse yok sayılır (çekirdek OSS: yetkilendirici kurulu değil).
    pub fn with_emit_child(mut self, f: impl Fn(&str, &str) -> Result<(), String> + 'a) -> Self {
        self.emit_child = Some(Box::new(f));
        self
    }

    /// `load_settings()` (çocuğun `cli_opts` doğrulaması için). Verilmezse varsayılan ayarlar.
    pub fn with_settings(mut self, f: impl Fn() -> Settings + 'a) -> Self {
        self.settings = Some(Box::new(f));
        self
    }

    /// `diag_log(event, **fields)` (kimlik bilgisi taşımaz).
    pub fn with_diag(mut self, f: impl Fn(&str, &[(&str, String)]) + 'a) -> Self {
        self.diag = Some(Box::new(f));
        self
    }

    /// Instance kayıtları (`register`/`forget`; `origin=agent`). Verilmezse `register` hata verir (kapalı yön).
    pub fn with_instances(mut self, docs: &'a StateDocs) -> Self {
        self.docs = Some(docs);
        self
    }

    /// `detect_display()` (spawn çağrısına geçer).
    pub fn with_display(mut self, display: impl Into<String>) -> Self {
        self.display = display.into();
        self
    }

    /// Metinle Enter arası bekleme (`provider.input_settle_delay()`).
    pub fn with_settle(mut self, settle: Duration) -> Self {
        self.settle = settle;
        self
    }

    /// `open_dialog_reason(cli, cwd, sid, pid)`: boş olmayan = açık diyalog, gönderme (`question_open`).
    /// Üretimde bağlayan `open_dialog_reason_strict` vermeli (tuş basılıyor).
    pub fn with_open_dialog(mut self, f: impl Fn(&Proc) -> String + 'a) -> Self {
        self.open_dialog = Some(Box::new(f));
        self
    }

    /// `web_ws.notify_status_changed`.
    pub fn with_notify(mut self, f: impl Fn() + 'a) -> Self {
        self.notify = Some(Box::new(f));
        self
    }

    /// Tam adlı canlı süreç: `Err(kod)` = yok / belirsiz.
    fn resolve_exact(&self, name: &str) -> Result<Proc, &'static str> {
        let mut hits: Vec<Proc> = self
            .host
            .scan()
            .into_iter()
            .filter(|p| p.name == name)
            .collect();
        match hits.len() {
            0 => Err("not_running"),
            1 => Ok(hits.remove(0)),
            _ => Err("ambiguous_name"),
        }
    }
}

impl AgentOps for RealAgentOps<'_> {
    fn send(&self, name: &str, text: &str) -> Result<(), String> {
        if name.is_empty() {
            return Err("not_running".into());
        }
        let p = self.resolve_exact(name)?;
        if !self.tmux.is_tmux_backed(p.pid) {
            return Err("not_tmux_backed".into());
        }
        if !matches!(self.tmux.has_session(&p.name), Ok(true)) {
            return Err("term_session_gone".into());
        }
        if let Some(f) = &self.open_dialog {
            if !f(&p).is_empty() {
                return Err("question_open".into());
            }
        }
        match self
            .tmux
            .send_text(&p.name, text, self.settle, MaskGuard::RefuseMasked)
        {
            Ok(()) => Ok(()),
            Err(TmuxError::Masked | TmuxError::MaskUnknown) => Err("term_mask_blocked".into()),
            Err(_) => Err("term_session_gone".into()),
        }
    }

    fn stop(&self, name: &str) -> Result<(), StopErr> {
        if name.is_empty() {
            return Err(StopErr::NotRunning);
        }
        // `_stop(exact=True)`: tam ad yoksa `no_exact_match` (Python); burada çağıranın "çalışıyor" ön denetimi var,
        // yine de yoksa HİÇBİR şey öldürülmez.
        let p = match self.resolve_exact(name) {
            Ok(p) => p,
            Err("not_running") => return Err(StopErr::Failed("no_exact_match".into())),
            Err(e) => return Err(StopErr::Failed(e.into())),
        };
        let plan = Plan {
            calls: vec![Call::Kill {
                pid: p.pid,
                name: p.name.clone(),
            }],
            reply: Json::Null,
            implemented: true,
            undo: None,
        };
        let applied = apply_stop(self.host, "tr", &plan, name, true);
        let ok = applied.reply.get("ok") == Some(&Json::Bool(true));
        if ok {
            return Ok(());
        }
        let e = applied
            .reply
            .get("error")
            .and_then(Json::as_str)
            .unwrap_or("stop failed")
            .to_string();
        if e == "not_running" {
            Err(StopErr::NotRunning)
        } else {
            Err(StopErr::Failed(e))
        }
    }

    fn notify_status_changed(&self) {
        if let Some(f) = &self.notify {
            f();
        }
    }

    fn as_start(&self) -> Option<&dyn StartOps> {
        Some(self)
    }
}

/// `Value` -> `Py` (cli_opts değerleri JSON ile aynı biçimde yazılır).
fn py_of(v: &serde_json::Value) -> cops_providers::pyjson::Py {
    cops_providers::pyjson::Py::parse(&v.to_string()).unwrap_or(cops_providers::pyjson::Py::Null)
}

impl StartOps for RealAgentOps<'_> {
    fn parent_session(&self, name: &str) -> Option<ParentSession> {
        self.parent_lookup.as_ref().and_then(|f| f(name))
    }

    fn name_taken(&self, name: &str) -> bool {
        self.host.registered(name) || self.host.scan().iter().any(|p| p.name == name)
    }

    fn emit_child(&self, parent: &str, name: &str) -> Result<(), String> {
        match &self.emit_child {
            Some(f) => f(parent, name),
            None => Ok(()),
        }
    }

    fn register(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        permission_mode: &str,
        effort: &str,
    ) -> Result<(), String> {
        let docs = self.docs.ok_or_else(|| "InstancesUnwired".to_string())?;
        let new = NewInstance {
            blueprint: None,
            cwd: cwd.into(),
            origin: "agent".into(),
            created_at: None,
            launch: Launch {
                cli: "ucli".into(),
                model: model.into(),
                permission_mode: permission_mode.into(),
                effort: effort.into(),
                cli_opts: Default::default(),
            },
        };
        Instances::new(docs)
            .record(name, &new)
            .map(|_| ())
            .map_err(|_| "InstancesError".to_string())
    }

    fn forget(&self, name: &str) -> Result<(), String> {
        let docs = self.docs.ok_or_else(|| "InstancesUnwired".to_string())?;
        Instances::new(docs)
            .forget(name)
            .map(|_| ())
            .map_err(|_| "InstancesError".to_string())
    }

    /// `web._start(name, fresh=True, cli="ucli", hidden=True, cli_opts=...)`: `cli_opts` doğrulanır (`validate_cli_opts`),
    /// açılış TEK yoldan: `apply_start` (kilit, spawn, bekleme, erken ölüm; `GuardLock` burada, kayıt kilidi dışarıda).
    fn start(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        permission_mode: &str,
        effort: &str,
        cli_opts: &[(String, cops_providers::pyjson::Py)],
    ) -> Result<(), StartFail> {
        if self.host.scan().iter().any(|p| p.name == name) {
            return Err(StartFail::Error(format!("already_running: {name}")));
        }
        let raw = serde_json::Value::Object(
            cli_opts
                .iter()
                .map(|(k, v)| (k.clone(), v.to_value()))
                .collect(),
        );
        let settings = self
            .settings
            .as_ref()
            .map_or_else(|| Settings::from_json(""), |f| f());
        let clean = ucli_opts::validate_opts(&raw, &settings, &|| {
            Err("exec_toolchain bu yolda desteklenmiyor".to_string())
        })
        .map_err(StartFail::Error)?;
        let opts_value = clean.clone();
        let opts_text = if clean.is_empty() {
            "None".to_string()
        } else {
            py_of(&serde_json::Value::Object(clean)).py_repr()
        };
        let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
        let plan = Plan {
            calls: vec![Call::Spawn(vec![
                kv("name", name),
                kv("cwd", cwd),
                kv("model", model),
                kv("display", &self.display),
                kv("permission_mode", permission_mode),
                kv("effort", effort),
                kv("force_new", "True"),
                kv("cli", "ucli"),
                kv("hidden", "True"),
                kv("cli_opts", &opts_text),
            ])],
            reply: Json::Null,
            implemented: true,
            undo: None,
        };
        // Python `str(dict)` metni Rust'ta ayrıştırılamaz: doğrulanmış yapı Host'a ayrıca verilir (yalnız bu açılış için).
        self.host.set_cli_opts(if opts_value.is_empty() {
            None
        } else {
            Some(opts_value.clone())
        });
        let applied = apply_start(self.host, "tr", &plan, true);
        self.host.set_cli_opts(None);
        if applied.reply.get("ok") == Some(&Json::Bool(true)) {
            return Ok(());
        }
        Err(StartFail::Error(
            applied
                .reply
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
        ))
    }

    fn diag(&self, event: &str, fields: &[(&str, String)]) {
        if let Some(f) = &self.diag {
            f(event, fields);
        }
    }
}
