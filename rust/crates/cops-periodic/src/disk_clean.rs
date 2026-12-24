//! C7 dilim 10: `disk_clean` (Python `disk_clean.py` + `periodic.run_disk_clean`). Periyodik GÜVENLİ disk temizliği: eski cargo `target`
//! dizinleri (>14 gün), eski cargo artifact birimleri (`cargo_sweep`), /tmp/claude-<uid> altında eski scratchpad (>3 gün) ve
//! scratchpad içi CACHEDIR.TAG'li derleme dizinleri, isteğe bağlı `docker builder prune`. Yalnız KENDİ uid'inin dosyaları; sembolik bağ
//! izlenmez/silinmez; `apply=false` ya da `mode=dry` iken HİÇBİR şey silinmez.
//! BU MODÜL SİLER: hiçbir kök gömülü değildir. Ev, tmp kökü, `/proc` kökü, uid, günlük yolu, derleyici/tutan-süreç denetimi ve disk yüzdesi
//! [`Ctx`] ile ENJEKTE edilir (testler yalnız geçici dizin verir); docker/`which` yalnız [`Sys`] üzerinden (tek dış kapı).
//! Ek koruma katmanı ([`Guard`], Python'da YOK, yalnız daha tutucu): silinecek her yol mutlak, `.`/`..` içermeyen, sembolik bağ olmayan,
//! kökün KENDİSİ olmayan (`.cargo-target*` kökleri hariç), ev/tmp kökü/üstleri olmayan, `ulaksec`/`huggingface`/`~/.cache` dışında ve
//! izinli kökün (cargo kökleri, `<tmp>/claude-<uid>`) içinde olmalı. Python'un bu denetimlerden geçmeyecek yolu silmesi mümkün değil
//! (keşif zaten kök içinde kalır); Rust ek olarak göreli/`..`'li cargo köklerini ve korunan adları reddeder.
//! Silme güvenliği (Python ile aynı): yaş = max(mtime, ctime); süreç taraması cwd/exe/fd/maps ve belirsizlikte "tutuluyor"; canlı claude
//! oturumunun scratch'i silinmez; derleyici/süreç/oturum denetimi silmeden hemen önce YİNELENİR ([`Ctx::late_block`]); tanınmayan ayar silmez.
//! Python'un istisna fırlatacağı ya da Rust'ın bilmediği kenarlar [`Unsupported`] verir (çağıran işi Python'a bırakır).
//! Bu modül hiçbir işe/READY listesine bağlı DEĞİL (copsd bağı sonra).
use crate::memory_prv::realpath;
use crate::schedule::{switch, Unsupported};
use cops_state::json::{Json, Map};
use cops_state::pycompat;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const NAME: &str = "disk_clean";
const COMPILERS: [&str; 2] = ["cargo", "rustc"];
const SKIP_DIRS: [&str; 7] = [
    ".git",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    ".cache",
];
/// Korunan ad bileşenleri (CLAUDE.md "Güvenlik": `ulaksec` + `~/.cache/huggingface`); Python `_PROTECTED_NAMES` ile aynı.
const PROTECTED_NAMES: [&str; 2] = ["ulaksec", "huggingface"];
const DAY: f64 = 86400.0;

/// Kendi uid'imizde olup /proc bağları bilerek okunamayan sistem süreçleri (Python `_OPAQUE_OK`): target/scratch tutmazlar.
const OPAQUE_OK: [&str; 3] = ["(sd-pam)", "ssh-agent", "gpg-agent"];

type R<T> = Result<T, Unsupported>;
/// Süreçlerin tuttuğu yollar.
pub type Refs = BTreeSet<PathBuf>;

/// Dış süreç sonucu (Python `subprocess.run(capture_output=True, text=True)`).
pub struct Out {
    pub rc: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Tek dış kapı: `docker`/`which`. Hata = Python istisna sınıf adı (`OSError`, `TimeoutExpired`).
pub trait Sys {
    /// `shutil.which(prog)`.
    fn which(&self, prog: &str) -> bool;
    fn run(&self, argv: &[String], timeout_secs: u64) -> Result<Out, String>;
}

/// Gerçek süreç çalıştırıcı (stdin boş). Zaman aşımında YALNIZ kendi başlattığı çocuk sonlandırılır.
pub struct RealSys;

impl Sys for RealSys {
    fn which(&self, prog: &str) -> bool {
        let Some(path) = std::env::var_os("PATH") else {
            return false;
        };
        std::env::split_paths(&path).any(|d| {
            std::fs::metadata(d.join(prog))
                .map(|m| m.is_file() && m.mode() & 0o111 != 0)
                .unwrap_or(false)
        })
    }
    fn run(&self, argv: &[String], timeout_secs: u64) -> Result<Out, String> {
        let Some((bin, args)) = argv.split_first() else {
            return Err("OSError".into());
        };
        let mut child = Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "OSError".to_string())?;
        let (mut so, mut se) = (
            child.stdout.take().ok_or("OSError")?,
            child.stderr.take().ok_or("OSError")?,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = so.read_to_end(&mut b);
            let _ = tx.send((0, b));
        });
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = se.read_to_end(&mut b);
            let _ = tx2.send((1, b));
        });
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            match child.try_wait() {
                Ok(Some(st)) => {
                    let (mut o, mut e) = (Vec::new(), Vec::new());
                    for _ in 0..2 {
                        if let Ok((k, b)) = rx.recv_timeout(Duration::from_secs(5)) {
                            if k == 0 {
                                o = b
                            } else {
                                e = b
                            }
                        }
                    }
                    return Ok(Out {
                        rc: st.code().unwrap_or(-1),
                        stdout: String::from_utf8_lossy(&o).into_owned(),
                        stderr: String::from_utf8_lossy(&e).into_owned(),
                    });
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15))
                }
                _ => {
                    #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("TimeoutExpired".into());
                }
            }
        }
    }
}

/// Çalışma bağlamı: bütün kökler çağıran tarafından verilir (gerçek bağda ev, `/tmp`, `/proc`; testte geçici dizinler).
pub struct Ctx<'a> {
    pub sys: &'a dyn Sys,
    /// `~` genişletmesi (cargo kökleri).
    pub home: PathBuf,
    /// Python `tmp_root` (`/tmp`); scratchpad kökü `<tmp_root>/claude-<uid>`.
    pub tmp_root: PathBuf,
    /// Python `proc` (`/proc`): derleyici ve tutan-süreç taraması.
    pub proc_root: PathBuf,
    /// Python `uid()`.
    pub uid: u32,
    /// Python `LOG` (`disk_cleanup.jsonl`); `None` = yazma.
    pub log: Option<PathBuf>,
    /// `disk_pct("/")` (okunamazsa `None` = Python istisnası -> `Unsupported`).
    pub disk_pct: &'a dyn Fn() -> Option<i64>,
    /// Python `compilers=` parametresi; `None` = `proc_root` taraması.
    pub compilers: Option<&'a dyn Fn() -> bool>,
    /// Python `held=`; `None` = `proc_root` taraması.
    pub held: Option<&'a dyn Fn(&Path) -> bool>,
    /// Python `_stamp` (dosyanın yaş damgası); `None` = [`stamp_of`]. ctime elle eskitilemediği için testler mtime verir.
    pub stamp: Option<&'a dyn Fn(&std::fs::Metadata) -> f64>,
    /// Python `live_session_ids()`: canlı claude oturum kimlikleri (küçük harf); `None` dönerse belirsiz = scratch silinmez.
    /// Gerçek bağ [`live_session_ids`].
    pub live: &'a dyn Fn() -> Option<BTreeSet<String>>,
}

