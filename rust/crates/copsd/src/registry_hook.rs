//! C5a: `POST /api/register`, `POST /api/edit`, `POST /api/labels` Rust'ta (`cops-ep-registry`, `docs/rs-ep-registry.md`).
//! Süreç AÇMAZ/KAPATMAZ; yalnız `roster.tsv`/`models.tsv`/`instances.json`/`labels.json` yazar (Python ile AYNI `roster.lock` /
//! `labels.json.lock` kilitleri). Kayıt YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa (açılışta bakılır), tek kullanıcıda
//! ve `--dist`/`HOME` varken yapılır; varsayılan KAPALI. Geri dönüş: `front_force_proxy` dosyasına `/api/register`, `/api/edit`,
//! `/api/labels` yaz + SIGHUP (istek tümüyle Python'a gider).
//!
//! Python `do_POST` sırası korunur: kimlik (vekil) -> gövde (<= 2 MiB, süreli) -> `host` (yerel dışı = Python'a, gövde aynen) ->
//! işleyici -> (yalnız `ok`ta) `/ws` uyandırması. `labels` yerel depodur: `host` yok sayılır, ajan token'ı vekilde 401 alır
//! (Python 403 verirdi; ikisi de reddeder). K5 olayı yalnız çok kullanıcı kipinin sahiplik belgesi içindir (o kipte bu uçlar
//! kaydedilmez), olay adı Python `EVENT_PATHS` ile aynıdır ama istek adı olaya taşınmaz (`event_for` gövdeyi görmez).
use crate::routes::RouteCtx;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_registry::Reply;
use cops_procscan::{find_sessions, CpuMode};
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::modelio::RealModelIo;
use cops_providers::real::probe::{CostGate, HomeProjects, SearchUrl};
use cops_providers::real::{Env as ProviderEnv, RealDeps, RealProbe};
use cops_providers::{Cli, Live, ModelSources, Paths, Providers, Settings as ProviderSettings};
use cops_proxy::gate::{BodyError, RouteEvent, RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::{pycompat, Json, StateDir, StateDocs};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

/// Durum dizininde bu dosya varsa üç uç Rust'ta (açılışta bakılır).
pub const ACTIVATION_FILE: &str = "front_registry_write";
pub const REGISTER_PATH: &str = "/api/register";
pub const EDIT_PATH: &str = "/api/edit";
pub const LABELS_PATH: &str = "/api/labels";
/// web.py `MAX_JSON_BODY_BYTES`.
pub const MAX_JSON_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Başlatma kapısı değildir: bu uçlar hiçbir başlatma payı ayırmaz.
struct NoSpawn;
impl CostGate for NoSpawn {
    fn check_and_reserve(&self, _: &str) -> Result<(), cops_providers::cost::CostRefusal> {
        Err(cops_providers::cost::CostRefusal::Unverifiable(
            "yalnız kayıt".into(),
        ))
    }
    fn release(&self, _: &str) {}
}
impl SearchUrl for NoSpawn {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

/// Sağlayıcı bilgisi (varsayılan model, eski klasörde konuşma geçmişi).
struct Info {
    paths: Paths,
    probe: RealProbe,
    models: ModelSources,
}

impl Info {
    fn new(
        state_dir: &Path,
        home: &str,
        dist: &Path,
        env: ProviderEnv,
        docs: Arc<StateDocs>,
    ) -> Option<Info> {
        let repo = dist
            .ends_with("py/webui/dist")
            .then(|| dist.ancestors().nth(3))
            .flatten()?;
        let paths = Paths {
            claudeops_dir: state_dir.to_str()?.to_string(),
            home: home.to_string(),
            repo_dir: std::path::absolute(repo).ok()?.to_str()?.to_string(),
        };
        let store = Arc::new(StateDocStore::new(docs));
        let probe = RealProbe::new(
            paths.clone(),
            env.clone(),
            RealDeps {
                docs: store.clone(),
                projects: Arc::new(HomeProjects::new(&paths.home)),
                cost: Arc::new(NoSpawn),
                search: Arc::new(NoSpawn),
                help: Arc::new(HelpCache::default()),
                panel_port: None,
            },
        );
        let models = ModelSources::new(Arc::new(RealModelIo::new(&paths, env, store)));
        Some(Info {
            paths,
            probe,
            models,
        })
    }

    fn settings(&self) -> ProviderSettings {
        ProviderSettings::from_json(
            &std::fs::read_to_string(self.paths.settings_json()).unwrap_or_default(),
        )
    }

    fn default_model(&self, cli: &str) -> String {
        let (s, c) = (self.settings(), Cli::parse(cli));
        let catalog = self.models.catalog(c, &s, &self.paths, &self.probe);
        Providers {
            settings: &s,
            catalog: &catalog,
            paths: &self.paths,
            probe: &self.probe,
        }
        .default_model_for(c)
    }

    fn has_history(&self, cli: &str, cwd: &str) -> bool {
        let s = self.settings();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        let live = Live {
            settings: &s,
            paths: &self.paths,
            probe: &self.probe,
            clock: Clock {
                now,
                zone: Zone::Local,
            },
        };
        live.resolve_resume_id(Cli::parse(cli), cwd, &BTreeSet::new(), "")
            .is_some()
    }
}

pub struct RegistryHook(Arc<Inner>);

struct Inner {
    /// YAZILABİLİR durum belgeleri (`RouteCtx::state` salt okumadır).
    docs: Arc<StateDocs>,
    info: Info,
    procs: cops_procscan::Config,
    wake: Arc<dyn WakeSink>,
}

impl RegistryHook {
    /// `None` = kayıt yapılmamalı (neden stderr'e yazılır).
    pub fn new(ctx: &RouteCtx) -> Option<RegistryHook> {
        let refuse = |why: &str| {
            eprintln!("copsd: /api/register|edit|labels Python'da: {why}");
            None
        };
        if ctx.multi_user {
            return refuse("yerel uç yetki kancası takılı");
        }
        let (Some(w), Some(home)) = (
            &ctx.status,
            ctx.env.home.as_deref().filter(|h| !h.is_empty()),
        ) else {
            return refuse("--dist ya da HOME yok");
        };
        let explicit = ctx.db != StateDir::at(&ctx.state_dir).db();
        let d = StateDocs::new(StateDir::at(&ctx.state_dir))
            .with_logger(|m| eprintln!("copsd: statedocs {m}"));
        let docs = Arc::new(if explicit { d.with_db_path(&ctx.db) } else { d });
        let Some(info) = Info::new(&ctx.state_dir, home, &w.dist, w.env.clone(), docs.clone())
        else {
            return refuse("--dist `py/webui/dist` değil");
        };
        Some(RegistryHook(Arc::new(Inner {
            docs,
            info,
            procs: cops_procscan::Config::for_dirs(Path::new(home), &ctx.state_dir),
            wake: ctx.wake.clone(),
        })))
    }
}

pub(crate) fn json_reply(status: u16, body: &Json) -> RouteResponse {
    let mut r = cops_ep_state::json_response(body);
    r.status = status;
    r
}

/// Gövde `{"ok": false, "error": ...}` (Python `_json(..., status)`).
pub(crate) fn fail(status: u16, msg: &str) -> RouteResponse {
    json_reply(
        status,
        &Json::parse(&format!(
            "{{\"ok\": false, \"error\": {}}}",
            serde_json_str(msg)
        ))
        .unwrap_or(Json::Null),
    )
}

fn serde_json_str(s: &str) -> String {
    Json::from(s.to_string()).to_compact()
}

/// `_host_from_body`: `str(data.get("host") or "local").strip() or "local"` yerel mi.
pub(crate) fn local_host(body: &Json) -> bool {
    let h = match body.get("host") {
        None => return true,
        Some(v) if !v.truthy() => return true,
        Some(Json::Str(s)) => s.clone(),
        Some(v) => pycompat::repr(v),
    };
    let h = pycompat::strip(&h);
    h.is_empty() || h == "local"
}

impl Inner {
    fn run(&self, path: &str, body: &Json) -> Reply {
        let lang = if body.get("lang").and_then(Json::as_str) == Some("en") {
            "en"
        } else {
            "tr"
        };
        if path == LABELS_PATH {
            return cops_ep_registry::labels(&self.docs, body);
        }
        let running: Vec<(String, String)> = find_sessions(&self.procs, CpuMode::Skip)
            .sessions
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    cops_procscan::session::base_name(&s.name).to_string(),
                )
            })
            .collect();
        let dm = |cli: &str| self.info.default_model(cli);
        let hh = |cli: &str, cwd: &str| self.info.has_history(cli, cwd);
        let c = cops_ep_registry::Ctx {
            docs: &self.docs,
            lang,
            running: &running,
            default_model: &dm,
            has_history: &hh,
        };
        if path == REGISTER_PATH {
            cops_ep_registry::register(&c, body)
        } else {
            cops_ep_registry::edit(&c, body)
        }
    }
}

