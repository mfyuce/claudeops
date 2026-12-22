//! Ortak oturum çekirdeği: `copsd` `session_hook.rs`ten TAŞINDI (davranış aynı). `/api/start|new-chat|adopt|stop` planlayıcı + uygulayıcı
//! (`cops-ep-session`) için gerçek yan etkiler (`RealHost`), spawn çalışma zamanı (`SpawnRuntime`) ve istek gövdesi yardımcıları tek yerde;
//! copsd kancaları ince sarmalayıcıdır, değnekçi motoru (B2 portları) aynı çekirdeği kullanır. Anahtar/etkinleştirme KANCADA kalır.
//! `cops-steward-core`a BAĞLANMAZ (serde_json `preserve_order` copsd ikilisine yayılır: docs/rs-b0.md R1).
use cops_ep_session::real_host::{Hooks as HostHooks, ProcfsScan, RealHost, Spawner};
use cops_ep_session::{Call, Ctx, Host};
use cops_providers::hooks::Hooks as SpawnHooks;
use cops_providers::pyjson::Py;
use cops_providers::real::agents::AgentRegistry;
use cops_providers::real::diaglog::DiagLog;
use cops_providers::real::launch::SystemClock;
use cops_providers::real::probe::RealProbe;
use cops_providers::real::runtime::SpawnRuntime;
use cops_providers::real::scan::{scan_config, ProcScan};
use cops_providers::real::tmux::CopsTmux;
use cops_providers::spawn_exec::{
    spawn_session, Launcher, SpawnDeps, SpawnFailure, StartRequest, Started,
};
use cops_providers::{Cli, Live, Providers, Settings as ProviderSettings};
use cops_state::{pycompat, Json, StateDocs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const START_PATH: &str = "/api/start";
pub const NEW_CHAT_PATH: &str = "/api/new-chat";
pub const ADOPT_PATH: &str = "/api/adopt";
pub const STOP_PATH: &str = "/api/stop";

/// Oturum çekirdeği durumu (eski `session_hook::Inner`ın wake/started DIŞINDAKİ alanları).
pub struct SessionSvc {
    /// Süreç başına TEK spawn çalışma zamanı (maliyet defteri, model önbellekleri, tanı günlüğü).
    pub rt: SpawnRuntime,
    /// YAZILABİLİR durum belgeleri (`RouteCtx::state` salt okumadır).
    pub docs: Arc<StateDocs>,
    /// Oturumların açıldığı tmux soketi (canlı `-L cops`; `--tmux-socket` yalnız yalıtılmış deneme).
    pub tmux: cops_tmux::Tmux,
    pub state_dir: PathBuf,
    /// `_NEW_CHAT_NAME_LOCK`: ad üretimi + kayıt.
    pub new_chat: Mutex<()>,
    /// K14 oturum MCP fabrikası (enterprise `notes`); her açılışta çağrılır.
    pub session_mcp: Option<cops_providers::hooks::SessionMcpFactory>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Start,
    NewChat,
    Adopt,
    Stop,
}

impl Kind {
    pub fn of(path: &str) -> Option<Kind> {
        Some(match path {
            START_PATH => Kind::Start,
            NEW_CHAT_PATH => Kind::NewChat,
            ADOPT_PATH => Kind::Adopt,
            STOP_PATH => Kind::Stop,
            _ => return None,
        })
    }
}

/// `data.get(k) is True`.
pub fn is_true(body: &Json, k: &str) -> bool {
    matches!(body.get(k), Some(Json::Bool(true)))
}

/// `str(data.get(k, "")).strip()`.
pub fn stripped(body: &Json, k: &str) -> String {
    let v = match body.get(k) {
        None => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(v) => pycompat::repr(v), // Python `str()` = `repr()` dizgi dışı JSON değerlerinde
    };
    pycompat::strip(&v).to_string()
}

/// `cli_opts if isinstance(cli_opts, dict) else None` ve `if cli_opts:`: dolu nesne mi.
pub fn has_cli_opts(body: &Json) -> bool {
    matches!(body.get("cli_opts"), Some(Json::Object(m)) if !m.is_empty())
}

/// Gövdenin yalnız `keys` alanları (Python dispatch'in ilettiği), `rename` ile yeniden adlandırılmış.
pub fn pick(body: &Json, keys: &[(&str, &str)]) -> Json {
    let mut m = cops_state::Map::new();
    for (from, to) in keys {
        if let Some(v) = body.get(from) {
            m.insert((*to).to_string(), v.clone());
        }
    }
    Json::Object(m)
}

pub fn err(lang: &str, key: &str, args: &[(&str, &str)]) -> Json {
    cops_ep_registry::err::err(lang, key, args).unwrap_or_else(|e| {
        let mut m = cops_state::Map::new();
        m.insert("ok".into(), Json::Bool(false));
        m.insert("error".into(), Json::from(format!("{e:?}")));
        Json::Object(m)
    })
}

/// ucli alt ajan ilişkisi (Python `web_agents.parent_closed` iş yapar mı): çocuk adı (`<üst>_aj<n>`), token dosyası,
/// `ucli_agents.json`da üst kaydı ya da bu üste ait çocuk. Belge okunamazsa/bozuksa `true` (kapalı yön: Python'a bırak).
pub fn agent_related(state_dir: &Path, name: &str) -> bool {
    if let Some((parent, n)) = name.rsplit_once("_aj") {
        let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0');
        if !parent.is_empty() && digits {
            return true;
        }
    }
    if !name.is_empty()
        && !name.contains('/')
        && std::fs::symlink_metadata(state_dir.join("ucli_agent_tokens").join(name)).is_ok()
    {
        return true;
    }
    let text = match std::fs::read_to_string(state_dir.join("ucli_agents.json")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text) else {
        return true;
    };
    if doc
        .get("parents")
        .and_then(|p| p.as_object())
        .is_some_and(|p| p.contains_key(name))
    {
        return true;
    }
    doc.get("children")
        .and_then(|c| c.as_object())
        .is_some_and(|c| {
            c.values()
                .any(|r| r.get("parent").and_then(|p| p.as_str()) == Some(name))
        })
}

/// Reaper gölgesinin etkinleştirme dosyası (durum dizini; varsayılan KAPALI). `copsd` `agents_reaper` de buna bakar.
pub const AGENTS_REAPER_ACTIVATION_FILE: &str = "front_agents_reaper";

/// `parent_closed` kancasının GÖLGE hali: hiçbir şey durdurmaz/yazmaz. Etkinken Rust'ın kapattığı ad hâlâ ajan ilişkiliyse
/// (kapı ile kill arasında çocuk açılmış olabilir) Python `parent_closed`ın dokunacağı canlı kayıtları günlüğe yazar.
/// Etkinleştirme dosyası her çağrıda bakılır. Çocuk adı (`/api/agents/stop`) atlanır: Python `parent_closed` çocukta yalnız
/// kaydı "stopped" yapar, onu da `plan_stop` hemen ardından `stopped_by_request` ile yazar.
pub fn shadow_parent_closed_hook(
    state_dir: PathBuf,
    paths: cops_providers::Paths,
    diag: DiagLog,
) -> Box<dyn Fn(&str) + Send + Sync> {
    Box::new(move |name| {
        if !state_dir.join(AGENTS_REAPER_ACTIVATION_FILE).is_file()
            || cops_providers::ucli::is_child_name(name)
            || !agent_related(&state_dir, name)
        {
            return;
        }
        let children: Vec<String> = AgentRegistry::new(&paths)
            .children_of(name)
            .into_iter()
            .filter(|(_, r)| r.get("status").and_then(Py::as_str) != Some("stopped"))
            .map(|(n, _)| n)
            .collect();
        diag.log(
            "ucli_agents_shadow_parent_closed",
            &[
                ("parent", serde_json::Value::from(name)),
                ("children", serde_json::Value::from(children)),
            ],
        );
    })
}

/// Yerel takvim günü `%Y%m%d` (`time.strftime`); okunamazsa boş (new-chat adı yine benzersizleştirilir).
pub fn local_today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let Ok(secs) = libc::time_t::try_from(now) else {
        return String::new();
    };
    // SAFETY: `tm` yalnız tam sayı/işaretçi alanlıdır, sıfır geçerli başlangıç; `localtime_r` yeniden girilebilir ve iki
    // işaretçi de bu çağrıya özel.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    format!(
        "{:04}{:02}{:02}",
        i64::from(tm.tm_year) + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

/// Gerçek [`Spawner`]: `SpawnDeps` açılış anında, istenen cli'nin kataloğuyla kurulur (Python `get_provider(cli)`).
struct RtSpawner<'a> {
    rt: &'a SpawnRuntime,
    settings: &'a ProviderSettings,
    probe: &'a RealProbe,
    launcher: Launcher,
    session_mcp: Option<&'a cops_providers::hooks::SessionMcpFactory>,
}

