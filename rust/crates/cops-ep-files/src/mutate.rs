//! Dosya gezgini YAZAN uçlar: `POST /api/files/{delete,rename,mkdir,write}` (`files.delete_path/rename_path/make_folder/
//! write_text`). YALNIZ proje kökü yazılabilir (`files._writable_roots`: sağlayıcı meta kökleri okunur ama değiştirilmez).
//!
//! İlke (`browse.rs`/`hooks.rs` ile aynı): Rust yalnız BAŞARI yolunu cevaplar. Her ön koşul (kök dışı, kökün kendisi, yok,
//! var, geçersiz ad, UTF-8 olmayan eski içerik, boyut sınırı, `create` kuralları, NUL, uzak `host`, imzalı iletim,
//! canlı-tekil olmayan oturum) yan etkiden ÖNCE denetlenir ve sağlanmazsa `None` = Python hata kodu/durumuyla cevaplar.
//! Yan etki başladıktan sonra bir G/Ç hatası gelirse de `None`: tek sistem çağrılı işlemlerde (unlink/mkdir/rename) etki
//! olmamıştır; `delete` dizin ağacında kısmi silme olabilir, Python kalanı yeniden dener (yanıt `io_error` yerine
//! `ok`/`not_found` olabilir; kayıp yok). Python `io_error.detail` metni Rust'ta ÜRETİLMEZ (bilinçli).
//!
//! İnce noktalar: göreli yol ilk köke (proje) göre çözülür (`files._absolute`); `write`, `delete`, `rename`, `mkdir` üst dizini sabitleyip işler (F4, S26);
//! `rename` dosyada `link`+`unlink` (hedef VARSA ezmez), dizinde `renameat2(RENAME_NOREPLACE)`; `write` mevcut dosyada aynı
//! dizinde geçici dosya + fsync + chmod + `rename` + dizin fsync, izinler korunur, tutarlı CRLF dosya CRLF kalır. `create`
//! de geçici dosya + fsync + üzerine YAZMAYAN rename. TEK istisna yukarıdaki `None` kuralına: `create` yarışında hedef
//! arada oluşmuşsa Rust Python'un `io_error` yanıtını (500) kendisi verir; `None` olsa Python yeniden dener ve ezerdi.
use crate::hooks::{normpath, signed_forward, FilesCfg};
use crate::resolve::{holds_state_dir, is_secret, pin_parent, realpath, within_roots};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{pycompat::strip, Json, Map};
use std::ffi::CString;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const DELETE_PATH: &str = "/api/files/delete";
pub const RENAME_PATH: &str = "/api/files/rename";
pub const MKDIR_PATH: &str = "/api/files/mkdir";
pub const WRITE_PATH: &str = "/api/files/write";
pub const PATHS: [&str; 4] = [DELETE_PATH, RENAME_PATH, MKDIR_PATH, WRITE_PATH];
/// Durum dizininde bu dosya varsa (açılışta) dört yazan uç Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_files_write_local";
const BODY_LIMIT: usize = 2 * 1024 * 1024;
/// `files.MAX_VIEW_BYTES`.
pub const MAX_VIEW_BYTES: usize = 5 * 1024 * 1024;
/// `files.CREATABLE_DOCS`.
pub const CREATABLE_DOCS: [&str; 3] = ["TODO.md", "TOBEDECIDED.md", "DONE.md"];

fn ok_obj(extra: &[(&str, Json)]) -> Json {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(true));
    for (k, v) in extra {
        m.insert((*k).into(), v.clone());
    }
    Json::Object(m)
}

/// `files._writable_roots`: yalnız `project`.
fn writable_roots(cfg: &FilesCfg, name: &str) -> Option<Vec<(String, String)>> {
    let f = cfg.find(name)?;
    Some(
        cfg.roots(&f)
            .into_iter()
            .filter(|(k, _)| k == "project")
            .collect(),
    )
}

fn clean(s: &str) -> bool {
    !s.contains('\0')
}

