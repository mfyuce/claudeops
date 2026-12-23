//! C7 dilim 9b: Python `periodic.run_chat_backup` yazan kısmı: `_write_changed` (dosya yazma, `_put`, eski parça silme), `.git/info/attributes`,
//! `_addable_paths`/`_batches`/`_porcelain_z_paths`, günlük (gün başına) commit, INDEX, kademeli push, `_check_repo`/`_private_remotes`/`_tree_mb`,
//! manifest/durum yazımı ve iş iletisi. Saf çekirdek [`crate::chat_backup`] (9a), INDEX [`crate::chat_index`].
//! Dış dünya: git/gh/glab çağrıları [`Sys`] (TEK çıkış kapısı; Python `_git` + `memory_backup._run`); ağ/rclone/uzak çekme/arşiv açma/db dökümü [`Hooks`]
//! arkasında, varsayılan [`NoHooks`] bunları YAPMAZ: uzak çekme/db dökümü/ham yükleme gereken yol [`Unsupported`] (çağıran Python'a bırakır).
//! Bu modül hiçbir işe/READY listesine bağlı DEĞİL (copsd bağı sonra). Gerçek `~/.claude`a, ağa dokunmaz: ev dizini [`Env`] ile enjekte.
use crate::chat_backup::pj;
use crate::chat_backup::{
    day_of, manifest_from_json, plan_chat_backup, prepare, py_int, Cfg, Entry, Env, Plan, Prepared,
    CHUNK_MB, DEST_PFX, MASK_VER,
};
use crate::chat_index;
use crate::schedule::Unsupported;
use cops_state::json::{py_float_repr, Json, Map};
use indexmap::IndexMap;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type R<T> = Result<T, Unsupported>;

pub const MASKVER_KEY: &str = "_maskver";
pub const BATCH_FILES: usize = 500;
pub const BATCH_BYTES: u64 = 300 * 1024 * 1024;
const RAW_ATTR: &str = "local/gemini-brain*/** -text -filter -ident -working-tree-encoding";
const OFF_WORDS: [&str; 10] = [
    "off", "0", "false", "no", "hayir", "hayır", "kapali", "kapalı", "none", "",
];

// ------------------------------------------------------------------ dış dünya

/// Tek süreç çıkış kapısı. `(rc, çıktı)`: `merge_stderr` doğruysa stdout+stderr (Python `_git`), değilse yalnız stdout (Python `_run`);
/// başlatılamaz/zaman aşımı = `(127, "")`. `env` = ek ortam değişkenleri. Asla panik/hata vermez.
pub trait Sys {
    fn run(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        timeout_secs: u64,
        merge_stderr: bool,
    ) -> (i32, String);
}

/// Gerçek süreç çalıştırıcı. `base_env` `Some` ise süreç ortamı YERİNE o kullanılır (testte yalıtık ortam); `None` = miras.
#[derive(Default)]
pub struct RealSys {
    pub base_env: Option<Vec<(String, String)>>,
}

impl Sys for RealSys {
    fn run(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        timeout_secs: u64,
        merge_stderr: bool,
    ) -> (i32, String) {
        let Some((bin, args)) = argv.split_first() else {
            return (127, String::new());
        };
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(c) = cwd {
            cmd.current_dir(c);
        }
        if let Some(b) = &self.base_env {
            cmd.env_clear();
            cmd.envs(b.iter().map(|(k, v)| (k, v)));
        }
        cmd.envs(env.iter().map(|(k, v)| (k, v)));
        let Ok(mut child) = cmd.spawn() else {
            return (127, String::new());
        };
        let (Some(mut so), Some(mut se)) = (child.stdout.take(), child.stderr.take()) else {
            #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
            let _ = child.kill();
            let _ = child.wait();
            return (127, String::new());
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = so.read_to_end(&mut b);
            let _ = tx.send((0u8, b));
        });
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = se.read_to_end(&mut b);
            let _ = tx2.send((1u8, b));
        });
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            match child.try_wait() {
                Ok(Some(st)) => {
                    let (mut o, mut e) = (Vec::new(), Vec::new());
                    for _ in 0..2 {
                        if let Ok((w, b)) = rx.recv_timeout(Duration::from_secs(5)) {
                            if w == 0 {
                                o = b;
                            } else {
                                e = b;
                            }
                        }
                    }
                    let mut s = String::from_utf8_lossy(&o).into_owned();
                    if merge_stderr {
                        s.push_str(&String::from_utf8_lossy(&e));
                    }
                    return (st.code().unwrap_or(-1), s);
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => {
                    #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
                    let _ = child.kill();
                    let _ = child.wait();
                    return (127, String::new());
                }
            }
        }
    }
}

/// `chat_remote.pull` sonucu.
#[derive(Debug, Clone, Default)]
pub struct PullResult {
    pub ok: bool,
    pub skipped: bool,
    pub msg: String,
}

/// Ağ/rclone/arşiv/db dökümü gerektiren Python adımları (`chat_remote`, `chat_dump`). Varsayılanlar GÜVENLİ: bir şey yapmaları gereken
/// durumda [`Unsupported`], yapacakları iş yoksa boş sonuç. Gerçek bağ copsd/Python köprüsünde yazılır.
pub trait Hooks {
    /// Python `diag_log`.
    fn log(&self, _msg: &str) {}
    /// `chat_remote.pull(PanelTransport(host, sess), host, day, dest)`.
    fn remote_pull(&self, _host: &str, _session: &str, _day: &str, _dest: &str) -> R<PullResult> {
        Err(Unsupported)
    }
    /// `chat_dump.ingest_remote_archives(mir)`; varsayılan: `mir/*/*.tgz` yoksa boş, varsa [`Unsupported`].
    fn ingest_remote_archives(&self, mirror: &str) -> R<IndexMap<String, Json>> {
        if has_tgz(mirror) {
            Err(Unsupported)
        } else {
            Ok(IndexMap::new())
        }
    }
    /// `chat_dump.stage_dumps(STAGE_DIR, stamps)`; dönüş = Python sözlüğü (`dumped`, `skipped`, `errors`, `files`).
    fn stage_dumps(&self, _stage: &str, _stamps: &mut IndexMap<String, String>) -> R<Json> {
        Err(Unsupported)
    }
    /// `chat_dump.raw_to_remote(remote)`: `""` = tamam.
    fn raw_to_remote(&self, _remote: &str) -> R<String> {
        Err(Unsupported)
    }
    /// `chat_dump.upload_files(remote, [(src, dest)])`: `{yüklenemeyen kaynak: hata}`.
    fn upload_files(
        &self,
        _remote: &str,
        _files: &[(String, String)],
    ) -> R<IndexMap<String, String>> {
        Err(Unsupported)
    }
    /// `chat_dump.prune_remote_archives(mir, keep, apply)`: `[(yol, bayt)]`; varsayılan: `mir/*/*.tgz` yoksa boş, varsa [`Unsupported`].
    fn prune_remote_archives(
        &self,
        mirror: &str,
        _keep: i64,
        _apply: bool,
    ) -> R<Vec<(String, u64)>> {
        if has_tgz(mirror) {
            Err(Unsupported)
        } else {
            Ok(Vec::new())
        }
    }
}