impl Spawner for RtSpawner<'_> {
    fn spawn(&self, req: &StartRequest) -> Result<Started, SpawnFailure> {
        let paths = self.rt.paths();
        let cli = Cli::parse(&req.cli);
        let catalog = self
            .rt
            .models
            .catalog(cli, self.settings, paths, self.probe);
        let providers = Providers {
            settings: self.settings,
            catalog: &catalog,
            paths,
            probe: self.probe,
        };
        let live = Live {
            settings: self.settings,
            paths,
            probe: self.probe,
            clock: self.rt.clock(),
        };
        let agy = self.rt.agy_sids();
        let scan = ProcScan::new(scan_config(paths), &agy, &self.rt.diag);
        // OSS: spawn kancası yok (çok kullanıcı kipinde bu uç kaydedilmez). K14 oturum MCP'si: enterprise fabrikası (copsd-ent),
        // eklenti yoksa boş (Python `attach_mcp_to_sessions` hiç çağrılmamış gibi).
        let hooks = SpawnHooks {
            repo_dir: paths.repo_dir.clone(),
            session_mcp: self.session_mcp.map(|f| f.entries()).unwrap_or_default(),
            ..SpawnHooks::default()
        };
        let deps = SpawnDeps {
            providers: &providers,
            resume: &live,
            scan: &scan,
            hooks: &hooks,
            cost: &*self.rt.ledger,
        };
        spawn_session(&deps, &self.launcher, req)
    }
}

