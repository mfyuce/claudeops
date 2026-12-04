//! `guard.guard_lock()`: spawn'ı yapan çağıranların (panel `_start`, `rc`, guard) SÜREÇLER ARASI kilidi. Python ile AYNI
//! dosya (`cops_state::paths::guard_lock`, `/tmp/claudeops-<uid>/guard.lock`) ve aynı kural:
//!
//! - kilit dizini yoksa yaratılır (`os.makedirs(exist_ok=True)`); dizin bağlantıysa ya da sahibi bu kullanıcı değilse
//!   ret (`PermissionError`, metin Python'la aynı);
//! - dosya `O_WRONLY|O_CREAT|O_NOFOLLOW`, 0600 açılır, hiç kesilmez; sahibi bu kullanıcı değilse ret;
//! - `flock(LOCK_EX|LOCK_NB)`; alınamazsa 0,5 sn arayla yeniden; geçen süre `timeout`u AŞINCA `TimeoutError` (metin
//!   Python'la aynı).
//!
//! `flock` açık dosya tanımı başınadır: aynı süreçte ikinci [`GuardLock::acquire`] de bekler (Python'daki gibi yeniden
//! giriş yok). Bu yüzden kilit [`crate::spawn_exec::spawn_session`] İÇİNDE alınmaz; kilidi tutan çağıran kanıtı
//! (`&GuardLock`) bağlayan uca ([`crate::real::start::start_locked`]) verir.
//!
//! Python'dan bilinçli sıkılık: açılış `O_NONBLOCK|O_NOCTTY` (kilit yolundaki FIFO Python'da açılışta asılırdı) ve normal
//! dosya olmayan kilit reddedilir (`PermissionError` sınıfı). Tanıtıcı `O_CLOEXEC` (Rust varsayılanı; Python `os.open`
//! da kalıtılmaz açar). İki dilde aynı: başka bir iş parçacığının `fork`u tanıtıcıyı `exec`e dek taşır, o kısa aralıkta
//! bırakılmış kilit hâlâ tutulu görünebilir (bu yüzden bekleme hep yoklamalı).

use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `guard_lock` yoklama aralığı (`time.sleep(0.5)`).
pub const GUARD_LOCK_POLL: Duration = Duration::from_millis(500);
/// `web.GUARD_LOCK_ACQUIRE_TIMEOUT` (= `web_steward.GUARD_LOCK_ACQUIRE_TIMEOUT`).
pub const GUARD_LOCK_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(60);

/// Kilit alınamadı. Python sınıfları: [`GuardLockError::class`].
#[derive(Debug)]
pub enum GuardLockError {
    /// `PermissionError`: dizin bağlantı ya da başkasının, dosya başkasının (ya da normal dosya değil).
    Unsafe(String),
    /// `TimeoutError`: `timeout` içinde alınamadı. `web._start` bunu `{"ok": false, "error": <metin>}` olarak döner.
    Timeout(String),
    /// Dizin yaratma / açma / `fstat` / `flock` hatası (`OSError`; ör. dosya bağlantıysa `ELOOP`).
    Io(io::Error),
}

impl GuardLockError {
    /// Python istisna sınıfı.
    pub fn class(&self) -> &'static str {
        match self {
            GuardLockError::Unsafe(_) => "PermissionError",
            GuardLockError::Timeout(_) => "TimeoutError",
            GuardLockError::Io(e) => crate::real::oserr::class_name(e),
        }
    }
}

impl fmt::Display for GuardLockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GuardLockError::Unsafe(m) | GuardLockError::Timeout(m) => f.write_str(m),
            GuardLockError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for GuardLockError {}

/// Tutulan `guard.lock`. Yalnız [`GuardLock::acquire`] / [`GuardLock::acquire_at`] kurar (alan özel): bir `&GuardLock`
/// elde olması kilidin GERÇEKTEN tutulduğunun kanıtıdır. Düşünce (tanıtıcı kapanınca) bırakılır.
#[derive(Debug)]
pub struct GuardLock {
    _file: File,
    path: PathBuf,
}

impl GuardLock {
    /// Canlı kilit: `cops_state::paths::guard_lock()` (Python `paths.GUARD_LOCK`).
    pub fn acquire(timeout: Duration) -> Result<GuardLock, GuardLockError> {
        GuardLock::acquire_at(&cops_state::paths::guard_lock(), timeout)
    }

    /// Verilen yoldaki kilit (testler geçici dizin verir; üretim [`GuardLock::acquire`]).
    pub fn acquire_at(path: &Path, timeout: Duration) -> Result<GuardLock, GuardLockError> {
        // SAFETY: `getuid` her zaman başarılı, argümansız sistem çağrısı.
        let uid = unsafe { libc::getuid() };
        GuardLock::acquire_as(path, timeout, uid)
    }

    /// `uid`: dizin ve dosyanın sahibi olması gereken kullanıcı (testte başka sahip).
    fn acquire_as(path: &Path, timeout: Duration, uid: u32) -> Result<GuardLock, GuardLockError> {
        let lock_dir = path.parent().unwrap_or(Path::new(""));
        if !lock_dir.as_os_str().is_empty() {
            std::fs::create_dir_all(lock_dir).map_err(GuardLockError::Io)?;
        }
        let dir_shown = lock_dir.to_string_lossy();
        let dst = std::fs::symlink_metadata(if lock_dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            lock_dir
        })
        .map_err(GuardLockError::Io)?;
        if dst.file_type().is_symlink() || dst.uid() != uid {
            return Err(GuardLockError::Unsafe(format!(
                "{dir_shown} güvenli değil (symlink ya da başka kullanıcının)"
            )));
        }
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
            .map_err(GuardLockError::Io)?;
        let meta = file.metadata().map_err(GuardLockError::Io)?;
        if meta.uid() != uid || !meta.is_file() {
            return Err(GuardLockError::Unsafe(format!(
                "{} başka kullanıcının",
                path.to_string_lossy()
            )));
        }
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => {
                    return Ok(GuardLock {
                        _file: file,
                        path: path.to_path_buf(),
                    })
                }
                Err(TryLockError::WouldBlock) => {
                    if start.elapsed() > timeout {
                        return Err(GuardLockError::Timeout(format!(
                            "guard.lock {:.0}s içinde alınamadı — başka guard çalışıyor",
                            timeout.as_secs_f64()
                        )));
                    }
                    std::thread::sleep(GUARD_LOCK_POLL);
                }
                Err(TryLockError::Error(e)) => return Err(GuardLockError::Io(e)),
            }
        }
    }

    /// Kilitlenen dosya.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_file_owned_by_someone_else_is_refused_and_not_held() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("g").join("guard.lock");
        GuardLock::acquire_at(&path, Duration::ZERO).unwrap();
        // SAFETY: `getuid` her zaman başarılı, argümansız sistem çağrısı.
        let me = unsafe { libc::getuid() };
        let err = GuardLock::acquire_as(&path, Duration::ZERO, me.wrapping_add(1)).unwrap_err();
        assert_eq!(err.class(), "PermissionError");
        assert!(err
            .to_string()
            .ends_with("güvenli değil (symlink ya da başka kullanıcının)"));
        GuardLock::acquire_at(&path, Duration::ZERO).unwrap();
    }
}