/// Hiçbir ağ/arşiv/dökümü yapmayan varsayılan.
pub struct NoHooks;
impl Hooks for NoHooks {}

fn has_tgz(mir: &str) -> bool {
    let Ok(rd) = std::fs::read_dir(mir) else {
        return false;
    };
    rd.flatten().any(|h| {
        h.path().is_dir()
            && std::fs::read_dir(h.path())
                .map(|r| {
                    r.flatten()
                        .any(|f| f.file_name().to_string_lossy().ends_with(".tgz"))
                })
                .unwrap_or(false)
    })
}

pub struct Ctx<'a> {
    pub sys: &'a dyn Sys,
    pub hooks: &'a dyn Hooks,
    pub env: &'a Env,
}

fn sv(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_string()).collect()
}

impl Ctx<'_> {
    /// Python `_git`: `git -C repo args...` (GIT_TERMINAL_PROMPT=0), çıktı stdout+stderr.
    fn git(&self, repo: &str, args: &[&str], timeout: u64) -> (i32, String) {
        self.gitx(repo, args, timeout, &[])
    }
    fn gitx(
        &self,
        repo: &str,
        args: &[&str],
        timeout: u64,
        extra: &[(String, String)],
    ) -> (i32, String) {
        let mut a = sv(&["git", "-C", repo]);
        a.extend(args.iter().map(|s| (*s).to_string()));
        let mut env = vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())];
        env.extend(extra.iter().cloned());
        self.sys.run(&a, None, &env, timeout, true)
    }
    /// Python `_git_dated`.
    fn git_dated(&self, repo: &str, day: &str, args: &[&str]) -> (i32, String) {
        let d = format!("{day}T12:00:00");
        self.gitx(
            repo,
            args,
            300,
            &[
                ("GIT_AUTHOR_DATE".into(), d.clone()),
                ("GIT_COMMITTER_DATE".into(), d),
            ],
        )
    }
    fn log(&self, m: &str) {
        self.hooks.log(m);
    }
}

fn gh_cred(url: &str) -> Vec<&'static str> {
    if url.contains("github.com") {
        vec!["-c", "credential.helper=!gh auth git-credential"]
    } else {
        vec![]
    }
}

fn trunc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
fn tail(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    c[c.len().saturating_sub(n)..].iter().collect()
}

fn py_split_ws(s: &str) -> Vec<&str> {
    s.split(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
        .filter(|x| !x.is_empty())
        .collect()
}

// ------------------------------------------------------------------ uzak/private denetimi (memory_backup eşleri)

/// `memory_backup.remotes_of`: `git remote -v`, `(push)` ile biten satırlar `ad -> url`.
fn remotes_of(ctx: &Ctx, repo: &str) -> IndexMap<String, String> {
    let (rc, out) = ctx.sys.run(
        &sv(&["git", "remote", "-v"]),
        Some(Path::new(repo)),
        &[],
        60,
        false,
    );
    let mut res = IndexMap::new();
    if rc == 0 {
        for ln in out.lines() {
            let parts = py_split_ws(ln);
            if parts.len() >= 2 && ln.trim_end().ends_with("(push)") {
                res.insert(parts[0].to_string(), parts[1].to_string());
            }
        }
    }
    res
}

/// `memory_backup.parse_remote`: `(github|gitlab, sahip/ad)`.
fn parse_remote(url: &str) -> Option<(&'static str, String)> {
    static RX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:https?://(?:[^@/]+@)?|ssh://git@|git@)(github\.com|gitlab\.com)[:/]+(.+?)(?:\.git)?/?$").expect("remote kalibi")
    });
    let t = url.trim();
    let c = RX.captures(t)?;
    Some((
        if &c[1] == "github.com" {
            "github"
        } else {
            "gitlab"
        },
        c[2].to_string(),
    ))
}

