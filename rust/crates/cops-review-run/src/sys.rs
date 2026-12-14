//! Tek `unsafe` yeri (D4): yeni oturumda (`setsid`) süreç başlatma ve YALNIZ kendi başlattığımız grubun sinyali.
//! PID/ağaç taraması, `pkill` ve başkasının sürecine sinyal YOK: çağıran pid'i kendi `Child`ından alır.
#![allow(unsafe_code)]
use std::fs::File;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

/// Python `Popen(..., start_new_session=True, stdin=DEVNULL)`: çocuk `setsid` ile kendi oturum/grup lideri olur (pgid == pid).
pub fn spawn_new_session(mut cmd: Command, stdout: File, stderr: File) -> io::Result<Child> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    // SAFETY: `fork` ile `exec` arasında yalnız eşzamansız-sinyal-güvenli `setsid` çağrılır, bellek ayrılmaz.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// `os.killpg(pid, sig)` (hata yutulur). `pid <= 1` HİÇBİR ŞEY yapmaz (Python `_killpg`). `sig == 0`: grup var mı?
/// Dönen: sinyal iletildi (ya da `sig == 0` iken grupta üye var).
pub fn killpg(pid: u32, sig: i32) -> bool {
    if pid <= 1 || pid > i32::MAX as u32 {
        return false;
    }
    // Gerekçeli istisna (rust/clippy.toml): pid, bu sürecin `spawn_new_session` ile açtığı VE henüz `wait` ile biçilmemiş
    // çocuğundan gelir (`Runner` pid'i biçer biçmez siler; grup, üyesi oldukça pid'i yeniden kullanıma kapatır). PID/ağaç
    // taraması, `pkill` ve başkasının grubu YOK; `pid <= 1` yukarıda elendi.
    #[allow(clippy::disallowed_methods)]
    // SAFETY: argümanlar düz tamsayı; yalnız `killpg` sistem çağrısı.
    let ok = unsafe { libc::killpg(pid as i32, sig) == 0 };
    ok
}
