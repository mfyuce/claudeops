//! C6c dilim 5 (`docs/rs-c6c.md`): OpenAI uyumlu `/v1` yüzü Rust'ta: `POST /v1/chat/completions` ve `GET /v1/models`.
//!
//! Çekirdek `cops-ep-v1`dedir (planlayıcı + gerçek `RealV1Host`, özel tmux soketinde kuru koşu testli, süreçler arası `flock`);
//! burası yalnız HTTP bağıdır. YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa (açılışta bakılır; varsayılan KAPALI), tek
//! kullanıcıda ve oturum çekirdeği kurulabiliyorsa kaydedilir. Geri dönüş: dosyayı sil + restart ya da `front_force_proxy` + SIGHUP.
//!
//! Kimlik: vekil `web.token`ı denetler (sorgu `?token=` ya da `Authorization: Bearer`); BAŞARISIZSA [`pass_unauthorized`]
//! ile istek Python'a gider ve Python'un OpenAI hata zarflı 401'ini verir (rs-ep-c6c-rest §B.3 riski kapandı: vekil kendi
//! `{"ok":false}` 401'ini üretmez).
//!
//! Python'a bırakılanlar (kanca `None`): gövde okunamadı, JSON NESNESİ değil (Python `_v1_error` 400 verir),
//! imzalı iletim. Gönderilen oturum yok/tur zaman aşımı gibi her şey planlayıcının kendi hata zarfıyla Rust'ta cevaplanır.
//!
//! [`pass_unauthorized`]: cops_proxy::gate::RouteHook::pass_unauthorized

use crate::routes::RouteCtx;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_v1::chat::{chat_completion, Out};
use cops_ep_v1::real_host::{NameLocks, RealV1Host, V1Env, LOCK_WAIT};
use cops_ep_v1::TIMEOUT_SECS;
use cops_providers::pyjson::Py;
use cops_providers::real::pane::TmuxPane;
use cops_providers::settings::Settings;
use cops_providers::Live;
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_proxy::routes::RouteTable;
use cops_state::StateDocs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// Etkinleştirme dosyası (durum dizininde).
pub const ACTIVATION_FILE: &str = "front_v1_local";
pub const CHAT_PATH: &str = "/v1/chat/completions";
pub const MODELS_PATH: &str = "/v1/models";

/// Python `MAX_JSON_BODY_BYTES`.
const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// Tur en çok `TIMEOUT_SECS` (180) + aynı ada bekleyen bir önceki tur ([`LOCK_WAIT`], 210): vekil varsayılanı (60) yetmez.
/// Vekil bu sürede 503 verir ama süren engelleyici işi DURDURAMAZ; bu yüzden gönderim süresi (`send_deadline`) bundan bir tam
/// tur önce dolar: istemciye hata döndükten sonra mesaj yazılmaz.
const HOOK_TIMEOUT: Duration = Duration::from_secs(420);
const _: () = assert!(HOOK_TIMEOUT.as_secs() > LOCK_WAIT.as_secs() + TIMEOUT_SECS as u64);
/// Aynı anda iş parçacığı tutan sohbet isteği tavanı: engelleyici havuz (tokio varsayılanı 512) öteki panel kancalarıyla ortak.
/// Fazlası iş parçacığı tutmadan, aynı süre sınırıyla bekler.
const MAX_CHATS: usize = 128;

/// Gerçek [`V1Env`]: tarama `cops-procscan`, kayıt `Instances`, tmux olguları `cops-tmux` (aynı `SysProbe` kuralı).
pub struct CopsdV1Env {
    pub scan: cops_procscan::Config,
    pub docs: Arc<StateDocs>,
    pub tmux: cops_tmux::Tmux,
    /// `agy_sids` yazım yolu için.
    pub svc: Arc<cops_session_svc::SessionSvc>,
}