/// `memory_backup.is_private`: YALNIZ görünürlük "private" okunduysa doğru; `why`ye neden eklenir.
fn is_private(ctx: &Ctx, kind: &str, path: &str, why: &mut Vec<String>) -> R<bool> {
    let argv = if kind == "github" {
        sv(&["gh", "repo", "view", path, "--json", "visibility"])
    } else {
        sv(&["glab", "repo", "view", path, "-F", "json"])
    };
    let (rc, out) = ctx.sys.run(&argv, None, &[], 60, false);
    if rc != 0 {
        why.push(format!(
            "sorgu başarısız rc={rc}: ağ/DNS ya da giriş olabilir"
        ));
        return Ok(false);
    }
    let v = match Json::parse(&out) {
        Ok(j) => j.get("visibility").cloned(),
        Err(_) => {
            if out.contains("NaN") || out.contains("Infinity") {
                return Err(Unsupported);
            }
            None
        }
    };
    let s = match &v {
        Some(Json::Str(s)) if !py_strip(s).is_empty() => py_strip(s).to_string(),
        _ => {
            why.push("yanıt okunamadı".into());
            return Ok(false);
        }
    };
    if s.to_lowercase() != "private" {
        why.push(format!("görünürlük {}", trunc(&s.to_lowercase(), 20)));
        return Ok(false);
    }
    Ok(true)
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// Python `_private_remotes`: `(remote'lar, private olmayan/doğrulanamayanlar)`.
fn private_remotes(ctx: &Ctx, repo: &str) -> R<(IndexMap<String, String>, Vec<String>)> {
    let rems = remotes_of(ctx, repo);
    let mut bad = Vec::new();
    for (name, url) in &rems {
        let pr = parse_remote(url);
        let mut why: Vec<String> = if pr.is_some() {
            vec![]
        } else {
            vec!["tanınmayan remote adresi".into()]
        };
        let ok = match &pr {
            Some((k, p)) => is_private(ctx, k, p, &mut why)?,
            None => false,
        };
        if !ok {
            bad.push(format!(
                "{name}{}",
                why.iter().map(|w| format!(" ({w})")).collect::<String>()
            ));
        }
    }
    Ok((rems, bad))
}

/// Python `_check_repo`: `(remote'lar, hata)`; hata boşsa kullanılabilir.
fn check_repo(ctx: &Ctx, repo: &str) -> R<(Option<IndexMap<String, String>>, String)> {
    if repo.is_empty() || !Path::new(repo).join(".git").exists() {
        return Ok((
            None,
            format!(
                "repo yok: {}",
                if repo.is_empty() { "(ayarsız)" } else { repo }
            ),
        ));
    }
    let (rems, bad) = private_remotes(ctx, repo)?;
    if rems.is_empty() {
        return Ok((None, format!("remote yok: {repo}")));
    }
    if !bad.is_empty() {
        return Ok((None, format!("private doğrulanamadı: {}", bad.join(", "))));
    }
    Ok((Some(rems), String::new()))
}

/// Python `_tree_mb`: `.git` altındaki dosya boyutları toplamı (MiB).
pub fn tree_mb(repo: &str) -> f64 {
    fn walk(d: &Path, total: &mut u64) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(&p, total);
            } else if ft.is_symlink() {
                if let Ok(m) = std::fs::metadata(&p) {
                    if m.is_file() {
                        *total += m.len();
                    }
                }
            } else if let Ok(m) = e.metadata() {
                *total += m.len();
            }
        }
    }
    let mut t = 0u64;
    walk(&Path::new(repo).join(".git"), &mut t);
    t as f64 / (1024.0 * 1024.0)
}

/// Python `_push_stepped`: büyük push koparsa uzak uçtan HEAD'e commit'leri eskiden yeniye tek tek it (force YOK).
fn push_stepped(ctx: &Ctx, repo: &str, name: &str, url: &str) -> bool {
    let cred = gh_cred(url);
    let (rc, br) = ctx.git(repo, &["symbolic-ref", "--short", "HEAD"], 300);
    let br = br.trim().to_string();
    let refspec = format!("refs/heads/{br}");
    let mut a: Vec<&str> = cred.clone();
    a.extend(["ls-remote", name, &refspec]);
    let (rc2, ls) = ctx.git(repo, &a, 300);
    if rc != 0 || rc2 != 0 {
        return false;
    }
    let old = ls.split_whitespace().next().unwrap_or("").to_string();
    let range = if old.is_empty() {
        "HEAD".to_string()
    } else {
        format!("{old}..HEAD")
    };
    let (rc, lst) = ctx.git(
        repo,
        &["rev-list", "--reverse", "--first-parent", &range],
        300,
    );
    let shas: Vec<String> = if rc == 0 {
        lst.split_whitespace().map(str::to_string).collect()
    } else {
        vec![]
    };
    for sha in &shas {
        let spec = format!("{sha}:refs/heads/{br}");
        let mut a: Vec<&str> = cred.clone();
        a.extend(["push", "-q", name, &spec]);
        if ctx.git(repo, &a, 3600).0 != 0 {
            return false;
        }
    }
    !shas.is_empty()
}

// ------------------------------------------------------------------ yol/yazma yardımcıları

/// Python `_literal`.
pub fn literal(path: &str) -> String {
    if path.chars().any(|c| "*?[\\".contains(c)) || path.starts_with(':') {
        format!(":(literal){path}")
    } else {
        path.to_string()
    }
}

/// Python `_batches`.
pub fn batches(repo: &str, files: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut size = 0u64;
    for f in files {
        let n = std::fs::symlink_metadata(Path::new(repo).join(f))
            .map(|m| m.len())
            .unwrap_or(0);
        if !cur.is_empty() && (cur.len() >= BATCH_FILES || size + n > BATCH_BYTES) {
            out.push(std::mem::take(&mut cur));
            size = 0;
        }
        cur.push(f.clone());
        size += n;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Python `_porcelain_z_paths`: rename/kopya (`R`/`C`) girdisinde eski yol atlanır.
pub fn porcelain_z_paths(por: &str) -> Vec<String> {
    let mut out = Vec::new();
    let parts: Vec<&str> = por.split('\0').collect();
    let mut i = 0;
    while i < parts.len() {
        let ln = parts[i];
        i += 1;
        let cs: Vec<char> = ln.chars().collect();
        if cs.len() < 4 {
            continue;
        }
        let st: String = cs[..2].iter().collect();
        if st.contains('R') || st.contains('C') {
            i += 1;
        }
        out.push(cs[3..].iter().collect());
    }
    out
}

/// Python `_own_removal`: çalışma ağacında olmayan `rel`i araç mı kaldırdı: aynı içeriğin öteki biçimi (bütün <-> parçalar, daha az parça)
/// yerinde mi. Commit edilemeden düşen koşudan kalmıştır; değilse dosya kaybolmuştur.
fn own_removal(repo: &str, rel: &str) -> bool {
    let full = |r: &str| Path::new(repo).join(r);
    let part = rel.rsplit_once(".part").filter(|(base, n)| {
        !base.is_empty() && n.len() >= 3 && n.bytes().all(|c| c.is_ascii_digit())
    });
    let Some((base, num)) = part else {
        return full(&format!("{rel}.part000")).is_file();
    };
    if full(base).is_file() {
        return true;
    }
    let sizes: Vec<u64> = (0u32..)
        .map(|n| std::fs::metadata(full(&format!("{base}.part{n:03}"))))
        .map_while(|m| m.ok().filter(std::fs::Metadata::is_file).map(|m| m.len()))
        .collect();
    let Ok(num) = num.parse::<usize>() else {
        return false;
    };
    // son parça tam dolu değilse dizi tamdır, sonrası fazlalıktı; tam doluysa devamı kaybolmuş olabilir
    sizes.len() <= num && sizes.last().is_some_and(|s| *s < CHUNK_MB * 1024 * 1024)
}

/// Python `_addable_paths`: diskte olmayan VE git'te izlenmeyen yol elenir.
fn addable_paths(ctx: &Ctx, repo: &str, files: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for f in files {
        if std::fs::symlink_metadata(Path::new(repo).join(f)).is_ok() {
            out.push(f.clone());
            continue;
        }
        let (rc, tracked) = ctx.git(repo, &["ls-files", "--", f], 300);
        if rc != 0 || !tracked.trim().is_empty() {
            out.push(f.clone());
        }
    }
    out
}

/// Python `_raw_attributes`.
fn raw_attributes(ctx: &Ctx, repo: &str) {
    let r = Path::new(repo);
    if !r.join("local").is_dir() || !r.join(".git").is_dir() {
        return;
    }
    let p = r.join(".git").join("info").join("attributes");
    let res = (|| -> std::io::Result<()> {
        let old = if p.exists() {
            std::fs::read_to_string(&p)?
        } else {
            String::new()
        };
        if !old.contains(RAW_ATTR) {
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d)?;
            }
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&p)?;
            use std::io::Write;
            let pre = if old.is_empty() || old.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            f.write_all(format!("{pre}{RAW_ATTR}\n").as_bytes())?;
        }
        Ok(())
    })();
    if let Err(e) = res {
        ctx.log(&format!(
            "periodic chat_backup: info/attributes yazılamadı: {e}"
        ));
    }
}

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

