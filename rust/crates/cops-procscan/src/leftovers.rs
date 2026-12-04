//! Sahipsiz CLI süreçleri ve CPU yakan süreçler (Python `orphan_watch.scan_procs` / `scan_cpu_hogs`, aşama 1) ile
//! yardımcı tmux soketlerinin sınıflandırılması (`scan_sockets` / `_server_alive`, aşama 2);
//! `docs/rs-proc.md` "orphan_watch Rust karşılığı". Ad karışmasın: `status::OrphanTracker` (terminalsiz oturumlar) AYRI iştir.
//!
//! **Salt okur:** dosya silmez, başka sürece sinyal göndermez, `kill-server` çalıştırmaz. Çalıştırdığı tek tmux komutu
//! [`tmux_probe`]taki `list-sessions`tır (sunucu başlatmaz; zaman aşımında yalnız kendi istemci çocuğu sonlandırılır).
//! Soket sonuçları ADAY listesidir; silme ve kapatma aşama 3.
//!
//! Girdiler çağırandan gelir: bilinen pid'ler (`find_sessions`), cops tmux soketinin pane pid'leri (Python `_pane_pids`;
//! tmux'a sormak çağıranın işi, sorulamazsa Python boş küme kullanır), kendi pid'i, `now` (epoch sn) ve önceki CPU
//! örnek tablosu (kalıcılaştırmak da çağıranın işi).
//!
//! Gizlilik: içerik yalnız [`OwnProc`] ile okunur. Ata zinciri bize ait olmayan ilk süreçte durur (o sürecin pid'i
//! zincire girer, `stat`ı/cmdline'ı okunmaz); Python yukarı yürümeyi sürdürür (sapma 15).

use crate::proc_cmd;
use crate::procfs::{is_gone, Access, OwnProc, ProcFs, Stat};
use crate::py;
use crate::Config;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

pub const MIN_AGE_S: f64 = 3600.0;
pub const CLI_NAMES: [&str; 5] = ["claude", "copilot", "codex", "agy", "ucli"];
/// Tek süreç ortalama CPU eşiği (1 çekirdek = 100).
pub const HOG_PCT: f64 = 300.0;
/// En kısa ölçüm penceresi (sn); daha kısada eski örnek korunur.
pub const HOG_MIN_SPAN_S: f64 = 300.0;
const ANCESTOR_STEPS: usize = 40;
const CMD_CHARS: usize = 160;
/// claudeops'un açtığı yardımcı soketlerin ad ön ekleri. Ana `cops` soketi ve `default` hiçbirine uymaz.
pub const SOCKET_PREFIXES: [&str; 6] = [
    "cops-usage-",
    "cops_e2e_",
    "ctxprobe",
    "cxtest",
    "copusage",
    "cops-cpusage-probe",
];
/// Yalnız kendi usage soketlerimiz kapatma adayı olur.
pub const KILLABLE_PREFIXES: [&str; 1] = ["cops-usage-"];
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const NO_SERVER: &[u8] = b"no server running on ";

#[derive(Debug, Clone, Copy)]
pub struct ProcsInput<'a> {
    /// Tanınan oturumların pid'leri.
    pub known: &'a HashSet<u32>,
    /// cops tmux soketindeki pane süreçleri.
    pub panes: &'a HashSet<u32>,
    /// Çağıran sürecin (panel) pid'i.
    pub own_pid: u32,
    /// Epoch saniye.
    pub now: f64,
}

/// Tanınmayan yaşlı CLI süreci.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Leftover {
    pub pid: u32,
    pub name: String,
    pub age_s: i64,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CpuHog {
    pub pid: u32,
    pub name: String,
    pub cmd: String,
    pub pct: i64,
    pub span_s: i64,
}

/// `[cpu_s, ts, create_time]` (Python'daki üçlüyle aynı JSON biçimi).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CpuSample(pub f64, pub f64, pub f64);

/// pid -> örnek (JSON'da anahtar dizgi, Python gibi).
pub type CpuSamples = BTreeMap<u32, CpuSample>;