/// `HANDOVER_MSG_DEFAULT` / `_EN` (`cops-ep-status` sabiti; parite testi Python sabitlerine karşı denetler).
fn handover_message(lang: &str) -> String {
    let both = cops_ep_status::handover_msg().to_compact();
    let v: serde_json::Value = serde_json::from_str(&both).unwrap_or_default();
    v.get(if lang == "en" { "en" } else { "tr" })
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// İşleyici sonucu: `None` = Python'a bırak (HİÇBİR yan etki yapılmadı).
pub type Outcome = Option<(u16, Json)>;

impl SessionSvc {
    pub fn settings(&self) -> ProviderSettings {
        ProviderSettings::from_json(
            &std::fs::read_to_string(self.rt.paths().settings_json()).unwrap_or_default(),
        )
    }

    pub fn run(&self, kind: Kind, body: &Json) -> Outcome {
        let lang = if body.get("lang").and_then(Json::as_str) == Some("en") {
            "en"
        } else {
            "tr"
        };
        // Python dispatch'in ön denetimleri (gövde ayrıştıktan sonra, işleyiciden önce).
        match kind {
            Kind::NewChat if stripped(body, "base").is_empty() => {
                return Some((400, err(lang, "base_required", &[])))
            }
            Kind::Start | Kind::Adopt | Kind::Stop if stripped(body, "name").is_empty() => {
                return Some((400, err(lang, "name_required", &[])))
            }
            _ => {}
        }
        if kind == Kind::Stop && !is_true(body, "force") && !is_true(body, "exact") {
            return None; // `human_stop_with_ho` (değnekçi devir kuralı) Python'da
        }
        if kind != Kind::Stop && has_cli_opts(body) {
            return None; // `validate_cli_opts` Rust'ta yok
        }

        let mut reply: Option<Option<Json>> = None;
        self.with_ctx(lang, &mut |ctx, host| {
            reply = Some(self.dispatch(kind, body, lang, ctx, host));
        });
        reply.flatten().map(|r| (200, r))
    }

    /// Gerçek yan etkiler (`RealHost`) ve planlayıcı bağlamı ([`Ctx`]) TAZE taramayla kurulur, `f` çağrılır. Her çağrıda yeniden
    /// kurulur (Python `_start`/`_stop` de her çağrıda taze `find_sessions`/`_fleet_status` yapar); `/api/snapshot/resume` her
    /// oturum için bir kez çağırır.
    pub fn with_ctx(&self, lang: &str, f: &mut dyn FnMut(&Ctx, &RealHost)) {
        let settings = self.settings();
        let probe = self.rt.probe();
        let paths = self.rt.paths();
        let tmux = Arc::new(CopsTmux::new(
            self.tmux.clone(),
            &paths.repo_dir,
            self.rt.env().clone(),
        ));
        let launcher = self.rt.launcher(tmux);
        let display = launcher.detect_display();
        let scan_cfg = scan_config(paths);
        let scan_for_jsonl = scan_cfg.clone();
        let scan_for_dialog = scan_cfg.clone();
        let host = RealHost::new(
            self.tmux.clone(),
            scan_cfg.clone(),
            Box::new(RtSpawner {
                rt: &self.rt,
                settings: &settings,
                probe: &probe,
                launcher,
                session_mcp: self.session_mcp.as_ref(),
            }),
            Box::new(ProcfsScan(scan_cfg)),
            Box::new(SystemClock),
            &self.docs,
        )
        .with_diag(&self.rt.diag)
        .with_hooks(HostHooks {
            // ilişki önceden süzüldü (`agent_related`): Python `parent_closed` bu oturumda no-op'tur. Gölge yalnız sızıntıyı izler.
            parent_closed: Some(shadow_parent_closed_hook(
                self.state_dir.clone(),
                paths.clone(),
                self.rt.diag.clone(),
            )),
            ..HostHooks::with_ledger(self.rt.ledger.clone())
        });

        let prov = |cli: &str, f: &dyn Fn(&Providers, Cli) -> String| {
            let c = Cli::parse(cli);
            let catalog = self.rt.models.catalog(c, &settings, paths, &probe);
            f(
                &Providers {
                    settings: &settings,
                    catalog: &catalog,
                    paths,
                    probe: &probe,
                },
                c,
            )
        };
        let default_model = |cli: &str| prov(cli, &|p, c| p.default_model_for(c));
        let default_effort = |cli: &str| prov(cli, &|p, c| p.default_effort_for(c));
        let resolved_model =
            |cli: &str, stored: &str| prov(cli, &|p, c| p.resolved_model_for(c, stored));
        let first_mode = |cli: &str| {
            Cli::parse(cli)
                .permission_modes()
                .first()
                .map_or_else(String::new, |m| (*m).to_string())
        };
        // Devir/sıkıştırma planlayıcılarının alanları (B2/B15: `/api/stop` ho kolu `apply_handover`ı bu bağlamla çağırır): gerçek
        // karşılıklar. `open_dialog` yalnız devir planlayıcısında okunur (`handover_target`: `question_open` reddi); `_stop`/`_start` bakmaz.
        let tmux_for_pid = self.tmux.clone();
        let tmux_backed = move |pid: u32| tmux_for_pid.is_tmux_backed(pid);
        let has_conversation = |cli: &str| Cli::parse(cli).has_conversation();
        let compact_command = |cli: &str| Cli::parse(cli).compact_command().map(str::to_string);
        let open_dialog = |p: &cops_ep_session::Proc| {
            cops_procscan::owner_dialog::open_dialog_reason(
                &scan_for_dialog,
                &p.cli,
                &p.cwd,
                Some(p.sid.as_str()).filter(|s| !s.is_empty()),
                p.pid,
            )
        };
        let has_jsonl = |cwd: &str, sid: &str| {
            cops_procscan::transcript::jsonl_path_for(&scan_for_jsonl, cwd, Some(sid)).is_some()
        };
        let prepare_input = |cli: &str, t: &str| Cli::parse(cli).prepare_input(t).into_owned();
        let handover_message = |lang: &str| handover_message(lang);
        let running = host.scan();
        let today = local_today();
        let ctx = Ctx {
            docs: &self.docs,
            lang,
            running: &running,
            display: &display,
            default_model: &default_model,
            default_effort: &default_effort,
            resolved_model: &resolved_model,
            today: &today,
            tmux_backed: &tmux_backed,
            has_conversation: &has_conversation,
            open_dialog: &open_dialog,
            compact_command: &compact_command,
            has_jsonl: &has_jsonl,
            first_permission_mode: &first_mode,
            prepare_input: &prepare_input,
            handover_message: &handover_message,
        };
        f(&ctx, &host);
    }

    /// Uç gövdesi: `None` = Python'a bırak (yan etki yapılmadı).
    pub fn dispatch(
        &self,
        kind: Kind,
        body: &Json,
        lang: &str,
        ctx: &Ctx,
        host: &RealHost,
    ) -> Option<Json> {
        let reply = match kind {
            Kind::Start => {
                // Python dispatch `hidden` iletmez (her zaman False); diğerleri `str(...)`.
                let b = pick(
                    body,
                    &[
                        ("name", "name"),
                        ("model", "model"),
                        ("permission_mode", "permission_mode"),
                        ("effort", "effort"),
                        ("fresh", "fresh"),
                        ("cli", "cli"),
                        ("lang", "lang"),
                    ],
                );
                cops_ep_session::start_session(ctx, host, lang, &b)?
            }
            Kind::NewChat => {
                let mut b = pick(
                    body,
                    &[
                        ("model", "model"),
                        ("permission_mode", "permission_mode"),
                        ("effort", "effort"),
                        ("cli", "cli"),
                        ("lang", "lang"),
                    ],
                );
                if let Json::Object(m) = &mut b {
                    m.insert("name".into(), Json::from(stripped(body, "base")));
                }
                let plan = {
                    let _g = self.new_chat.lock().unwrap_or_else(|e| e.into_inner());
                    if cops_ep_session::new_chat_cli(ctx, &b).as_deref() == Some("ucli") {
                        return None;
                    }
                    cops_ep_session::plan_new_chat(ctx, &b)
                };
                if plan.calls.is_empty() {
                    plan.reply
                } else {
                    cops_ep_session::apply_reopen(host, lang, &plan, false).reply
                }
            }
            Kind::Adopt => {
                let old = stripped(body, "name");
                let mut b = pick(
                    body,
                    &[
                        ("new_name", "new_name"),
                        ("model", "model"),
                        ("permission_mode", "permission_mode"),
                        ("effort", "effort"),
                        ("lang", "lang"),
                    ],
                );
                if let Json::Object(m) = &mut b {
                    m.insert("old_name".into(), Json::from(old.clone()));
                }
                if cops_ep_session::adopt_cli(ctx, &b).as_deref() == Some("ucli") {
                    return None;
                }
                let plan = cops_ep_session::plan_adopt(ctx, &b);
                if plan.calls.is_empty() {
                    plan.reply
                } else {
                    cops_ep_session::apply_adopt(host, lang, &plan, &old).reply
                }
            }
            Kind::Stop => {
                let name = stripped(body, "name");
                let exact = is_true(body, "exact");
                let mut b = pick(body, &[("lang", "lang")]);
                if let Json::Object(m) = &mut b {
                    m.insert("name".into(), Json::from(name.clone()));
                    m.insert("exact".into(), Json::Bool(exact));
                }
                let plan = cops_ep_session::plan_stop(ctx, &b);
                let related = std::iter::once(name.as_str())
                    .chain(plan.calls.iter().filter_map(|c| match c {
                        Call::Kill { name, .. } => Some(name.as_str()),
                        _ => None,
                    }))
                    .any(|n| agent_related(&self.state_dir, n));
                if related {
                    return None;
                }
                if plan.calls.is_empty() {
                    plan.reply
                } else {
                    cops_ep_session::apply_stop(host, lang, &plan, &name, exact).reply
                }
            }
        };
        Some(reply)
    }
}
