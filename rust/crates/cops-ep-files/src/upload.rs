//! `POST /api/files/upload` yerel dalı, AKIŞLI (`web.py _handle_files_upload` + `files.resolve_upload_target/write_upload`).
//! Gövde TAMPONLANMAZ: 1 MiB'lık parçalar aynı dizindeki geçici dosyaya yazılır (bellek tavanı ~1 MiB + hyper çerçevesi).
//! Karar gövdeden ÖNCE: parametre/boyut hataları Python ile aynı yanıtı Rust'ta verir; uzak host, bilinmeyen/belirsiz oturum,
//! kök dışı hedef, geçersiz ad, var olan dosya (overwrite yok) = Python'a (gövde okunmadan, bayt bayt).
use crate::hooks::FilesCfg;
use crate::resolve::{is_secret, pin_parent, within_roots, PinnedParent};
use bytes::Bytes;
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodySink, RouteResponse, StreamHook, StreamStart};
use cops_state::{Json, Map};
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub const UPLOAD_PATH: &str = "/api/files/upload";
/// `files.MAX_UPLOAD_BYTES`.
pub const MAX_UPLOAD_BYTES: u64 = 200 * 1024 * 1024;
/// Parça tamponu (Python `_UPLOAD_CHUNK`).
pub const CHUNK: usize = 1024 * 1024;

fn perr(
    status: u16,
    en: bool,
    key: &str,
    name: &str,
    filename: &str,
    extra: &str,
) -> RouteResponse {
    let msg = match (key, en) {
        ("name_required", false) => "name gerekli".to_string(),
        ("name_required", true) => "name is required".to_string(),
        ("filename_required", false) => "filename gerekli".to_string(),
        ("filename_required", true) => "filename is required".to_string(),
        ("files_empty_upload", false) => "gönderilen dosya boş".to_string(),
        ("files_empty_upload", true) => "uploaded file is empty".to_string(),
        ("files_upload_incomplete", false) => {
            format!("{name}: '{filename}' eksik geldi (bağlantı koptu), kaydedilmedi")
        }
        ("files_upload_incomplete", true) => {
            format!("{name}: '{filename}' arrived incomplete (connection dropped), not saved")
        }
        ("files_upload_too_large", false) => {
            format!("{name}: dosya yükleme sınırını aşıyor (>{extra}MB)")
        }
        ("files_upload_too_large", true) => {
            format!("{name}: file exceeds the upload size limit (>{extra}MB)")
        }
        ("files_exists", false) => {
            format!("{name}: '{filename}' zaten var (üzerine yazmak için overwrite gönderin)")
        }
        ("files_exists", true) => {
            format!("{name}: '{filename}' already exists (send overwrite to replace it)")
        }
        _ => format!("{name}: {extra}"), // files_io_error
    };
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str(msg));
    m.insert("code".into(), Json::Str(key.into()));
    let mut r = cops_ep_state::json_response(&Json::Object(m));
    r.status = status;
    r
}

fn q(raw: &str, k: &str) -> String {
    cops_auth::query_param(raw, k).unwrap_or_default()
}

fn strip(s: &str) -> String {
    s.trim().to_string()
}

pub struct UploadHook(pub Arc<FilesCfg>);

struct Target {
    dest: PathBuf,
    length: u64,
    overwrite: bool,
    en: bool,
    name: String,
    filename: String,
}

impl UploadHook {
    /// Gövdeden önceki karar. `Ok(Target)` = Rust alır; `Err(None)` = Python; `Err(Some(r))` = bu yanıt.
    fn decide(cfg: &FilesCfg, view: &RequestView) -> Result<Target, Option<RouteResponse>> {
        if view
            .headers
            .iter()
            .any(|(k, _)| k.starts_with("x-cops-fwd"))
        {
            return Err(None);
        }
        let raw = &view.raw_query;
        let en = q(raw, "lang") == "en";
        let name = strip(&q(raw, "name"));
        let dir_path = Some(strip(&q(raw, "path"))).filter(|s| !s.is_empty());
        let filename = strip(&q(raw, "filename"));
        let overwrite = q(raw, "overwrite") == "1";
        if name.is_empty() {
            return Err(Some(perr(400, en, "name_required", "", "", "")));
        }
        if filename.is_empty() {
            return Err(Some(perr(400, en, "filename_required", "", "", "")));
        }
        let length: i64 = view
            .header("content-length")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        if length <= 0 {
            return Err(Some(perr(400, en, "files_empty_upload", "", "", "")));
        }
        if length as u64 > MAX_UPLOAD_BYTES {
            let mb = (MAX_UPLOAD_BYTES / (1024 * 1024)).to_string();
            return Err(Some(perr(
                413,
                en,
                "files_upload_too_large",
                &name,
                "",
                &mb,
            )));
        }
        if !cops_ep_state::local_host(raw) {
            return Err(None);
        }
        let found = (cfg.lookup)(&name).ok_or(None)?;
        // `_writable_roots`: yalnız proje kökü.
        let cwd = crate::hooks::normpath(&found.0);
        if !Path::new(&cwd).is_dir() {
            return Err(None);
        }
        let roots = vec![("project".to_string(), cwd.clone())];
        let target_dir = dir_path.unwrap_or(cwd);
        let real_dir = within_roots(&target_dir, &roots, &cfg.state_dir).ok_or(None)?;
        if !real_dir.is_dir() {
            return Err(None);
        }
        let safe = filename.rsplit('/').next().unwrap_or("").to_string(); // os.path.basename
        if safe.is_empty() || safe == "." || safe == ".." || safe.contains('\0') {
            return Err(None);
        }
        let mut dest = real_dir.join(&safe);
        if is_secret(&dest, &cfg.state_dir) {
            return Err(None); // Python `forbidden` yanıtını verir
        }
        if std::fs::symlink_metadata(&dest)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            dest = within_roots(&dest.to_string_lossy(), &roots, &cfg.state_dir).ok_or(None)?;
        }
        if !overwrite && dest.exists() {
            return Err(None);
        }
        Ok(Target {
            dest,
            length: length as u64,
            overwrite,
            en,
            name,
            filename,
        })
    }
}

