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
//! Python'un istisna fırlatacağı ya da Rust'ın bilmediği kenarlar [`Unsupported`] verir (çağıran işi Python'a bırakır).
//! Bu modül hiçbir işe/READY listesine bağlı DEĞİL (copsd bağı sonra).
use crate::memory_prv::realpath;
use crate::schedule::Unsupported;
use cops_state::json::{py_float_repr, Json, Map};
use std::collections::BTreeSet;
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
/// Korunan ad bileşenleri (CLAUDE.md "Güvenlik": `ulaksec` + `~/.cache/huggingface`). Python'da AÇIK liste yoktu, bu ek korumadır.
const PROTECTED_NAMES: [&str; 2] = ["ulaksec", "huggingface"];
const DAY: f64 = 86400.0;

type R<T> = Result<T, Unsupported>;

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

/// Python `disk_pct("/")`: `int(round(used*100/total))` (yarım çift yuvarlama).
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

/// Python `_held_by_process`: kendi uid'imizin bir süreci cwd'si ya da açık dosyasıyla `path` altında mı; `proc` okunamazsa güvenli taraf.
pub fn held_by_process(path: &Path, proc: &Path, uid: u32) -> bool {
    let real = realpath(path);
    let pre = format!("{}/", real.to_string_lossy());
    let Ok(rd) = std::fs::read_dir(proc) else {
        return true;
    };
    for e in rd.flatten() {
        let n = e.file_name();
        let Some(s) = n.to_str() else { continue };
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let pdir = e.path();
        match std::fs::metadata(&pdir) {
            Ok(m) if m.uid() == uid => {}
            _ => continue,
        }
        let mut links = vec![pdir.join("cwd")];
        if let Ok(fds) = std::fs::read_dir(pdir.join("fd")) {
            links.extend(fds.flatten().map(|f| f.path()));
        }
        for l in links {
            let Ok(t) = std::fs::read_link(&l) else {
                continue;
            };
            let t = t.to_string_lossy().into_owned();
            if format!("{t}/").starts_with(&pre) || t == pre.trim_end_matches('/') {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------- ağaç ölçümü

fn mtime_of(m: &std::fs::Metadata) -> f64 {
    m.mtime() as f64 + m.mtime_nsec() as f64 / 1e9
}

/// Python `tree_info`: `(toplam bayt, en yeni dosya mtime, sahip_hepsi_bizim)`. `newer_than` aşılınca erken çıkar. Sembolik bağ izlenmez;
/// dizin mtime'ı yaş ölçüsü DEĞİL. Hiç dosya yoksa kökün kendi mtime'ı.
pub fn tree_info(path: &Path, newer_than: Option<f64>, uid: u32) -> (i64, f64, bool) {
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
            newest = newest.max(mtime_of(&st));
            if let Some(nt) = newer_than {
                if newest > nt {
                    return (total, newest, ours);
                }
            }
        }
    }
    if newest == 0.0 {
        if let Ok(m) = std::fs::symlink_metadata(path) {
            newest = mtime_of(&m);
        }
    }
    (total, newest, ours)
}

fn path_bytes(p: &Path, uid: u32) -> i64 {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => tree_info(p, None, uid).0,
        Ok(m) => m.size() as i64,
        Err(_) => 0,
    }
}

// ---------------------------------------------------------------- korunma

fn is_protected(p: &Path, home: &Path) -> bool {
    p.starts_with(home.join(".cache"))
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
                if !SKIP_DIRS.contains(&n.as_str()) && !link && !is_protected(&p, home) {
                    stack.push((p, depth + 1));
                }
            }
        }
    }
    sort_paths(&mut found);
    found
}