impl V1Env for CopsdV1Env {
    fn scan(&self) -> Result<Vec<cops_procscan::Session>, String> {
        let scan = cops_procscan::find_sessions(&self.scan, cops_procscan::CpuMode::Skip);
        if let Some(e) = scan.diag.proc_root_error {
            return Err(format!("süreç tablosu okunamadı: {e}"));
        }
        Ok(scan.sessions)
    }
    fn registered(&self, name: &str) -> bool {
        !matches!(
            cops_state::instances::Instances::new(&self.docs).get(name),
            None | Some(cops_state::Json::Null)
        )
    }
    fn tmux_backed(&self, pid: u32) -> bool {
        self.tmux.is_tmux_backed(pid)
    }
    fn has_session(&self, name: &str) -> bool {
        self.tmux.has_session(name).unwrap_or(false)
    }
    fn remember_live_sid(&self, name: &str, sid: &str) {
        if let Err(e) = cops_providers::agy_resume::remember_live_sid(&self.svc.rt.agy_sids(), name, sid) {
            eprintln!("copsd: agy kimliği kaydedilemedi ({name}): {e}");
        }
    }
    fn open_dialog(&self, s: &cops_procscan::Session) -> String {
        cops_procscan::owner_dialog::open_dialog_reason_strict(
            &self.scan,
            &s.cli,
            &s.cwd,
            s.sid.as_deref(),
            s.pid,
        )
    }
}

/// `secrets.token_hex(12)`: `/dev/urandom`dan 12 bayt; okunamazsa saat + sayaç (benzersizlik yeter, tahmin edilemezlik gerekmez).
pub(crate) fn token_hex12() -> String {
    use std::io::Read;
    let mut b = [0u8; 12];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok();
    if !ok {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mix = (t ^ (u128::from(std::process::id()) << 64) ^ u128::from(n)).to_le_bytes();
        b.copy_from_slice(&mix[..12]);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

struct Inner {
    env: CopsdV1Env,
    svc: Arc<cops_session_svc::SessionSvc>,
    paths: cops_providers::Paths,
    locks: NameLocks,
    lock_dir: PathBuf,
    /// [`MAX_CHATS`].
    slots: Arc<Semaphore>,
}

impl Inner {
    /// `RealV1Host`u (ödünç alan yapılarla) kurup `f`e verir. `send_deadline`: bu andan sonra mesaj gönderilmez.
    fn with_host<R>(
        &self,
        send_deadline: Instant,
        f: impl FnOnce(&RealV1Host<'_, TmuxPane>) -> R,
    ) -> R {
        let settings = Settings::from_json(
            &std::fs::read_to_string(self.paths.settings_json()).unwrap_or_default(),
        );
        let probe = self.svc.rt.probe();
        let live = Live {
            settings: &settings,
            paths: &self.paths,
            probe: &probe,
            clock: self.svc.rt.clock(),
        };
        let pane =
            TmuxPane::new(self.svc.tmux.clone()).with_diag(Arc::new(self.svc.rt.diag.clone()));
        let lock_dir = self.lock_dir.to_string_lossy().into_owned();
        let host = RealV1Host {
            env: &self.env,
            pane: &pane,
            live: &live,
            locks: &self.locks,
            lock_dir: Some(&lock_dir),
            send_deadline,
            new_id: &|| format!("chatcmpl-{}", token_hex12()),
            now: &unix_now,
        };
        f(&host)
    }
}

/// YAZAN kancanın engelleyici işi: panik Python'a YENİDEN oynatılmaz (`None` olurdu; mesaj ikinci kez yazılırdı, ucli ikinci kez
/// koşardı), `on_panic` yanıtı döner.
pub(crate) fn no_replay(
    done: Result<Option<RouteResponse>, tokio::task::JoinError>,
    on_panic: impl FnOnce() -> RouteResponse,
) -> Option<RouteResponse> {
    done.unwrap_or_else(|e| {
        eprintln!("copsd: route_hook_failed: {e}");
        Some(on_panic())
    })
}

fn signed_forward(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

/// `Out` -> Python `_json` / `_sse_chunks` baytları.
fn out_response(out: &Out) -> RouteResponse {
    match out {
        Out::Json(r) => RouteResponse {
            status: r.status,
            headers: vec![(
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: r.body_bytes(),
        },
        Out::Stream(chunks) => RouteResponse {
            status: 200,
            headers: vec![
                (
                    "Content-Type".into(),
                    "text/event-stream; charset=utf-8".into(),
                ),
                ("Cache-Control".into(), "no-cache".into()),
            ],
            body: cops_ep_v1::sse_body(chunks).into_bytes(),
        },
    }
}

pub struct V1Hook {
    inner: Arc<Inner>,
}

impl V1Hook {
    fn serve_chat(inner: &Inner, body: &[u8], send_deadline: Instant) -> Option<RouteResponse> {
        let text = std::str::from_utf8(body).ok()?;
        let text = if text.is_empty() { "{}" } else { text };
        let data = Py::parse(text)?;
        if !matches!(data, Py::Object(_)) {
            return None; // Python `_v1_error` 400
        }
        Some(inner.with_host(send_deadline, |h| {
            out_response(&chat_completion(h, &data))
        }))
    }
}

impl RouteHook for V1Hook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        match (view.method.as_str(), view.path.as_str()) {
            ("POST", CHAT_PATH) => Some(BODY_LIMIT),
            ("GET", MODELS_PATH) if !signed_forward(view) => Some(0),
            _ => None,
        }
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass*: çağrılmaz
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn pass_unauthorized(&self) -> bool {
        true
    }
    fn timeout(&self) -> Duration {
        HOOK_TIMEOUT
    }
    fn handle_or_pass(&self, _view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let inner = self.inner.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let models = inner.with_host(Instant::now(), |h| h.models());
                Some(cops_ep_state::json_response(&models))
            })
            .await
            .ok()
            .flatten()
        })
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let inner = self.inner.clone();
        // isteğin gelişinden sayılır: sırada geçen süre de paydan düşer
        let send_deadline = Instant::now() + LOCK_WAIT;
        Box::pin(async move {
            if signed_forward(&req.view) {
                return None;
            }
            let b = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) => {
                    return Some(out_response(&Out::Json(cops_ep_v1::oversized_body())))
                }
                Err(BodyError::Read) => return None,
            };
            let slot = inner.slots.clone().acquire_owned();
            let Ok(Ok(slot)) = tokio::time::timeout_at(send_deadline.into(), slot).await else {
                return Some(out_response(&Out::Json(cops_ep_v1::overloaded())));
            };
            let done = tokio::task::spawn_blocking(move || {
                let _slot = slot; // istek kesilse de iş bitene kadar tutulur
                V1Hook::serve_chat(&inner, &b, send_deadline)
            })
            .await;
            no_replay(done, || {
                out_response(&Out::Json(cops_ep_v1::internal_error()))
            })
        })
    }
}

