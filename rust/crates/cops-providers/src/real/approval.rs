//! Onay kayıt defteri (`ucli_approval.{dir_for, register, set_state, pending, recover_resuming}`): Python ile aynı
//! dosyalar, aynı `flock`, aynı atomik 0600 yazım.
//!
//! Belirsizlikte RET: okunamayan ya da normal olmayan defter ezilmez; bozuk defterin önce `.corrupt-<özet>` kopyası
//! bırakılır; bitmemiş kayıt aynı anahtarla değiştirilmez; sembolik bağ olan koşu dizini kullanılmaz; kilit alınamazsa
//! yazılmaz. Onay kartı yalnız normal dosyadan okunur; `suspended/` (transkript) ASLA okunmaz. Cevap yazma, sürdürme ve
//! koşu listeleme aşağıdaki yazan yarıdadır (C6c dilim 1): hepsi aynı `index.json.lock` altında.

use crate::approval::{self, NewRun, StateChange};
use crate::probe::{Diag, Paths};
use crate::pyfmt::abspath;
use crate::pyjson::Py;
use crate::real::effects::{atomic_write_text, makedirs};
use crate::real::lock::{log_refused, FileLock, LOCK_TIMEOUT};
use crate::real::oserr;
use crate::spawn_exec::DiagSink;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Defter ve onay kartı okuma sınırı (Python sınırsız): aşan dosya okunamaz sayılır.
pub const INDEX_MAX_BYTES: u64 = 16 << 20;

/// `recover_resuming`in varsayılan `max_age`i (saniye).
pub const RECOVER_MAX_AGE: f64 = 7.0 * 86400.0;

/// Python istisnasının sınıfı ve metni (günlüğe ve `UcliError`a aynen gider). Belge içeriği taşımaz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalError {
    pub class: &'static str,
    pub text: String,
}

impl fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for ApprovalError {}

fn fail(class: &'static str, text: impl Into<String>) -> ApprovalError {
    ApprovalError {
        class,
        text: text.into(),
    }
}

fn os_error(e: &io::Error, path: &str) -> ApprovalError {
    fail(oserr::class_name(e), oserr::text(e, path))
}

/// Yuva dolu: `FileExistsError(EEXIST, "run_key kullanımda", run_key)`.
fn in_use(run_key: &str) -> ApprovalError {
    custom(
        "FileExistsError",
        libc::EEXIST,
        "run_key kullanımda",
        run_key,
    )
}