/// Atlanan süreçler: boş sonuç "bir şey yok" mu "okunamadı" mı ayrılsın.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LeftoverDiag {
    /// Tarama sırasında çıkan süreçler.
    pub procs_vanished: u32,
    /// Sahipliği belirlenemeyen süreçler.
    pub procs_unreadable: u32,
    /// Bize ait olup bir alanı (ya da atası) okunamadığı için atlanan süreçler.
    pub read_errors: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProcsReport {
    pub procs: Vec<Leftover>,
    pub diag: LeftoverDiag,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct HogReport {
    /// Yüzdeye göre azalan.
    pub hogs: Vec<CpuHog>,
    /// Sonraki çağrıya verilecek tablo.
    pub samples: CpuSamples,
    pub diag: LeftoverDiag,
}

struct Table {
    proc: ProcFs,
    own: Vec<OwnProc>,
    boot: f64,
    tck: f64,
    diag: LeftoverDiag,
}

impl Table {
    /// `/proc` kökü ya da `btime` okunamazsa hata: sonuç "yok" değil "bilinmiyor".
    fn load(cfg: &Config) -> io::Result<Table> {
        let proc = ProcFs::new(&cfg.proc_root, cfg.uid);
        let (own, counts) = proc.own_processes_checked()?;
        let boot = proc
            .boot_time()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "/proc/stat btime okunamadı"))?;
        Ok(Table {
            proc,
            own,
            boot: boot as f64,
            tck: cfg.clk_tck as f64,
            diag: LeftoverDiag {
                procs_vanished: counts.vanished,
                procs_unreadable: counts.unreadable,
                read_errors: 0,
            },
        })
    }

    /// psutil `create_time()`.
    fn created(&self, st: &Stat) -> f64 {
        st.starttime as f64 / self.tck + self.boot
    }
}

fn note(diag: &mut LeftoverDiag, e: &io::Error) {
    if is_gone(e) {
        diag.procs_vanished += 1;
    } else {
        diag.read_errors += 1;
    }
}

fn comm_stat(p: &OwnProc) -> io::Result<(Vec<u8>, Stat)> {
    p.try_comm_stat()?.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
}

/// psutil `name()`: 15 karaktere kesilmiş `comm`, `cmdline[0]`ın dosya adı onunla başlıyorsa tamamlanır.
/// Uzunluk Python gibi sayılır (`surrogateescape`: her geçersiz bayt bir karakter). `cmdline` yalnız gerekirse çağrılır;
/// izin hatasında kısa ad kalır, başka hata yukarı gider.
fn process_name(comm: &[u8], cmdline: impl FnOnce() -> io::Result<Vec<String>>) -> io::Result<String> {
    let name = String::from_utf8_lossy(comm).into_owned();
    let chars: usize = comm
        .utf8_chunks()
        .map(|c| c.valid().chars().count() + c.invalid().len())
        .sum();
    if chars < 15 {
        return Ok(name);
    }
    let argv = match cmdline() {
        Ok(a) => a,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(name),
        Err(e) => return Err(e),
    };
    let full = argv.first().and_then(|a| a.rsplit('/').next());
    Ok(match full {
        Some(f) if f.starts_with(&name) => f.to_owned(),
        _ => name,
    })
}

/// `"app-server" in " ".join(argv).split()`.
fn is_app_server(joined: &str) -> bool {
    joined.split(py::is_space).any(|t| t == "app-server")
}

/// Ata pid zinciri (psutil `parent()` kuralları) ve zincirde `app-server` var mı.
fn parent_chain(proc: &ProcFs, mut pid: u32, mut st: Stat) -> io::Result<(Vec<u32>, bool)> {
    let mut chain = Vec::new();
    let mut helper = false;
    for _ in 0..ANCESTOR_STEPS {
        let ppid = st.ppid;
        if pid == 1 || ppid == 0 {
            break;
        }
        match proc.access(ppid) {
            Access::Own(parent) => {
                let ps = match comm_stat(&parent) {
                    Ok((_, ps)) => ps,
                    Err(e) if is_gone(&e) => break,
                    Err(e) => return Err(e),
                };
                // çocuktan sonra başlamışsa pid yeniden kullanılmış: ata bilinmiyor
                if ps.starttime > st.starttime {
                    break;
                }
                chain.push(ppid);
                // okunamayan cmdline = "bilinmiyor" (Python `_ancestor_cmd` boş döner)
                helper |= is_app_server(&parent.cmdline().join(" "));
                (pid, st) = (ppid, ps);
            }
            Access::NotOwn => {
                chain.push(ppid);
                break;
            }
            Access::Gone => break,
            Access::Unreadable => return Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        }
    }
    Ok((chain, helper))
}