/// Python `_put`: atomik, 0600; içerik aynıysa dokunmaz. `Ok(true)` = yazıldı.
fn put(dest: &Path, blob: &[u8]) -> std::io::Result<bool> {
    if dest.exists() {
        if let Ok(old) = std::fs::read(dest) {
            if old == blob {
                return Ok(false);
            }
        }
    }
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".copstmp");
    let tmp = std::path::PathBuf::from(tmp);
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(blob)?;
    }
    std::fs::rename(&tmp, dest)?;
    Ok(true)
}

/// Python `glob(escape(join(repo, base)) + ".part*")` + `\.part\d{3,}$` süzgeci; repo'ya göreli, sıralı.
fn list_parts(repo: &str, base: &str) -> Vec<String> {
    let full = pj(repo, base);
    let fp = Path::new(&full);
    let (Some(dir), Some(name)) = (fp.parent(), fp.file_name().and_then(|n| n.to_str())) else {
        return vec![];
    };
    let prefix = format!("{name}.part");
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.starts_with(&prefix))
        .filter(|n| {
            let t = &n[prefix.len()..];
            t.len() >= 3 && t.bytes().all(|c| c.is_ascii_digit())
        })
        .collect();
    v.sort();
    let bdir = Path::new(base)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    v.into_iter()
        .map(|n| {
            if bdir.is_empty() {
                n
            } else {
                format!("{bdir}/{n}")
            }
        })
        .collect()
}

/// `_write_changed` istatistiği.
#[derive(Debug, Default)]
pub struct Stats {
    pub redacted: usize,
    pub unchanged: usize,
    /// `days[grup][gün] = yollar`.
    pub days: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    pub skipped_group: IndexMap<String, usize>,
    pub db: Vec<Entry>,
    pub write_err: Vec<String>,
    pub read_err: Vec<String>,
}

/// Python `_write_changed`. `repos` = grup -> doğrulanmış repo yolu (olmayan/boş = o grup atlanır).
pub fn write_changed(
    plan: &Plan,
    repos: &HashMap<String, String>,
    cfg: &Cfg,
) -> R<(Vec<String>, IndexMap<String, String>, Stats)> {
    cfg.limit_bytes()?;
    let mut written: Vec<String> = Vec::new();
    let mut sigs: IndexMap<String, String> = IndexMap::new();
    let mut stats = Stats::default();
    for ent in &plan.changed {
        let group = if ent.group.is_empty() {
            "claude".to_string()
        } else {
            ent.group.clone()
        };
        let repo = repos.get(&group).cloned().unwrap_or_default();
        if repo.is_empty() || !Path::new(&repo).join(".git").exists() {
            *stats.skipped_group.entry(group).or_insert(0) += 1;
            continue;
        }
        let raw = match std::fs::read(&ent.src) {
            Ok(raw) => raw,
            // taramadan sonra silinmiş
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                stats.read_err.push(format!("{}: {}", ent.src, io_name(&e)));
                continue;
            }
        };
        let blobs = match prepare(ent, &raw, cfg)? {
            Prepared::Db => {
                stats.db.push(ent.clone());
                continue;
            }
            Prepared::Blobs { blobs, redacted } => {
                stats.redacted += redacted;
                blobs
            }
        };
        let mut changed = false;
        let mut failed = String::new();
        for (rel, data) in &blobs {
            match put(Path::new(&pj(&repo, rel)), data) {
                Err(e) => {
                    failed = format!("{rel}: {}", io_name(&e));
                    break;
                }
                Ok(true) => {
                    changed = true;
                    written.push(rel.clone());
                    stats
                        .days
                        .entry(group.clone())
                        .or_default()
                        .entry(ent.day.clone())
                        .or_default()
                        .push(rel.clone());
                }
                Ok(false) => {}
            }
        }
        if !failed.is_empty() {
            stats.write_err.push(failed);
            continue;
        }
        // boyut sınıfı değişti: eski parça/bütün dosya kalmasın; yazılamayan sürüm eskisini kaldırmaz
        let keep: BTreeSet<&str> = blobs.iter().map(|(r, _)| r.as_str()).collect();
        let base = ent.dest.clone();
        let mut stale_all = vec![base.clone()];
        stale_all.extend(list_parts(&repo, &base));
        for stale in stale_all {
            if !keep.contains(stale.as_str()) && Path::new(&pj(&repo, &stale)).is_file() {
                std::fs::remove_file(pj(&repo, &stale)).map_err(|_| Unsupported)?;
                written.push(stale.clone());
                stats
                    .days
                    .entry(group.clone())
                    .or_default()
                    .entry(ent.day.clone())
                    .or_default()
                    .push(stale);
                changed = true;
            }
        }
        if !changed {
            stats.unchanged += 1;
        }
        sigs.insert(ent.src.clone(), ent.sig.clone());
        sigs.insert(
            format!("{DEST_PFX}{}", ent.dest),
            (ent.mt as i64).to_string(),
        );
    }
    Ok((written, sigs, stats))
}

