//! `review/export` (C9 üçüncü dilim, `docs/rs-ep-steward.md` §28) dosya sistemi ve alt süreç yardımcıları: Python
//! `web_review._export_write_path`, `review.changed_after_review` ve hedef dosya yazımı. SAF DEĞİLDİR ama hiçbir durum belgesine
//! dokunmaz; yalnız proje klasörlerini okur, yazım [`Staged`] ile iki aşamalıdır (önce geçici dosya hazırlanır, sonra yerine
//! konur: hazırlık başarısızsa HİÇBİR yazım görünmez).
//!
//! İlke: her belirsizlik `None`/[`WritePath::Defer`] (= Python'a, yazım yok). Python ile AYNI davranışı bilerek bırakanlar
//! (sembolik bağ reddi, hedef yok) ayrı yanıttır; belirsiz olanlar (göreli yol, okunamayan `.git`, git hatası) Python'a gider.
use cops_review_core::export::where_text;
use cops_review_core::py;
use cops_state::{Json, Map};
use regex::Regex;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// `subprocess.run(..., timeout=10)`.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// `_export_write_path` sonucu.
#[derive(Debug, PartialEq, Eq)]
pub enum WritePath {
    /// Yazılacak yol.
    Path(String),
    /// Python `""`: beklenmeyen sembolik bağ, YAZMA (uyarı + günlük).
    Refused,
    /// Python'dan farklı davranabilirdik (göreli yol, büyük `.git`, G/Ç hatası): Python'a bırak.
    Defer,
}

fn exists(p: &str) -> bool {
    std::fs::metadata(p).is_ok()
}

/// `web_review._export_write_path(root, fname)`. Hedef sembolik bağsa bağ KOPARILMAZ: yalnız worktree'nin ANA checkout'undaki aynı
/// adlı, bize ait normal dosyayı gösteriyorsa oraya yazılır; başka her bağda [`WritePath::Refused`].
pub fn write_path(root: &str, fname: &str) -> WritePath {
    let target = py::path_join(root, &[fname]);
    match std::fs::symlink_metadata(&target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return WritePath::Path(target),
        Err(_) => return WritePath::Defer, // `islink` hatayı yutup False derdi; sonraki `open` neye döneceği belirsiz
        Ok(m) if !m.file_type().is_symlink() => return WritePath::Path(target),
        Ok(_) => {}
    }
    // sembolik bağ: Python `realpath` + `.git` okuma + `stat`; her başarısızlık "" (red)
    let Ok(real) = std::fs::canonicalize(&target) else {
        return WritePath::Refused; // kopuk bağ/döngü: `os.stat(real)` OSError
    };
    let real = real.to_string_lossy().into_owned();
    let Ok(git_bytes) = std::fs::read(py::path_join(root, &[".git"])) else {
        return WritePath::Refused;
    };
    if git_bytes.len() > 4096 {
        return WritePath::Defer; // Python 4096 KARAKTER okur ve bloğu çözer; uzun dosyada davranış belirsiz
    }
    let Ok(gitdir) = String::from_utf8(git_bytes) else {
        return WritePath::Refused; // `UnicodeDecodeError`
    };
    let Ok(st) = std::fs::metadata(&real) else {
        return WritePath::Refused;
    };
    let gitdir = gitdir.replace("\r\n", "\n").replace('\r', "\n");
    let gitdir = py::strip(&gitdir);
    let real_dir = py::dirname(&real);
    let worktrees = format!(
        "{}/",
        py::path_join(&py::realpath(real_dir), &[".git", "worktrees"])
    );
    // SAFETY: getuid her zaman başarılıdır.
    let uid = unsafe { libc::getuid() };
    let Some(rest) = gitdir.strip_prefix("gitdir: ") else {
        return WritePath::Refused;
    };
    if py::basename(&real) != fname || !st.is_file() || st.uid() != uid {
        return WritePath::Refused;
    }
    if !rest.starts_with('/') {
        return WritePath::Defer; // göreli gitdir Python'da SÜREÇ dizinine göre çözülür (copsd ile panel farklı olabilir)
    }
    if py::realpath(rest).starts_with(&worktrees) {
        WritePath::Path(real)
    } else {
        WritePath::Refused
    }
}