fn leftover(t: &Table, p: &OwnProc, input: &ProcsInput<'_>) -> io::Result<Option<Leftover>> {
    let (comm, st) = comm_stat(p)?;
    let name = process_name(&comm, || p.try_cmdline())?;
    if !CLI_NAMES.contains(&name.as_str()) {
        return Ok(None);
    }
    let age = input.now - t.created(&st);
    if age <= MIN_AGE_S {
        return Ok(None);
    }
    let cmd = p.try_cmdline()?.join(" ");
    // Chrome eklentisinin köprü süreci ve codex app-server daemon'u CLI oturumu değil
    if cmd.contains("native-host") || cmd.contains("--chrome") || is_app_server(&cmd) {
        return Ok(None);
    }
    let (chain, helper) = parent_chain(&t.proc, p.pid(), st)?;
    if helper || chain.contains(&input.own_pid) || chain.iter().any(|c| input.known.contains(c) || input.panes.contains(c)) {
        return Ok(None);
    }
    Ok(Some(Leftover {
        pid: p.pid(),
        name,
        age_s: age as i64,
        cwd: p.try_cwd()?,
    }))
}

/// Tanınmayan (bilinen pid'ler ve cops pane ağaçları dışı), yaşı 1 saati aşan CLI süreçleri, pid sırasıyla.
pub fn scan_procs(cfg: &Config, input: &ProcsInput<'_>) -> io::Result<ProcsReport> {
    let mut t = Table::load(cfg)?;
    let mut diag = t.diag;
    let mut procs = Vec::new();
    for p in std::mem::take(&mut t.own) {
        if input.known.contains(&p.pid()) {
            continue;
        }
        match leftover(&t, &p, input) {
            Ok(found) => procs.extend(found),
            Err(e) => note(&mut diag, &e),
        }
    }
    Ok(ProcsReport { procs, diag })
}

fn hog_step(
    t: &Table,
    p: &OwnProc,
    prev: &CpuSamples,
    now: f64,
    threshold: f64,
    samples: &mut CpuSamples,
) -> io::Result<Option<CpuHog>> {
    let (comm, st) = comm_stat(p)?;
    let cpu_s = st.utime as f64 / t.tck + st.stime as f64 / t.tck;
    let created = t.created(&st);
    // aynı süreç mi (pid yeniden kullanımı değil)
    let old = prev.get(&p.pid()).filter(|o| (o.2 - created).abs() < 1.0);
    if let Some(o) = old.filter(|o| now - o.1 < HOG_MIN_SPAN_S) {
        samples.insert(p.pid(), *o);
        return Ok(None);
    }
    samples.insert(p.pid(), CpuSample(cpu_s, now, created));
    let Some(o) = old else { return Ok(None) };
    let span = now - o.1;
    let pct = if span > 0.0 { (cpu_s - o.0) / span * 100.0 } else { 0.0 };
    // `pct > threshold` değilse (NaN dahil) uyarı yok
    if pct.partial_cmp(&threshold) != Some(std::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let argv = p.try_cmdline()?;
    Ok(Some(CpuHog {
        pid: p.pid(),
        cmd: argv.join(" ").chars().take(CMD_CHARS).collect(),
        name: process_name(&comm, || Ok(argv))?,
        pct: pct.round_ties_even() as i64,
        span_s: span as i64,
    }))
}

/// İki örnek arasında ortalama CPU'su `threshold`u aşan süreçler (`own_pid` hariç) ve yeni örnek tablosu.
/// `Err` dönerse çağıran eski tabloyu KORUMALI.
pub fn scan_cpu_hogs(cfg: &Config, prev: &CpuSamples, own_pid: u32, now: f64, threshold: f64) -> io::Result<HogReport> {
    let mut t = Table::load(cfg)?;
    let mut diag = t.diag;
    let mut hogs = Vec::new();
    let mut samples = CpuSamples::new();
    for p in std::mem::take(&mut t.own) {
        if p.pid() == own_pid {
            continue;
        }
        match hog_step(&t, &p, prev, now, threshold, &mut samples) {
            Ok(found) => hogs.extend(found),
            Err(e) => note(&mut diag, &e),
        }
    }
    // kararlı sıralama: eşitlikte pid sırası
    hogs.sort_by_key(|h| std::cmp::Reverse(h.pct));
    // önemsiz süreçler tabloda tutulmaz
    samples.retain(|_, s| s.0 > 1.0);
    Ok(HogReport { hogs, samples, diag })
}

/// Soketin sunucu durumu (Python `_server_alive`: `True` / `False` / `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Server {
    Alive,
    /// Yalnız tmux'un kesin "no server running" yanıtı.
    Dead,
    /// Zaman aşımı, tmux çalıştırılamadı, başka hata: takılmış ama canlı sunucunun soketine dokunulmaz.
    Unknown,
}