fn lexists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

fn is_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// `files._resolve_entry`: son bileşen symlink ise ÇÖZMEZ (dizin çözülür ve kök-içi doğrulanır).
fn resolve_entry(path: &str, roots: &[(String, String)], state_dir: &Path) -> Option<PathBuf> {
    // `files._absolute`: göreli yol ilk köke (proje) göre
    let abs = Path::new(&roots.first()?.1).join(path);
    let lex = PathBuf::from(normpath(abs.to_str()?));
    if is_link(&lex) {
        let parent = within_roots(lex.parent()?.to_str()?, roots, state_dir)?;
        let entry = parent.join(lex.file_name()?);
        return (!is_secret(&entry, state_dir)).then_some(entry);
    }
    within_roots(path, roots, state_dir)
}

/// `files._is_a_root`.
fn is_a_root(real: &Path, roots: &[(String, String)]) -> bool {
    roots
        .iter()
        .any(|(_, r)| realpath(r).is_some_and(|rr| rr == real))
}

/// Python `os.path.basename` (son `/`ten sonrası; `a/` -> boş).
fn basename(s: &str) -> &str {
    s.rsplit_once('/').map_or(s, |(_, b)| b)
}

/// `rename`/`mkdir` yeni ad kuralı: `basename((x or "").strip())`, boş/`.`/`..` geçersiz.
fn safe_name(x: &str) -> Option<String> {
    let s = strip(x);
    let b = basename(s).to_string();
    (!b.is_empty() && b != "." && b != ".." && clean(&b)).then_some(b)
}

pub fn do_delete(cfg: &FilesCfg, name: &str, path: &str) -> Option<Json> {
    if path.starts_with("//") || !clean(path) {
        return None;
    }
    let roots = writable_roots(cfg, name)?;
    let real = resolve_entry(path, &roots, &cfg.state_dir)?;
    if is_a_root(&real, &roots) || !lexists(&real) || holds_state_dir(&real, &cfg.state_dir) {
        return None;
    }
    delete_resolved(&real)?;
    Some(ok_obj(&[]))
}

/// Doğrulanmış yolu siler; üst dizin sabitlenir (S26: ara dizin sonradan bağa çevrilirse kök dışı silinmesin).
fn delete_resolved(real: &Path) -> Option<()> {
    let pin = pin_parent(real)?;
    let real = pin.path();
    let is_dir = std::fs::metadata(real).is_ok_and(|m| m.is_dir()) && !is_link(real);
    let r = if is_dir {
        std::fs::remove_dir_all(real)
    } else {
        std::fs::remove_file(real)
    };
    r.ok()
}

/// `files._rename_noreplace`: hedef VARSA hata (boş dizin dahil ezmez). `Ok(true)` yapıldı, `Ok(false)` hedef var.
fn rename_noreplace(src: &Path, dst: &Path) -> std::io::Result<bool> {
    let (s, d) = (
        CString::new(src.as_os_str().as_bytes()).map_err(std::io::Error::other)?,
        CString::new(dst.as_os_str().as_bytes()).map_err(std::io::Error::other)?,
    );
    // SAFETY: iki NUL sonlu C dizgesi, çağrı süresince yaşıyor.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            s.as_ptr(),
            libc::AT_FDCWD,
            d.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        return Ok(true);
    }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EEXIST | libc::ENOTEMPTY) => Ok(false),
        Some(libc::ENOSYS | libc::EINVAL | libc::EPERM | libc::ENOTSUP) => {
            if lexists(dst) {
                return Ok(false);
            }
            std::fs::rename(src, dst)?;
            Ok(true)
        }
        _ => Err(e),
    }
}