/// Etkin mi (dosya var).
pub fn enabled(state_dir: &Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

/// Rotaları kaydeder; ön koşul eksikse hiçbir şey kaydetmez (neden stderr'e).
pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    if !enabled(&ctx.state_dir) {
        return;
    }
    if ctx.multi_user {
        eprintln!("copsd: /v1 Python'da: yerel uç yetki kancası takılı");
        return;
    }
    let (paths, svc) = match (crate::session_hook::paths_of(ctx), ctx.shared_session_svc()) {
        (Ok(p), Ok(s)) => (p, s),
        (Err(why), _) | (_, Err(why)) => {
            eprintln!("copsd: /v1 Python'da: {why}");
            return;
        }
    };
    let scan = cops_procscan::Config::for_dirs(Path::new(&paths.home), &ctx.state_dir);
    let inner = Arc::new(Inner {
        env: CopsdV1Env {
            scan,
            docs: ctx.state.clone(),
            tmux: ctx.tmux.clone(),
            svc: svc.clone(),
        },
        lock_dir: ctx.state_dir.join("v1_locks"),
        locks: NameLocks::default(),
        slots: Arc::new(Semaphore::new(MAX_CHATS)),
        paths,
        svc,
    });
    let hook: Arc<dyn RouteHook> = Arc::new(V1Hook { inner });
    table.post(CHAT_PATH, hook.clone());
    table.get(MODELS_PATH, hook);
    eprintln!("copsd: /v1/chat/completions + /v1/models (C6c dilim 5) Rust'ta");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_panicking_write_is_answered_not_replayed_to_python() {
        let run = |f: fn() -> Option<RouteResponse>| async move {
            no_replay(tokio::task::spawn_blocking(f).await, || {
                out_response(&Out::Json(cops_ep_v1::internal_error()))
            })
        };
        let r = run(|| panic!("deneme")).await.expect("Python'a düştü");
        assert_eq!(r.status, 500);
        let body = String::from_utf8(r.body).unwrap();
        assert!(body.starts_with(r#"{"error": {"message""#), "{body}");
        // panik yoksa kancanın kararı aynen: `None` Python'a
        assert!(run(|| None).await.is_none());
    }
}