impl StreamHook for UploadHook {
    fn route(&self, view: &RequestView) -> bool {
        view.method == "POST" && view.path == UPLOAD_PATH
    }
    fn start(&self, view: RequestView) -> BoxFut<'_, StreamStart> {
        let cfg = self.0.clone();
        Box::pin(async move {
            let r = tokio::task::spawn_blocking(move || UploadHook::decide(&cfg, &view)).await;
            match r {
                Ok(Ok(t)) => StreamStart::Sink(Box::new(UploadSink::new(t))),
                Ok(Err(Some(resp))) => StreamStart::Respond(resp),
                _ => StreamStart::Pass,
            }
        })
    }
}

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Hedefle AYNI dizinde, hedef adını İÇERMEYEN kısa geçici ad (`files._tmp_name`).
fn tmp_name(dest: &Path) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    dest.parent().unwrap_or(Path::new("/")).join(format!(
        ".claudeops-upload-{}-{n}-{t:08x}.tmp",
        std::process::id()
    ))
}

/// Açılmış geçici dosya: sahibi düşünce silinir (istek yarıda iptal edilse, hatta `spawn_blocking` sürerken
/// bekleyen future düşse bile; o durumda görevin çıktısı atılır). Taşıma sonrası silme sessizce boşa düşer.
struct TmpFile {
    path: PathBuf,
    f: File,
    /// `path` bu sabitlenmiş dizin üzerinden (F4); `pin.path()` = hedef. Silme (`drop`) anında da açık.
    pin: PinnedParent,
}

impl Drop for TmpFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct UploadSink {
    t: Target,
    file: Option<TmpFile>,
    buf: Vec<u8>,
    received: u64,
}

impl UploadSink {
    fn new(t: Target) -> UploadSink {
        UploadSink {
            t,
            file: None,
            buf: Vec::with_capacity(CHUNK),
            received: 0,
        }
    }

    fn io_err(&self, e: &std::io::Error) -> RouteResponse {
        perr(
            500,
            self.t.en,
            "files_io_error",
            &self.t.name,
            "",
            &if e.to_string() == "forbidden" {
                "forbidden".to_string()
            } else {
                format!("io_error: {e}")
            },
        )
    }

    /// Tamponu diske yazar (ilk çağrıda hedefin üst dizinini sabitler, geçici dosyayı O_EXCL|O_NOFOLLOW açar).
    async fn flush(&mut self) -> Result<(), RouteResponse> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let data = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
        let (dest, file) = (self.t.dest.clone(), self.file.take());
        let r = tokio::task::spawn_blocking(move || -> std::io::Result<TmpFile> {
            let mut t = match file {
                Some(t) => t,
                None => {
                    // Python `write_upload`: sabitlenemezse "forbidden" (500 `files_io_error`)
                    let pin =
                        pin_parent(&dest).ok_or_else(|| std::io::Error::other("forbidden"))?;
                    let tmp = tmp_name(pin.path());
                    let f = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .custom_flags(libc::O_NOFOLLOW)
                        .mode(0o644)
                        .open(&tmp)?;
                    TmpFile { path: tmp, f, pin }
                }
            };
            t.f.write_all(&data)?;
            Ok(t)
        })
        .await;
        match r {
            Ok(Ok(f)) => {
                self.file = Some(f);
                Ok(())
            }
            Ok(Err(e)) => Err(self.io_err(&e)),
            Err(_) => Err(perr(
                500,
                self.t.en,
                "files_io_error",
                &self.t.name,
                "",
                "io_error: görev düştü",
            )),
        }
    }

    fn cleanup(&mut self) {
        self.file = None;
    }
}