/// `OSError(errno, strerror, path)` (Python'ın kendi metniyle).
fn custom(class: &'static str, errno: i32, what: &str, path: &str) -> ApprovalError {
    fail(
        class,
        format!(
            "[Errno {errno}] {what}: {}",
            crate::pyfmt::py_str_repr(path)
        ),
    )
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `_read_regular`: normal dosyanın baytları (FIFO bloklamaz); yoksa None.
fn read_regular(path: &Path) -> Result<Option<Vec<u8>>, ApprovalError> {
    let open = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let path = &*path.to_string_lossy();
    let file = match open {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(os_error(&e, path)),
    };
    if !file.metadata().map_err(|e| os_error(&e, path))?.is_file() {
        return Err(custom("OSError", libc::EINVAL, "normal dosya değil", path));
    }
    let mut raw = Vec::new();
    file.take(INDEX_MAX_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|e| os_error(&e, path))?;
    if raw.len() as u64 > INDEX_MAX_BYTES {
        return Err(custom("OSError", libc::EFBIG, "defter çok büyük", path));
    }
    Ok(Some(raw))
}

/// `_clear_run_artifacts`: anahtar yeni koşuya verilirken önceki koşunun `consumed` işareti ve kartları silinir
/// (bağlantı İZLENMEZ); silinemezse hata, kayıt yapılmaz.
fn clear_run_artifacts(dir: &str) -> Result<(), ApprovalError> {
    let consumed = format!("{dir}/consumed");
    match fs::remove_file(&consumed) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(os_error(&e, &consumed)),
        _ => {}
    }
    for sub in ["pending", "suspended", "answers"] {
        let path = format!("{dir}/{sub}");
        for entry in fs::read_dir(&path).map_err(|e| os_error(&e, &path))? {
            let entry = entry.map_err(|e| os_error(&e, &path))?;
            let inner = entry.path();
            let name = inner.to_string_lossy();
            let kind = entry.file_type().map_err(|e| os_error(&e, &name))?;
            if kind.is_dir() {
                fs::remove_dir_all(&inner)
            } else {
                fs::remove_file(&inner)
            }
            .map_err(|e| os_error(&e, &name))?;
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct ApprovalStore {
    root: String,
    now: fn() -> f64,
    lock_timeout: Duration,
    diag: Option<Arc<dyn DiagSink>>,
}

impl std::fmt::Debug for ApprovalStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalStore")
            .field("root", &self.root)
            .field("lock_timeout", &self.lock_timeout)
            .finish_non_exhaustive()
    }
}

impl ApprovalStore {
    pub fn new(paths: &Paths) -> ApprovalStore {
        ApprovalStore {
            root: paths.ucli_approval_root(),
            now: unix_now,
            lock_timeout: LOCK_TIMEOUT,
            diag: None,
        }
    }

    /// Reddedilen defter kilidinin (`file_lock_refused`) yazılacağı günlük.
    pub fn with_diag(mut self, diag: Arc<dyn DiagSink>) -> ApprovalStore {
        self.diag = Some(diag);
        self
    }

    pub fn with_clock(mut self, now: fn() -> f64) -> ApprovalStore {
        self.now = now;
        self
    }

    pub fn with_lock_timeout(mut self, timeout: Duration) -> ApprovalStore {
        self.lock_timeout = timeout;
        self
    }

    pub fn index_path(&self) -> String {
        format!("{}/index.json", self.root)
    }

    /// `dir_for`: koşunun dizini; `create` ise dizin ve `pending|suspended|answers` 0700 açılır.
    pub fn dir_for(&self, run_key: &str, create: bool) -> Result<String, ApprovalError> {
        if !approval::valid_run_key(run_key) {
            return Err(fail("ValueError", "geçersiz run_key"));
        }
        let dir = format!("{}/{run_key}", self.root);
        if create {
            makedirs(&self.root, 0o700).map_err(|(p, e)| os_error(&e, &p))?;
            for sub in ["", "pending", "suspended", "answers"] {
                let path = if sub.is_empty() {
                    dir.clone()
                } else {
                    format!("{dir}/{sub}")
                };
                if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                    return Err(custom(
                        "OSError",
                        libc::ELOOP,
                        "onay dizini sembolik bağ",
                        &path,
                    ));
                }
                makedirs(&path, 0o700).map_err(|(p, e)| os_error(&e, &p))?;
                fs::set_permissions(&path, Permissions::from_mode(0o700))
                    .map_err(|e| os_error(&e, &path))?;
            }
        }
        Ok(dir)
    }

    /// Ham defter; yoksa None. Okunamıyorsa, normal dosya değilse ya da sınırı aşıyorsa hata.
    fn read_index(&self) -> Result<Option<Vec<u8>>, ApprovalError> {
        read_regular(Path::new(&self.index_path()))
    }

    /// `_load_index`: yok/okunamaz/bozuk defter boştur.
    fn load_index(&self) -> Vec<(String, Py)> {
        self.read_index()
            .ok()
            .flatten()
            .and_then(|raw| approval::parse_index(&raw))
            .unwrap_or_default()
    }

    /// `_load_index_for_overwrite`: bozuk defterin önce 0600 kopyası bırakılır.
    fn load_index_for_overwrite(&self) -> Result<Vec<(String, Py)>, ApprovalError> {
        let Some(raw) = self.read_index()? else {
            return Ok(Vec::new());
        };
        if let Some(index) = approval::parse_index(&raw) {
            return Ok(index);
        }
        let digest: String = Sha256::digest(&raw)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let copy = format!("{}.corrupt-{}", self.index_path(), &digest[..12]);
        let open = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&copy);
        match open {
            Ok(mut f) => f.write_all(&raw).map_err(|e| os_error(&e, &copy))?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(os_error(&e, &copy)),
        }
        Ok(Vec::new())
    }

    fn lock(&self) -> Result<FileLock, ApprovalError> {
        let path = self.index_path();
        let lock = format!("{path}.lock");
        // hatanın metnindeki yol, düşen adımın yoludur (dizin açma ya da kilit dosyası)
        let refused = |e: &io::Error, at: &str| {
            fail(
                "LockError",
                format!("{lock} alınamadı: {}", oserr::text(e, at)),
            )
        };
        makedirs(&self.root, 0o777).map_err(|(p, e)| {
            log_refused(&abspath(&path, "/"), self.diag.as_deref());
            refused(&e, &p)
        })?;
        FileLock::acquire_logged(&path, "/", self.lock_timeout, self.diag.as_deref())
            .map_err(|e| refused(&e, &lock))
    }

    fn write_index(&self, index: Vec<(String, Py)>) -> Result<(), ApprovalError> {
        let path = self.index_path();
        atomic_write_text(&path, &Py::Object(index).dumps_pretty(), Some(0o600))
            .map_err(|e| os_error(&e, &path))
    }

    /// `run_key` yeni koşuya verilebilir mi (kilitsiz ön denetim; kesin karar [`ApprovalStore::register`]de, kilit altında).
    pub fn slot_free(&self, run_key: &str) -> bool {
        approval::slot_free(&self.load_index(), run_key)
    }

    /// `prepare_run`: yeni koşu ucli BAŞLAMADAN. Yuva boşsa (kayıt yok ya da bitmiş) önceki koşunun artıkları silinir,
    /// dizin döner; doluysa `FileExistsError` ve dosyalara dokunulmaz. Silme [`ApprovalStore::register`]de olsaydı askıya
    /// alınan ucli'nin az önce yazdığı kart ve görev durumu da silinirdi (Python `695fa079` eşi).
    pub fn prepare_run(&self, run_key: &str) -> Result<String, ApprovalError> {
        let dir = self.dir_for(run_key, true)?;
        let _lock = self.lock()?;
        if !approval::slot_free(&self.load_index_for_overwrite()?, run_key) {
            return Err(in_use(run_key));
        }
        clear_run_artifacts(&dir)?;
        Ok(dir)
    }

    /// `register`: koşuyu `running` olarak kayda alır, dizinini açar ve döner. Koşu dizinindeki dosyalara dokunmaz.
    pub fn register(&self, run_key: &str, run: NewRun<'_>) -> Result<String, ApprovalError> {
        self.register_as(run_key, run, None)
    }

    /// `register` + `set_state(run_key, "suspended")` TEK kilit ve TEK yazımla (yalnız Rust). Python iki adımda yazar;
    /// arada çöken süreç `running` kaydı bırakır ve o anahtar elle temizlenene dek kullanılamaz. Kaydın, yazanın
    /// öldüğünü kanıtlayacak bir alanı yoktur (pid/açılış kimliği yok), bu yüzden açılış kurtarması `running`e
    /// dokunmaz; Rust yazarı o aralığı hiç açmaz (`docs/rs-prov.md` G10 aday 3).
    pub fn register_suspended(
        &self,
        run_key: &str,
        run: NewRun<'_>,
    ) -> Result<String, ApprovalError> {
        self.register_as(run_key, run, Some("suspended"))
    }

    fn register_as(
        &self,
        run_key: &str,
        run: NewRun<'_>,
        state: Option<&str>,
    ) -> Result<String, ApprovalError> {
        let dir = self.dir_for(run_key, true)?;
        let _lock = self.lock()?;
        let mut index = self.load_index_for_overwrite()?;
        if !approval::insert_run(&mut index, run_key, run, (self.now)()) {
            return Err(in_use(run_key));
        }
        if let Some(state) = state {
            approval::change_state(&mut index, run_key, state);
        }
        self.write_index(index)?;
        Ok(dir)
    }

    /// `set_state`: kayıt yoksa `Ok(false)`.
    pub fn set_state(&self, run_key: &str, state: &str) -> Result<bool, ApprovalError> {
        if !approval::STATES.contains(&state) {
            return Err(fail("ValueError", "geçersiz durum"));
        }
        let _lock = self.lock()?;
        let mut index = self.load_index();
        match approval::change_state(&mut index, run_key, state) {
            StateChange::Missing => Ok(false),
            StateChange::NotARecord => Err(fail("TypeError", "onay kaydı nesne değil")),
            StateChange::Changed => self.write_index(index).map(|()| true),
        }
    }

    /// `_consumed`: onay kullanıldı ama sonucu kayda yazılamadı işareti.
    fn consumed(&self, run_key: &str) -> bool {
        self.dir_for(run_key, false)
            .is_ok_and(|d| fs::symlink_metadata(format!("{d}/consumed")).is_ok())
    }

    /// `_pending_files`: `pending/*.json` kartları (ad sırasıyla). Okunamayan ya da bozuk kart atlanır.
    fn pending_files(&self, run_key: &str) -> Vec<Py> {
        let Ok(dir) = self.dir_for(run_key, false) else {
            return Vec::new();
        };
        let pending = format!("{dir}/pending");
        let Ok(mut names) = fs::read_dir(&pending).and_then(|entries| {
            entries
                .map(|e| e.map(|e| e.file_name()))
                .collect::<io::Result<Vec<_>>>()
        }) else {
            return Vec::new();
        };
        names.sort();
        names
            .iter()
            .filter(|n| n.as_bytes().ends_with(b".json"))
            .filter_map(|n| {
                // UTF-8 olmayan ad Python'da da okunur (surrogateescape): yol bayt olarak kurulur
                let path = Path::new(&pending).join(n);
                let raw = read_regular(&path).ok().flatten()?;
                Py::parse(std::str::from_utf8(&raw).ok()?)
            })
            .filter(approval::is_card)
            .collect()
    }

    /// `pending`: bekleyen onaylar; `now` yoksa saat.
    pub fn pending(&self, run_key: &str, now: Option<f64>) -> Vec<Py> {
        let now = now.unwrap_or_else(self.now);
        self.pending_files(run_key)
            .iter()
            .filter_map(|card| approval::pending_view(card, now))
            .collect()
    }

    /// `recover_resuming`: açılışta yarım kalan sürdürmeler ([`approval::recover`]); dönen değişiklik sayısı.
    pub fn recover_resuming(&self, now: Option<f64>, max_age: f64) -> Result<usize, ApprovalError> {
        let now = now.unwrap_or_else(self.now);
        let _lock = self.lock()?;
        let mut index = self.load_index();
        let n = approval::recover(&mut index, now, max_age, |key| {
            self.consumed(key) || approval::resume_started(&self.pending_files(key))
        })
        .map_err(|e| fail(e.class, e.text))?;
        if n > 0 {
            self.write_index(index)?;
        }
        Ok(n)
    }

    /// `list_runs`: kayıttaki koşular (`argv_resume` sunulmaz), anahtara göre sıralı. `all_users` yanlışsa yalnız
    /// `owner == uid`. `suspended` satıra `pending` eklenir.
    pub fn list_runs(&self, uid: &str, all_users: bool) -> Vec<Py> {
        let mut index = self.load_index();
        index.sort_by(|a, b| a.0.cmp(&b.0));
        index
            .iter()
            .filter_map(|(key, rec)| {
                if !all_users && rec.get("owner").and_then(Py::as_str) != Some(uid) {
                    return None;
                }
                let Py::Object(mut row) = approval::run_row(key, rec)? else {
                    return None;
                };
                if rec.get("state").and_then(Py::as_str) == Some("suspended") {
                    row.push(("pending".into(), Py::Array(self.pending(key, None))));
                }
                Some(Py::Object(row))
            })
            .collect()
    }

    /// `set_result`: durum + kısa sonuç + `finished_at`; kayıt yoksa `Ok(false)`.
    pub fn set_result(
        &self,
        run_key: &str,
        state: &str,
        result: &Py,
    ) -> Result<bool, ApprovalError> {
        if !approval::STATES.contains(&state) {
            return Err(fail("ValueError", "geçersiz durum"));
        }
        let _lock = self.lock()?;
        let mut index = self.load_index();
        match approval::apply_result(&mut index, run_key, state, result, (self.now)()) {
            StateChange::Missing => Ok(false),
            StateChange::NotARecord => Err(fail("AttributeError", "onay kaydı nesne değil")),
            StateChange::Changed => self.write_index(index).map(|()| true),
        }
    }

    /// `begin_resume`: `suspended` -> `resuming` kilit altında ATOMİK (çift sürdürme yok); kayıtlı argv döner. Başka
    /// durumdaysa, kayıt yoksa ya da `consumed` işareti varsa `None` (kimse sürdürmez).
    pub fn begin_resume(&self, run_key: &str) -> Result<Option<Vec<String>>, ApprovalError> {
        let _lock = self.lock()?;
        let mut index = self.load_index();
        if self.consumed(run_key) {
            return Ok(None);
        }
        let Some(argv) = approval::take_resume(&mut index, run_key) else {
            return Ok(None);
        };
        self.write_index(index)?;
        Ok(Some(argv))
    }

    /// `_mark_consumed`: kayıt kilitlenemediğinde bile yazılabilen işaret (kilitsiz). Yazılamazsa yalnız günlüğe düşer.
    pub fn mark_consumed(&self, run_key: &str) {
        let made = (|| -> Result<(), ApprovalError> {
            let dir = self.dir_for(run_key, false)?;
            makedirs(&dir, 0o700).map_err(|(p, e)| os_error(&e, &p))?;
            let mark = format!("{dir}/consumed");
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&mark)
                .map(drop)
                .map_err(|e| os_error(&e, &mark))
        })();
        if let (Err(e), Some(sink)) = (made, self.diag.as_deref()) {
            let error = format!("{}: {}", e.class, e.text);
            sink.log(&Diag {
                event: "ucli_approval_mark_failed",
                fields: vec![
                    ("run_key", json!(run_key)),
                    ("error", json!(error.chars().take(200).collect::<String>())),
                ],
            });
        }
    }

    /// `answer`: cevabı `answers/<id>.json` olarak yazar (0600, atomik). Doğrulama hatası `Ok(Err(metin))`
    /// (Python `(False, hata)`); bekleyen kart yok ya da süresi dolmuşsa da öyle. Kilit ALMAZ (Python da almaz): tek
    /// dosya, atomik yazım.
    pub fn answer(
        &self,
        run_key: &str,
        approval_id: &str,
        decision: &str,
        edited: Option<&Py>,
        note: &str,
        now: Option<f64>,
    ) -> Result<Result<(), &'static str>, ApprovalError> {
        if let Err(text) = approval::check_answer(approval_id, decision, edited, note) {
            return Ok(Err(text));
        }
        let cards = self.pending(run_key, now);
        let Some(card) = cards
            .iter()
            .find(|c| c.get("id").and_then(Py::as_str) == Some(approval_id))
        else {
            return Ok(Err("no such pending approval"));
        };
        if matches!(card.get("expired"), Some(Py::Bool(true))) {
            return Ok(Err("approval expired"));
        }
        let dir = self.dir_for(run_key, false)?;
        let path = format!("{dir}/answers/{approval_id}.json");
        let body = approval::answer_body(approval_id, decision, edited, note);
        atomic_write_text(&path, &body.dumps_pretty(), Some(0o600))
            .map_err(|e| os_error(&e, &path))?;
        Ok(Ok(()))
    }
}