/// Python `cargo_candidates`.
pub fn cargo_candidates(
    roots: &[PathBuf],
    idle_days: f64,
    now: f64,
    home: &Path,
    uid: u32,
) -> Vec<Item> {
    let cutoff = now - idle_days * DAY;
    find_targets(roots, home)
        .into_iter()
        .map(|d| {
            let (size, newest, ours) = tree_info(&d, Some(cutoff), uid);
            let elig = newest <= cutoff && ours;
            let why = if elig {
                String::new()
            } else if !ours {
                "başkasının dosyası var".into()
            } else {
                format!("son {} günde değişmiş", fmt_g(idle_days))
            };
            Item {
                kind: "cargo",
                path: d,
                bytes: size,
                idle_days: Some(round1((now - newest) / DAY)),
                eligible: elig,
                why,
                ..Default::default()
            }
        })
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

/// Python `cargo_sweep_candidates` (artifact düzeyi; profil başına tek aday).
pub fn cargo_sweep_candidates(
    roots: &[PathBuf],
    idle_days: f64,
    now: f64,
    home: &Path,
    uid: u32,
) -> Vec<Item> {
    let cutoff = now - idle_days * DAY;
    let mut out = Vec::new();
    for t in find_targets(roots, home) {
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
            let bytes = paths.iter().map(|p| path_bytes(p, uid)).sum();
            out.push(Item {
                kind: "cargo_sweep",
                path: prof,
                units: Some(stale.len() as i64),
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

fn judge(
    ctx: &Ctx,
    kind: &'static str,
    d: &Path,
    cutoff: f64,
    idle_days: f64,
    now: f64,
    with_held: bool,
) -> Item {
    let (size, newest, ours) = tree_info(d, Some(cutoff), ctx.uid);
    let (mut elig, mut why) = (newest <= cutoff && ours, String::new());
    if !ours {
        why = "başkasının dosyası var".into();
    } else if newest > cutoff {
        why = format!("son {} günde değişmiş", fmt_g(idle_days));
    } else if with_held && ctx.held(d) {
        elig = false;
        why = "bir süreç içinde çalışıyor".into();
    }
    Item {
        kind,
        path: d.to_path_buf(),
        bytes: size,
        idle_days: Some(round1((now - newest) / DAY)),
        eligible: elig,
        why,
        ..Default::default()
    }
}

/// Python `scratch_candidates`: `<tmp>/claude-<uid>/<proje>/<oturum>`.
pub fn scratch_candidates(ctx: &Ctx, idle_days: f64, now: f64) -> R<Vec<Item>> {
    let root = ctx.scratch_root();
    let cutoff = now - idle_days * DAY;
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
            out.push(judge(ctx, "scratch", &sdir, cutoff, idle_days, now, true));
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
    let cutoff = now - idle_days * DAY;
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
                out.push(judge(
                    ctx,
                    "scratch_cargo",
                    &d,
                    cutoff,
                    idle_days,
                    now,
                    true,
                ));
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

fn py_str(v: &Json) -> R<String> {
    Ok(match v {
        Json::Null => "None".into(),
        Json::Bool(b) => if *b { "True" } else { "False" }.into(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => py_float_repr(*f),
        Json::Str(s) => s.clone(),
        _ => return Err(Unsupported),
    })
}

/// `str(cfg.get(key, default)).lower()`.
fn cfg_lower(cfg: &Json, key: &str, default: &str) -> R<String> {
    match cfg.get(key) {
        None => Ok(default.to_string()),
        Some(v) => Ok(py_str(v)?.to_lowercase()),
    }
}

/// `float(cfg.get(key) or default)`.
fn num_or(cfg: &Json, key: &str, default: f64) -> R<f64> {
    match cfg.get(key) {
        Some(v) if v.truthy() => match v {
            Json::Int(i) => Ok(*i as f64),
            Json::Float(f) => Ok(*f),
            Json::Bool(b) => Ok(f64::from(u8::from(*b))),
            Json::Str(s) => s.trim().parse::<f64>().map_err(|_| Unsupported),
            _ => Err(Unsupported),
        },
        _ => Ok(default),
    }
}

fn is_off(s: &str) -> bool {
    matches!(s, "off" | "0" | "false")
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

/// Python `run(cfg, apply, now, tmp_root=, compilers=)`. `apply` yanlış ya da `cfg.mode=dry` iken hiçbir şey silinmez.
pub fn run(ctx: &Ctx, cfg: &Json, apply: bool, now: f64) -> R<RunResult> {
    let do_ = apply && cfg_lower(cfg, "mode", "on")? != "dry";
    let mut items: Vec<Item> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let roots = roots_of(ctx, cfg)?;
    let guard = Guard {
        home: ctx.home.clone(),
        tmp_root: ctx.tmp_root.clone(),
        scratch_root: ctx.scratch_root(),
        cargo_roots: roots.clone(),
    };
    let idle = num_or(cfg, "cargo_idle_days", 14.0)?;
    if !is_off(&cfg_lower(cfg, "cargo", "on")?) {
        if ctx.compilers_running() {
            notes.push("cargo/rustc çalışıyor: cargo target atlandı".into());
        } else {
            items.extend(cargo_candidates(&roots, idle, now, &ctx.home, ctx.uid));
        }
    }
    let sweep = cfg_lower(cfg, "cargo_sweep", "dry")?;
    if !is_off(&sweep) && !ctx.compilers_running() {
        for mut it in cargo_sweep_candidates(&roots, idle, now, &ctx.home, ctx.uid) {
            if sweep == "dry" {
                it.eligible_dry = true;
                it.dry_only = true;
            }
            items.push(it);
        }
    }
    if !is_off(&sweep) && !ctx.compilers_running() {
        for mut it in
            scratch_cargo_candidates(ctx, num_or(cfg, "scratch_cargo_idle_days", 1.0)?, now)?
        {
            if sweep == "dry" {
                it.dry_only = true;
            }
            items.push(it);
        }
    }
    if !is_off(&cfg_lower(cfg, "scratch", "on")?) {
        items.extend(scratch_candidates(
            ctx,
            num_or(cfg, "scratch_idle_days", 3.0)?,
            now,
        )?);
    }
    let (mut freed, mut removed) = (0i64, 0i64);
    for it in items.iter_mut() {
        it.removed = false;
        if it.dry_only {
            continue;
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
    if matches!(
        cfg_lower(cfg, "docker", "off")?.as_str(),
        "on" | "1" | "true"
    ) {
        let d = docker_prune(ctx.sys, do_, "72h");
        freed += d.bytes;
        items.push(d);
    }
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
    let r = run(ctx, cfg, apply, now)?;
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
