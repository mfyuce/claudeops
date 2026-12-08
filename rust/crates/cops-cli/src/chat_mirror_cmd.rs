//! `cops-rs chat-mirror <rclone-uzak-kökü>`: gece sohbet yedeği, YEREL KOPYA TUTMADAN (TBD#509 (b); yalnız Rust'ta).
//!
//! `chat_mirror.sh` yerel `backups/chat-mirror`a `rsync -a` ederdi. Bu komut aynı kaynakları aynı rsync filtreleriyle (kuru
//! çalıştırma) listeler, son başarılı koşudan beri değişen (ctime) düz dosyaları doğrudan `<uzak>/<makine>/live/` altına
//! `rclone copy` eder. Uzakta hiçbir şey silinmez: canlıdan silinen sohbet yedekte kalır. Bir adım düşerse damga ilerlemez.
//! Kaynak listesi Python `chat_sources.default_sources()` ile aynıdır (`chat_sources.toml` üzerine yazması burada yok).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Hiçbir kaynakta yedeğe girmez (kimlik, anahtar, izin ayarı).
const SECRET_EXCLUDES: [&str; 8] = [
    "auth.json",
    "auth.lock",
    "google_accounts.json",
    "oauth_creds.json",
    "*oauth-token*",
    "installation_id",
    "*.credentials*",
    "settings.json",
];

/// Koşu ayarı.
pub struct Cfg {
    /// `$HOME`
    pub home: PathBuf,
    /// `CLAUDEOPS_DIR` (reviewer kökü bunun altında)
    pub claudeops_dir: PathBuf,
    /// rclone uzak kökü, ör. `gdrive:chat-mirror`
    pub remote: String,
    /// rclone ikilisi
    pub rclone: PathBuf,
    /// yolun `live` öncesindeki makine adı
    pub host: String,
}

struct Source {
    path: PathBuf,
    dest: String,
    includes: &'static [&'static str],
    excludes: &'static [&'static str],
}

fn sources(c: &Cfg) -> Vec<Source> {
    let h = &c.home;
    let shared = h.join(".claude/claudeops");
    let reviewer = c.claudeops_dir.join("steward/stewards/reviewer");
    let src = |path: PathBuf, dest: &str, includes, excludes| Source {
        path,
        dest: dest.to_string(),
        includes,
        excludes,
    };
    let mut out = vec![
        src(h.join(".claude/projects"), "claude-projects", &[], &[]),
        src(
            h.join(".codex"),
            "codex",
            &[],
            &["cache", "tmp", "node_repl", "packages", "vendor_imports"],
        ),
        src(h.join(".gemini"), "gemini", &[], &["tmp"]),
        src(
            h.join(".copilot"),
            "copilot",
            &[
                "data.db*",
                "command-history-state.json",
                "session-store.db*",
                "session-state/",
                "session-state/*/",
                "session-state/*/events.jsonl",
            ],
            &["*"],
        ),
        src(reviewer.join("reviews"), "reviewer/reviews", &[], &["*.rc"]),
        src(
            reviewer.join("claude_cfg/projects"),
            "reviewer/claude_cfg-projects",
            &[],
            &[],
        ),
        src(shared.join("ucli_usage"), "ucli-usage", &[], &[]),
        src(shared.join("ucli-state"), "ucli-state", &[], &[]),
    ];
    // reviewer agy_home*: yalnız sohbet veritabanları
    for name in dir_names(&reviewer) {
        if name.starts_with("agy_home") {
            out.push(src(
                reviewer.join(&name),
                &format!("reviewer/agy/{name}"),
                &[
                    ".gemini/",
                    ".gemini/antigravity-cli/",
                    ".gemini/antigravity-cli/conversations/",
                    ".gemini/antigravity-cli/conversations/**",
                    ".gemini/antigravity-cli/conversation_summaries.db*",
                ],
                &["*"],
            ));
        }
    }
    // ucli sohbetleri proje köklerinde (`find $HOME/work -maxdepth 6 -path '*/.ucli/chat'`)
    let mut roots = Vec::new();
    ucli_roots(&h.join("work"), 0, &mut roots);
    roots.sort();
    for dir in roots {
        let project = dir.parent().and_then(Path::parent);
        let name = project
            .and_then(|p| p.strip_prefix(h).ok())
            .map(|p| p.to_string_lossy().replace('/', "__"));
        if let Some(name) = name {
            out.push(src(dir, &format!("ucli/{name}"), &[], &[]));
        }
    }
    out
}

/// `dir` altındaki dizin adları (sıralı; sembolik bağ ve okunamayan dizin atlanır).
fn dir_names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    out.sort();
    out
}

fn ucli_roots(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for name in dir_names(dir) {
        let child = dir.join(&name);
        if name == "chat" && dir.file_name().is_some_and(|n| n == ".ucli") {
            out.push(child.clone());
        }
        if depth + 1 < 6 {
            ucli_roots(&child, depth + 1, out);
        }
    }
}

/// `YYYY-MM-DD HH:MM:SS` (yerel saat).
fn stamp_text() -> String {
    // SAFETY: `time` boş işaretçi kabul eder; `localtime_r` yalnız verilen `tm`ye yazar.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

struct Run<'a> {
    cfg: &'a Cfg,
    state: PathBuf,
    /// son başarılı koşunun başlangıcı (yoksa her şey)
    since: Option<(i64, i64)>,
    failed: bool,
}

