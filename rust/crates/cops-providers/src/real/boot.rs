//! Açılış kurtarması (`web.py` panel açılışındaki `ucli_approval.recover_resuming()`), yalnız onay sürdürmelerinin
//! SAHİBİ olan süreç için.
//!
//! Tehlike: `recover_resuming` `resuming` kaydını "önceki süreçte ölen sürdürme" sayar ve `suspended`a çevirir. Kararı
//! yalnız kart durumuna (`lost` = `consumed` işareti ya da hiçbir kart `pending` değil) bakar; sürdürmenin CANLI olup
//! olmadığını bilmez. Sürdürmeyi başka bir süreç yürütürken (bugün Python paneli, `/api/ucli/approvals` ->
//! `begin_resume` -> `ucli ... --resume-approval <id>`) ve ucli kartı henüz `resumed` yapmamışken kurtarma koşarsa kayıt
//! `suspended`a döner, kart hâlâ `pending` görünür: aynı onay yeniden cevaplanıp İKİNCİ KEZ sürdürülebilir. Bu yüzden:
//!
//! - kurtarma ancak [`ResumeOwner`] kanıtıyla çağrılır. Kanıt, onay kökünde `resume-owner.lock` üzerinde süreç ömrü
//!   boyunca tutulan `flock`tur (iki Rust sahibi olamaz). Python bu kilidi ALMAZ: kanıtı yalnız onay sürdürmelerini
//!   TEK BAŞINA yürüten süreç kurar. Bugün o süreç Python panelidir; copsd (ön vekil) kurmaz. Rust süreci ancak T7
//!   `/api/ucli/approvals` cevap + sürdürme yolunu devralıp Python'unki kapatıldığında sahip olur.
//! - kanıt olsa da canlı bir sürdürme süreci görülürse (bu kullanıcıya ait, argv'sinde `--resume-approval` olan
//!   herhangi bir süreç; `KillMode=process` ile panel restart'ından sağ çıkmış olanlar dahil) ya da süreç listesi
//!   okunamazsa kurtarma HİÇ koşmaz (kapalı yön): `ucli_approval_recover_skipped`. Python açılışı da aynı denetimi yapar
//!   (`ucli_approval._recover_at_boot`; `docs/rs-prov.md` "Açılış kurtarması").
//!
//! Kalan tek aralık (`begin_resume` yazıldı, ucli henüz başlamadı) sahiplik şartıyla kapanır: sahip açılırken kendi
//! sürdürmesi yoktur, başka sürdüren de olmamalıdır.

use crate::probe::{Diag, Paths};
use crate::pyfmt::py_str_repr;
use crate::real::approval::{ApprovalError, ApprovalStore};
use crate::real::effects::makedirs;
use crate::real::lock::FileLock;
use crate::spawn_exec::DiagSink;
use serde_json::json;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Sürdürme sürecini tanıyan bayrak (`ucli_client._run_resume`: `argv + ["--resume-approval", id]`).
pub const RESUME_FLAG: &str = "--resume-approval";
/// `cmdline` okuma sınırı.
const CMDLINE_MAX: u64 = 1 << 20;

/// Onay sürdürmelerinin sahibi olma kanıtı (bkz. modül belgesi). Düşünce kilit bırakılır; süreç ömrü boyunca tutun.
#[derive(Debug)]
pub struct ResumeOwner {
    _lock: FileLock,
    proc_root: PathBuf,
    uid: u32,
}

impl ResumeOwner {
    /// Sahipliği alır: `<durum>/ucli_approval/resume-owner.lock` üzerinde beklemesiz `flock`. Başka bir süreç (ya da bu
    /// süreçte başka bir örnek) tutuyorsa hata.
    ///
    /// ŞART (çağıran sağlar, kod denetleyemez): bu durum dizinindeki onaylara cevap yazıp sürdürmeyi başlatan TEK süreç
    /// bu süreçtir. Python paneli `/api/ucli/approvals`ı sunarken hiçbir Rust süreci bunu çağırmaz.
    pub fn claim(paths: &Paths) -> io::Result<ResumeOwner> {
        let root = paths.ucli_approval_root();
        makedirs(&root, 0o700).map_err(|(_, e)| e)?;
        let lock = FileLock::acquire(&format!("{root}/resume-owner"), "/", Duration::ZERO)?;
        // SAFETY: argümansız, her zaman başarılı sistem çağrısı.
        let uid = unsafe { libc::getuid() };
        Ok(ResumeOwner {
            _lock: lock,
            proc_root: PathBuf::from("/proc"),
            uid,
        })
    }