pub fn do_rename(cfg: &FilesCfg, name: &str, path: &str, new_name: &str) -> Option<Json> {
    if path.starts_with("//") || !clean(path) {
        return None;
    }
    let roots = writable_roots(cfg, name)?;
    let real = resolve_entry(path, &roots, &cfg.state_dir)?;
    if is_a_root(&real, &roots) || !lexists(&real) || holds_state_dir(&real, &cfg.state_dir) {
        return None;
    }
    let safe = safe_name(new_name)?;
    let new_real = real.parent()?.join(&safe);
    if is_secret(&new_real, &cfg.state_dir) {
        return None;
    }
    let real_s = real.to_str()?.to_string();
    if new_real == real {
        return Some(ok_obj(&[("path", Json::Str(real_s))]));
    }
    if lexists(&new_real) {
        return None; // exists
    }
    rename_resolved(&real, &new_real)?;
    Some(ok_obj(&[(
        "path",
        Json::Str(new_real.to_str()?.to_string()),
    )]))
}

/// Doğrulanmış yolu AYNI dizindeki `new_real` adına taşır; hedef varsa `None`.
fn rename_resolved(real: &Path, new_real: &Path) -> Option<()> {
    // S26: iki ad aynı dizinde, tek sabitleme ikisine yeter
    let pin = pin_parent(real)?;
    let real = pin.path();
    let new_real = &real.parent()?.join(new_real.file_name()?);
    let is_dir = std::fs::metadata(real).is_ok_and(|m| m.is_dir()) && !is_link(real);
    if is_dir {
        if !rename_noreplace(real, new_real).ok()? {
            return None;
        }
    } else {
        match std::fs::hard_link(real, new_real) {
            Ok(()) => {
                if std::fs::remove_file(real).is_err() {
                    let _ = std::fs::remove_file(new_real);
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return None,
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::EPERM | libc::ENOTSUP | libc::EXDEV | libc::EMLINK)
                ) =>
            {
                if !rename_noreplace(real, new_real).ok()? {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    Some(())
}

pub fn do_mkdir(cfg: &FilesCfg, name: &str, dir_path: Option<&str>, folder: &str) -> Option<Json> {
    if let Some(d) = dir_path {
        if d.starts_with("//") || !clean(d) {
            return None;
        }
    }
    let roots = writable_roots(cfg, name)?;
    let first = roots.first()?;
    let target = dir_path.unwrap_or(&first.1);
    let real_dir = within_roots(target, &roots, &cfg.state_dir)?;
    if !std::fs::metadata(&real_dir).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let safe = safe_name(folder)?;
    let dest = real_dir.join(&safe);
    if is_secret(&dest, &cfg.state_dir) || dest.exists() {
        return None;
    }
    mkdir_resolved(&dest)?;
    Some(ok_obj(&[("path", Json::Str(dest.to_str()?.to_string()))]))
}

/// Doğrulanmış yolda tek seviye dizin açar.
fn mkdir_resolved(dest: &Path) -> Option<()> {
    let pin = pin_parent(dest)?; // S26
    std::fs::create_dir(pin.path()).ok()
}

fn fsync_dir(p: &Path) {
    if let Ok(d) = std::fs::File::open(p) {
        let _ = d.sync_all();
    }
}

/// `files.write_text` `create` dalı: hedef ya TAM görünür ya hiç. `Ok(false)` = hedef arada oluşmuş (dokunulmadı).
/// Her başarısız yolda geçici dosya silinir.
fn create_atomic(dst: &Path, content: &[u8]) -> std::io::Result<bool> {
    let tmp = tmp_name(dst);
    let res = (|| -> std::io::Result<bool> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)?;
        f.write_all(content)?;
        f.sync_all()?;
        rename_noreplace(&tmp, dst)
    })();
    if matches!(res, Ok(true)) {
        if let Some(d) = dst.parent() {
            fsync_dir(d);
        }
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Python `repr(str)` (yol adları için yeterli alt küme).
fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// `web._files_mutation_err` `io_error` kolu (`FileExistsError` metniyle), durum 500.
fn exists_race(name: &str, dst: &Path) -> Option<(u16, Json)> {
    let detail = format!("[Errno 17] File exists: {}", py_repr(dst.to_str()?));
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str(format!("{name}: {detail}")));
    m.insert("code".into(), Json::Str("files_io_error".into()));
    Some((500, Json::Object(m)))
}

pub fn do_write(
    cfg: &FilesCfg,
    name: &str,
    path: &str,
    content: &str,
    create: bool,
) -> Option<(u16, Json)> {
    if path.starts_with("//") || !clean(path) {
        return None;
    }
    let roots = writable_roots(cfg, name)?;
    let resolved = within_roots(path, &roots, &cfg.state_dir)?;
    if !resolved.parent().is_some_and(|d| d.is_dir()) {
        return None;
    }
    // F4: üst dizin sabitlenir; aşağıdaki her adım `/proc/self/fd/<n>/<ad>` üzerinden
    let pin = pin_parent(&resolved)?;
    let real = pin.path().to_path_buf();
    let is_file = std::fs::metadata(&real).is_ok_and(|m| m.is_file());
    if !is_file {
        let base = real.file_name()?.to_str()?;
        let dir_ok = real.parent().is_some_and(|d| d.is_dir());
        if !(create && CREATABLE_DOCS.contains(&base) && dir_ok && !lexists(&real)) {
            return None;
        }
        if content.len() > MAX_VIEW_BYTES {
            return None;
        }
        return match create_atomic(&real, content.as_bytes()).ok()? {
            true => Some((200, ok_obj(&[("created", Json::Bool(true))]))),
            false => exists_race(name, &real),
        };
    }
    // mevcut dosya: eski içerik (en çok MAX+1 bayt) UTF-8 olmalı
    let old = {
        use std::io::Read;
        let mut buf = Vec::new();
        let _ = std::fs::File::open(&real)
            .and_then(|f| f.take(MAX_VIEW_BYTES as u64 + 1).read_to_end(&mut buf));
        buf
    };
    if std::str::from_utf8(&old).is_err() {
        return None; // bad_encoding
    }
    let mut content = content.to_string();
    let no_crlf: Vec<u8> = {
        // `old.replace(b"\r\n", b"")`
        let mut o = Vec::with_capacity(old.len());
        let mut i = 0;
        while i < old.len() {
            if old[i] == b'\r' && old.get(i + 1) == Some(&b'\n') {
                i += 2;
            } else {
                o.push(old[i]);
                i += 1;
            }
        }
        o
    };
    if old.windows(2).any(|w| w == b"\r\n") && !no_crlf.contains(&b'\n') {
        content = content.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if content.len() > MAX_VIEW_BYTES {
        return None;
    }
    let mode = std::fs::metadata(&real).ok()?.mode() & 0o777; // setuid/setgid/sticky taşınmaz (Python 5b5ed2d7 sonrası ile aynı)
    let tmp = tmp_name(&real);
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.flush()?;
        f.sync_all()?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
        std::fs::rename(&tmp, &real)?;
        if let Some(d) = real.parent() {
            fsync_dir(d);
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some((200, ok_obj(&[])))
}

fn tmp_name(dest: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    dest.parent().unwrap_or(Path::new("/")).join(format!(
        ".claudeops-save-{}-{n}-{t:08x}.tmp",
        std::process::id()
    ))
}

/// `(data.get(k) or "").strip()`; metin olmayan dolu değer Python'da AttributeError: `None` = Python'a.
pub(crate) fn text(m: &Map, k: &str) -> Option<String> {
    match m.get(k) {
        None => Some(String::new()),
        Some(v) if !v.truthy() => Some(String::new()),
        Some(Json::Str(s)) => Some(strip(s).to_string()),
        Some(_) => None,
    }
}

fn serve(cfg: &FilesCfg, path: &str, view: &RequestView, body: &[u8]) -> Option<RouteResponse> {
    if signed_forward(view) {
        return None;
    }
    let text_body = std::str::from_utf8(body).ok()?;
    let data = Json::parse(if text_body.is_empty() {
        "{}"
    } else {
        text_body
    })
    .ok()?;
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
    let mut status = 200;
    let out = match path {
        DELETE_PATH => {
            let p = text(m, "path")?;
            if p.is_empty() {
                return None;
            }
            do_delete(cfg, &name, &p)?
        }
        RENAME_PATH => {
            let (p, n) = (text(m, "path")?, text(m, "new_name")?);
            if p.is_empty() || n.is_empty() {
                return None;
            }
            do_rename(cfg, &name, &p, &n)?
        }
        MKDIR_PATH => {
            let p = text(m, "path")?;
            let f = text(m, "folder_name")?;
            if f.is_empty() {
                return None;
            }
            do_mkdir(cfg, &name, (!p.is_empty()).then_some(p.as_str()), &f)?
        }
        _ => {
            let p = text(m, "path")?;
            let Some(Json::Str(content)) = m.get("content") else {
                return None;
            };
            if p.is_empty() {
                return None;
            }
            let create = m.get("create") == Some(&Json::Bool(true));
            let (st, out) = do_write(cfg, &name, &p, content, create)?;
            status = st;
            out
        }
    };
    let mut resp = cops_ep_state::json_response(&out);
    resp.status = status;
    Some(resp)
}

/// Dört yazan uçtan biri (yol başına bir örnek).
pub struct MutateHook {
    cfg: Arc<FilesCfg>,
    path: &'static str,
}

impl MutateHook {
    pub fn new(cfg: Arc<FilesCfg>, path: &'static str) -> MutateHook {
        debug_assert!(PATHS.contains(&path));
        MutateHook { cfg, path }
    }
}

impl RouteHook for MutateHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == self.path).then_some(BODY_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass_body: çağrılmaz
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let (cfg, path) = (self.cfg.clone(), self.path);
        Box::pin(async move {
            let b = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) | Err(BodyError::Read) => return None,
            };
            tokio::task::spawn_blocking(move || serve(&cfg, path, &req.view, &b))
                .await
                .ok()
                .flatten()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_atomic_writes_whole_and_never_clobbers() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("TODO.md");
        assert!(create_atomic(&p, "icerik ş\n".as_bytes()).unwrap());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "icerik ş\n");
        assert!(!create_atomic(&p, b"baska").unwrap());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "icerik ş\n");
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn exists_race_matches_python_error() {
        let (st, v) = exists_race("s", Path::new("/a/it's/TODO.md")).unwrap();
        assert_eq!(st, 500);
        assert_eq!(
            cops_ep_state::json_response(&v).body,
            br#"{"ok": false, "error": "s: [Errno 17] File exists: \"/a/it's/TODO.md\"", "code": "files_io_error"}"#
        );
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    /// `root/sub` doğrulandıktan sonra dışarıyı (`out`) gösteren bağa çevrilmiş.
    fn swapped() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(d.path()).unwrap();
        let (sub, out) = (base.join("root/sub"), base.join("out"));
        for p in [&sub, &out] {
            std::fs::create_dir_all(p.join("t")).unwrap();
            std::fs::write(p.join("a.txt"), "eski").unwrap();
        }
        std::fs::rename(&sub, base.join("root/sub.old")).unwrap();
        std::os::unix::fs::symlink(&out, &sub).unwrap();
        (d, sub, out)
    }

    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// S26: ara dizin değiştiyse silme/yeniden adlandırma/klasör açma kök dışında hiçbir şeye dokunmaz.
    #[test]
    fn swapped_parent_is_refused_by_delete_rename_mkdir() {
        let (_d, sub, out) = swapped();
        assert!(delete_resolved(&sub.join("a.txt")).is_none());
        assert!(delete_resolved(&sub.join("t")).is_none());
        assert!(rename_resolved(&sub.join("a.txt"), &sub.join("b.txt")).is_none());
        assert!(rename_resolved(&sub.join("t"), &sub.join("u")).is_none());
        assert!(mkdir_resolved(&sub.join("yeni")).is_none());
        assert_eq!(names(&out), ["a.txt", "t"]);
    }
}