impl Run<'_> {
    fn log(&self, msg: &str) {
        let line = format!("{} {msg}\n", stamp_text());
        let done = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.state.join("mirror.log"))
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if done.is_err() {
            eprint!("{line}");
        }
    }

    fn fail(&mut self, msg: &str) {
        self.failed = true;
        self.log(&format!("HATA {msg}"));
    }

    fn remote(&self, dest: &str) -> String {
        format!(
            "{}/{}/live/{dest}",
            self.cfg.remote.trim_end_matches('/'),
            self.cfg.host
        )
    }

    /// rsync filtreleriyle seçilen ve damgadan yeni olan düz dosyalar (kaynağa göreli, satır başına).
    fn changed(&self, s: &Source, empty: &Path) -> Result<Vec<u8>, String> {
        let mut cmd = Command::new("rsync");
        cmd.args(["-a", "-n", "-8", "--out-format=%n"]);
        // kimlik dışlamaları include'lardan ÖNCE (rsync: ilk eşleşen kazanır)
        for e in SECRET_EXCLUDES {
            cmd.arg(format!("--exclude={e}"));
        }
        for i in s.includes {
            cmd.arg(format!("--include={i}"));
        }
        for e in s.excludes {
            cmd.arg(format!("--exclude={e}"));
        }
        let mut from = s.path.clone().into_os_string();
        from.push("/");
        let out = cmd
            .arg(from)
            .arg(empty)
            .output()
            .map_err(|e| format!("rsync: {e}"))?;
        // 24 = tarama sırasında dosya kayboldu (geçici dosyalar)
        if !matches!(out.status.code(), Some(0 | 24)) {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "rsync {:?}: {}",
                out.status.code(),
                err.trim().chars().take(300).collect::<String>()
            ));
        }
        let mut list = Vec::new();
        for line in out.stdout.split(|b| *b == b'\n') {
            if line.is_empty() || line.ends_with(b"/") {
                continue;
            }
            let rel = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(line);
            let Ok(meta) = fs::symlink_metadata(s.path.join(rel)) else {
                continue;
            };
            let newer = self
                .since
                .is_none_or(|t| (meta.ctime(), meta.ctime_nsec()) > t);
            if meta.is_file() && newer {
                list.extend_from_slice(line);
                list.push(b'\n');
            }
        }
        Ok(list)
    }

    fn rclone(&mut self, args: &[&std::ffi::OsStr]) -> bool {
        match Command::new(&self.cfg.rclone).args(args).output() {
            Ok(o) if o.status.success() => true,
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                let tail: Vec<char> = err.trim().chars().rev().take(300).collect();
                self.log(&format!(
                    "rclone {:?}: {}",
                    o.status.code(),
                    tail.into_iter().rev().collect::<String>()
                ));
                false
            }
            Err(e) => {
                self.log(&format!("rclone çalışmadı: {e}"));
                false
            }
        }
    }

    fn put(&mut self, s: &Source, empty: &Path) {
        if !s.path.is_dir() {
            return;
        }
        let list = match self.changed(s, empty) {
            Ok(l) => l,
            Err(e) => return self.fail(&format!("liste {}: {e}", s.dest)),
        };
        if list.is_empty() {
            return;
        }
        let file = self.state.join("files-from");
        if let Err(e) = fs::write(&file, &list) {
            return self.fail(&format!("liste yazılamadı {}: {e}", s.dest));
        }
        let remote = self.remote(&s.dest);
        let ok = self.rclone(&[
            "copy".as_ref(),
            "--no-traverse".as_ref(),
            "--local-no-check-updated".as_ref(),
            "--files-from-raw".as_ref(),
            file.as_os_str(),
            s.path.as_os_str(),
            remote.as_ref(),
        ]);
        if ok {
            let n = list.iter().filter(|b| **b == b'\n').count();
            self.log(&format!("ok {} {n}", s.dest));
        } else {
            self.fail(&format!("yükleme {}", s.dest));
        }
    }
}

/// Koşar; çıkış kodu 0 = her şey uzakta, 1 = en az bir adım düştü (damga ilerlemedi).
pub fn run(cfg: &Cfg) -> i32 {
    let state = cfg.home.join(".claude/claudeops/backups/chat-mirror");
    let empty = state.join("empty");
    if let Err(e) = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&empty)
    {
        eprintln!("cops-rs: chat-mirror: {}: {e}", empty.display());
        return 1;
    }
    let stamp = state.join("last_ok");
    let started = state.join("last_ok.new");
    if let Err(e) = fs::write(&started, b"") {
        eprintln!("cops-rs: chat-mirror: damga yazılamadı: {e}");
        return 1;
    }
    let since = fs::metadata(&stamp)
        .ok()
        .map(|m| (m.mtime(), m.mtime_nsec()));
    let mut r = Run {
        cfg,
        state,
        since,
        failed: false,
    };
    let history = cfg.home.join(".claude/history.jsonl");
    if history.is_file() {
        let remote = r.remote("claude-history.jsonl");
        let ok = r.rclone(&[
            "copyto".as_ref(),
            "--local-no-check-updated".as_ref(),
            history.as_os_str(),
            remote.as_ref(),
        ]);
        if !ok {
            r.fail("yükleme claude-history");
        }
    }
    for s in sources(cfg) {
        r.put(&s, &empty);
    }
    if r.failed {
        r.log("HATA: bitti, damga ilerlemedi");
        return 1;
    }
    if let Err(e) = fs::rename(&started, &stamp) {
        r.fail(&format!("damga taşınamadı: {e}"));
        return 1;
    }
    r.log(&format!("done {}", r.remote("")));
    0
}

/// Makine adı (yedek yolunda; `raw_remote` ile aynı ad).
pub fn hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: tampon ve uzunluğu geçerli; sonuç aşağıda ilk NUL'a kadar okunur.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    let name = buf.split(|b| *b == 0).next()?;
    let name = std::str::from_utf8(name).ok()?;
    (rc == 0 && !name.is_empty()).then(|| name.to_string())
}