    /// Süreç listesi kökü (test: sahte `/proc` ağacı).
    pub fn with_proc_root(mut self, root: impl Into<PathBuf>) -> ResumeOwner {
        self.proc_root = root.into();
        self
    }
}

/// [`recover_at_boot`] sonucu.
#[derive(Debug, PartialEq)]
pub enum BootRecovery {
    /// Kurtarma koştu; değişiklik sayısı (`recover_resuming`in dönüşü).
    Recovered(usize),
    /// Canlı sürdürme süreci var: kurtarma koşmadı (pid'ler).
    LiveResume(Vec<u32>),
    /// Süreç listesi okunamadı: kurtarma koşmadı (yalnız hata sınıfı).
    ProcUnreadable(&'static str),
    /// Kurtarma hata verdi, belge yazılmadı (Python `ucli_approval_recover_failed`).
    Failed(ApprovalError),
}

/// `uid`e ait, argv'sinde [`RESUME_FLAG`] (ya da `--resume-approval=...`) taşıyan süreçler. Okunurken kaybolan süreç
/// atlanır; liste ya da bu kullanıcının bir sürecinin argv'si okunamazsa hata (çağıran kapalı yöne düşer).
pub fn live_resumes(proc_root: &Path, uid: u32) -> io::Result<Vec<u32>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(proc_root)? {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let dir = entry.path();
        let meta = match fs::symlink_metadata(&dir) {
            Ok(m) => m,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e),
        };
        if meta.uid() != uid {
            continue;
        }
        let mut raw = Vec::new();
        match File::open(dir.join("cmdline"))
            .and_then(|f| f.take(CMDLINE_MAX).read_to_end(&mut raw))
        {
            Ok(_) => {}
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e),
        }
        let resuming = raw.split(|b| *b == 0).any(|arg| {
            arg == RESUME_FLAG.as_bytes() || arg.starts_with(format!("{RESUME_FLAG}=").as_bytes())
        });
        if resuming {
            found.push(pid);
        }
    }
    found.sort_unstable();
    Ok(found)
}

/// Süreç okuma sırasında bitti (`ENOENT`, `ESRCH`).
fn gone(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

/// Python `repr(e)` yaklaşığı: `Sınıf('metin')` (OSError'un çok argümanlı repr'i birebir değil).
fn exc_repr(e: &ApprovalError) -> String {
    let full = format!("{}({})", e.class, py_str_repr(&e.text));
    full.chars().take(200).collect()
}

/// Açılış kurtarması: canlı sürdürme yoksa `recover_resuming(now, max_age)`. Hata ve atlama `diag`a düşer; istisna
/// fırlatmaz (Python açılışı kurtarma hatasında durmaz).
pub fn recover_at_boot(
    owner: &ResumeOwner,
    store: &ApprovalStore,
    diag: &dyn DiagSink,
    now: Option<f64>,
    max_age: f64,
) -> BootRecovery {
    match live_resumes(&owner.proc_root, owner.uid) {
        Ok(pids) if !pids.is_empty() => {
            diag.log(&Diag {
                event: "ucli_approval_recover_skipped",
                fields: vec![("reason", json!("live_resume")), ("pids", json!(pids))],
            });
            return BootRecovery::LiveResume(pids);
        }
        Ok(_) => {}
        Err(e) => {
            let class = crate::real::oserr::class_name(&e);
            diag.log(&Diag {
                event: "ucli_approval_recover_skipped",
                fields: vec![
                    ("reason", json!("proc_unreadable")),
                    ("error", json!(class)),
                ],
            });
            return BootRecovery::ProcUnreadable(class);
        }
    }
    match store.recover_resuming(now, max_age) {
        Ok(n) => BootRecovery::Recovered(n),
        Err(e) => {
            diag.log(&Diag {
                event: "ucli_approval_recover_failed",
                fields: vec![("error", json!(exc_repr(&e)))],
            });
            BootRecovery::Failed(e)
        }
    }
}