// ------------------------------------------------------------------ ayar yardımcıları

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

fn py_num(v: &Json) -> R<f64> {
    match v {
        Json::Int(i) => Ok(*i as f64),
        Json::Float(f) => Ok(*f),
        Json::Bool(b) => Ok(f64::from(u8::from(*b))),
        _ => Err(Unsupported),
    }
}

/// `float(cfg.get(key) or default)`.
fn num_or(cfg: &Json, key: &str, default: f64) -> R<f64> {
    match cfg.get(key) {
        Some(v) if v.truthy() => py_num(v),
        _ => Ok(default),
    }
}

fn repr_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn has_local(cfg: &Json) -> R<bool> {
    match cfg.get("sources") {
        None | Some(Json::Null) => Ok(false),
        Some(Json::Array(a)) => Ok(a.iter().any(|x| x.as_str() == Some("local"))),
        Some(v) if !v.truthy() => Ok(false),
        _ => Err(Unsupported),
    }
}

fn today_iso() -> String {
    day_of(unsafe { libc::time(std::ptr::null_mut()) } as f64)
}

fn obj_str(m: &IndexMap<String, String>) -> Json {
    Json::Object(
        m.iter()
            .map(|(k, v)| (k.clone(), Json::Str(v.clone())))
            .collect(),
    )
}

fn int_of(j: &Json) -> R<i64> {
    match j {
        Json::Int(i) => Ok(*i),
        Json::Float(f) if f.is_finite() => Ok(*f as i64),
        Json::Bool(b) => Ok(i64::from(*b)),
        _ => Err(Unsupported),
    }
}

// ------------------------------------------------------------------ çalıştırıcı

fn fail(mut res: Map, msg: String) -> R<Json> {
    res.insert("ok".into(), Json::Bool(false));
    res.insert("msg".into(), Json::Str(msg));
    Ok(Json::Object(res))
}

