//! `kill.py` portu: `kill_session` (SIGTERM, grace, SIGKILL; PID yeniden kullanımına karşı create_time) ve
//! `kill_session_and_parent` (tmux-backed: ad-bazlı temizlik, süreç AĞACINA dokunulmaz; değilse üst bash). `pkill` YOK, süreç ağacı YOK.
//! İşletim sistemi [`Os`], tmux/tarama [`Env`] arkasında: testler sahte, üretimde [`LibcOs`] + copsd bağındaki `Env`.
use crate::KillResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcErr {
    NoSuch,
    Denied,
}

/// Süreç işlemleri (psutil karşılığı).
pub trait Os {
    /// `psutil.Process(pid).create_time()`.
    fn create_time(&self, pid: u32) -> Result<f64, ProcErr>;
    /// `ct` = çağıranın aynı pid için okuduğu `create_time`: gerçek uygulama sinyalden HEMEN önce kimliği doğrular.
    fn term(&self, pid: u32, ct: f64) -> Result<(), ProcErr>;
    fn kill9(&self, pid: u32, ct: f64) -> Result<(), ProcErr>;
    /// `proc.wait(timeout)`: süreç `secs` içinde çıktıysa true.
    fn wait(&self, pid: u32, secs: f64) -> bool;
    /// Üst süreç `spawn_session`ın pencere kabuğuysa ([`is_window_wrapper`]) (pid, create_time); başka bir bash ise `None`.
    fn parent_bash(&self, pid: u32) -> Option<(u32, f64)>;
}

/// tmux / tarama ortamı (copsd bağında uygulanır; hedefler hep tam ad `=ad`).
pub trait Env {
    /// `Session.bg_pid` (katlanmış Claude arka plan süreci).
    fn bg_pid(&self, pid: u32) -> Option<u32>;
    fn tmux_backed(&self, pid: u32) -> bool;
    /// Süreç bir kabukta elle açılmış (`tmux_host_pane`) ya da oturumun sahibi bilinmiyor: yalnız süreç kapanır.
    fn nested(&self, _pid: u32, _name: &str) -> bool {
        false
    }
    /// `find_outer_bash_pids(name)`: öldürmeden ÖNCE yakalanır.
    fn outer_windows(&self, name: &str) -> Vec<(u32, f64)>;
    /// `tmux kill-session -t =name` (en iyi çaba, idempotent).
    fn tmux_kill_session(&self, name: &str);
    fn step(&self, name: &str, pid: u32, step: &str);
}

/// `kill.is_window_wrapper`: tmux'suz açılışta pencereye verilen kabuk mu (tam `bash -c <betik>`; betik `cd ... && ` ile başlar,
/// `WINDOW_TAIL` ya da eski `; exec bash` ile biter). Yalnız `-c` yetmez (sahibin kendi betiği). Emin değilse `false`.
pub fn is_window_wrapper(argv: &[String]) -> bool {
    let [shell, flag, script] = argv else {
        return false;
    };
    shell.rsplit('/').next() == Some("bash")
        && flag == "-c"
        && script.starts_with("cd ")
        && script.contains(" && ")
        && (script.ends_with(cops_providers::spawn::WINDOW_TAIL) || script.ends_with("; exec bash"))
}

/// `kill_session`. `Err(Denied)` yalnız Python'daki `AccessDenied` kaçışı için değil, çağıranın temizlik sonrası görmesi için
/// ayrı döner: bu işlev içinde izin hataları `already_dead`e çevrilir (Python ile aynı).
pub fn kill_session(os: &dyn Os, pid: u32, grace: f64, create_time: Option<f64>) -> KillResult {
    let Ok(ct) = os.create_time(pid) else {
        return KillResult::AlreadyDead;
    };
    if let Some(want) = create_time {
        if ct != want {
            return KillResult::AlreadyDead;
        }
    }
    if os.term(pid, ct).is_err() {
        return KillResult::AlreadyDead;
    }
    if os.wait(pid, grace) {
        return KillResult::Clean;
    }
    let _ = os.kill9(pid, ct);
    os.wait(pid, 2.0);
    KillResult::Forced
}

fn kill_if_same(os: &dyn Os, pid: u32, ct: f64) -> bool {
    if os.create_time(pid) == Ok(ct) {
        return os.kill9(pid, ct).is_ok();
    }
    false
}