impl Ctx<'_> {
    fn compilers_running(&self) -> bool {
        match self.compilers {
            Some(f) => f(),
            None => compilers_running(&self.proc_root),
        }
    }
    fn held(&self, p: &Path) -> bool {
        match self.held {
            Some(f) => f(p),
            None => held_by_process(p, &self.proc_root, self.uid),
        }
    }
    fn held_paths(&self) -> Option<Refs> {
        held_paths(&self.proc_root, self.uid)
    }
    fn stamp(&self, m: &std::fs::Metadata) -> f64 {
        match self.stamp {
            Some(f) => f(m),
            None => stamp_of(m),
        }
    }
    fn tree_info(&self, p: &Path, newer_than: Option<f64>) -> (i64, f64, bool) {
        tree_info(p, newer_than, self.uid, &|m: &std::fs::Metadata| {
            self.stamp(m)
        })
    }
    /// Python `_late_block`: silmeden HEMEN önceki son denetim (tarama uzun sürer; arada derleme/süreç/oturum başlamış olabilir).
    /// Engel nedeni ya da boş dize. `cargo_sweep`te tutulan birimler `paths`ten düşer.
    fn late_block(&self, it: &mut Item) -> String {
        if it.kind != "scratch" && self.compilers_running() {
            return "cargo/rustc tarama sırasında başladı".into();
        }
        if it.kind == "cargo_sweep" {
            let left = drop_held(it.paths.clone(), self.held_paths().as_ref());
            if left.len() != it.paths.len() {
                it.bytes = left.iter().map(|p| path_bytes(p, self.uid)).sum();
                it.paths = left;
            }
            return if it.paths.is_empty() {
                HELD_WHY.into()
            } else {
                String::new()
            };
        }
        if it.kind == "scratch" {
            let why = session_block(&file_name(&it.path), (self.live)().as_ref());
            if !why.is_empty() {
                return why.into();
            }
        }
        if self.held(&it.path) {
            HELD_WHY.into()
        } else {
            String::new()
        }
    }
    fn scratch_root(&self) -> PathBuf {
        self.tmp_root.join(format!("claude-{}", self.uid))
    }
    fn expanduser(&self, p: &str) -> PathBuf {
        if p == "~" {
            self.home.clone()
        } else if let Some(r) = p.strip_prefix("~/") {
            self.home.join(r)
        } else {
            PathBuf::from(p)
        }
    }
}

/// Gerçek `uid` (bağ sırasında `Ctx.uid` için).
pub fn real_uid() -> u32 {
    // SAFETY: `getuid` hata vermez, bellek dokunmaz.
    unsafe { libc::getuid() }
}

/// Python `disk_pct("/")`: `int(round(used*100/(used+free)))` (yarım çift yuvarlama).
pub fn real_disk_pct() -> Option<i64> {
    crate::api::disk_used_pct().map(|p| p.round_ties_even() as i64)
}

// ---------------------------------------------------------------- süreç taramaları

/// Python `compilers_running`: cargo/rustc (HERHANGİ bir kullanıcının) çalışıyor mu; `proc` okunamazsa güvenli taraf = çalışıyor.
pub fn compilers_running(proc: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(proc) else {
        return true;
    };
    for e in rd.flatten() {
        let n = e.file_name();
        let Some(s) = n.to_str() else { continue };
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(b) = std::fs::read(e.path().join("comm")) else {
            continue;
        };
        let comm = String::from_utf8_lossy(&b);
        if COMPILERS.contains(&comm.trim()) {
            return true;
        }
    }
    false
}

const HELD_WHY: &str = "bir süreç kullanıyor";