/// Hedef dosyanın metni (`open(target, encoding="utf-8").read()`, `FileNotFoundError` = `""`). Evrensel satır sonu çevrimi
/// (`\r\n`, `\r` -> `\n`). Düz dosya olmayan hedef (dizin, FIFO, ...) ya da UTF-8 olmayan içerik `None` (Python istisna verir).
pub fn read_target(target: &str) -> Option<String> {
    match std::fs::metadata(target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(String::new()),
        Err(_) => return None,
        Ok(m) if !m.is_file() => return None,
        Ok(_) => {}
    }
    let text = String::from_utf8(std::fs::read(target).ok()?).ok()?;
    Some(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Hazırlanmış (henüz yerine konmamış) hedef dosya: `_uniq_tmp(target)` + `write` + `os.replace` iki parçaya bölünmüş hâli.
#[derive(Debug)]
pub struct Staged {
    tmp: PathBuf,
    target: PathBuf,
    done: bool,
}

impl Staged {
    /// `os.replace(tmp, target)`. Başarısızsa geçici dosya silinir.
    pub fn commit(mut self) -> bool {
        self.done = true;
        let ok = std::fs::rename(&self.tmp, &self.target).is_ok();
        if !ok {
            let _ = std::fs::remove_file(&self.tmp);
        }
        ok
    }
}

impl Drop for Staged {
    /// Yerine konmadan düşen hazırlık geçici dosyayı bırakmaz.
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// Geçici dosyayı hedefin yanında yazar (`open(tmp, "w")`: izinler `0666 & ~umask`, hedef değişmez). Hata `None`.
pub fn stage(target: &str, text: &str) -> Option<Staged> {
    cops_state::paths::guard_write(Path::new(target));
    let mut rnd = [0u8; 4];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut rnd))
        .ok()?;
    let tid = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::thread::current().id().hash(&mut h);
        h.finish() & 0xffff_ffff
    };
    let tmp = PathBuf::from(format!(
        "{target}.{}.{tid}.{:02x}{:02x}{:02x}{:02x}.tmp",
        std::process::id(),
        rnd[0],
        rnd[1],
        rnd[2],
        rnd[3]
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o666)
        .open(&tmp)
        .ok()?;
    let staged = Staged {
        tmp,
        target: PathBuf::from(target),
        done: false,
    };
    f.write_all(text.as_bytes()).ok()?;
    f.flush().ok()?;
    Some(staged)
}

// ── changed_after_review ─────────────────────────────────────────────────────────────────────────────────────────────

/// `_where_file`: bulgunun `where` dosyası (gerçek yol), proje kökünün ALTINDA düz dosya değilse `""`.
fn where_file(row: &Map, cwd: &str) -> String {
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"^[{s}]*`?([^{s}:`]+\.[A-Za-z0-9]+)", s = py::S)).expect("sabit kalıp")
    });
    let w = where_text(row);
    let Some(m) = FILE.captures(&w) else {
        return String::new();
    };
    let path = py::realpath(&py::path_join(cwd, &[&m[1]]));
    let root = py::realpath(cwd);
    if path.starts_with(&format!("{root}/")) && std::fs::metadata(&path).is_ok_and(|m| m.is_file())
    {
        path
    } else {
        String::new()
    }
}

fn mtime(p: &str) -> Option<f64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    })
}

/// `git` ikilisi: yalnız güvenilir `PATH` girdilerinde aranır (kabuk yok, göreli ad yok).
fn find_git(path_env: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    path_env.split(':').filter(|d| !d.is_empty()).find_map(|d| {
        let p = Path::new(d).join("git");
        let m = std::fs::metadata(&p).ok()?;
        (m.is_file() && m.permissions().mode() & 0o111 != 0).then_some(p)
    })
}

/// `git -C <kök> --literal-pathspecs log -1 --format=%ct -- <yol>` çıktısı (kırpılmış). Sabit argv, kabuk YOK, ortam TEMİZ
/// (yalnız güvenilir `PATH`, `HOME`, `XDG_CONFIG_HOME`, `LC_ALL=C`; `GIT_*` değişkenleri çocuğa geçmez), `timeout` sonunda öldürülür.
/// Başlatılamama, zaman aşımı, sıfır olmayan çıkış, UTF-8 olmayan çıktı `None` (belirsiz: Python'a).
fn git_commit_time(cwd: &str, path: &str, timeout: Duration) -> Option<String> {
    let path_env = cops_state::paths::trusted_path_env(&std::env::var("PATH").ok()?);
    let git = find_git(&path_env)?;
    let mut cmd = Command::new(git);
    cmd.args([
        "-C",
        cwd,
        "--literal-pathspecs",
        "log",
        "-1",
        "--format=%ct",
        "--",
        path,
    ])
    .env_clear()
    .env("PATH", &path_env)
    .env("LC_ALL", "C")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    for k in ["HOME", "XDG_CONFIG_HOME"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                // Yalnız bu işlevin başlattığı git çocuğu (zaman aşımı ya da bekleme hatası).
                #[allow(clippy::disallowed_methods)]
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    // çıktı tek satır: boru dolmaz
    let mut raw = Vec::new();
    child.stdout.take()?.read_to_end(&mut raw).ok()?;
    Some(py::strip(&String::from_utf8(raw).ok()?).to_string())
}

/// `review.changed_after_review(row, cwd)`: bulgunun dosyası review raporundan SONRA değişti mi (git son commit zamanı, git yoksa
/// mtime). `None` = git çağrısı belirsiz sonuçlandı (Python'a bırak); Python bu durumlarda `False` derdi.
pub fn changed_after_review(row: &Map, cwd: &str) -> Option<bool> {
    changed_after_review_within(row, cwd, GIT_TIMEOUT)
}

pub fn changed_after_review_within(row: &Map, cwd: &str, timeout: Duration) -> Option<bool> {
    let path = where_file(row, cwd);
    let report = py::str_or_empty(row.get("review_file"));
    if path.is_empty() || report.is_empty() || !exists(&report) {
        return Some(false);
    }
    let Some(mut t) = mtime(&path) else {
        return Some(false);
    };
    if exists(&py::path_join(cwd, &[".git"])) {
        let out = git_commit_time(cwd, &path, timeout)?;
        if !out.is_empty() && out.chars().all(|c| c.is_ascii_digit()) {
            t = out.parse().ok()?;
        }
    }
    Some(mtime(&report).is_some_and(|r| t > r))
}

/// Yanıt/günlük için `Json::Array` dizgeleri.
pub fn strs(v: &[String]) -> Json {
    Json::Array(v.iter().map(|x| Json::from(x.as_str())).collect())
}
