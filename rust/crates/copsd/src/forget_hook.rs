//! rsremote: `POST /api/instances/forget` Rust'ta (`cops_ep_registry::instance_forget`). Geçmiş'ten gizler, süreç AÇMAZ/KAPATMAZ;
//! yalnız `instances.json` yazar (Python ile AYNI `instances.json.lock`). Kayıt YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa
//! (açılışta bakılır) ve tek kullanıcıda yapılır; varsayılan KAPALI. Geri dönüş: dosyayı sil + restart ya da `front_force_proxy`
//! dosyasına `/api/instances/forget` yaz + SIGHUP. Python `do_POST` sırası (`registry_hook` ile aynı): kimlik (vekil) -> gövde
//! (<= 2 MiB) -> `host` (yerel dışı = Python/B3a vekili) -> işleyici -> yalnız `ok`ta `/ws` uyandırması.
use crate::registry_hook::{fail, json_reply, local_host, MAX_JSON_BODY_BYTES};
use crate::routes::RouteCtx;
use cops_auth::authz::{BoxFut, RequestView};
use cops_procscan::{find_sessions, CpuMode};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::{Json, StateDir, StateDocs};
use std::sync::Arc;

pub const ACTIVATION_FILE: &str = "front_instances_forget";
pub const PATH: &str = "/api/instances/forget";

pub struct ForgetHook {
    docs: Arc<StateDocs>,
    procs: cops_procscan::Config,
    wake: Arc<dyn WakeSink>,
}

impl ForgetHook {
    /// `None` = kayıt yapılmamalı (neden stderr'e yazılır).
    pub fn new(ctx: &RouteCtx) -> Option<ForgetHook> {
        if ctx.multi_user {
            eprintln!("copsd: POST {PATH} Python'da: yerel uç yetki kancası takılı");
            return None;
        }
        let Some(home) = ctx.env.home.as_deref().filter(|h| !h.is_empty()) else {
            eprintln!("copsd: POST {PATH} Python'da: HOME yok");
            return None;
        };
        let dir = StateDir::at(&ctx.state_dir);
        let d = StateDocs::new(dir.clone()).with_logger(|m| eprintln!("copsd: statedocs {m}"));
        let docs = if ctx.db != dir.db() {
            d.with_db_path(&ctx.db)
        } else {
            d
        };
        Some(ForgetHook {
            docs: Arc::new(docs),
            procs: cops_procscan::Config::for_dirs(std::path::Path::new(home), &ctx.state_dir),
            wake: ctx.wake.clone(),
        })
    }

    fn run(&self, body: &Json) -> Option<cops_ep_registry::Reply> {
        let lang = if body.get("lang").and_then(Json::as_str) == Some("en") {
            "en"
        } else {
            "tr"
        };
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
        let dm = |_: &str| String::new();
        let hh = |_: &str, _: &str| false;
        let c = cops_ep_registry::Ctx {
            docs: &self.docs,
            lang,
            running: &running,
            default_model: &dm,
            has_history: &hh,
        };
        cops_ep_registry::instance_forget(&c, body)
    }
}

impl RouteHook for ForgetHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        // İmzalı iletilen istek (`X-Cops-Fwd*`) doğrulaması Python/enterprise'ta: kardeş kancalar gibi bırakılır.
        (view.method == "POST" && view.path == PATH && !cops_ep_hosts::has_fwd_header(view))
            .then_some(MAX_JSON_BODY_BYTES)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let bytes =
                match req.body {
                    Ok(b) => b,
                    Err(BodyError::TooLarge) => return Some(fail(
                        400,
                        "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body",
                    )),
                    Err(_) => return None,
                };
            let Ok(text) = std::str::from_utf8(&bytes) else {
                return Some(fail(400, "geçersiz JSON / invalid JSON"));
            };
            let text = if text.trim().is_empty() { "{}" } else { text };
            let Ok(data) = Json::parse(text) else {
                return Some(fail(400, "geçersiz JSON / invalid JSON"));
            };
            if !matches!(data, Json::Object(_)) {
                return Some(fail(
                    400,
                    "JSON gövde bir nesne olmalı / JSON body must be an object",
                ));
            }
            if !local_host(&data) {
                return None;
            }
            let me = self.clone_parts();
            let reply = tokio::task::spawn_blocking(move || me.run(&data))
                .await
                .ok()??;
            if reply.body.get("ok").is_some_and(Json::truthy) {
                self.wake.wake();
            }
            Some(json_reply(reply.status, &reply.body))
        })
    }
}

impl ForgetHook {
    fn clone_parts(&self) -> ForgetHook {
        ForgetHook {
            docs: self.docs.clone(),
            procs: self.procs.clone(),
            wake: self.wake.clone(),
        }
    }
}