/// Bu arada ölen sürecin hatası (Python `FileNotFoundError`/`ProcessLookupError`).
fn gone(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

/// Python `_add_path`: silinmiş/yeniden derlenmiş ikiliye çekirdek " (deleted)" ekler; ekli ve eksiz hali birlikte tutulur.
fn add_path(out: &mut Refs, p: PathBuf) {
    let bare = p
        .as_os_str()
        .as_bytes()
        .strip_suffix(b" (deleted)")
        .map(|b| PathBuf::from(OsStr::from_bytes(b)));
    out.extend(bare);
    out.insert(p);
}

fn add_link(out: &mut Refs, link: &Path) -> std::io::Result<()> {
    match std::fs::read_link(link) {
        Ok(t) => {
            add_path(out, t);
            Ok(())
        }
        Err(e) if gone(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

/// `maps` satırının dosya yolu (6. alan, `/` ile başlıyorsa).
fn maps_path(line: &[u8]) -> Option<&[u8]> {
    let mut rest = line.trim_ascii_start();
    for _ in 0..5 {
        let end = rest.iter().position(u8::is_ascii_whitespace)?;
        rest = rest[end..].trim_ascii_start();
    }
    rest.starts_with(b"/").then_some(rest)
}

/// Tek sürecin cwd, exe, açık dosya ve mmap yolları. Hata = okunamadı (ölmüş süreç hata değildir).
fn proc_refs(d: &Path, out: &mut Refs) -> std::io::Result<()> {
    for name in ["cwd", "exe"] {
        add_link(out, &d.join(name))?;
    }
    match std::fs::read_dir(d.join("fd")) {
        Ok(rd) => {
            for f in rd {
                match f {
                    Ok(f) => add_link(out, &f.path())?,
                    Err(e) if gone(&e) => break,
                    Err(e) => return Err(e),
                }
            }
        }
        Err(e) if gone(&e) => {}
        Err(e) => return Err(e),
    }
    match std::fs::read(d.join("maps")) {
        Ok(b) => {
            for p in b.split(|c| *c == b'\n').filter_map(maps_path) {
                add_path(out, PathBuf::from(OsStr::from_bytes(p)));
            }
        }
        Err(e) if gone(&e) => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// Python `_held_paths`: kendi uid'imizin süreçlerinin tuttuğu yollar (cwd, exe, açık dosyalar, mmap). `None` = belirsiz (`/proc` ya da
/// bir sürecimiz okunamadı): çağıran SİLMEMELİ.
pub fn held_paths(proc: &Path, uid: u32) -> Option<Refs> {
    let mut out = Refs::new();
    for e in std::fs::read_dir(proc).ok()? {
        let e = e.ok()?;
        let n = e.file_name();
        if n.is_empty() || !n.as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let d = e.path();
        match std::fs::metadata(&d) {
            Ok(m) if m.uid() == uid => {}
            _ => continue,
        }
        if proc_refs(&d, &mut out).is_ok() {
            continue;
        }
        match std::fs::read(d.join("comm")) {
            Ok(b) if OPAQUE_OK.contains(&String::from_utf8_lossy(&b).trim()) => {}
            Err(e) if gone(&e) => {} // bu arada öldü
            _ => return None,
        }
    }
    Some(out)
}

/// Python `_under`: tutulan yollardan biri `path`in kendisi ya da altında mı.
fn under(path: &Path, refs: &Refs) -> bool {
    let real = realpath(path);
    refs.iter().any(|t| t.starts_with(&real))
}

/// Python `_held_by_process`: kendi uid'imizin bir süreci cwd/exe/açık dosya/mmap ile `path` altında mı. Belirsizse `true`.
pub fn held_by_process(path: &Path, proc: &Path, uid: u32) -> bool {
    held_paths(proc, uid).is_none_or(|refs| under(path, &refs))
}

// ---------------------------------------------------------------- canlı oturumlar

/// Python `live_session_ids`: canlı claude oturumlarının kimlikleri (küçük harf). `None` = belirsiz (tarama düştü, kayıt okunamadı ya da
/// oturumun kimliği bilinmiyor). Tarama bg oturumunu ön yüze katlarken ön yüzün kendi kimliğini bırakır ve adsız kaydı atlar: pid
/// kayıtları da okunur. Python'dan daha tutucu: cwd'si okunamayan CLI süreci de belirsizdir (satır sessizce düşerdi).
pub fn live_session_ids(cfg: &cops_procscan::Config) -> Option<BTreeSet<String>> {
    let scan = cops_procscan::find_sessions(cfg, cops_procscan::CpuMode::Skip);
    if scan.diag.proc_root_error.is_some() || scan.diag.cwd_unreadable > 0 {
        return None;
    }
    let mut out = BTreeSet::new();
    for s in scan.sessions.iter().filter(|s| s.cli == "claude") {
        out.insert(known_id(s.sid.as_deref())?);
    }
    let rd = match std::fs::read_dir(cfg.claude_dir.join("sessions")) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(out),
        Err(_) => return None,
    };
    for e in rd {
        let e = e.ok()?;
        if !e.file_name().as_bytes().ends_with(b".json") {
            continue;
        }
        let text = match std::fs::read_to_string(e.path()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, // oturum bu arada kapandı
            Err(_) => return None,
        };
        let rec = Json::parse(&text).ok()?;
        let Some(Json::Int(pid)) = rec.get("pid") else {
            return None;
        };
        if cfg.proc_root.join(pid.to_string()).exists() {
            out.insert(known_id(rec.get("sessionId").and_then(Json::as_str))?);
        }
    }
    Some(out)
}

fn known_id(sid: Option<&str>) -> Option<String> {
    sid.filter(|s| !s.is_empty()).map(pycompat::lower)
}

/// Python `_SID_RE.fullmatch`: 8-4-4-4-12 onaltılık oturum kimliği.
fn is_sid(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Python `_session_block`: scratch dizini `name` canlı bir oturumun olabilir mi; engel nedeni ya da boş dize. Adı oturum kimliği olmayan
/// dizin (Claude Code'un yeni `s/<12 hane>` düzeni...) sahibine bağlanamaz: canlı claude varken silinmez.
fn session_block(name: &str, live: Option<&BTreeSet<String>>) -> &'static str {
    match live {
        None => "canlı oturumlar belirlenemedi",
        Some(l) if l.contains(&pycompat::lower(name)) => "canlı claude oturumunun dizini",
        Some(l) if !l.is_empty() && !is_sid(name) => {
            "sahibi olan oturum bilinmiyor, canlı claude var"
        }
        Some(_) => "",
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ---------------------------------------------------------------- ağaç ölçümü

fn mtime_of(m: &std::fs::Metadata) -> f64 {
    m.mtime() as f64 + m.mtime_nsec() as f64 / 1e9
}

/// Python `_stamp`: dosyanın buraya geldiği ya da son değiştiği an. mtime tek başına yetmez: `cp -p`, `tar x`, `rsync -a` eski mtime'ı korur.
pub fn stamp_of(m: &std::fs::Metadata) -> f64 {
    mtime_of(m).max(m.ctime() as f64 + m.ctime_nsec() as f64 / 1e9)
}

/// Python `tree_info`: `(toplam bayt, en yeni dosya damgası, sahip_hepsi_bizim)`. `newer_than` aşılınca erken çıkar. Sembolik bağ izlenmez;
/// dizin damgası yaş ölçüsü DEĞİL. Hiç dosya yoksa kökün kendi damgası.
pub fn tree_info(
    path: &Path,
    newer_than: Option<f64>,
    uid: u32,
    stamp: &dyn Fn(&std::fs::Metadata) -> f64,
) -> (i64, f64, bool) {
    let (mut total, mut newest, mut ours) = (0i64, 0.0f64, true);
    let mut stack = vec![path.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(st) = std::fs::symlink_metadata(e.path()) else {
                continue;
            };
            if st.uid() != uid {
                ours = false;
            }
            total += st.size() as i64;
            if st.is_dir() {
                stack.push(e.path());
                continue;
            }
            newest = newest.max(stamp(&st));
            if let Some(nt) = newer_than {
                if newest > nt {
                    return (total, newest, ours);
                }
            }
        }
    }
    if newest == 0.0 {
        if let Ok(m) = std::fs::symlink_metadata(path) {
            newest = stamp(&m);
        }
    }
    (total, newest, ours)
}

fn path_bytes(p: &Path, uid: u32) -> i64 {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => tree_info(p, None, uid, &stamp_of).0,
        Ok(m) => m.size() as i64,
        Err(_) => 0,
    }
}

// ---------------------------------------------------------------- korunma

/// Python `_protected`: `~/.cache` altı ya da adında korunan bir bileşen olan yol (bağ üzerinden gelinse de).
fn is_protected(p: &Path, home: &Path) -> bool {
    in_protected(p, &home.join(".cache"))
        || in_protected(&realpath(p), &realpath(&home.join(".cache")))
}

/// Yolun yazılışına göre (bağ çözülmeden).
fn in_protected(p: &Path, cache: &Path) -> bool {
    p.starts_with(cache)
        || p.components().any(|c| {
            c.as_os_str()
                .to_str()
                .is_some_and(|s| PROTECTED_NAMES.contains(&s))
        })
}

/// Silme öncesi son denetim (yalnız Rust; bkz. modül başı).
pub struct Guard {
    pub home: PathBuf,
    pub tmp_root: PathBuf,
    pub scratch_root: PathBuf,
    /// Genişletilmiş cargo kökleri.
    pub cargo_roots: Vec<PathBuf>,
}

/// Silme türü: izinli kök kümesini seçer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cargo,
    CargoSweep,
    Scratch,
    ScratchCargo,
}

impl Guard {
    /// `Ok(())` ya da ret nedeni.
    pub fn check(&self, kind: Kind, p: &Path) -> Result<(), &'static str> {
        if !p.is_absolute()
            || p.as_os_str()
                .as_bytes()
                .split(|b| *b == b'/')
                .any(|s| s == b"." || s == b"..")
        {
            return Err("güvensiz yol (göreli, . ya da ..)");
        }
        if p == Path::new("/") || p == self.home || p == self.tmp_root || p == self.scratch_root {
            return Err("kök silinmez");
        }
        if self.home.starts_with(p)
            || self.tmp_root.starts_with(p)
            || self.scratch_root.starts_with(p)
        {
            return Err("kökün üstü silinmez");
        }
        if is_protected(p, &self.home) {
            return Err("korunan yol");
        }
        if std::fs::symlink_metadata(p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err("sembolik bağ");
        }
        let inside = |root: &Path| p.starts_with(root) && p != root;
        let ok = match kind {
            Kind::Cargo => {
                self.cargo_roots.iter().any(|r| inside(r))
                    || self.cargo_roots.iter().any(|r| {
                        p == r
                            && r.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.starts_with(".cargo-target"))
                    })
            }
            Kind::CargoSweep => self.cargo_roots.iter().any(|r| inside(r)),
            Kind::Scratch | Kind::ScratchCargo => inside(&self.scratch_root),
        };
        if ok {
            Ok(())
        } else {
            Err("izinli kök dışı")
        }
    }
}

// ---------------------------------------------------------------- aday bulma

/// Aday/öğe (Python öğe sözlüğü). Günlük anahtar sırası [`Item::log_json`]'da.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub kind: &'static str,
    pub path: PathBuf,
    pub paths: Vec<PathBuf>,
    pub units: Option<i64>,
    pub bytes: i64,
    pub idle_days: Option<f64>,
    pub eligible: bool,
    pub why: String,
    pub eligible_dry: bool,
    pub dry_only: bool,
    pub removed: bool,
    /// Docker öğesi: `Some(ran)`.
    pub docker_ran: Option<bool>,
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

fn fmt_g(x: f64) -> String {
    // Python `f"{x:g}"` (yaygın durumlar): tam sayıysa ondalıksız.
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        let s = format!("{x}");
        s
    }
}

impl Item {
    fn log_json(&self) -> Json {
        let mut m = Map::new();
        let s = |p: &Path| Json::Str(p.to_string_lossy().into_owned());
        m.insert("kind".into(), Json::Str(self.kind.into()));
        if let Some(ran) = self.docker_ran {
            m.insert("ran".into(), Json::Bool(ran));
            m.insert("why".into(), Json::Str(self.why.clone()));
            m.insert("bytes".into(), Json::Int(self.bytes));
            return Json::Object(m);
        }
        m.insert("path".into(), s(&self.path));
        if let Some(u) = self.units {
            m.insert("units".into(), Json::Int(u));
        }
        m.insert("bytes".into(), Json::Int(self.bytes));
        if let Some(d) = self.idle_days {
            m.insert("idle_days".into(), Json::Float(d));
        }
        m.insert("eligible".into(), Json::Bool(self.eligible));
        m.insert("why".into(), Json::Str(self.why.clone()));
        if self.kind == "cargo_sweep" && self.dry_only {
            m.insert("eligible_dry".into(), Json::Bool(true));
        }
        if self.dry_only {
            m.insert("dry_only".into(), Json::Bool(true));
        }
        m.insert("removed".into(), Json::Bool(self.removed));
        Json::Object(m)
    }
}

fn sort_paths(v: &mut Vec<PathBuf>) {
    v.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
    v.dedup();
}

fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

fn is_real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| m.is_dir())
        .unwrap_or(false)
}