impl RouteHook for RegistryHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST"
            && matches!(view.path.as_str(), REGISTER_PATH | EDIT_PATH | LABELS_PATH))
        .then_some(MAX_JSON_BODY_BYTES)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        // `may_pass_body` açık: vekil `handle_or_pass_body` çağırır; buraya gelinmez.
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let path = req.view.path.clone();
            let labels = path == LABELS_PATH;
            let bytes = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) => {
                    return Some(if labels {
                        fail(413, "payload too large")
                    } else {
                        fail(
                            400,
                            "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body",
                        )
                    })
                }
                Err(_) => return None, // gövde okunamadı: Python kendi hatasını verir
            };
            let text = match std::str::from_utf8(&bytes) {
                Ok(t) => t,
                Err(_) => {
                    return Some(if labels {
                        fail(400, "invalid JSON")
                    } else {
                        fail(400, "geçersiz JSON / invalid JSON")
                    })
                }
            };
            let text = if text.trim().is_empty() { "{}" } else { text };
            let parsed = match Json::parse(text) {
                Ok(v) => v,
                Err(_) => {
                    return Some(if labels {
                        fail(400, "invalid JSON")
                    } else {
                        fail(400, "geçersiz JSON / invalid JSON")
                    })
                }
            };
            let data = match (&parsed, labels) {
                (Json::Object(_), _) => parsed,
                (_, true) => Json::object(), // labels: `data if isinstance(data, dict) else {}`
                (_, false) => {
                    return Some(fail(
                        400,
                        "JSON gövde bir nesne olmalı / JSON body must be an object",
                    ))
                }
            };
            if !labels && !local_host(&data) {
                return None; // uzak host: Python (ya da B3a vekili), gövde aynen
            }
            let inner = self.0.clone();
            let reply = tokio::task::spawn_blocking(move || inner.run(&path, &data))
                .await
                .ok()?; // görev düştü: Python cevaplasın (yazım yarım kalmış olabilir, Python kilitle yeniden dener)
            if reply.body.get("ok").is_some_and(Json::truthy) {
                self.0.wake.wake();
            }
            Some(json_reply(reply.status, &reply.body))
        })
    }

    fn event_for(&self, view: &RequestView, _resp: &RouteResponse) -> Option<RouteEvent> {
        let ev = match view.path.as_str() {
            REGISTER_PATH => "created",
            EDIT_PATH => "renamed",
            _ => return None,
        };
        Some(RouteEvent {
            name: ev.into(),
            payload: serde_json::json!({"path": view.path}),
        })
    }
}