/// `list-sessions` sonucunun yorumu. Geçerli UTF-8 olmayan stderr `Unknown` (Python `text=True` burada istisna atar).
pub fn classify_probe(success: bool, stderr: &[u8]) -> Server {
    if success {
        Server::Alive
    } else if stderr.starts_with(NO_SERVER) && std::str::from_utf8(stderr).is_ok() {
        Server::Dead
    } else {
        Server::Unknown
    }
}

/// Python `_sock_dir()`.
pub fn default_sock_dir(uid: u32) -> PathBuf {
    PathBuf::from(format!("/tmp/tmux-{uid}"))
}

/// `tmux -L <ad> list-sessions` (10 sn). `tmpdir` her zaman `TMUX_TMPDIR` olarak verilir: yoklanan soket,
/// listelenen `<tmpdir>/tmux-<uid>/<ad>` ile aynı olsun (canlıda `/tmp`; sapma 17).
pub fn tmux_probe(tmpdir: &Path, name: &str) -> Server {
    let mut cmd = Command::new("tmux");
    cmd.args(["-L", name, "list-sessions"]).env("TMUX_TMPDIR", tmpdir);
    match proc_cmd::run_stderr(cmd, PROBE_TIMEOUT) {
        Some((status, err)) => classify_probe(status.success(), &err),
        None => Server::Unknown,
    }
}

/// Sunucusu canlı, sahibi ölü, yaşlı soket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SocketOrphan {
    pub name: String,
    pub age_s: i64,
    /// Addaki sondaki sayı; yoksa 0.
    pub owner_pid: u32,
}

/// Durumu belirlenemeyen soket: hiçbir aday listesine girmez.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnknownSocket {
    pub name: String,
    pub reason: UnknownReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    /// Sunucu yoklaması sonuçsuz.
    Probe,
    /// Addaki sayı pid olamıyor (`pid_t` taşması, ASCII dışı rakam).
    OwnerPid,
    /// Ad geçerli UTF-8 değil (aday adı birebir yazılamaz).
    Name,
    /// Dosya var ama `stat` edilemedi.
    Stat,
}

/// Aday listeleri; hiçbiri uygulanmaz. Ad sırasıyla.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SocketsReport {
    /// Sunucusu kesin olmayan soket dosyaları (Python siler).
    pub would_delete: Vec<String>,
    /// Canlı, sahibi ölü, yaşlı `cops-usage-*` soketleri (Python `kill-server` + siler).
    pub would_kill: Vec<SocketOrphan>,
    /// Aynı durumda olup kapatılmayacaklar (yalnız rapor).
    pub orphans: Vec<SocketOrphan>,
    pub unknown: Vec<UnknownSocket>,
}

/// Addaki sondaki sayı (Python `(\d+)$`: sondaki tek `\n`den önce de eşleşir, Unicode rakam sayılır).
/// Sayı yoksa `Some(0)`; pid olamıyorsa `None`.
fn owner_pid(name: &str) -> Option<u32> {
    static TAIL: LazyLock<Option<regex::Regex>> = LazyLock::new(|| regex::Regex::new(r"(\d+)\n?\z").ok());
    let Some(digits) = TAIL.as_ref()?.captures(name).and_then(|c| c.get(1)) else {
        return Some(0);
    };
    let pid = digits.as_str().parse::<u32>().ok()?;
    i32::try_from(pid).is_ok().then_some(pid)
}