/// Python `_find_targets`: `.cargo-target*` kökleri ve kök altında (derinlik <= 5) `target/` (yanında Cargo.toml ya da CACHEDIR.TAG).
pub fn find_targets(roots: &[PathBuf], home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let cache = home.join(".cache");
    for r in roots {
        if !is_real_dir(r) || is_protected(r, home) {
            continue;
        }
        let base = r.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if base.starts_with(".cargo-target") {
            found.push(r.clone());
            continue;
        }
        let mut stack = vec![(r.clone(), 0usize)];
        while let Some((d, depth)) = stack.pop() {
            if depth > 5 {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            let mut subs: Vec<(String, PathBuf, bool)> = Vec::new(); // (ad, yol, sembolik)
            for e in rd.flatten() {
                let p = e.path();
                let Ok(lm) = std::fs::symlink_metadata(&p) else {
                    continue;
                };
                let link = lm.file_type().is_symlink();
                // os.walk sınıflaması: sembolik bağ hedefi dizinse `dirs`te
                let is_dir = if link {
                    std::fs::metadata(&p).map(|m| m.is_dir()).unwrap_or(false)
                } else {
                    lm.is_dir()
                };
                if is_dir {
                    subs.push((e.file_name().to_string_lossy().into_owned(), p, link));
                }
            }
            if let Some((_, td, link)) = subs.iter().find(|(n, _, _)| n == "target") {
                if !link && (is_file(&td.join("CACHEDIR.TAG")) || is_file(&d.join("Cargo.toml"))) {
                    found.push(td.clone());
                }
            }
            for (n, p, link) in subs {
                if !SKIP_DIRS.contains(&n.as_str()) && !link && !in_protected(&p, &cache) {
                    stack.push((p, depth + 1));
                }
            }
        }
    }
    sort_paths(&mut found);
    found
}

/// Python `cargo_candidates`.
pub fn cargo_candidates(ctx: &Ctx, roots: &[PathBuf], idle_days: f64, now: f64) -> Vec<Item> {
    find_targets(roots, &ctx.home)
        .into_iter()
        .map(|d| judge(ctx, "cargo", &d, idle_days, now, ""))
        .collect()
}

fn norm(x: &str) -> String {
    x.replace('-', "_")
}

fn unit_age(fp_dir: &Path) -> f64 {
    if let Ok(m) = std::fs::symlink_metadata(fp_dir.join("invoked.timestamp")) {
        return mtime_of(&m);
    }
    let mut newest = 0.0f64;
    if let Ok(rd) = std::fs::read_dir(fp_dir) {
        for e in rd.flatten() {
            if let Ok(m) = std::fs::symlink_metadata(e.path()) {
                newest = newest.max(mtime_of(&m));
            }
        }
    }
    if newest != 0.0 {
        newest
    } else {
        std::fs::symlink_metadata(fp_dir)
            .map(|m| mtime_of(&m))
            .unwrap_or(0.0)
    }
}

fn profile_dirs(target: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(target) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if !is_real_dir(&p) {
            continue;
        }
        if p.join(".fingerprint").is_dir() {
            out.push(p);
            continue;
        }
        let Ok(rd2) = std::fs::read_dir(&p) else {
            continue;
        };
        for e2 in rd2.flatten() {
            let p2 = e2.path();
            if is_real_dir(&p2) && p2.join(".fingerprint").is_dir() {
                out.push(p2);
            }
        }
    }
    sort_paths(&mut out);
    out
}

/// Python `_unit_keys`: çıktı dosyasının ait olabileceği birim adları.
fn unit_keys(path: &Path) -> Vec<String> {
    let name = file_name(path);
    let base = name.split('.').next().unwrap_or("");
    let mut keys = vec![norm(base)];
    keys.extend(base.strip_prefix("lib").map(norm));
    keys
}

/// Python `_drop_held`: bir sürecin tuttuğu yolu, aynı birimin öteki çıktıları ve parmak iziyle birlikte listeden çıkarır.
/// `refs` yoksa (belirsiz) hiçbiri silinmez.
fn drop_held(paths: Vec<PathBuf>, refs: Option<&Refs>) -> Vec<PathBuf> {
    let Some(refs) = refs else {
        return Vec::new();
    };
    // binlerce yol: önce ilgisiz başvurular elenir
    let dirs: BTreeSet<&Path> = paths.iter().filter_map(|p| p.parent()).collect();
    let parents: Vec<PathBuf> = dirs.into_iter().map(realpath).collect();
    let near: Refs = refs
        .iter()
        .filter(|t| parents.iter().any(|d| t.starts_with(d)))
        .cloned()
        .collect();
    if near.is_empty() {
        return paths;
    }
    let busy: BTreeSet<String> = paths
        .iter()
        .filter(|p| under(p, &near))
        .flat_map(|p| unit_keys(p))
        .collect();
    paths
        .into_iter()
        .filter(|p| !unit_keys(p).iter().any(|k| busy.contains(k)))
        .collect()
}

/// Python `cargo_sweep_candidates` (artifact düzeyi; profil başına tek aday). Bir süreç birimin çıktısını kullanıyorsa yalnız o birim kalır.
pub fn cargo_sweep_candidates(ctx: &Ctx, roots: &[PathBuf], idle_days: f64, now: f64) -> Vec<Item> {
    let (cutoff, uid) = (now - idle_days * DAY, ctx.uid);
    let mut out = Vec::new();
    let refs = ctx.held_paths(); // binlerce dosya için süreçler bir kez taranır
    for t in find_targets(roots, &ctx.home) {
        if is_protected(&t, &ctx.home) {
            continue;
        }
        for prof in profile_dirs(&t) {
            let fp = prof.join(".fingerprint");
            let Ok(rd) = std::fs::read_dir(&fp) else {
                continue;
            };
            let mut stale: Vec<String> = Vec::new();
            for e in rd.flatten() {
                let p = e.path();
                if !is_real_dir(&p) {
                    continue;
                }
                match std::fs::symlink_metadata(&p) {
                    Ok(m) if m.uid() == uid => {}
                    _ => continue,
                }
                if unit_age(&p) <= cutoff {
                    stale.push(e.file_name().to_string_lossy().into_owned());
                }
            }
            if stale.is_empty() {
                continue;
            }
            stale.sort();
            let want: BTreeSet<String> = stale.iter().map(|u| norm(u)).collect();
            let mut paths: Vec<PathBuf> = stale.iter().map(|u| fp.join(u)).collect();
            for sub in ["deps", "build", "examples"] {
                let Ok(rd) = std::fs::read_dir(prof.join(sub)) else {
                    continue;
                };
                let mut es: Vec<_> = rd.flatten().collect();
                es.sort_by_key(|e| e.file_name());
                for e in es {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let base = name.split('.').next().unwrap_or("").to_string();
                    let cand = match base.strip_prefix("lib") {
                        Some(rest) if want.contains(&norm(rest)) => rest.to_string(),
                        _ => base,
                    };
                    let link = std::fs::symlink_metadata(e.path())
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false);
                    if want.contains(&norm(&cand)) && !link {
                        paths.push(e.path());
                    }
                }
            }
            let paths = drop_held(paths, refs.as_ref());
            if paths.is_empty() {
                continue;
            }
            let units = paths.iter().filter(|p| p.parent() == Some(&*fp)).count();
            let bytes = paths.iter().map(|p| path_bytes(p, uid)).sum();
            out.push(Item {
                kind: "cargo_sweep",
                path: prof,
                units: Some(units as i64),
                bytes,
                eligible: true,
                paths,
                ..Default::default()
            });
        }
    }
    out
}