impl BodySink for UploadSink {
    fn write(&mut self, chunk: Bytes) -> BoxFut<'_, Result<(), RouteResponse>> {
        Box::pin(async move {
            self.received += chunk.len() as u64;
            self.buf.extend_from_slice(&chunk);
            if self.buf.len() >= CHUNK {
                if let Err(r) = self.flush().await {
                    self.cleanup();
                    return Err(r);
                }
            }
            Ok(())
        })
    }

    fn finish(mut self: Box<Self>, complete: bool) -> BoxFut<'static, RouteResponse> {
        Box::pin(async move {
            if complete && self.received == self.t.length {
                if let Err(r) = self.flush().await {
                    self.cleanup();
                    return r;
                }
                let (overwrite, file) = (self.t.overwrite, self.file.take());
                let r = tokio::task::spawn_blocking(move || match file {
                    Some(t) => commit(&t.f, &t.path, t.pin.path(), overwrite),
                    None => Commit::Err(std::io::Error::other("boş gövde")),
                })
                .await;
                return match r {
                    Ok(Commit::Done) => {
                        let mut m = Map::new();
                        m.insert("ok".into(), Json::Bool(true));
                        m.insert(
                            "path".into(),
                            Json::Str(self.t.dest.to_string_lossy().into_owned()),
                        );
                        cops_ep_state::json_response(&Json::Object(m))
                    }
                    Ok(Commit::Exists) => perr(
                        409,
                        self.t.en,
                        "files_exists",
                        &self.t.name,
                        &self.t.filename,
                        "",
                    ),
                    Ok(Commit::Err(e)) => perr(
                        500,
                        self.t.en,
                        "files_io_error",
                        &self.t.name,
                        "",
                        &format!("io_error: {e}"),
                    ),
                    Err(_) => perr(
                        500,
                        self.t.en,
                        "files_io_error",
                        &self.t.name,
                        "",
                        "io_error: görev düştü",
                    ),
                };
            }
            self.cleanup();
            perr(
                400,
                self.t.en,
                "files_upload_incomplete",
                &self.t.name,
                &self.t.filename,
                "",
            )
        })
    }
}

enum Commit {
    Done,
    Exists,
    Err(std::io::Error),
}

/// `write_upload` sonu: fsync, izin koru, `replace` ya da `link` (atomik, ezmez), dizin fsync.
fn commit(f: &File, tmp: &Path, dest: &Path, overwrite: bool) -> Commit {
    let res = (|| -> Result<Commit, std::io::Error> {
        f.sync_all()?;
        // Üzerine yazılan dosyanın izinleri (+x) korunur; setuid/setgid/sticky taşınmaz.
        if !std::fs::symlink_metadata(dest)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            if let Ok(m) = std::fs::metadata(dest) {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    tmp,
                    std::fs::Permissions::from_mode(m.permissions().mode() & 0o777),
                );
            }
        }
        if overwrite {
            std::fs::rename(tmp, dest)?;
        } else {
            match std::fs::hard_link(tmp, dest) {
                Ok(()) => std::fs::remove_file(tmp)?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = std::fs::remove_file(tmp);
                    return Ok(Commit::Exists);
                }
                Err(e)
                    if matches!(
                        e.raw_os_error(),
                        Some(libc::EPERM | libc::ENOTSUP | libc::EXDEV | libc::EMLINK)
                    ) =>
                {
                    if std::fs::symlink_metadata(dest).is_ok() {
                        let _ = std::fs::remove_file(tmp);
                        return Ok(Commit::Exists);
                    }
                    std::fs::rename(tmp, dest)?;
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(dir) = dest.parent() {
            if let Ok(d) = File::open(dir) {
                let _ = d.sync_all();
            }
        }
        Ok(Commit::Done)
    })();
    match res {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(tmp);
            Commit::Err(e)
        }
    }
}

#[cfg(test)]
mod drop_tests {
    use super::*;
    use std::task::{Context, Poll, Waker};

    fn sink(dir: &Path) -> UploadSink {
        UploadSink::new(Target {
            dest: dir.join("big.bin"),
            overwrite: false,
            length: 3 * CHUNK as u64,
            name: "s1".into(),
            filename: "big.bin".into(),
            en: true,
        })
    }

    fn count(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropping_a_half_written_sink_removes_the_temp() {
        let d = tempfile::tempdir().unwrap();
        let mut s = sink(d.path());
        s.write(Bytes::from(vec![7u8; CHUNK])).await.ok().unwrap();
        assert_eq!(count(d.path()), 1);
        drop(s);
        assert_eq!(count(d.path()), 0);
    }

    #[test]
    fn dropping_the_write_future_mid_flush_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        let _g = rt.enter();
        // Tek engelleyici iş parçacığı meşgulken ilk yoklama beklemede kalır: yazım future düştükten SONRA koşar.
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let busy = tokio::task::spawn_blocking(move || wait.recv());
        let mut s = sink(d.path());
        {
            let mut fut = s.write(Bytes::from(vec![7u8; CHUNK]));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Pending));
        }
        drop(s);
        go.send(()).unwrap();
        rt.block_on(async {
            busy.await.unwrap().unwrap();
            tokio::task::spawn_blocking(|| ()).await.unwrap();
        });
        assert_eq!(count(d.path()), 0);
    }
}
