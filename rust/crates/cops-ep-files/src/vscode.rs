//! `POST /api/vscode/open` (web.py `_vscode_open`): oturumun proje kökünü ya da bir yolunu `code -n <yol>` ile AYRI VS Code
//! penceresinde açar (ateşle-unut). Yol çözümü `files.resolve_path`: `path` yoksa İLK kök; kök içi (symlink çözülmüş) ve VAR
//! (dosya ya da dizin) olmalı; okuma kökleri (claude transkript dizini) da geçerlidir (yazan uçların aksine).
//!
//! İlke (`browse.rs` ile aynı): Rust yalnız başarıyı cevaplar; kök dışı/yok, kök yok, `code` yok, göreli yol (Python süreç
//! cwd'sine göre çözer), NUL, uzak `host`, imzalı iletim, canlı-tekil olmayan oturum = `None` (Python hata kodunu üretir).
//! Pencereyi açan dış dünya [`CodeLauncher`] arkasında (görünür pencere = test edilemez yan etki); bağlanmadıkça uç kaydedilmez.
use crate::hooks::{signed_forward, FilesCfg};
use crate::mutate::text;
use crate::resolve::within_roots;
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{pycompat::strip, Json, Map};
use std::path::Path;
use std::sync::Arc;

pub const PATH: &str = "/api/vscode/open";
/// Durum dizininde bu dosya varsa (açılışta) uç Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_vscode_open_local";
const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// VS Code'u başlatan sınır.
pub trait CodeLauncher: Send + Sync {
    /// `shutil.which("code") is not None` (çağıran sürecin `PATH`i).
    fn available(&self) -> bool;
    /// `subprocess.Popen(["code", "-n", target], DEVNULL, DEVNULL)` + çocuğu arka planda toplamak. `Err` = başlatılamadı.
    fn open(&self, target: &Path) -> Result<(), String>;
}

/// Üretim: `PATH` araması + `code -n <yol>`, çocuk ayrı iş parçacığında beklenir (zombi kalmaz).
pub struct SystemCode;

impl CodeLauncher for SystemCode {
    fn available(&self) -> bool {
        std::env::var_os("PATH").is_some_and(|p| {
            std::env::split_paths(&p).any(|d| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::metadata(d.join("code"))
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
        })
    }
    fn open(&self, target: &Path) -> Result<(), String> {
        let mut child = std::process::Command::new("code")
            .arg("-n")
            .arg(target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

/// `files_mod.resolve_path` başarı yolu (`path` yok = ilk kök).
fn resolve(cfg: &FilesCfg, name: &str, path: Option<&str>) -> Option<std::path::PathBuf> {
    let f = cfg.find(name)?;
    let roots = cfg.roots(&f);
    let first = roots.first()?;
    let real = within_roots(path.unwrap_or(&first.1), &roots)?;
    real.exists().then_some(real)
}

fn serve(
    cfg: &FilesCfg,
    code: &dyn CodeLauncher,
    view: &RequestView,
    body: &[u8],
) -> Option<RouteResponse> {
    if signed_forward(view) {
        return None;
    }
    let t = std::str::from_utf8(body).ok()?;
    let data = Json::parse(if t.is_empty() { "{}" } else { t }).ok()?;
    let m = data.as_object()?;
    match m.get("host") {
        None => {}
        Some(v) if !v.truthy() => {}
        Some(Json::Str(h)) => {
            let h = strip(h);
            if !(h.is_empty() || h == "local") {
                return None;
            }
        }
        Some(_) => return None,
    }
    let name = text(m, "name")?;
    if name.is_empty() {
        return None;
    }
    // `data.get("path") or None`: ŞERİTLENMEZ; metin olmayan dolu değer Python'a
    let path: Option<&str> = match m.get("path") {
        None => None,
        Some(v) if !v.truthy() => None,
        Some(Json::Str(s)) => Some(s),
        Some(_) => return None,
    };
    if let Some(p) = path {
        if !p.starts_with('/') || p.starts_with("//") || p.contains('\0') {
            return None;
        }
    }
    let real = resolve(cfg, &name, path)?;
    if !code.available() {
        return None; // vscode_not_found
    }
    code.open(&real).ok()?;
    let mut out = Map::new();
    out.insert("ok".into(), Json::Bool(true));
    Some(cops_ep_state::json_response(&Json::Object(out)))
}

/// `POST /api/vscode/open` (yerel dal; başarı yolu).
pub struct VscodeHook {
    cfg: Arc<FilesCfg>,
    code: Arc<dyn CodeLauncher>,
}

impl VscodeHook {
    pub fn new(cfg: Arc<FilesCfg>, code: Arc<dyn CodeLauncher>) -> VscodeHook {
        VscodeHook { cfg, code }
    }
}

impl RouteHook for VscodeHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == PATH).then_some(BODY_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass_body: çağrılmaz
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let (cfg, code) = (self.cfg.clone(), self.code.clone());
        Box::pin(async move {
            let b = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) | Err(BodyError::Read) => return None,
            };
            tokio::task::spawn_blocking(move || serve(&cfg, &*code, &req.view, &b))
                .await
                .ok()
                .flatten()
        })
    }
}