fn list_sorted(d: &Path) -> R<Vec<PathBuf>> {
    let rd = std::fs::read_dir(d).map_err(|_| Unsupported)?;
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    sort_paths(&mut v);
    Ok(v)
}

/// Kökün kendisi güvenli mi (`lstat` hata = boş; sembolik bağ ya da başka uid = boş).
fn scratch_root_ok(root: &Path, uid: u32) -> bool {
    match std::fs::symlink_metadata(root) {
        Ok(m) => !m.file_type().is_symlink() && m.uid() == uid,
        Err(_) => false,
    }
}

/// Aday kararı (Python `_verdict` + öğe sözlüğü). `block`: çağıranın kendi engel nedeni (boş = yok).
fn judge(ctx: &Ctx, kind: &'static str, d: &Path, idle_days: f64, now: f64, block: &str) -> Item {
    let cutoff = now - idle_days * DAY;
    let (size, newest, ours) = ctx.tree_info(d, Some(cutoff));
    let why = if !ours {
        "başkasının dosyası var".into()
    } else if newest > cutoff {
        format!("son {} günde değişmiş", fmt_g(idle_days))
    } else if is_protected(d, &ctx.home) {
        "korunan yol".into()
    } else if !block.is_empty() {
        block.to_string()
    } else if ctx.held(d) {
        HELD_WHY.into()
    } else {
        String::new()
    };
    Item {
        kind,
        path: d.to_path_buf(),
        bytes: size,
        idle_days: Some(round1((now - newest) / DAY)),
        eligible: why.is_empty(),
        why,
        ..Default::default()
    }
}

/// Python `scratch_candidates`: `<tmp>/claude-<uid>/<proje>/<oturum>`.
pub fn scratch_candidates(ctx: &Ctx, idle_days: f64, now: f64) -> R<Vec<Item>> {
    let live = (ctx.live)();
    let root = ctx.scratch_root();
    let mut out = Vec::new();
    if !scratch_root_ok(&root, ctx.uid) {
        return Ok(out);
    }
    for pdir in list_sorted(&root)? {
        if !is_real_dir(&pdir) {
            continue;
        }
        for sdir in list_sorted(&pdir)? {
            if !is_real_dir(&sdir) {
                continue;
            }
            let block = session_block(&file_name(&sdir), live.as_ref());
            out.push(judge(ctx, "scratch", &sdir, idle_days, now, block));
        }
    }
    Ok(out)
}

fn walk_tagged(sp: &Path) -> Vec<PathBuf> {
    let mut tagged = Vec::new();
    let mut stack = vec![(sp.to_path_buf(), 0usize)];
    while let Some((dp, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dp) else {
            continue;
        };
        let mut subs = Vec::new();
        let mut has_tag = false;
        for e in rd.flatten() {
            let p = e.path();
            let Ok(lm) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            let link = lm.file_type().is_symlink();
            let is_dir = if link {
                std::fs::metadata(&p).map(|m| m.is_dir()).unwrap_or(false)
            } else {
                lm.is_dir()
            };
            if is_dir {
                subs.push((p, link));
            } else if e.file_name() == "CACHEDIR.TAG" {
                has_tag = true;
            }
        }
        if has_tag && dp != sp {
            tagged.push(dp);
            continue;
        }
        if depth >= 3 {
            continue;
        }
        for (p, link) in subs {
            if !link {
                stack.push((p, depth + 1));
            }
        }
    }
    sort_paths(&mut tagged);
    tagged
}