fn front_and_parent(
    os: &dyn Os,
    env: &dyn Env,
    pid: u32,
    grace: f64,
    name: &str,
    scanned: Option<f64>,
) -> KillResult {
    let pid_ct = os.create_time(pid).ok();
    if scanned.is_some() && pid_ct != scanned {
        return KillResult::AlreadyDead; // taranan süreç gitmiş, pid başkasının olabilir: üstüne/tmux'una da dokunma
    }
    // Kabukta elle açılmış CLI (kabuğun oturumu aynı adı taşısa da): YALNIZ süreci kapat; `kill-session NAME` / dış pencere taraması
    // ilgisiz oturumu ya da kabuğun kendisini öldürürdü (28 Ara).
    if !name.is_empty() && env.nested(pid, name) {
        env.step(name, pid, "nested_process_only");
        return kill_session(os, pid, grace, pid_ct);
    }
    if env.tmux_backed(pid) {
        env.step(name, pid, "find_outer_bash_pids");
        let outer = if name.is_empty() {
            vec![]
        } else {
            env.outer_windows(name)
        };
        env.step(name, pid, "kill_session");
        let result = kill_session(os, pid, grace, pid_ct);
        env.step(name, pid, "kill_session_done");
        if !name.is_empty() {
            env.tmux_kill_session(name);
        }
        let count = outer.len();
        let mut killed = 0usize;
        for (opid, ct) in outer {
            if kill_if_same(os, opid, ct) {
                killed += 1;
            }
        }
        env.step(
            name,
            pid,
            &format!("outer_windows_loop count={count} killed={killed}"),
        );
        env.step(name, pid, "done");
        return result;
    }
    let parent = os.parent_bash(pid);
    let result = kill_session(os, pid, grace, pid_ct);
    if let Some((ppid, pct)) = parent {
        let _ = kill_if_same(os, ppid, pct);
    }
    result
}

/// `kill_session_and_parent(pid, grace, name)` taranan kimlik olmadan (denetimsiz; mümkünse [`kill_scanned`]).
pub fn kill_session_and_parent(
    os: &dyn Os,
    env: &dyn Env,
    pid: u32,
    grace: f64,
    name: &str,
) -> KillResult {
    kill_scanned(os, env, pid, grace, name, None)
}

/// `kill_session_and_parent(pid, grace, name, create_time)`: `scanned` = taramada okunan başlangıç zamanı
/// (`Session.proc_id.start_time` -> [`scanned_time`]; [`Os::create_time`] ile aynı birim); tutmazsa hiçbir ön yüz sürecine sinyal gitmez.
/// YALNIZ çağıranın tam çözdüğü `pid`; sonra katlanmış arka plan süreci.
pub fn kill_scanned(
    os: &dyn Os,
    env: &dyn Env,
    pid: u32,
    grace: f64,
    name: &str,
    scanned: Option<f64>,
) -> KillResult {
    let bg = env.bg_pid(pid);
    let bg_ct = bg.and_then(|b| os.create_time(b).ok());
    let bg = bg.filter(|_| bg_ct.is_some());
    let result = front_and_parent(os, env, pid, grace, name, scanned);
    if let (Some(b), Some(ct)) = (bg, bg_ct) {
        kill_session(os, b, grace, Some(ct));
    }
    result
}

/// Gerçek işletim sistemi uygulaması (libc + /proc). Yalnız KENDİ çağırdığı pid'e sinyal yollar; hedef çözümü çağıranın işidir.
pub struct LibcOs;

/// psutil/`cops-tmux` ile aynı birim: epoch SANİYESİ (starttime tick / CLK_TCK + btime). `Os::create_time` ve `Env::outer_windows`
/// aynı birimde konuşmalıdır; aksi halde `kill_if_same` hiçbir zaman eşleşmez (dış pencere kapanmaz).
fn clk_tck() -> Option<f64> {
    // SAFETY: yan etkisiz sistem sorgusu.
    let t = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    (t > 0).then_some(t as f64)
}