/// Python `run_chat_backup(cfg, apply, state)`. `state["chat_backup"]` (`manifest`, `dump_stamps`) yerinde güncellenir (Python gibi).
/// Dönüş = Python sonuç sözlüğü. Python'un istisna fırlatacağı ya da Rust'ın bilmediği kenarlar [`Unsupported`].
pub fn run_chat_backup(ctx: &Ctx, cfg_j: &Json, apply: bool, state: &mut Json) -> R<Json> {
    let cfg = Cfg::from_json(cfg_j);
    let home = ctx.env.home.as_str();
    let Json::Object(st) = state else {
        return Err(Unsupported);
    };
    // manifest = dict(state.chat_backup.manifest or {})
    let cb0 = st.get("chat_backup").cloned().unwrap_or(Json::Null);
    let (man_j, stamps_j) = match &cb0 {
        Json::Null => (Json::Null, Json::Null),
        Json::Object(m) => (
            m.get("manifest").cloned().unwrap_or(Json::Null),
            m.get("dump_stamps").cloned().unwrap_or(Json::Null),
        ),
        v if !v.truthy() => (Json::Null, Json::Null),
        _ => return Err(Unsupported),
    };
    let man_j = if man_j.truthy() { man_j } else { Json::Null };
    let mut manifest: IndexMap<String, String> = IndexMap::new();
    for (k, v) in manifest_from_json(&man_j)? {
        manifest.insert(k, v);
    }
    // HashMap sırası bozar: özgün sıra için yeniden kur
    if let Json::Object(o) = &man_j {
        manifest = o
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    match v {
                        Json::Str(s) => s.clone(),
                        Json::Int(i) => i.to_string(),
                        _ => String::new(),
                    },
                )
            })
            .collect();
    }
    if !manifest.is_empty() && manifest.get(MASKVER_KEY).map(String::as_str) != Some(MASK_VER) {
        manifest.retain(|k, _| k.starts_with(DEST_PFX));
    }
    let mirror = pj(&ctx.env.claudeops_dir, "backups/chat-mirror");
    let mut dump_info: Option<Json> = None;
    let mut warns: Vec<String> = Vec::new();
    let local = has_local(cfg_j)?;
    if apply {
        match cfg_j.get("remote_pull") {
            Some(Json::Object(rp)) if !rp.is_empty() => {
                let day = today_iso().replace('-', "");
                let mut hosts: Vec<(String, String)> = Vec::new();
                for (h, s) in rp {
                    hosts.push((h.clone(), py_str(s)?));
                }
                hosts.sort();
                for (host, sess) in hosts {
                    let dest = pj(
                        &pj(&mirror, &host),
                        &format!("{host}-chat-backup-{day}.tgz"),
                    );
                    if Path::new(&dest).exists() {
                        continue;
                    }
                    let r = ctx.hooks.remote_pull(&host, &sess, &day, &dest)?;
                    ctx.log(&format!(
                        "periodic chat_backup: remote_pull {host}: {}{}",
                        r.msg,
                        if r.ok { "" } else { " HATA" }
                    ));
                    if !r.ok && !r.skipped {
                        warns.push(trunc(&format!("uzak çekme {host}: {}", r.msg), 120));
                    }
                }
            }
            Some(Json::Object(_)) | None | Some(Json::Null) => {}
            Some(v) if !v.truthy() => {}
            _ => return Err(Unsupported),
        }
    }
    if apply && local {
        let ing = ctx.hooks.ingest_remote_archives(&mirror)?;
        ctx.log(&format!(
            "periodic chat_backup: uzak arşiv {} host",
            ing.len()
        ));
        let mut keys: Vec<&String> = ing.keys().collect();
        keys.sort();
        for h in keys {
            if let Some(Json::Str(s)) = ing.get(h) {
                if s.starts_with("HATA") {
                    warns.push(trunc(&format!("uzak arşiv {h}: {s}"), 120));
                }
            }
        }
    }
    let dump_on = match cfg_j.get("dump_db") {
        None => true,
        Some(v) => !OFF_WORDS.contains(&py_str(v)?.to_lowercase().as_str()),
    };
    if apply && local && dump_on {
        let mut stamps: IndexMap<String, String> = IndexMap::new();
        match &stamps_j {
            Json::Object(o) if !o.is_empty() => {
                for (k, v) in o {
                    let Json::Str(s) = v else {
                        return Err(Unsupported);
                    };
                    stamps.insert(k.clone(), s.clone());
                }
            }
            Json::Null => {}
            v if !v.truthy() => {}
            _ => return Err(Unsupported),
        }
        let mut di = ctx.hooks.stage_dumps(
            &pj(&ctx.env.claudeops_dir, "backups/chat-dump"),
            &mut stamps,
        )?;
        set_cb(st, "dump_stamps", obj_str(&stamps))?;
        if let Some(rr) = cfg_j.get("raw_remote").filter(|v| v.truthy()) {
            let e = ctx.hooks.raw_to_remote(&py_str(rr)?)?;
            if let Json::Object(m) = &mut di {
                m.insert("raw_err".into(), Json::Str(e));
            }
        }
        dump_info = Some(di);
    }
    let manifest_h: HashMap<String, String> = manifest
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let plan = plan_chat_backup(&cfg, &manifest_h, ctx.env)?;
    let mut res = Map::new();
    res.insert("ok".into(), Json::Bool(true));
    res.insert("seen".into(), Json::Int(plan.seen as i64));
    res.insert("changed".into(), Json::Int(plan.changed.len() as i64));
    res.insert("repo".into(), Json::Str(plan.repo.clone()));
    res.insert("applied".into(), Json::Bool(false));
    if !local {
        return fail(res, "kaynak listesinde 'local' yok".into());
    }
    let mut groups: BTreeSet<String> = plan.changed.iter().map(|e| e.group.clone()).collect();
    groups.insert("claude".into());
    let mut remotes: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
    let mut missing: IndexMap<String, String> = IndexMap::new();
    let mut grepo: HashMap<String, String> = HashMap::new();
    for g in &groups {
        let repo = cfg.group_repo(g, home)?;
        let (rems, err) = check_repo(ctx, &repo)?;
        grepo.insert(g.clone(), repo);
        match rems {
            None => {
                missing.insert(g.clone(), err);
            }
            Some(r) => {
                remotes.insert(g.clone(), r);
            }
        }
    }
    let repo_name = py_str(cfg_j.get("repo_name").unwrap_or(&Json::Null))?;
    if missing.contains_key("claude") && remotes.is_empty() {
        let mut hint = format!("önce private {repo_name} oluştur: gh/glab, iki remote");
        if missing["claude"].contains("sorgu başarısız") {
            hint = format!("ağı ve girişi denetle; yalnız repo yoksa private {repo_name} oluştur");
        }
        let m = format!("{} ({hint})", missing["claude"]);
        return fail(res, m);
    }
    let per: IndexMap<String, usize> = groups
        .iter()
        .map(|g| {
            (
                g.clone(),
                plan.changed.iter().filter(|e| &e.group == g).count(),
            )
        })
        .collect();
    if apply {
        let mut ms: Vec<(&String, &String)> = missing.iter().collect();
        ms.sort();
        for (g, err) in ms {
            if per.get(g).copied().unwrap_or(0) > 0 {
                warns.push(trunc(
                    &format!("{g} grubu ATLANDI ({} dosya yazılmadı): {err}", per[g]),
                    160,
                ));
            }
        }
    }
    let missing_j = obj_str(&missing);
    if !apply {
        let per_repr = format!(
            "{{{}}}",
            per.iter()
                .map(|(g, n)| format!("{}: {n}", repr_str(g)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let mut ms: Vec<&String> = missing.keys().collect();
        ms.sort();
        let msg = format!(
            "plan: {} yeni/değişen dosya ({} taranan); yazılmadı; gruplar {per_repr}{}",
            plan.changed.len(),
            plan.seen,
            if missing.is_empty() {
                String::new()
            } else {
                format!(
                    "; repo'suz atlanacak: [{}]",
                    ms.iter()
                        .map(|s| repr_str(s))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        );
        res.insert("msg".into(), Json::Str(msg));
        res.insert("missing".into(), missing_j);
        return Ok(Json::Object(res));
    }
    let max_repo = num_or(cfg_j, "max_repo_mb", 3000.0)?;
    for g in remotes.keys() {
        let repo = &grepo[g];
        if tree_mb(repo) > max_repo {
            let lim = py_str(cfg_j.get("max_repo_mb").unwrap_or(&Json::Null))?;
            let m = format!(
                "{g}: .git {} MB > sınır {lim} MB: sahibe sor",
                tree_mb(repo) as i64
            );
            return fail(res, m);
        }
    }
    let wrepos: HashMap<String, String> = remotes
        .keys()
        .map(|g| (g.clone(), grepo[g].clone()))
        .collect();
    let (written, mut sigs, mut stats) = write_changed(&plan, &wrepos, &cfg)?;
    res.insert("applied".into(), Json::Bool(true));
    res.insert("written".into(), Json::Int(written.len() as i64));
    res.insert("redacted".into(), Json::Int(stats.redacted as i64));
    res.insert("skipped_big".into(), Json::Array(vec![]));
    res.insert("missing".into(), missing_j);
    if let Some(first) = stats.read_err.first() {
        warns.push(format!(
            "{} kaynak dosya okunamadı, YEDEKLENMEDİ: {}",
            stats.read_err.len(),
            tail(first, 100)
        ));
    }
    if let Some(first) = stats.write_err.first() {
        warns.push(trunc(
            &format!("{} dosya yazılamadı: {first}", stats.write_err.len()),
            160,
        ));
    }
    if !stats.db.is_empty() {
        let raw_remote = match cfg_j.get("raw_remote") {
            Some(v) if v.truthy() => py_str(v)?.trim().to_string(),
            _ => String::new(),
        };
        if raw_remote.is_empty() {
            warns.push(format!(
                "{} veritabanı/büyük ikili YEDEKLENMEDİ (repoya girmez, raw_remote boş)",
                stats.db.len()
            ));
        } else {
            let files: Vec<(String, String)> = stats
                .db
                .iter()
                .map(|e| (e.src.clone(), e.dest.clone()))
                .collect();
            let bad = ctx.hooks.upload_files(&raw_remote, &files)?;
            for e in &stats.db {
                if !bad.contains_key(&e.src) {
                    sigs.insert(e.src.clone(), e.sig.clone());
                    sigs.insert(format!("{DEST_PFX}{}", e.dest), (e.mt as i64).to_string());
                }
            }
            if let Some(f) = bad.values().next() {
                warns.push(trunc(
                    &format!(
                        "{} veritabanı/büyük ikili ham yedeğe yüklenemedi: {f}",
                        bad.len()
                    ),
                    160,
                ));
            }
        }
    }
    for g in remotes.keys() {
        stats.days.entry(g.clone()).or_default();
    }
    let mut push_err: Vec<String> = Vec::new();
    let gkeys: Vec<String> = stats.days.keys().cloned().collect();
    for g in gkeys {
        let Some(rems) = remotes.get(&g) else {
            continue;
        };
        let repo = grepo[&g].clone();
        let mut days = stats.days.remove(&g).unwrap_or_default();
        raw_attributes(ctx, &repo);
        let (rc, por) = ctx.git(
            &repo,
            &[
                "status",
                "--porcelain",
                "-z",
                "--untracked-files=all",
                "--ignored",
                "--",
                "local",
                "memory",
            ],
            300,
        );
        if rc == 0 {
            let planned: BTreeSet<String> = days.values().flatten().cloned().collect();
            let mut lost: Vec<String> = Vec::new();
            for rel in porcelain_z_paths(&por) {
                if !rel.is_empty() && !rel.ends_with(".copstmp") && !planned.contains(&rel) {
                    let gone = std::fs::symlink_metadata(Path::new(&repo).join(&rel)).is_err();
                    if gone && !own_removal(&repo, &rel) {
                        lost.push(rel); // yedek koşusu repodan silmez: kaybolan dosyanın silinmesi gönderilmez
                        continue;
                    }
                    let d = match std::fs::metadata(Path::new(&repo).join(&rel)) {
                        Ok(m) => day_of(m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9),
                        Err(_) => today_iso(),
                    };
                    days.entry(d).or_default().push(rel);
                }
            }
            if let Some(first) = lost.first() {
                warns.push(format!(
                    "{g}: {} yedek dosyası çalışma ağacında yok, silme gönderilmedi (ör. {}); geri getir: git -C {repo} checkout HEAD -- local memory",
                    lost.len(),
                    tail(first, 120)
                ));
            }
        }
        for (day, dfiles) in &days {
            for files in batches(&repo, &addable_paths(ctx, &repo, dfiles)) {
                let spec: Vec<String> = files.iter().map(|f| literal(f)).collect();
                let mut a: Vec<&str> = vec!["add", "-f", "--"];
                a.extend(spec.iter().map(String::as_str));
                let (rc, out) = ctx.git(&repo, &a, 300);
                if rc != 0 {
                    return fail(res, format!("{g} git add: {}", tail(&out, 200)));
                }
                let msg = format!("sohbet yedegi {day}: {} dosya", files.len());
                let mut a: Vec<&str> = vec!["commit", "-q", "-m", &msg, "--"];
                a.extend(spec.iter().map(String::as_str));
                let (rc, out) = ctx.git_dated(&repo, day, &a);
                if rc != 0 {
                    return fail(res, format!("{g} git commit: {}", tail(&out, 200)));
                }
            }
        }
        // INDEX.jsonl/INDEX.md; hata yedeği durdurmaz
        let (rc, lst) = ctx.git(&repo, &["ls-files", "-z", "--", "local", "memory"], 300);
        if rc == 0 {
            let host: String = {
                let mut out = String::new();
                let mut prev = false;
                for c in ctx.env.hostname.chars() {
                    if c.is_ascii_alphanumeric() || "._-".contains(c) {
                        out.push(c);
                        prev = false;
                    } else if !prev {
                        out.push('-');
                        prev = true;
                    }
                }
                out
            };
            let files: Vec<String> = lst
                .split('\0')
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect();
            match chat_index::write_index(&repo, &files, &host)? {
                Err(e) => ctx.log(&format!("periodic chat_backup: INDEX hatası {e}")),
                Ok(idx) => {
                    let mut a: Vec<&str> = vec!["add", "--"];
                    a.extend(idx.iter().map(String::as_str));
                    let (rc_a, out_a) = ctx.git(&repo, &a, 300);
                    if rc_a != 0 {
                        warns.push(trunc(
                            &format!("{g} INDEX git add: {}", tail(&out_a, 80)),
                            120,
                        ));
                    } else {
                        let mut d: Vec<&str> = vec!["diff", "--cached", "--quiet", "--"];
                        d.extend(idx.iter().map(String::as_str));
                        if ctx.git(&repo, &d, 300).0 != 0 {
                            let mut c: Vec<&str> =
                                vec!["commit", "-q", "-m", "INDEX guncellendi", "--"];
                            c.extend(idx.iter().map(String::as_str));
                            let (rc_c, out_c) = ctx.git_dated(&repo, &today_iso(), &c);
                            if rc_c != 0 {
                                warns.push(trunc(
                                    &format!("{g} INDEX git commit: {}", tail(&out_c, 80)),
                                    120,
                                ));
                            }
                        }
                    }
                }
            }
        }
        let head = ctx
            .git(&repo, &["rev-parse", "HEAD"], 300)
            .1
            .trim()
            .to_string();
        let head12: String = head.chars().take(12).collect();
        for (name, url) in rems {
            if days.is_empty() {
                let mut a = gh_cred(url);
                a.extend(["ls-remote", name, "HEAD"]);
                let (rc0, o0) = ctx.git(&repo, &a, 300);
                if rc0 == 0 && o0.starts_with(&head12) {
                    continue;
                }
            }
            let mut args: Vec<&str> = vec![];
            if url.contains("github.com") {
                args.extend(["-c", "credential.helper=!gh auth git-credential"]);
            }
            args.extend(["push", "-q", name, "HEAD"]);
            let (mut rc, out) = ctx.git(&repo, &args, 3600);
            if rc != 0 && push_stepped(ctx, &repo, name, url) {
                rc = 0;
            }
            if rc != 0 {
                push_err.push(format!("{g} push {name}: {}", tail(&out, 200)));
                continue;
            }
            let mut a = gh_cred(url);
            a.extend(["ls-remote", name, "HEAD"]);
            let (rc, out) = ctx.git(&repo, &a, 300);
            if rc != 0 || !out.starts_with(&head12) {
                push_err.push(format!("{g} ls-remote {name} eşleşmedi"));
            }
        }
        stats.days.insert(g, days);
    }
    if !push_err.is_empty() {
        return fail(res, push_err.join("; "));
    }
    // manifest güncelle
    let mut done: IndexMap<String, String> = IndexMap::new();
    for e in &plan.changed {
        if let Some(s) = sigs.get(&e.src) {
            done.insert(e.src.clone(), s.clone());
        }
    }
    for (k, v) in &plan.marks {
        let cur = py_int(manifest.get(k).map(String::as_str).unwrap_or("0"))?;
        let cur = match cur {
            Some(x) => x,
            None if manifest.get(k).map(|s| s.is_empty()).unwrap_or(false) => 0,
            None => return Err(Unsupported),
        };
        let new = py_int(v)?.ok_or(Unsupported)?;
        if cur < new {
            done.insert(k.clone(), v.clone());
        }
    }
    for e in &plan.changed {
        let k = format!("{DEST_PFX}{}", e.dest);
        if let Some(s) = sigs.get(&k) {
            done.insert(k, s.clone());
        }
    }
    for (k, v) in done {
        manifest.insert(k, v);
    }
    manifest.insert(MASKVER_KEY.into(), MASK_VER.into());
    set_cb(st, "manifest", obj_str(&manifest))?;
    let mode = match cfg_j.get("remote_tgz_prune") {
        None => "dry".to_string(),
        Some(v) => py_str(v)?.trim().to_lowercase(),
    };
    let dump_bad = dump_info.as_ref().map(dump_failed).unwrap_or(false);
    if warns.is_empty() && !dump_bad && !OFF_WORDS.contains(&mode.as_str()) {
        let keep = match cfg_j.get("remote_tgz_keep") {
            Some(v) if v.truthy() => int_of(v)?,
            _ => 3,
        };
        let pr = ctx
            .hooks
            .prune_remote_archives(&mirror, keep, mode == "on")?;
        if !pr.is_empty() {
            ctx.log(&format!(
                "periodic chat_backup: uzak tgz budama ({}): {} dosya",
                if mode == "on" {
                    "SİLİNDİ"
                } else {
                    "KURU ÇALIŞTIRMA"
                },
                pr.len()
            ));
        }
    }
    let mut ok = true;
    if let Some(di) = &dump_info {
        res.insert("dump".into(), di.clone());
        if dump_bad {
            ok = false;
            res.insert("ok".into(), Json::Bool(false));
        }
    }
    let mut msg = format!(
        "{} dosya yazıldı/gönderildi, {} sır maskelendi",
        written.len(),
        stats.redacted
    );
    if let Some(di) = &dump_info {
        let n = |k: &str| di.get(k).and_then(Json::as_i64).unwrap_or(0);
        msg.push_str(&format!(
            "; db dökümü {} db/{} dosya",
            n("dumped"),
            n("files")
        ));
        if !ok {
            let first = match di.get("errors") {
                Some(Json::Array(a)) if !a.is_empty() => py_str(&a[0])?,
                _ => py_str(di.get("raw_err").unwrap_or(&Json::Null))?,
            };
            msg.push_str(&format!("; DÖKÜM HATASI {first}"));
        }
    }
    if !stats.skipped_group.is_empty() {
        let r = format!(
            "{{{}}}",
            stats
                .skipped_group
                .iter()
                .map(|(g, n)| format!("{}: {n}", repr_str(g)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        msg.push_str(&format!("; repo'suz atlanan: {r}"));
    }
    if !warns.is_empty() {
        msg.push_str(&format!("; UYARI {}", warns.join("; ")));
    }
    res.insert("msg".into(), Json::Str(msg));
    if !warns.is_empty() {
        res.insert(
            "warnings".into(),
            Json::Array(warns.iter().map(|w| Json::Str(w.clone())).collect()),
        );
    }
    Ok(Json::Object(res))
}

/// `dump_info.get("errors") or dump_info.get("raw_err")` doğruluğu.
fn dump_failed(di: &Json) -> bool {
    di.get("errors").is_some_and(Json::truthy) || di.get("raw_err").is_some_and(Json::truthy)
}

fn set_cb(st: &mut Map, key: &str, val: Json) -> R<()> {
    let e = st
        .entry("chat_backup".into())
        .or_insert_with(|| Json::Object(Map::new()));
    match e {
        Json::Object(m) => {
            m.insert(key.into(), val);
            Ok(())
        }
        _ => Err(Unsupported),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_and_porcelain() {
        assert_eq!(literal("a[1].png"), ":(literal)a[1].png");
        assert_eq!(literal("ok.txt"), "ok.txt");
        assert_eq!(
            porcelain_z_paths("?? a b\0R  new\0old\0 M c\0"),
            vec!["a b", "new", "c"]
        );
    }

    #[test]
    fn parse_remote_cases() {
        assert_eq!(parse_remote("https://github.com/o/r.git").unwrap().1, "o/r");
        assert!(parse_remote("/tmp/x.git").is_none());
        assert_eq!(parse_remote("git@gitlab.com:o/r").unwrap().0, "gitlab");
    }

    #[test]
    fn own_removal_rules() {
        let td = tempfile::tempdir().unwrap();
        let repo = td.path().to_str().unwrap();
        let put = |n: &str, len: u64| {
            let f = std::fs::File::create(td.path().join(n)).unwrap();
            f.set_len(len).unwrap(); // seyrek dosya: 45 MiB yazılmaz
        };
        assert!(!own_removal(repo, "a"), "hiçbir biçimi yok: kaybolmuş");
        put("a.part000", 1);
        assert!(own_removal(repo, "a"), "bütün -> parçalar");
        put("b", 1);
        assert!(own_removal(repo, "b.part002"), "parçalar -> bütün");
        put("c.part000", CHUNK_MB * 1024 * 1024);
        put("c.part001", 5);
        assert!(own_removal(repo, "c.part002"), "daha az parça");
        assert!(
            !own_removal(repo, "c.part001"),
            "dizi içindeki parça kaybolmuş"
        );
        put("d.part000", CHUNK_MB * 1024 * 1024);
        assert!(
            !own_removal(repo, "d.part001"),
            "son parça tam dolu: devamı kaybolmuş olabilir"
        );
        assert!(!own_removal(repo, "x.part01"));
    }

    #[test]
    fn tails() {
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(trunc("abçdef", 3), "abç");
    }
}