/// Python `scratch_cargo_candidates`: `<tmp>/claude-<uid>/<proje>/<oturum>/scratchpad/**` içinde CACHEDIR.TAG'li dizinler.
pub fn scratch_cargo_candidates(ctx: &Ctx, idle_days: f64, now: f64) -> R<Vec<Item>> {
    let root = ctx.scratch_root();
    let mut out = Vec::new();
    if !scratch_root_ok(&root, ctx.uid) {
        return Ok(out);
    }
    for pdir in list_sorted(&root)? {
        if !is_real_dir(&pdir) {
            continue;
        }
        for sess in list_sorted(&pdir)? {
            let sp = sess.join("scratchpad");
            if !is_real_dir(&sp) {
                continue;
            }
            for d in walk_tagged(&sp) {
                out.push(judge(ctx, "scratch_cargo", &d, idle_days, now, ""));
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- silme

fn io_name(e: &std::io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(2) => "FileNotFoundError",
        Some(13) | Some(1) => "PermissionError",
        Some(17) => "FileExistsError",
        Some(20) => "NotADirectoryError",
        Some(21) => "IsADirectoryError",
        _ => "OSError",
    }
}

fn io_why(e: &std::io::Error) -> String {
    let full = e.to_string();
    let msg = match full.rfind(" (os error") {
        Some(i) => full[..i].to_string(),
        None => full,
    };
    format!("{}: {msg}", io_name(e)).chars().take(120).collect()
}

/// Python `_remove` (dizin; Python `shutil.rmtree` dosyada hata verir) + [`Guard`].
fn remove_dir(g: &Guard, kind: Kind, p: &Path) -> Result<(), String> {
    g.check(kind, p).map_err(|s| s.to_string())?;
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p).map_err(|e| io_why(&e)),
        Ok(_) => Err("NotADirectoryError: Not a directory".into()),
        Err(e) => Err(io_why(&e)),
    }
}

/// Python `_remove_file` + [`Guard`].
fn remove_file(g: &Guard, kind: Kind, p: &Path) -> Result<(), String> {
    g.check(kind, p).map_err(|s| s.to_string())?;
    std::fs::remove_file(p).map_err(|e| io_why(&e))
}

// ---------------------------------------------------------------- docker

/// Python `_parse_size` (docker "Total reclaimed space" değeri).
pub fn parse_size(s: &str) -> i64 {
    let unit_mul = |u: &str| -> f64 {
        match u {
            "B" => 1.0,
            "KB" => 1e3,
            "MB" => 1e6,
            "GB" => 1e9,
            "TB" => 1e12,
            "KIB" => 1024.0,
            "MIB" => 1024.0 * 1024.0,
            "GIB" => 1024.0 * 1024.0 * 1024.0,
            _ => 1.0,
        }
    };
    let s = s.replace(',', ".");
    let parts: Vec<&str> = s.split_whitespace().collect();
    let Some(first) = parts.first() else { return 0 };
    let (num, unit) = if parts.len() == 1 {
        let t = first.trim_end_matches(['B', 'K', 'M', 'G', 'T', 'i', 'I', 'b']);
        let t = if t.is_empty() { "0" } else { t };
        let u: String = first
            .chars()
            .filter(|c| c.is_alphabetic())
            .collect::<String>()
            .to_uppercase();
        (
            t.parse::<f64>(),
            if u.is_empty() { "B".to_string() } else { u },
        )
    } else {
        (first.parse::<f64>(), parts[1].to_uppercase())
    };
    match num {
        Ok(n) if (n * unit_mul(&unit)).is_finite() => (n * unit_mul(&unit)) as i64,
        _ => 0,
    }
}

/// Python `docker_prune`.
pub fn docker_prune(sys: &dyn Sys, apply: bool, until: &str) -> Item {
    let mk = |ran: bool, why: &str, bytes: i64| Item {
        kind: "docker",
        why: why.into(),
        bytes,
        docker_ran: Some(ran),
        ..Default::default()
    };
    if !sys.which("docker") {
        return mk(false, "docker yok", 0);
    }
    if !apply {
        return mk(false, "kuru çalıştırma", 0);
    }
    let argv: Vec<String> = [
        "docker",
        "builder",
        "prune",
        "-f",
        "--filter",
        &format!("until={until}"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let r = match sys.run(&argv, 300) {
        Ok(r) => r,
        Err(cls) => return mk(false, &cls, 0),
    };
    let mut freed = 0;
    for line in r.stdout.lines() {
        if line.to_lowercase().starts_with("total reclaimed space:") {
            freed = parse_size(line.split_once(':').map(|x| x.1).unwrap_or("").trim());
        }
    }
    let why: String = if r.rc == 0 {
        String::new()
    } else {
        r.stderr.trim().chars().take(120).collect()
    };
    mk(r.rc == 0, &why, freed)
}

/// Python `fmt_bytes`.
pub fn fmt_bytes(n: i64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut x = n as f64 / 1024.0;
    for u in ["KB", "MB", "GB", "TB"] {
        if x < 1024.0 || u == "TB" {
            return format!("{x:.1} {u}");
        }
        x /= 1024.0;
    }
    format!("{x}")
}

// ---------------------------------------------------------------- yapılandırma

/// Python `_idle_days`: boşta gün eşiği. Yok/boş = varsayılan; sonlu ve > 0 olmayan ya da sayı olmayan değer `None` (o tür taranmaz,
/// silinmez) + not: negatif ya da NaN eşikte her dosya "eski" görünür.
fn idle_days_of(cfg: &Json, key: &str, default: f64, notes: &mut Vec<String>) -> Option<f64> {
    let v = match cfg.get(key) {
        None | Some(Json::Null) => return Some(default),
        Some(Json::Str(s)) if s.is_empty() => return Some(default),
        Some(v) => v,
    };
    let days = match v {
        Json::Int(i) => Some(*i as f64),
        Json::Float(f) => Some(*f),
        Json::BigInt(t) => pycompat::parse_float(t),
        Json::Str(s) => pycompat::parse_float(s),
        _ => None,
    };
    if let Some(d) = days.filter(|d| d.is_finite() && *d > 0.0) {
        return Some(d);
    }
    let shown = pycompat::str_of(v);
    notes.push(format!(
        "{key} geçersiz ({}): bu eşiği kullanan türler silinmedi",
        pycompat::repr_str(pycompat::prefix_chars(&shown, 40))
    ));
    None
}

// ---------------------------------------------------------------- glob

fn match_seg(pat: &[char], name: &[char]) -> bool {
    match pat.first() {
        None => name.is_empty(),
        Some('*') => (0..=name.len()).any(|i| match_seg(&pat[1..], &name[i..])),
        Some('?') => !name.is_empty() && match_seg(&pat[1..], &name[1..]),
        Some('[') => {
            let Some(end) = pat.iter().skip(2).position(|c| *c == ']').map(|i| i + 2) else {
                return !name.is_empty() && name[0] == '[' && match_seg(&pat[1..], &name[1..]);
            };
            let Some(&c) = name.first() else { return false };
            let (neg, set) = match pat[1] {
                '!' => (true, &pat[2..end]),
                _ => (false, &pat[1..end]),
            };
            let mut hit = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == '-' {
                    hit |= set[i] <= c && c <= set[i + 2];
                    i += 3;
                } else {
                    hit |= set[i] == c;
                    i += 1;
                }
            }
            hit != neg && match_seg(&pat[end + 1..], &name[1..])
        }
        Some(p) => name.first() == Some(p) && match_seg(&pat[1..], &name[1..]),
    }
}

/// Python `glob.glob` (yalnız `*`, `?`, `[...]`; `**` yok; gizli ad yalnız `.` ile başlayan kalıpla eşleşir); sonuç sıralı.
pub fn glob(pattern: &str) -> Vec<PathBuf> {
    let abs = pattern.starts_with('/');
    let segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let mut cur: Vec<PathBuf> = vec![if abs {
        PathBuf::from("/")
    } else {
        PathBuf::from(".")
    }];
    let relative = !abs;
    for (i, seg) in segs.iter().enumerate() {
        let last = i + 1 == segs.len();
        let mut next = Vec::new();
        let magic = seg.contains(['*', '?', '[']);
        for base in &cur {
            if !magic {
                let p = if relative && base == Path::new(".") {
                    PathBuf::from(seg)
                } else {
                    base.join(seg)
                };
                let ok = if last {
                    std::fs::symlink_metadata(&p).is_ok()
                } else {
                    p.is_dir()
                };
                if ok {
                    next.push(p);
                }
                continue;
            }
            let Ok(rd) = std::fs::read_dir(base) else {
                continue;
            };
            let pc: Vec<char> = seg.chars().collect();
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with('.') && !seg.starts_with('.') {
                    continue;
                }
                let nc: Vec<char> = n.chars().collect();
                if !match_seg(&pc, &nc) {
                    continue;
                }
                let p = if relative && base == Path::new(".") {
                    PathBuf::from(&n)
                } else {
                    base.join(&n)
                };
                if last || p.is_dir() {
                    next.push(p);
                }
            }
        }
        cur = next;
    }
    sort_paths(&mut cur);
    cur
}

fn roots_of(ctx: &Ctx, cfg: &Json) -> R<Vec<PathBuf>> {
    let list: Vec<&Json> = match cfg.get("cargo_roots") {
        None | Some(Json::Null) => vec![],
        Some(v) if !v.truthy() => vec![],
        Some(Json::Array(a)) => a.iter().collect(),
        _ => return Err(Unsupported),
    };
    let mut out = Vec::new();
    for r in list {
        let Json::Str(s) = r else {
            return Err(Unsupported);
        };
        let p = ctx.expanduser(s);
        let ps = p.to_string_lossy().into_owned();
        if ps.contains(['*', '?', '[']) {
            out.extend(glob(&ps));
        } else {
            out.push(p);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- çalıştırıcı

/// Python `run` sonuç sözlüğü.
#[derive(Clone, Debug)]
pub struct RunResult {
    pub applied: bool,
    pub disk_pct: i64,
    pub candidates: i64,
    pub candidate_bytes: i64,
    pub removed: i64,
    pub freed_bytes: i64,
    pub notes: Vec<String>,
    pub at: f64,
    pub items: Vec<Item>,
}

impl RunResult {
    pub fn mode(&self) -> &'static str {
        if self.applied {
            "on"
        } else {
            "dry"
        }
    }
    fn head(&self) -> Map {
        let mut m = Map::new();
        m.insert("ok".into(), Json::Bool(true));
        m.insert("applied".into(), Json::Bool(self.applied));
        m.insert("mode".into(), Json::Str(self.mode().into()));
        m.insert("disk_pct".into(), Json::Int(self.disk_pct));
        m.insert("candidates".into(), Json::Int(self.candidates));
        m.insert("candidate_bytes".into(), Json::Int(self.candidate_bytes));
        m.insert("removed".into(), Json::Int(self.removed));
        m.insert("freed_bytes".into(), Json::Int(self.freed_bytes));
        m.insert(
            "notes".into(),
            Json::Array(self.notes.iter().map(|n| Json::Str(n.clone())).collect()),
        );
        m.insert("at".into(), Json::Float(self.at));
        m
    }
    /// Python `run` dönüş sözlüğü.
    pub fn to_json(&self) -> Json {
        Json::Object(self.head())
    }
    /// Python günlük satırı (`disk_cleanup.jsonl`).
    pub fn log_json(&self) -> Json {
        let mut m = self.head();
        let items: Vec<Json> = self
            .items
            .iter()
            .filter(|i| i.eligible || i.dry_only || i.kind == "docker")
            .map(Item::log_json)
            .collect();
        m.insert("items".into(), Json::Array(items));
        Json::Object(m)
    }
}

/// Python `run(cfg, apply, now, tmp_root=, compilers=)`. `apply` yanlışsa ya da `cfg.mode` açıkça "on" değilse hiçbir şey silinmez; tür
/// anahtarı (cargo, cargo_sweep, scratch, docker) "dry" ise o tür yalnız ölçülür, tanınmayan değer "off" sayılır.
pub fn run(ctx: &Ctx, cfg: &Json, apply: bool, now: f64) -> R<RunResult> {
    let mut items: Vec<Item> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut sw = |key: &str, default: &'static str| match cfg.get(key) {
        None => default,
        Some(v) => {
            let s = switch(v);
            if s.is_empty() {
                notes.push(format!(
                    "{key} değeri tanınmadı ({}): silinmedi",
                    pycompat::repr(v)
                ));
            }
            s
        }
    };
    // Python sözlük sırası: tanınmayan değer notları bu sırayla
    let mode = sw("mode", "on");
    let cargo = sw("cargo", "on");
    let sweep = sw("cargo_sweep", "dry");
    let scratch = sw("scratch", "on");
    let docker = sw("docker", "off");
    let active = |s: &str| s == "on" || s == "dry";
    let do_ = apply && mode == "on";
    let roots = roots_of(ctx, cfg)?;
    let guard = Guard {
        home: ctx.home.clone(),
        tmp_root: ctx.tmp_root.clone(),
        scratch_root: ctx.scratch_root(),
        cargo_roots: roots.clone(),
    };
    let cargo_days = if active(cargo) || active(sweep) {
        idle_days_of(cfg, "cargo_idle_days", 14.0, &mut notes)
    } else {
        None
    };
    if let Some(idle) = cargo_days.filter(|_| active(cargo)) {
        if ctx.compilers_running() {
            notes.push("cargo/rustc çalışıyor: cargo target atlandı".into());
        } else {
            items.extend(dry(cargo, cargo_candidates(ctx, &roots, idle, now)));
        }
    }
    if let Some(idle) = cargo_days.filter(|_| active(sweep)) {
        if !ctx.compilers_running() {
            for mut it in dry(sweep, cargo_sweep_candidates(ctx, &roots, idle, now)) {
                it.eligible_dry = it.dry_only;
                items.push(it);
            }
        }
    }
    let scargo_days = if active(sweep) {
        idle_days_of(cfg, "scratch_cargo_idle_days", 1.0, &mut notes)
    } else {
        None
    };
    if let Some(days) = scargo_days {
        if !ctx.compilers_running() {
            items.extend(dry(sweep, scratch_cargo_candidates(ctx, days, now)?));
        }
    }
    let scratch_days = if active(scratch) {
        idle_days_of(cfg, "scratch_idle_days", 3.0, &mut notes)
    } else {
        None
    };
    if let Some(days) = scratch_days {
        items.extend(dry(scratch, scratch_candidates(ctx, days, now)?));
    }
    let (mut freed, mut removed) = (0i64, 0i64);
    for it in items.iter_mut() {
        it.removed = false;
        if it.dry_only {
            continue;
        }
        if it.eligible && do_ {
            let why = ctx.late_block(it);
            if !why.is_empty() {
                notes.push(format!("{} silinmedi: {why}", it.kind));
                it.eligible = false;
                it.why = why;
                continue;
            }
        }
        if it.eligible && do_ && it.kind == "cargo_sweep" {
            let mut n_ok = 0;
            for p in &it.paths {
                let r = if std::fs::symlink_metadata(p)
                    .map(|m| m.is_dir())
                    .unwrap_or(false)
                {
                    remove_dir(&guard, Kind::CargoSweep, p)
                } else {
                    remove_file(&guard, Kind::CargoSweep, p)
                };
                n_ok += i32::from(r.is_ok());
            }
            it.removed = n_ok > 0;
            if n_ok > 0 {
                freed += it.bytes;
                removed += 1;
            }
            continue;
        }
        if it.eligible && do_ {
            let kind = match it.kind {
                "cargo" => Kind::Cargo,
                "scratch_cargo" => Kind::ScratchCargo,
                _ => Kind::Scratch,
            };
            match remove_dir(&guard, kind, &it.path) {
                Ok(()) => {
                    it.removed = true;
                    freed += it.bytes;
                    removed += 1;
                }
                Err(why) => it.why = why,
            }
        }
    }
    if active(docker) {
        let d = docker_prune(ctx.sys, do_ && docker == "on", "72h");
        freed += d.bytes;
        items.push(d);
    }
    let mut seen = BTreeSet::new();
    notes.retain(|n| seen.insert(n.clone()));
    let elig: Vec<&Item> = items.iter().filter(|i| i.eligible).collect();
    let (candidates, candidate_bytes) = (elig.len() as i64, elig.iter().map(|i| i.bytes).sum());
    let disk_pct = (ctx.disk_pct)().ok_or(Unsupported)?;
    let res = RunResult {
        applied: do_,
        disk_pct,
        candidates,
        candidate_bytes,
        removed,
        freed_bytes: freed,
        notes,
        at: now,
        items,
    };
    write_log(ctx, &res);
    Ok(res)
}

/// Python `_dry`: tür anahtarı "dry" ise adaylar yalnız ölçülür (günlüğe ve toplama girer, silinmez).
fn dry(switch: &str, mut items: Vec<Item>) -> Vec<Item> {
    if switch == "dry" {
        for it in &mut items {
            it.dry_only = true;
        }
    }
    items
}

fn write_log(ctx: &Ctx, res: &RunResult) {
    let Some(path) = &ctx.log else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{}", res.log_json().to_compact());
    }
}

/// Python `periodic.run_disk_clean`: `{ok, msg, applied}`; `state[<_name|disk_clean>].detail` YERİNDE yazılır.
pub fn run_disk_clean(ctx: &Ctx, cfg: &Json, apply: bool, now: f64, state: &mut Json) -> R<Json> {
    // `enabled` tanınmazsa zamanlayıcı işi açık sayar; silen iş bu durumda kuru koşar
    let unknown = cfg.get("enabled").filter(|v| switch(v).is_empty());
    let mut r = run(ctx, cfg, apply && unknown.is_none(), now)?;
    if let Some(v) = unknown {
        r.notes.push(format!(
            "enabled değeri tanınmadı ({}): silinmedi",
            pycompat::repr(v)
        ));
    }
    let name = match cfg.get("_name") {
        None => "disk_clean".to_string(),
        Some(Json::Str(s)) => s.clone(),
        Some(_) => return Err(Unsupported),
    };
    let Json::Object(sm) = state else {
        return Err(Unsupported);
    };
    let slot = sm.entry(name).or_insert_with(Json::object);
    let Json::Object(slot) = slot else {
        return Err(Unsupported);
    };
    let mut d = Map::new();
    for k in [
        "mode",
        "disk_pct",
        "candidates",
        "candidate_bytes",
        "removed",
        "freed_bytes",
        "notes",
    ] {
        if let Some(v) = r.head().shift_remove(k) {
            d.insert(k.into(), v);
        }
    }
    slot.insert("detail".into(), Json::Object(d));
    let mut msg = format!("disk %{}, ", r.disk_pct);
    if r.applied {
        msg += &format!(
            "{} silindi, {} boşaldı",
            r.removed,
            fmt_bytes(r.freed_bytes)
        );
    } else {
        msg += &format!(
            "kuru: {} aday, {}",
            r.candidates,
            fmt_bytes(r.candidate_bytes)
        );
    }
    if !r.notes.is_empty() {
        msg += &format!(" | {}", r.notes.join("; "));
    }
    let mut o = Map::new();
    o.insert("ok".into(), Json::Bool(true));
    o.insert("msg".into(), Json::Str(msg));
    o.insert("applied".into(), Json::Bool(r.applied));
    Ok(Json::Object(o))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn g(td: &Path) -> Guard {
        Guard {
            home: td.join("home"),
            tmp_root: td.join("tmp"),
            scratch_root: td.join("tmp/claude-1"),
            cargo_roots: vec![td.join("home/proj"), td.join("home/.cargo-target-x")],
        }
    }

    #[test]
    fn guard_refuses_unsafe_paths() {
        let td = tempfile::tempdir().unwrap();
        let d = td.path();
        for p in [
            "home/proj/a/target",
            "home/.cargo-target-x/rel",
            "tmp/claude-1/p/s",
        ] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let gd = g(d);
        assert!(gd.check(Kind::Cargo, &d.join("home/proj/a/target")).is_ok());
        assert!(
            gd.check(Kind::Cargo, &d.join("home/.cargo-target-x"))
                .is_ok(),
            "cargo-target kökü kendisi silinebilir"
        );
        assert!(gd.check(Kind::Scratch, &d.join("tmp/claude-1/p/s")).is_ok());
        // kök, ev, tmp, üstleri
        assert!(
            gd.check(Kind::Cargo, &d.join("home/proj")).is_err(),
            "kökün kendisi"
        );
        assert!(gd.check(Kind::Cargo, &d.join("home")).is_err());
        assert!(gd.check(Kind::Scratch, &d.join("tmp")).is_err());
        assert!(gd.check(Kind::Scratch, &d.join("tmp/claude-1")).is_err());
        assert!(gd.check(Kind::Cargo, d).is_err(), "üst");
        assert!(gd.check(Kind::Cargo, Path::new("/")).is_err());
        // `..` ve göreli
        assert!(gd
            .check(Kind::Cargo, &d.join("home/proj/../../tmp"))
            .is_err());
        assert!(gd
            .check(Kind::Cargo, &d.join("home/proj/./a/target"))
            .is_err());
        assert!(gd.check(Kind::Cargo, Path::new("home/proj/a")).is_err());
        // kök dışı
        assert!(gd.check(Kind::Cargo, &d.join("tmp/claude-1/p/s")).is_err());
        assert!(gd
            .check(Kind::Scratch, &d.join("home/proj/a/target"))
            .is_err());
        // sembolik bağ
        symlink(d.join("tmp"), d.join("home/proj/lnk")).unwrap();
        assert_eq!(
            gd.check(Kind::Cargo, &d.join("home/proj/lnk")),
            Err("sembolik bağ")
        );
    }

    #[test]
    fn guard_protected_names() {
        let td = tempfile::tempdir().unwrap();
        let d = td.path();
        let gd = g(d);
        for p in [
            "home/proj/ulaksec/target",
            "home/proj/x/huggingface/y",
            "home/.cache/huggingface/hub",
            "home/.cache/foo",
        ] {
            std::fs::create_dir_all(d.join(p)).unwrap();
            assert_eq!(gd.check(Kind::Cargo, &d.join(p)), Err("korunan yol"), "{p}");
        }
    }

    #[test]
    fn guard_protects_through_symlinked_parent() {
        let td = tempfile::tempdir().unwrap();
        let d = td.path();
        std::fs::create_dir_all(d.join("home/work/ulaksec/x/target")).unwrap();
        std::fs::create_dir_all(d.join("home/proj")).unwrap();
        symlink(d.join("home/work/ulaksec"), d.join("home/proj/kisa")).unwrap();
        assert_eq!(
            g(d).check(Kind::Cargo, &d.join("home/proj/kisa/x/target")),
            Err("korunan yol")
        );
    }

    #[test]
    fn maps_line_paths() {
        let p = |s: &'static str| maps_path(s.as_bytes()).map(|b| std::str::from_utf8(b).unwrap());
        assert_eq!(
            p("7f01-7f02 r-xp 00000000 08:01 42                 /a b/c.so"),
            Some("/a b/c.so")
        );
        assert_eq!(p("7f00-7f01 rw-p 00000000 00:00 0 "), None);
        assert_eq!(p("7f00-7f01 rw-p 00000000 00:00 0      [heap]"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn session_block_rules() {
        let sid = "0a1b2c3d-1111-2222-3333-444455556666";
        let live = |v: &[&str]| {
            v.iter()
                .map(|s| s.to_string())
                .collect::<BTreeSet<String>>()
        };
        assert!(!session_block(sid, None).is_empty(), "belirsiz = silme");
        assert_eq!(session_block("s", Some(&live(&[]))), "");
        assert!(!session_block(&sid.to_uppercase(), Some(&live(&[sid]))).is_empty());
        assert_eq!(session_block(sid, Some(&live(&["baska"]))), "");
        assert!(!session_block("320543550427", Some(&live(&["baska"]))).is_empty());
    }

    #[test]
    fn drop_held_keeps_whole_unit() {
        let td = tempfile::tempdir().unwrap();
        let d = td.path().canonicalize().unwrap();
        let v = |xs: &[&str]| xs.iter().map(|x| d.join(x)).collect::<Vec<PathBuf>>();
        let paths = v(&[".fingerprint/a-b-1", "deps/liba_b-1.rlib", "deps/c-2"]);
        let refs = Refs::from([d.join("deps/liba_b-1.rlib"), PathBuf::from("/baska")]);
        assert_eq!(drop_held(paths.clone(), Some(&refs)), v(&["deps/c-2"]));
        assert_eq!(drop_held(paths.clone(), Some(&Refs::new())), paths);
        assert!(drop_held(paths, None).is_empty(), "belirsiz = silme");
    }

    #[test]
    fn glob_basics() {
        let td = tempfile::tempdir().unwrap();
        let d = td.path();
        for p in [
            ".cargo-target-a",
            ".cargo-target-b/x",
            "vis/.hid",
            "vis/a1",
            "vis/b2",
        ] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let r = glob(&format!("{}/.cargo-target*", d.display()));
        assert_eq!(
            r,
            vec![d.join(".cargo-target-a"), d.join(".cargo-target-b")]
        );
        assert_eq!(
            glob(&format!("{}/vis/*", d.display())),
            vec![d.join("vis/a1"), d.join("vis/b2")],
            "gizli ad * ile eşleşmez"
        );
        assert_eq!(glob(&format!("{}/vis/[ab]?", d.display())).len(), 2);
        assert_eq!(
            glob(&format!("{}/vis/[!a]?", d.display())),
            vec![d.join("vis/b2")]
        );
        assert!(glob(&format!("{}/yok*", d.display())).is_empty());
    }

    #[test]
    fn size_and_bytes_formats() {
        assert_eq!(parse_size("14.8GB"), 14_800_000_000);
        assert_eq!(parse_size("1.5 GiB"), 1_610_612_736);
        assert_eq!(parse_size("0B"), 0);
        assert_eq!(parse_size("1,5MB"), 1_500_000);
        assert_eq!(parse_size("bozuk"), 0);
        assert_eq!(parse_size(""), 0);
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(1023), "1023 B");
        assert_eq!(fmt_bytes(1536), "1.5 KB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024 * 1024), "5.0 GB");
    }
}