fn boot_time() -> Option<f64> {
    let raw = std::fs::read_to_string("/proc/stat").ok()?;
    raw.lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

fn ticks_to_epoch(ticks: u64) -> Option<f64> {
    Some(ticks as f64 / clk_tck()? + boot_time()?)
}

/// Taramadaki başlangıç saat tikini (`ProcId.start_time`) [`Os::create_time`] birimine (epoch saniyesi) çevirir.
pub fn scanned_time(start_ticks: u64) -> Option<f64> {
    ticks_to_epoch(start_ticks)
}

fn epoch_to_ticks(ct: f64) -> Option<u64> {
    let t = ((ct - boot_time()?) * clk_tck()?).round();
    (t >= 0.0).then_some(t as u64)
}

fn stat_fields(pid: u32) -> Option<(String, char, u32, u64)> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (l, r) = (s.find('(')?, s.rfind(')')?);
    let comm = s[l + 1..r].to_string();
    let rest: Vec<&str> = s[r + 2..].split(' ').collect();
    let state = rest.first()?.chars().next()?;
    let ppid = rest.get(1)?.parse().ok()?;
    let start = rest.get(19)?.parse().ok()?;
    Some((comm, state, ppid, start))
}

/// Sinyalden HEMEN önce `ProcFs::verify` (clippy.toml ön şartı: `ProcId` + doğrulama): pid yeniden kullanılmış, başkasının ya da
/// yok ise sinyal GİTMEZ.
fn sig(pid: u32, ct: f64, signal: i32) -> Result<(), ProcErr> {
    use cops_procscan::procfs::{Liveness, ProcFs, ProcId};
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(ProcErr::NoSuch);
    }
    // SAFETY: getuid argümansız ve her zaman başarılıdır.
    let uid = unsafe { libc::getuid() };
    let fs = ProcFs::new(std::path::Path::new("/proc"), uid);
    let Some(start_time) = epoch_to_ticks(ct) else {
        return Err(ProcErr::NoSuch);
    };
    match fs.verify(&ProcId { pid, start_time }) {
        Liveness::Same => {}
        Liveness::Gone | Liveness::Replaced => return Err(ProcErr::NoSuch),
        _ => return Err(ProcErr::Denied),
    }
    // SAFETY: tek tamsayı sinyal çağrısı; pid > 0 ve kimlik (starttime + uid) az önce doğrulandı (0/negatif grup sinyali ASLA).
    #[allow(clippy::disallowed_methods)]
    let r = unsafe { libc::kill(pid as i32, signal) };
    if r == 0 {
        return Ok(());
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => Err(ProcErr::NoSuch),
        _ => Err(ProcErr::Denied),
    }
}

impl Os for LibcOs {
    fn create_time(&self, pid: u32) -> Result<f64, ProcErr> {
        stat_fields(pid)
            .and_then(|f| ticks_to_epoch(f.3))
            .ok_or(ProcErr::NoSuch)
    }
    fn term(&self, pid: u32, ct: f64) -> Result<(), ProcErr> {
        sig(pid, ct, libc::SIGTERM)
    }
    fn kill9(&self, pid: u32, ct: f64) -> Result<(), ProcErr> {
        sig(pid, ct, libc::SIGKILL)
    }
    fn wait(&self, pid: u32, secs: f64) -> bool {
        let t0 = std::time::Instant::now();
        loop {
            match stat_fields(pid) {
                None => return true,
                Some((_, 'Z' | 'X', ..)) => return true,
                _ => {}
            }
            if t0.elapsed().as_secs_f64() >= secs {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    fn parent_bash(&self, pid: u32) -> Option<(u32, f64)> {
        let (_, _, ppid, _) = stat_fields(pid)?;
        let (comm, _, _, start) = stat_fields(ppid)?;
        if comm != "bash" {
            return None;
        }
        // SAFETY: getuid argümansız ve her zaman başarılıdır.
        let uid = unsafe { libc::getuid() };
        let argv = cops_procscan::procfs::ProcFs::new(std::path::Path::new("/proc"), uid)
            .own(ppid)?
            .try_cmdline()
            .ok()?;
        if !is_window_wrapper(&argv) {
            return None;
        }
        Some((ppid, ticks_to_epoch(start)?))
    }
}

#[cfg(test)]
mod scanned_time_tests {
    use super::*;

    /// Taranan kimlik `create_time` birimindedir; ham tik verilirse her kapatma "already_dead" olurdu.
    #[test]
    fn scanned_time_matches_create_time() {
        let pid = std::process::id();
        let ticks = stat_fields(pid).unwrap().3;
        assert_eq!(scanned_time(ticks), LibcOs.create_time(pid).ok());
    }
}