/// `sock_dir`deki yardımcı soketleri sınıflandırır. `probe` sunucu durumunu söyler (canlıda [`tmux_probe`]).
/// Sahip canlılığı `cfg.proc_root`tan: yalnız `Access::Gone` ölü sayılır (sinyal 0 yok).
/// Dizin yoksa boş rapor; dizin ya da `/proc` okunamazsa `Err` (sonuç "yok" değil "bilinmiyor").
pub fn scan_sockets(cfg: &Config, sock_dir: &Path, now: f64, probe: &mut dyn FnMut(&str) -> Server) -> io::Result<SocketsReport> {
    let proc = ProcFs::new(&cfg.proc_root, cfg.uid);
    // `/proc` okunamıyorsa her sahip "yok" görünürdü
    if proc.boot_time().is_none() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "/proc/stat btime okunamadı"));
    }
    let mut out = SocketsReport::default();
    let entries = match std::fs::read_dir(sock_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        let bytes = name.as_encoded_bytes();
        if SOCKET_PREFIXES.iter().any(|p| bytes.starts_with(p.as_bytes())) {
            names.push(name);
        }
    }
    names.sort();
    for raw in names {
        let unknown = |reason| UnknownSocket {
            name: raw.to_string_lossy().into_owned(),
            reason,
        };
        let meta = match std::fs::metadata(sock_dir.join(&raw)) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                out.unknown.push(unknown(UnknownReason::Stat));
                continue;
            }
        };
        if !meta.file_type().is_socket() && !meta.is_file() {
            continue;
        }
        let Some(name) = raw.to_str() else {
            out.unknown.push(unknown(UnknownReason::Name));
            continue;
        };
        let age = now - (meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9);
        match probe(name) {
            Server::Unknown => out.unknown.push(unknown(UnknownReason::Probe)),
            Server::Dead => out.would_delete.push(name.to_owned()),
            Server::Alive => {
                let Some(owner) = owner_pid(name) else {
                    out.unknown.push(unknown(UnknownReason::OwnerPid));
                    continue;
                };
                let owner_dead = owner == 0 || matches!(proc.access(owner), Access::Gone);
                if !owner_dead || age <= MIN_AGE_S {
                    continue;
                }
                let found = SocketOrphan {
                    name: name.to_owned(),
                    age_s: age as i64,
                    owner_pid: owner,
                };
                if KILLABLE_PREFIXES.iter().any(|p| name.starts_with(p)) {
                    out.would_kill.push(found);
                } else {
                    out.orphans.push(found);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_completion_like_psutil() {
        let argv = |a: &str| {
            let a = a.to_owned();
            move || Ok(vec![a])
        };
        let n = |comm: &[u8], a: &str| process_name(comm, argv(a)).unwrap();
        assert_eq!(n(b"gnome-keyring-d", "/usr/bin/gnome-keyring-daemon"), "gnome-keyring-daemon");
        assert_eq!(n(b"gnome-keyring-d", "/usr/bin/other"), "gnome-keyring-d");
        assert_eq!(n(b"claude", "/usr/bin/claude-extended-name"), "claude");
        // 15 bayt ama 15'ten az karakter: tamamlanmaz
        assert_eq!(n("ğğğğğğğa".as_bytes(), "ğğğğğğğab"), "ğğğğğğğa");
        let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(process_name(b"gnome-keyring-d", denied).unwrap(), "gnome-keyring-d");
        let gone = || Err(io::Error::from_raw_os_error(libc::ESRCH));
        assert!(process_name(b"gnome-keyring-d", gone).is_err());
    }

    #[test]
    fn app_server_is_a_whole_word() {
        assert!(is_app_server("codex app-server"));
        assert!(is_app_server("sh -c codex\u{1c}app-server"));
        assert!(!is_app_server("codex app-server2 --app-server"));
    }

    #[test]
    fn main_and_default_sockets_match_no_prefix() {
        for name in ["cops", "default"] {
            assert!(!SOCKET_PREFIXES.iter().any(|p| name.starts_with(p)), "{name}");
        }
        assert!(KILLABLE_PREFIXES.iter().all(|k| SOCKET_PREFIXES.contains(k)));
    }

    #[test]
    fn owner_pid_from_trailing_digits() {
        assert_eq!(owner_pid("cops-usage-copilot-424242"), Some(424242));
        assert_eq!(owner_pid("cops_e2e_x"), Some(0));
        assert_eq!(owner_pid("ctxprobe00"), Some(0));
        assert_eq!(owner_pid("cxtest7\n"), Some(7));
        assert_eq!(owner_pid("cxtest2147483647"), Some(2_147_483_647));
        assert_eq!(owner_pid("cxtest2147483648"), None);
        assert_eq!(owner_pid("cxtest99999999999999999999"), None);
        assert_eq!(owner_pid("cxtest\u{663}"), None);
    }

    #[test]
    fn samples_use_python_json_shape() {
        let s: CpuSamples = serde_json::from_str(r#"{"10": [1.5, 2.0, 3]}"#).unwrap();
        assert_eq!(s[&10], CpuSample(1.5, 2.0, 3.0));
        assert_eq!(serde_json::to_string(&s).unwrap(), r#"{"10":[1.5,2.0,3.0]}"#);
    }
}
