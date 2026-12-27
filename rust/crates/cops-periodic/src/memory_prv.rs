//! C7 dilim 8: `memory_prv` yürütücü çekirdeği (Python `commands/memory_backup.py` -prv kipi + `periodic.run_memory_prv`). Kayıtlı (roster) projelerin
//! Claude hafızası (`~/.claude/projects/*/memory/*.md`) YALNIZ public ya da "public olacak" işaretli projelerde kişisel `<ad>-prv` reposuna gider
//! (ayrı gitdir `~/.<ad>-docs.git`, work-tree = proje dizini, yalnız açık yolla `add`, iki remote). Ana repoya GİRMEZ (`.git/info/exclude`).
//! Dış dünya ([`Sys`]): git/gh/glab çağrıları tek arayüzden geçer; testler sahte `gh/glab` + gerçek `git` (yalnız geçici dizin) kullanır.
//! Sır taraması Python `SECRET_PATTERNS` ile aynı kalıplar; sır DEĞERİ hiçbir iletiye/hataya girmez (yalnız dosya adı + etiket).
//! Python'un istisna fırlatacağı kenarlar (okunamayan kaynak dizini, kısmi G/Ç hatası, geçersiz UTF-8 roster, tanınmayan işaret türü) burada
//! [`Unsupported`] verir: çağıran işi Python'a bırakır. Bu modül hiçbir işe/READY listesine bağlı DEĞİL (copsd bağı sonra).
use crate::schedule::Unsupported;
use cops_state::json::Json;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const NAME: &str = "memory_prv";
pub const OWNER: &str = "mfyuce";
/// Python `GITLAB_ONLY`.
pub const GITLAB_ONLY: [&str; 1] = ["iggy"];
/// Python `BACKUP_MSG`.
const BACKUP_MSG: &str = "chore(memory): Claude hafıza yedeği";
/// Python `UNTRACK_MSG`: "hafıza ana repodan çıkarıldı" commit'i bu iletiyle bulunur.
pub const UNTRACK_MSG: &str =
    "chore: Claude hafızası artık -prv reposunda (git rm --cached; geçmiş kalır)";

type R<T> = Result<T, Unsupported>;

/// Python `SECRET_PATTERNS` (sıra ve etiketler aynı). `\s` Python'da `\x1c-\x1f`i de kapsar: sınıfa açıkça eklendi.
static SECRETS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    let defs: [(&str, &str); 11] = [
        ("BEGIN PRIVATE KEY", r"BEGIN [A-Z ]*PRIVATE KEY"),
        ("sk-ant-", r"sk-ant-[A-Za-z0-9_\-]{8,}"),
        ("ghp_", r"ghp_[A-Za-z0-9]{20,}"),
        ("glpat-", r"glpat-[A-Za-z0-9_\-]{10,}"),
        ("AKIA", r"AKIA[0-9A-Z]{16}"),
        ("sk-or-", r"sk-or-[A-Za-z0-9_\-]{20,}"),
        ("evren_llm_", r"evren_llm_[A-Za-z0-9_\-]{20,}"),
        ("gsk_", r"gsk_[A-Za-z0-9]{20,}"),
        ("xai-", r"xai-[A-Za-z0-9]{20,}"),
        ("AIza", r"AIza[0-9A-Za-z_\-]{35}"),
        (
            "password=",
            r#"(?i)(?:password|passwd|pwd)[\s\x1c-\x1f]*[=:][\s\x1c-\x1f]*['"]?[^\s\x1c-\x1f'"<>$*]{4,}"#,
        ),
    ];
    defs.iter()
        .filter_map(|(l, p)| Regex::new(p).ok().map(|r| (*l, r)))
        .collect()
});

/// Python `scan_secrets`: `"<dosya>: <etiket>"` (dosya adına göre sıralı, kalıp sırasıyla). DEĞER dönmez.
pub fn scan_secrets(texts: &BTreeMap<String, String>) -> Vec<String> {
    let mut hits = Vec::new();
    for (name, text) in texts {
        for (label, rx) in SECRETS.iter() {
            if rx.is_match(text) {
                hits.push(format!("{name}: {label}"));
            }
        }
    }
    hits
}

/// Python `_run` yerine tek çıkış kapısı: `(rc, stdout)`; başlatılamaz/zaman aşımı = `(127, "")`. Asla panik/hata vermez.
pub trait Sys {
    fn run(&self, argv: &[String], cwd: Option<&Path>, timeout_secs: u64) -> (i32, String);
}

/// Gerçek süreç çalıştırıcı (stdin boş, stderr atılır). Zaman aşımında YALNIZ kendi başlattığı çocuk sonlandırılır.
pub struct RealSys;

impl Sys for RealSys {
    fn run(&self, argv: &[String], cwd: Option<&Path>, timeout_secs: u64) -> (i32, String) {
        let Some((bin, args)) = argv.split_first() else {
            return (127, String::new());
        };
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(c) = cwd {
            cmd.current_dir(c);
        }
        let Ok(mut child) = cmd.spawn() else {
            return (127, String::new());
        };
        let Some(mut out) = child.stdout.take() else {
            #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
            let _ = child.kill();
            let _ = child.wait();
            return (127, String::new());
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            match child.try_wait() {
                Ok(Some(st)) => {
                    let buf = rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
                    return (
                        st.code().unwrap_or(-1),
                        String::from_utf8_lossy(&buf).into_owned(),
                    );
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15))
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

/// Çalışma bağlamı: dış arayüz + `~` yerine geçen ev dizini (testte geçici dizin; gerçek `~/.claude`a dokunulmaz).
pub struct Ctx<'a> {
    pub sys: &'a dyn Sys,
    pub home: PathBuf,
}

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_string()).collect()
}

impl Ctx<'_> {
    fn run(&self, a: &[&str], cwd: Option<&Path>, timeout: u64) -> (i32, String) {
        self.sys.run(&v(a), cwd, timeout)
    }
    /// `git --git-dir=<gd> <args>` (Python `_g`).
    fn g(&self, gd: &Path, args: &[&str], cwd: Option<&Path>, timeout: u64) -> (i32, String) {
        let mut a = vec!["git".to_string(), format!("--git-dir={}", gd.display())];
        a.extend(args.iter().map(|s| (*s).to_string()));
        self.sys.run(&a, cwd, timeout)
    }
    pub fn projects_root(&self) -> PathBuf {
        self.home.join(".claude").join("projects")
    }
    pub fn roster_path(&self) -> PathBuf {
        self.home.join(".claude/claudeops/roster.tsv")
    }
    pub fn created_log(&self) -> PathBuf {
        self.home.join(".claude/claudeops/memory-prv-created.log")
    }
    fn mirror_root(&self) -> PathBuf {
        self.home
            .join(".claude/claudeops/backups/chat-mirror/claude-projects")
    }
    /// Python `gitdir_of`.
    pub fn gitdir_of(&self, name: &str) -> PathBuf {
        self.home.join(format!(".{name}-docs.git"))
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

/// Python `os.path.realpath` (kesin değil): var olan en uzun önek çözülür, kalanı sözcüksel birleştirilir.
pub fn realpath(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut norm = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                norm.pop();
            }
            Component::CurDir => {}
            o => norm.push(o.as_os_str()),
        }
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = norm.clone();
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            let mut r = c;
            for t in tail.iter().rev() {
                r.push(t);
            }
            return r;
        }
        match (cur.file_name().map(|f| f.to_os_string()), cur.parent()) {
            (Some(f), Some(par)) => {
                tail.push(f);
                cur = par.to_path_buf();
            }
            _ => return norm,
        }
    }
}

/// Python `slug`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut in_bad = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            in_bad = false;
        } else if !in_bad {
            out.push('-');
            in_bad = true;
        }
    }
    let t = out.trim_matches('-');
    if t.is_empty() {
        "proje".into()
    } else {
        t.into()
    }
}

/// Python `targets_for`.
pub fn targets_for(name: &str) -> Vec<&'static str> {
    if GITLAB_ONLY.contains(&name) {
        vec!["gitlab"]
    } else {
        vec!["origin", "gitlab"]
    }
}

static REMOTE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:https?://(?:[^@/]+@)?|ssh://git@|git@)(github\.com|gitlab\.com)[:/]+(.+?)(?:\.git)?/?$").ok()
});

/// Python `parse_remote`: (`github`|`gitlab`, `sahip/ad`) ya da None (başka host = şirket içi/bilinmeyen).
pub fn parse_remote(url: &str) -> Option<(&'static str, String)> {
    let c = REMOTE_RE.as_ref()?.captures(url.trim())?;
    let kind = if &c[1] == "github.com" {
        "github"
    } else {
        "gitlab"
    };
    Some((kind, c[2].to_string()))
}

/// Python `remotes_of`: `git remote -v` push satırları, ad -> url (ilk görülme sırası).
pub fn remotes_of(cx: &Ctx, repo: &Path) -> Vec<(String, String)> {
    let (rc, out) = cx.run(&["git", "remote", "-v"], Some(repo), 60);
    let mut res: Vec<(String, String)> = Vec::new();
    if rc == 0 {
        for ln in out.lines() {
            let parts: Vec<&str> = ln.split_whitespace().collect();
            if parts.len() >= 2 && ln.trim_end().ends_with("(push)") {
                match res.iter_mut().find(|(n, _)| n == parts[0]) {
                    Some(e) => e.1 = parts[1].to_string(),
                    None => res.push((parts[0].to_string(), parts[1].to_string())),
                }
            }
        }
    }
    res
}

/// Python `visibility_of`: "private" | "public" | None (sorgu başarısız/belirsiz). GitLab `internal` = private.
pub fn visibility_of(cx: &Ctx, kind: &str, path: &str) -> Option<&'static str> {
    let (rc, out) = if kind == "github" {
        cx.run(
            &["gh", "repo", "view", path, "--json", "visibility"],
            None,
            60,
        )
    } else {
        cx.run(&["glab", "repo", "view", path, "-F", "json"], None, 60)
    };
    if rc != 0 {
        return None;
    }
    let j = Json::parse(&out).ok()?;
    let s = j
        .as_object()?
        .get("visibility")?
        .as_str()?
        .trim()
        .to_lowercase();
    match s.as_str() {
        "internal" | "private" => Some("private"),
        "public" => Some("public"),
        _ => None,
    }
}

/// Python `is_private`: `None` YALNIZ görünürlük "private" okunduysa ("internal" DEĞİL); değilse ileti için neden.
fn private_block(cx: &Ctx, kind: &str, path: &str) -> Option<String> {
    let (rc, out) = if kind == "github" {
        cx.run(
            &["gh", "repo", "view", path, "--json", "visibility"],
            None,
            60,
        )
    } else {
        cx.run(&["glab", "repo", "view", path, "-F", "json"], None, 60)
    };
    if rc != 0 {
        return Some(format!(
            "sorgu başarısız rc={rc}: ağ/DNS ya da giriş olabilir"
        ));
    }
    let v = Json::parse(&out)
        .ok()
        .and_then(|j| {
            Some(
                j.as_object()?
                    .get("visibility")?
                    .as_str()?
                    .trim()
                    .to_lowercase(),
            )
        })
        .filter(|s| !s.is_empty());
    match v.as_deref() {
        None => Some("yanıt okunamadı".into()),
        Some("private") => None,
        Some(o) => Some(format!(
            "görünürlük {}",
            o.chars().take(20).collect::<String>()
        )),
    }
}

/// Python `_push_block`: `rn`ye itmenin engeli ya da boş. git'in GERÇEKTEN iteceği her adres (`get-url --push`) tanınmalı ve şu
/// an "private" okunmalı; doğrulanamayan hedef engeldir (hafıza herkese açık bir repoya gitmesin).
fn push_block(cx: &Ctx, gd: &Path, repo: &Path, rn: &str) -> String {
    let (rc, out) = cx.g(
        gd,
        &["remote", "get-url", "--push", "--all", rn],
        Some(repo),
        60,
    );
    let urls: Vec<&str> = if rc == 0 {
        out.split_whitespace().collect()
    } else {
        Vec::new()
    };
    if urls.is_empty() {
        return "itme adresi okunamadı".into();
    }
    for url in urls {
        let Some((kind, path)) = parse_remote(url) else {
            return "bilinmeyen host, private doğrulanamadı".into();
        };
        if let Some(why) = private_block(cx, kind, &path) {
            return format!("{kind} {path} private doğrulanamadı ({why})");
        }
    }
    String::new()
}

/// Python `_merge_prv_remote`: uzak main ileride/ayrıksa HEAD'e birleştirir (rebase/force YOK). Boş = push edilebilir, dolu = neden
/// elle gerekiyor. Uzaktaki değişiklik `memory/` dışına taşıyorsa çalışma ağacına dokunulmaz.
fn merge_prv_remote(cx: &Ctx, gd: &Path, rn: &str, repo: &Path) -> String {
    let g = |args: &[&str], timeout: u64| cx.g(gd, args, Some(repo), timeout);
    if g(&["fetch", "-q", rn, "main"], 120).0 != 0 {
        return String::new(); // uzak dal yok/erişilemiyor: push kendi başına sonucu söyler
    }
    let (rc, out) = g(&["rev-parse", "-q", "--verify", "FETCH_HEAD"], 60);
    let tip = out.trim();
    if rc != 0 || tip.is_empty() {
        return String::new();
    }
    if g(&["merge-base", "--is-ancestor", tip, "HEAD"], 60).0 != 1 {
        return String::new();
    }
    let (rc, base) = g(&["merge-base", "HEAD", tip], 60);
    if rc != 0 || base.trim().is_empty() {
        return "uzak ileride, elle birleştir (ortak geçmiş yok)".into();
    }
    let (rc, names) = g(
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            base.trim(),
            tip,
        ],
        60,
    );
    if rc != 0
        || names
            .split('\0')
            .any(|n| !n.is_empty() && !n.starts_with("memory/"))
    {
        return "uzak ileride, elle birleştir (memory/ dışında değişiklik var)".into();
    }
    if g(&["merge", "-q", "--no-edit", tip], 60).0 != 0 {
        if g(&["rev-parse", "-q", "--verify", "MERGE_HEAD"], 60).0 == 0 {
            g(&["merge", "--abort"], 60);
        }
        return "uzak ileride, elle birleştir (merge yapılamadı)".into();
    }
    String::new()
}

/// Python `public_marks` sonrası: ayar sözlüğü (`memory_prv_public`) -> ad -> "on" | özel -prv adı. Sözlük değilse boş.
/// Python `str(v)`nin kesin bilinmeyen biçimleri (kayan nokta, liste, sözlük) [`Unsupported`].
pub fn marks_from_json(raw: Option<&Json>) -> R<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let Some(Json::Object(m)) = raw else {
        return Ok(out);
    };
    for (k, val) in m.iter() {
        let s = match val {
            Json::Str(s) => s.clone(),
            Json::Int(i) => i.to_string(),
            Json::Bool(true) => "True".into(),
            Json::Bool(false) => "False".into(),
            Json::Null => "None".into(),
            _ => return Err(Unsupported),
        };
        out.insert(k.clone(), s);
    }
    Ok(out)
}

/// Python `roster_cwds`: `roster.tsv` -> realpath(cwd) -> ad. Eksik/okunamayan dosya = boş; geçersiz UTF-8 = [`Unsupported`].
pub fn roster_cwds(cx: &Ctx, path: Option<&Path>) -> R<BTreeMap<PathBuf, String>> {
    let mut res = BTreeMap::new();
    let p = path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| cx.roster_path());
    let Ok(bytes) = std::fs::read(&p) else {
        return Ok(res);
    };
    let text = String::from_utf8(bytes).map_err(|_| Unsupported)?;
    for ln in text.split_inclusive('\n') {
        if ln.starts_with('#') || ln.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = ln.trim_end_matches('\n').split('\t').collect();
        if parts.len() >= 2 && !parts[1].trim().is_empty() {
            res.insert(
                realpath(&cx.expanduser(parts[1].trim())),
                parts[0].trim().to_string(),
            );
        }
    }
    Ok(res)
}

fn cwd_from_dir(dir: &Path) -> String {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, fp) in files {
        let Ok(bytes) = std::fs::read(&fp) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for line in text.split_inclusive('\n').take(30) {
            let Ok(j) = Json::parse(line) else { continue };
            if let Some(c) = j
                .as_object()
                .and_then(|o| o.get("cwd"))
                .and_then(Json::as_str)
            {
                if !c.trim().is_empty() {
                    return c.trim().to_string();
                }
            }
        }
    }
    String::new()
}

/// Python `read_cwd`: transkriptlerin ilk satırlarındaki `cwd`; yoksa sohbet aynasındaki aynı kodlanmış adlı dizinden; yoksa "".
pub fn read_cwd(cx: &Ctx, projdir: &Path) -> String {
    let c = cwd_from_dir(projdir);
    if !c.is_empty() {
        return c;
    }
    let Some(base) = projdir.file_name() else {
        return String::new();
    };
    let mirror = cx.mirror_root().join(base);
    if mirror.is_dir() {
        return cwd_from_dir(&mirror);
    }
    String::new()
}

/// Python `changed_files`: (kaynak `*.md` -> metin, hedefte farklı/yeni dosya adları). `README.md` alınmaz. Kaynak dizini okunamazsa [`Unsupported`].
pub fn changed_files(memdir: &Path, dest: &Path) -> R<(BTreeMap<String, String>, Vec<String>)> {
    let mut names: Vec<String> = std::fs::read_dir(memdir)
        .map_err(|_| Unsupported)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut texts = BTreeMap::new();
    let mut changed = Vec::new();
    for f in names {
        let src = memdir.join(&f);
        if !f.ends_with(".md") || f == "README.md" || !src.is_file() {
            continue;
        }
        let bytes = std::fs::read(&src).map_err(|_| Unsupported)?;
        texts.insert(f.clone(), String::from_utf8_lossy(&bytes).into_owned());
        let same = std::fs::read(dest.join(&f))
            .map(|d| d == bytes)
            .unwrap_or(false);
        if !same {
            changed.push(f);
        }
    }
    Ok((texts, changed))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Skip,
    Remote,
    Private,
}

/// Python plan/uygulama kaydı (`ent` sözlüğü).
#[derive(Debug, Clone)]
pub struct Ent {
    pub proj: String,
    pub memdir: PathBuf,
    pub status: Status,
    pub reason: String,
    pub actions: Vec<String>,
    pub cwd: Option<String>,
    pub roster_name: Option<String>,
    pub flagged: bool,
    pub why: String,
    pub name: Option<String>,
    pub repo: Option<PathBuf>,
    pub has_repo: bool,
    pub prv: String,
    pub gitdir: PathBuf,
    pub targets: Vec<&'static str>,
    pub remotes: Vec<(String, String)>,
    pub company: bool,
    pub tracked: Vec<String>,
    /// Ana repodaki `memory/` altında hafıza kopyası OLMAYAN yollar (doluysa projeye hiç dokunulmaz).
    pub foreign: Vec<String>,
    /// Hafıza repodan çıkarılmış ama en az bir uzağa itilememiş.
    pub untrack_unpushed: bool,
    /// "yeni" | "var"
    pub prv_state: String,
    /// (kind, repo adı, uzakta var mı)
    pub creates: Vec<(String, String, bool)>,
    pub changed: Vec<String>,
    /// Kaynaktaki bütün `*.md` adları (sıralı).
    pub names: Vec<String>,
    pub readme_changed: bool,
    pub result: Option<String>,
}

impl Ent {
    fn new(projdir: &Path, memdir: &Path) -> Ent {
        Ent {
            proj: projdir
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            memdir: memdir.to_path_buf(),
            status: Status::Skip,
            reason: String::new(),
            actions: Vec::new(),
            cwd: None,
            roster_name: None,
            flagged: false,
            why: String::new(),
            name: None,
            repo: None,
            has_repo: false,
            prv: String::new(),
            gitdir: PathBuf::new(),
            targets: Vec::new(),
            remotes: Vec::new(),
            company: false,
            tracked: Vec::new(),
            foreign: Vec::new(),
            untrack_unpushed: false,
            prv_state: String::new(),
            creates: Vec::new(),
            changed: Vec::new(),
            names: Vec::new(),
            readme_changed: false,
            result: None,
        }
    }
    fn skip(mut self, why: impl Into<String>) -> Ent {
        self.reason = why.into();
        self
    }
}

/// Python `_is_our_readme`: `memory/README.md` bu aracın yazdığı mı.
fn is_our_readme(text: &str) -> bool {
    text.trim_start().starts_with("# Claude hafıza yedeği")
}

/// Python `_is_deleted_copy`: hafıza dizininden silinmiş bir dosyanın eski kopyası mı: üst düzey `.md` ve ona dokunan HER commit
/// bu aracın yedek commit'i.
fn is_deleted_copy(cx: &Ctx, repo: &Path, path: &str) -> bool {
    let rel = path.strip_prefix("memory/").unwrap_or(path);
    if !path.ends_with(".md") || rel.contains('/') {
        return false;
    }
    let spec = format!(":(literal){path}");
    let (rc, out) = cx.run(
        &["git", "log", "--format=%s", "HEAD", "--", &spec],
        Some(repo),
        60,
    );
    rc == 0 && !out.is_empty() && out.lines().all(|s| s == BACKUP_MSG)
}

/// Python `_foreign_tracked`: ana repoda izlenen `memory/` yollarından hafıza kopyası OLMAYANLAR: hafıza dizininde adı geçen
/// `.md`ler, kaynağı sonradan silinmiş yedek kopyaları (`is_deleted_copy`) ve bizim README kopyadır. Biri bile yabancıysa klasör
/// projenin kendi kaynağıdır.
fn foreign_tracked(
    cx: &Ctx,
    repo: &Path,
    tracked: &[String],
    names: &BTreeMap<String, String>,
) -> Vec<String> {
    let ours = |path: &String| {
        let rel = path.strip_prefix("memory/").unwrap_or(path);
        if names.contains_key(rel) {
            return true;
        }
        if rel == "README.md" {
            let (rc, txt) = cx.run(&["git", "show", ":memory/README.md"], Some(repo), 60);
            if rc == 0 && is_our_readme(&txt) {
                return true;
            }
        }
        is_deleted_copy(cx, repo, path)
    };
    tracked.iter().filter(|p| !ours(p)).cloned().collect()
}

/// `git --git-dir=<gd> <head...> -- <paths...>`.
fn g_paths(cx: &Ctx, gd: &Path, repo: &Path, head: &[&str], paths: &[String]) -> (i32, String) {
    let mut a = head.to_vec();
    a.push("--");
    a.extend(paths.iter().map(String::as_str));
    cx.g(gd, &a, Some(repo), 120)
}

/// Python `_prv_dirty`: -prv'nin HEAD'inde çalışma ağacındaki haliyle bulunmayan hafıza yolları (yeni/değişmiş, önceki koşuda
/// commit'lenememiş dahil). Yalnız hafıza dizinindeki adlar ve bizim README.
fn prv_dirty(cx: &Ctx, gd: &Path, repo: &Path, names: &[String]) -> Vec<String> {
    let dest = repo.join("memory");
    let mut paths: Vec<String> = names
        .iter()
        .filter(|f| dest.join(f).is_file())
        .map(|f| format!("memory/{f}"))
        .collect();
    let ours = std::fs::read(dest.join("README.md"))
        .is_ok_and(|b| is_our_readme(&String::from_utf8_lossy(&b)));
    if ours {
        paths.push("memory/README.md".into());
    }
    if paths.is_empty() {
        return paths;
    }
    let ls = ["ls-tree", "-r", "-z", "--name-only", "HEAD", "--", "memory"];
    let (rc, have) = cx.g(gd, &ls, Some(repo), 120);
    if rc != 0 {
        return paths; // henüz hiç commit yok
    }
    let have: HashSet<&str> = have.split('\0').collect();
    let (rc, diff) = g_paths(cx, gd, repo, &["diff", "--name-only", "-z", "HEAD"], &paths);
    let diff: HashSet<&str> = diff.split('\0').collect();
    paths
        .iter()
        .filter(|x| rc != 0 || !have.contains(x.as_str()) || diff.contains(x.as_str()))
        .cloned()
        .collect()
}

/// Python `_prv_behind`: HEAD'i içermeyen (ya da okunamayan) -prv uzakları: gerçek uzak ref'e bakılır, yerel izleme ref'ine değil.
fn prv_behind(
    cx: &Ctx,
    gd: &Path,
    repo: &Path,
    remotes: &[&'static str],
    head: &str,
) -> Vec<&'static str> {
    let has_head = |rn: &str| {
        let (rc, ls) = cx.g(gd, &["ls-remote", rn, "refs/heads/main"], Some(repo), 60);
        let sha = ls.split_whitespace().next().filter(|_| rc == 0);
        let Some(sha) = sha else { return false };
        if sha == head {
            return true;
        }
        // uzak ileride olabilir (başka makine itmiş): HEAD onun atasıysa itilecek bir şey yok
        let fetch = ["fetch", "-q", rn, "refs/heads/main"];
        cx.g(gd, &fetch, Some(repo), 120).0 == 0
            && cx
                .g(
                    gd,
                    &["merge-base", "--is-ancestor", head, sha],
                    Some(repo),
                    120,
                )
                .0
                == 0
    };
    remotes.iter().copied().filter(|rn| !has_head(rn)).collect()
}

/// Python `_untrack_commit`: `rng` içindeki en yeni "hafıza repodan çıkarıldı" commit'i; yoksa ya da aralık çözülemezse boş dize.
fn untrack_commit(cx: &Ctx, repo: &Path, rng: &str) -> String {
    let grep = format!("--grep={UNTRACK_MSG}");
    let (rc, out) = cx.run(
        &[
            "git",
            "log",
            "-1",
            "--format=%H",
            "--fixed-strings",
            &grep,
            rng,
            "--",
        ],
        Some(repo),
        60,
    );
    if rc == 0 {
        out.trim().to_string()
    } else {
        String::new()
    }
}

/// Ana reponun üzerinde olduğu dal; detached HEAD'de `None`.
fn branch_of(cx: &Ctx, repo: &Path) -> Option<String> {
    let (rc, br) = cx.run(
        &["git", "symbolic-ref", "--short", "-q", "HEAD"],
        Some(repo),
        60,
    );
    (rc == 0).then(|| br.trim().to_string())
}

/// Python `_untrack_unpushed`: çıkarma commit'i yerelde olup bir uzağın (yerel izleme ref'ine göre) almadığı durum var mı. Ağsız; kesin
/// karar itmeden önce.
fn untrack_unpushed(cx: &Ctx, repo: &Path, remotes: &[(String, String)]) -> bool {
    let Some(br) = branch_of(cx, repo) else {
        return false;
    };
    if untrack_commit(cx, repo, "HEAD").is_empty() {
        return false;
    }
    remotes.iter().any(|(rn, _)| {
        let r = format!("refs/remotes/{rn}/{br}");
        cx.run(&["git", "rev-parse", "-q", "--verify", &r], Some(repo), 60)
            .0
            != 0
            || !untrack_commit(cx, repo, &format!("{r}..HEAD")).is_empty()
    })
}

/// Python `_push_untrack`: çıkarma commit'ini (daha sonraki yerel commit'leri DEĞİL) almamış uzaklara iter. Dönüş: hâlâ hafızayı gösteren
/// uzaklar.
fn push_untrack(cx: &Ctx, repo: &Path, remotes: &[(String, String)]) -> Vec<String> {
    let Some(br) = branch_of(cx, repo) else {
        return vec!["detached HEAD".into()];
    };
    let r = format!("refs/heads/{br}");
    let mut bad = Vec::new();
    for (rn, _) in remotes {
        let (rc, ls) = cx.run(&["git", "ls-remote", rn, &r], Some(repo), 60);
        if rc == 0 && ls.trim().is_empty() {
            continue; // dal uzakta hiç yok: orada hafıza da yok, yerel dalı yayımlama
        }
        if rc != 0 || cx.run(&["git", "fetch", "-q", rn, &r], Some(repo), 120).0 != 0 {
            bad.push(format!("{rn}: okunamadı"));
            continue;
        }
        let sha = untrack_commit(cx, repo, "FETCH_HEAD..HEAD");
        if !sha.is_empty()
            && cx
                .run(&["git", "push", rn, &format!("{sha}:{r}")], Some(repo), 120)
                .0
                != 0
        {
            bad.push(format!("{rn}: push"));
        }
    }
    bad
}

/// Python `_remote_repo_exists`: Some(true/false); sorgu belirsizse None (oluşturma denenmez).
pub fn remote_repo_exists(cx: &Ctx, kind: &str, name: &str) -> Option<bool> {
    let full = format!("{OWNER}/{name}");
    let (rc, out) = if kind == "github" {
        cx.run(&["gh", "repo", "view", &full, "--json", "name"], None, 60)
    } else {
        cx.run(&["glab", "repo", "view", &full, "-F", "json"], None, 60)
    };
    if rc == 0 && !out.trim().is_empty() {
        return Some(true);
    }
    let (rc2, out2) = if kind == "github" {
        cx.run(&["gh", "api", "user", "-q", ".login"], None, 60)
    } else {
        cx.run(&["glab", "api", "user"], None, 60)
    };
    if rc2 == 0 && !out2.trim().is_empty() {
        Some(false)
    } else {
        None
    }
}

/// Python `PRV_README`.
fn prv_readme(name: &str, src: &Path) -> String {
    format!(
        "# Claude hafıza yedeği ({name})\n\nBu dizin Claude'un bu projeye ait hafıza dosyalarının (`*.md`) YEDEĞİDİR; `py/cops memory-backup --apply` yazar.\nAsıl yol (kaynak): `{src}`\n\nGeri yükleme: `mkdir -p \"{src}\" && cp memory/*.md \"{src}/\"` (README.md hariç). Sır içermez (yedekleme öncesi taranır).\n",
        src = src.display()
    )
}

/// Python `plan_prv`: salt-okunur planlama (`gh/glab` sorguları dışında yan etki yok).
pub fn plan_prv(
    cx: &Ctx,
    memdir: &Path,
    roster: &BTreeMap<PathBuf, String>,
    marks: &BTreeMap<String, String>,
) -> R<Ent> {
    let projdir = memdir.parent().unwrap_or(memdir);
    let mut ent = Ent::new(projdir, memdir);
    let cwd = read_cwd(cx, projdir);
    if cwd.is_empty() {
        return Ok(ent.skip("cwd bulunamadı"));
    }
    ent.cwd = Some(cwd.clone());
    let rcwd = realpath(Path::new(&cwd));
    let Some(rname) = roster.get(&rcwd) else {
        return Ok(ent.skip("roster dışı"));
    };
    ent.roster_name = Some(rname.clone());
    if !Path::new(&cwd).is_dir() {
        ent.status = Status::Remote;
        ent.reason =
            "uzak proje (dizin bu makinede yok): hafıza oradaki ~/.claude/projects altında".into();
        return Ok(ent);
    }
    let (texts, _) = changed_files(memdir, &Path::new(&cwd).join("memory"))?;
    if texts.is_empty() {
        return Ok(ent.skip("kaynak boş"));
    }
    let (rc, top) = cx.run(
        &["git", "rev-parse", "--show-toplevel"],
        Some(Path::new(&cwd)),
        60,
    );
    let has_repo = rc == 0 && !top.trim().is_empty();
    let mark = marks.get(rname);
    let flagged = mark.is_some();
    ent.flagged = flagged;
    if !flagged {
        // Sahip kuralı (13 Kas): -prv yalnız public repolar ve "public olacak" işaretliler için; private repoda hafıza DOKUNULMAZ.
        let mut vis: Vec<&str> = Vec::new();
        if has_repo {
            for (_rn, url) in remotes_of(cx, &rcwd) {
                match parse_remote(&url) {
                    None => vis.push("private"),
                    Some((k, p)) => vis.push(visibility_of(cx, k, &p).unwrap_or("belirsiz")),
                }
            }
        }
        if vis.contains(&"belirsiz") {
            return Ok(ent.skip("görünürlük doğrulanamadı (gh/glab): sahibe bildir"));
        }
        if !vis.contains(&"public") {
            ent.status = Status::Private;
            ent.reason =
                "private/yerel repo: -prv gerekmez, hafıza repoda kalır (dokunulmaz)".into();
            return Ok(ent);
        }
        ent.why = "public repo".into();
    } else {
        ent.why = "public olacak işareti".into();
    }
    let hits = scan_secrets(&texts);
    if !hits.is_empty() {
        return Ok(ent.skip(format!("sır taraması: {} (sahibe bildir)", hits.join("; "))));
    }
    let mut name = slug(
        &rcwd
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    match mark.map(String::as_str) {
        Some(m) if !m.is_empty() && m != "on" => name = slug(m.strip_suffix("-prv").unwrap_or(m)),
        Some(_) if name == "v1" || name == "v2" => name = slug(rname),
        _ => {}
    }
    if has_repo && realpath(Path::new(top.trim())) != rcwd {
        return Ok(ent.skip("cwd repo kökü değil (üst repo var): sahibe bildir"));
    }
    ent.prv = format!("{name}-prv");
    ent.gitdir = cx.gitdir_of(&name);
    ent.targets = targets_for(&name);
    ent.name = Some(name);
    ent.repo = Some(rcwd.clone());
    ent.has_repo = has_repo;
    let mut acts: Vec<String> = Vec::new();
    if has_repo {
        let rems = remotes_of(cx, &rcwd);
        ent.company = rems.iter().any(|(_, u)| parse_remote(u).is_none());
        ent.remotes = rems;
        let excluded = std::fs::read(rcwd.join(".git/info/exclude"))
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .lines()
                    .any(|l| matches!(l.trim(), "/memory/" | "/memory" | "memory/"))
            })
            .unwrap_or(false);
        if !excluded {
            acts.push("exclude /memory/".into());
        }
        let (rc, tracked) = cx.run(&["git", "ls-files", "-z", "--", "memory"], Some(&rcwd), 60);
        ent.tracked = if rc == 0 {
            tracked
                .split('\0')
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect()
        } else {
            Vec::new()
        };
        ent.foreign = foreign_tracked(cx, &rcwd, &ent.tracked, &texts);
        if !ent.foreign.is_empty() {
            // repodan çıkarma, exclude ve kopyalama projenin kendi dosyalarına zarar verir: hiçbirini yapma
            let why = format!(
                "ana repodaki memory/ hafıza kopyası değil ({} yabancı dosya: {}): dokunulmadı, sahibe bildir",
                ent.foreign.len(),
                ent.foreign[..ent.foreign.len().min(3)].join(", ")
            );
            return Ok(ent.skip(why));
        }
        if !ent.tracked.is_empty() {
            acts.push(format!(
                "git rm --cached memory ({} dosya; geçmiş kalır{})",
                ent.tracked.len(),
                if ent.company {
                    ", ŞİRKET repo: itme YOK"
                } else {
                    ", push"
                }
            ));
        } else if !ent.company && untrack_unpushed(cx, &rcwd, &ent.remotes) {
            ent.untrack_unpushed = true;
            acts.push("önceki koşuda itilememiş untrack commit'i -> push".into());
        }
    }
    let gd = ent.gitdir.clone();
    if gd.is_dir() {
        let (rc, wt) = cx.g(&gd, &["config", "core.worktree"], None, 120);
        if rc != 0 || realpath(Path::new(wt.trim())) != rcwd {
            return Ok(ent.skip(format!(
                "{} başka bir work-tree'ye bağlı: sahibe bildir",
                gd.display()
            )));
        }
        let (_, rem) = cx.g(&gd, &["remote"], None, 120);
        let have: HashSet<&str> = rem.split_whitespace().collect();
        if !ent.targets.iter().all(|t| have.contains(t)) {
            let why = format!(
                "{} gerekli remote'lara ({}) sahip değil: sahibe bildir",
                gd.display(),
                ent.targets.join("+")
            );
            return Ok(ent.skip(why));
        }
        ent.prv_state = "var".into();
    } else {
        ent.prv_state = "yeni".into();
        acts.push(format!("gitdir {}", gd.display()));
        for kind in ["github", "gitlab"] {
            if kind == "github" && !ent.targets.contains(&"origin") {
                continue;
            }
            let Some(ex) = remote_repo_exists(cx, kind, &ent.prv) else {
                return Ok(ent.skip(format!(
                    "{kind} oturumu/durumu doğrulanamadı (oluşturma denenmez)"
                )));
            };
            acts.push(format!(
                "{kind} {OWNER}/{} {}",
                ent.prv,
                if ex {
                    "mevcut: remote ekle"
                } else {
                    "OLUŞTUR (private)"
                }
            ));
            ent.creates.push((kind.to_string(), ent.prv.clone(), ex));
        }
    }
    let dest = rcwd.join("memory");
    let (texts, changed) = changed_files(memdir, &dest)?;
    ent.changed = changed;
    ent.names = texts.into_keys().collect();
    ent.readme_changed = !dest.join("README.md").is_file();
    if !ent.changed.is_empty() || ent.readme_changed {
        acts.push(format!(
            "{} dosya{} -> commit + push (iki remote)",
            ent.changed.len(),
            if ent.readme_changed { " + README" } else { "" }
        ));
    }
    if ent.prv_state == "var" {
        let left = prv_dirty(cx, &gd, &rcwd, &ent.names)
            .iter()
            .filter(|x| !ent.changed.iter().any(|c| x["memory/".len()..] == *c))
            .count();
        if left > 0 {
            acts.push(format!(
                "önceki koşudan commit'lenmemiş {left} dosya -> commit + push"
            ));
        }
        let unpushed = ent.targets.iter().any(|rn| {
            let rng = format!("{rn}/main..HEAD");
            let (_, n) = cx.g(&gd, &["rev-list", "--count", &rng], Some(&rcwd), 120);
            !matches!(n.trim(), "0" | "")
        });
        if unpushed {
            acts.push("önceki koşudan itilmemiş commit -> push".into());
        }
    }
    ent.actions = acts;
    ent.status = Status::Ok;
    Ok(ent)
}

fn local_stamp() -> String {
    // SAFETY: localtime_r/strftime yalnız yerel yığın tamponlarına yazar.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
        let mut buf = [0u8; 64];
        let fmt = b"%Y-%m-%d %H:%M:%S\0";
        let n = libc::strftime(buf.as_mut_ptr().cast(), buf.len(), fmt.as_ptr().cast(), &tm);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
}

fn write_file(p: &Path, data: &[u8]) -> R<()> {
    std::fs::write(p, data).map_err(|_| Unsupported)
}

/// Python `apply_prv`: planı uygular; sonuç metni (hata `HATA:` ile başlar). Yalnız açık yollar `add` edilir (asla -A).
/// Python'un istisna fırlatacağı G/Ç hataları (dizin/dosya yazılamadı) [`Unsupported`].
pub fn apply_prv(cx: &Ctx, ent: &Ent) -> R<String> {
    let (Some(repo), Some(name)) = (ent.repo.as_deref(), ent.name.as_deref()) else {
        return Err(Unsupported);
    };
    let mut msgs: Vec<&str> = Vec::new();
    // hafızayı hâlâ gösteren ana repo uzakları: yedek yine alınır, sonuç HATA olur
    let mut main_bad: Vec<String> = Vec::new();
    if ent.has_repo {
        let exc_dir = repo.join(".git").join("info");
        if ent.actions.iter().any(|a| a == "exclude /memory/") {
            std::fs::create_dir_all(&exc_dir).map_err(|_| Unsupported)?;
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(exc_dir.join("exclude"))
                .map_err(|_| Unsupported)?;
            f.write_all(b"\n/memory/\n").map_err(|_| Unsupported)?;
        }
        if !ent.tracked.is_empty() {
            if !ent.company && branch_of(cx, repo).is_none() {
                return Ok("HATA: ana repo dal üzerinde değil (detached HEAD), untrack yapılmadı (sahibe bildir)".into());
            }
            let (rc, staged) = cx.run(&["git", "diff", "--cached", "--name-only"], Some(repo), 60);
            if rc != 0 || !staged.trim().is_empty() {
                return Ok("HATA: ana repoda hazırlanmış (staged) değişiklik var, untrack yapılmadı (sahibe bildir)".into());
            }
            let (rc, _) = cx.run(
                &["git", "rm", "-r", "--cached", "-q", "--", "memory"],
                Some(repo),
                60,
            );
            if rc != 0 {
                return Ok("HATA: git rm --cached".into());
            }
            let (rc, _) = cx.run(&["git", "commit", "-m", UNTRACK_MSG], Some(repo), 60);
            if rc != 0 {
                // indekste bırakma: sonraki koşu "izlenmiyor" sanıp vazgeçer
                cx.run(&["git", "reset", "-q", "--", "memory"], Some(repo), 60);
                return Ok("HATA: untrack commit".into());
            }
            if ent.company {
                msgs.push("şirket repo: untrack commit YEREL, itilmedi (sahibe bildir)");
            }
        }
        if (!ent.tracked.is_empty() || ent.untrack_unpushed) && !ent.company {
            main_bad = push_untrack(cx, repo, &ent.remotes);
        }
    }
    let res = apply_prv_repo(cx, ent, repo, name, &msgs)?;
    if main_bad.is_empty() {
        return Ok(res);
    }
    Ok(format!(
        "HATA: hafıza ana repodan kaldırıldı ama itilemedi, uzakta hâlâ görünüyor ({}); -prv: {res}",
        main_bad.join(", ")
    ))
}

/// Python `_apply_prv_repo`: `apply_prv`nin -prv ayağı: gerekirse repo/gitdir oluştur, kopyala, commit, it, doğrula.
fn apply_prv_repo(cx: &Ctx, ent: &Ent, repo: &Path, name: &str, msgs: &[&str]) -> R<String> {
    let gd = ent.gitdir.as_path();
    if ent.prv_state == "yeni" {
        for (kind, rname, exists) in &ent.creates {
            if *exists {
                continue;
            }
            let full = format!("{OWNER}/{rname}");
            let (rc, _) = if kind == "github" {
                cx.run(&["gh", "repo", "create", &full, "--private"], None, 120)
            } else {
                cx.run(&["glab", "repo", "create", rname, "--private"], None, 120)
            };
            if rc != 0 {
                return Ok(format!("HATA: {kind} repo oluşturulamadı"));
            }
            if let Some(dir) = cx.created_log().parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(cx.created_log())
            {
                let _ = writeln!(f, "{} {kind} {full}", local_stamp());
            }
        }
        let gds = gd.display().to_string();
        let (rc, _) = cx.run(
            &["git", "init", "-q", "--bare", "-b", "main", &gds],
            None,
            60,
        );
        if rc != 0 {
            return Ok("HATA: git init".into());
        }
        let repo_s = repo.display().to_string();
        cx.g(gd, &["config", "core.bare", "false"], None, 120);
        cx.g(gd, &["config", "core.worktree", &repo_s], None, 120);
        cx.g(
            gd,
            &["config", "status.showUntrackedFiles", "no"],
            None,
            120,
        );
        if ent.targets.contains(&"origin") {
            cx.g(
                gd,
                &[
                    "remote",
                    "add",
                    "origin",
                    &format!("git@github.com:{OWNER}/{}.git", ent.prv),
                ],
                None,
                120,
            );
        }
        cx.g(
            gd,
            &[
                "remote",
                "add",
                "gitlab",
                &format!("git@gitlab.com:{OWNER}/{}.git", ent.prv),
            ],
            None,
            120,
        );
        let first = ent.targets[0];
        let (rc, _) = cx.g(gd, &["fetch", "-q", first, "main"], Some(repo), 120);
        if rc == 0 {
            // repo zaten vardı ve main'i var: geçmişini koru (mixed reset: çalışma ağacına dokunmaz)
            cx.g(
                gd,
                &["reset", "-q", &format!("{first}/main")],
                Some(repo),
                120,
            );
        }
    }
    let dest = repo.join("memory");
    std::fs::create_dir_all(&dest).map_err(|_| Unsupported)?;
    for f in &ent.changed {
        let data = std::fs::read(ent.memdir.join(f)).map_err(|_| Unsupported)?;
        write_file(&dest.join(f), &data)?;
    }
    if ent.readme_changed {
        write_file(
            &dest.join("README.md"),
            prv_readme(name, &ent.memdir).as_bytes(),
        )?;
    }
    // Neyin gideceğine bu koşuda kopyalanana değil -prv'nin gerçek durumuna bakılır: önceki koşuda add/commit/push düştüyse
    // dosyalar kaynakla aynı görünür ama yedekte yoktur.
    let paths = prv_dirty(cx, gd, repo, &ent.names);
    if !paths.is_empty() {
        if g_paths(cx, gd, repo, &["add"], &paths).0 != 0 {
            return Ok("HATA: git add".into());
        }
        if g_paths(cx, gd, repo, &["commit", "-m", BACKUP_MSG], &paths).0 != 0 {
            return Ok("HATA: git commit".into());
        }
    }
    let (rc, head) = cx.g(gd, &["rev-parse", "HEAD"], Some(repo), 120);
    let head = head.trim().to_string();
    if rc != 0 || head.is_empty() {
        return Ok("HATA: -prv HEAD okunamadı".into());
    }
    let tail = if msgs.is_empty() {
        String::new()
    } else {
        format!("; {}", msgs.join("; "))
    };
    let behind = if paths.is_empty() {
        prv_behind(cx, gd, repo, &ent.targets, &head)
    } else {
        ent.targets.clone()
    };
    if behind.is_empty() {
        return Ok(format!("değişiklik yok{tail}"));
    }
    if cx
        .g(
            gd,
            &["rev-parse", "-q", "--verify", "MERGE_HEAD"],
            Some(repo),
            60,
        )
        .0
        == 0
    {
        return Ok("HATA: -prv deposunda yarım kalmış birleştirme var (sahibe bildir)".into());
    }
    let mut bad: Vec<String> = Vec::new();
    let mut pushable = Vec::new();
    for rn in &behind {
        // önce hepsi birleştirilir, sonra aynı HEAD hepsine gider
        let block = push_block(cx, gd, repo, rn); // yeni ya da var olan -prv: her itmeden önce
        if !block.is_empty() {
            bad.push(format!("{rn}: itilmedi, {block} (sahibe bildir)"));
            continue;
        }
        let why = merge_prv_remote(cx, gd, rn, repo);
        if why.is_empty() {
            pushable.push(*rn);
        } else {
            bad.push(format!("{rn}: {why}"));
        }
    }
    let head = cx
        .g(gd, &["rev-parse", "HEAD"], Some(repo), 60)
        .1
        .trim()
        .to_string();
    for rn in &pushable {
        let (rc, _) = cx.g(gd, &["push", rn, "HEAD:refs/heads/main"], Some(repo), 180);
        if rc != 0 {
            bad.push(format!("{rn}: push"));
            continue;
        }
        let (rc, out) = cx.g(gd, &["ls-remote", rn, "refs/heads/main"], Some(repo), 60);
        if rc != 0 || out.split_whitespace().next() != Some(head.as_str()) {
            bad.push(format!("{rn}: ls-remote uyuşmadı"));
        }
    }
    if !bad.is_empty() {
        return Ok(format!("HATA: {}", bad.join(", ")));
    }
    Ok(format!(
        "yedeklendi ({} dosya, {} remote doğrulandı){tail}",
        paths.len(),
        behind.len()
    ))
}

/// Python `run_prv`: `(kayıtlar, hata sayısı)`. `roster`/`marks` None = varsayılan kaynaklar (`roster.tsv`; işaretler çağıranın sağladığı ayardan,
/// None = boş). `apply` False = salt plan.
pub fn run_prv(
    cx: &Ctx,
    root: &Path,
    apply: bool,
    only: &[String],
    roster: Option<&BTreeMap<PathBuf, String>>,
    marks: &BTreeMap<String, String>,
) -> R<(Vec<Ent>, usize)> {
    let owned;
    let roster = match roster {
        Some(r) => r,
        None => {
            owned = roster_cwds(cx, None)?;
            &owned
        }
    };
    let mut names: Vec<String> = std::fs::read_dir(root)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut ents: Vec<Ent> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut names_seen: BTreeMap<String, PathBuf> = BTreeMap::new();
    for n in names {
        let memdir = root.join(&n).join("memory");
        if !memdir.is_dir() {
            continue;
        }
        let mut ent = plan_prv(cx, &memdir, roster, marks)?;
        if ent.repo.as_ref().is_some_and(|r| seen.contains(r)) {
            continue; // aynı cwd'ye giden birden çok proje dizini: ilki
        }
        if ent.status == Status::Ok {
            let nm = ent.name.clone().unwrap_or_default();
            if let Some(other) = names_seen.get(&nm) {
                ent.reason = format!(
                    "ad çakışması: '{nm}' başka bir projede de var ({}); sahibe bildir",
                    other.display()
                );
                ent.status = Status::Skip;
                ent.actions.clear();
            } else {
                names_seen.insert(nm, ent.repo.clone().unwrap_or_default());
            }
        }
        if !only.is_empty() {
            let keys = [
                ent.name.clone().unwrap_or_default(),
                ent.proj.clone(),
                ent.roster_name.clone().unwrap_or_default(),
            ];
            if !only.iter().any(|o| keys.contains(o)) {
                continue;
            }
        }
        if let Some(r) = &ent.repo {
            seen.insert(r.clone());
        }
        if apply && ent.status == Status::Ok {
            ent.result = Some(apply_prv(cx, &ent)?);
        }
        ents.push(ent);
    }
    let failed = ents
        .iter()
        .filter(|e| e.result.as_deref().is_some_and(|r| r.starts_with("HATA")))
        .count();
    Ok((ents, failed))
}

/// Python `run_memory_prv` sonucu.
#[derive(Debug, PartialEq)]
pub struct JobResult {
    pub ok: bool,
    pub msg: String,
    pub applied: bool,
    pub created: Vec<String>,
    pub secret: Vec<String>,
    pub skipped: usize,
}

fn roster_or_proj(e: &Ent) -> String {
    match e.roster_name.as_deref() {
        Some(r) if !r.is_empty() => r.to_string(),
        _ => e.proj.clone(),
    }
}

/// Python `periodic.run_memory_prv`: `run_prv(PROJECTS_ROOT, apply, [])` + günlük özet iletisi. `marks`: ayardaki `memory_prv_public`.
pub fn run_memory_prv(cx: &Ctx, apply: bool, marks: &BTreeMap<String, String>) -> R<JobResult> {
    let (ents, failed) = run_prv(cx, &cx.projects_root(), apply, &[], None, marks)?;
    let ok: Vec<&Ent> = ents.iter().filter(|e| e.status == Status::Ok).collect();
    let mut created: BTreeSet<String> = BTreeSet::new();
    for e in &ok {
        if apply
            && e.result
                .as_deref()
                .is_some_and(|r| r.contains("yedeklendi ("))
        {
            for (_k, n, ex) in &e.creates {
                if !ex {
                    created.insert(n.clone());
                }
            }
        }
    }
    let created: Vec<String> = created.into_iter().collect();
    let skipped = ents
        .iter()
        .filter(|e| e.status != Status::Ok && e.reason.contains("sahibe bildir"))
        .count();
    let secret: Vec<String> = ents
        .iter()
        .filter(|e| e.reason.starts_with("sır taraması"))
        .map(roster_or_proj)
        .collect();
    let foreign: Vec<String> = ents
        .iter()
        .filter(|e| !e.foreign.is_empty())
        .map(roster_or_proj)
        .collect();
    let mut msg = format!("{} proje", ok.len());
    if failed > 0 {
        msg += &format!(", {failed} hata");
    }
    if !created.is_empty() {
        msg += &format!(", oluşturulan: {}", created.join(", "));
    }
    if !secret.is_empty() {
        msg += &format!(", SIR TARAMASINDA TAKILAN: {}", secret.join(", "));
    }
    if !foreign.is_empty() {
        msg += &format!(
            ", memory/ KAYNAK KLASÖRÜ (yedeklenmedi): {}",
            foreign.join(", ")
        );
    }
    if !apply {
        msg += " (plan)";
    }
    Ok(JobResult {
        ok: failed == 0,
        msg,
        applied: apply,
        created,
        secret,
        skipped,
    })
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(w - n))
    }
}

/// Python `render_prv`.
pub fn render_prv(ents: &[Ent], apply: bool) -> String {
    let mut out: Vec<String> = vec![
        format!(
            "memory-backup -prv kipi ({})",
            if apply {
                "APPLY"
            } else {
                "DRY-RUN: hiçbir şey yazılmadı, hiçbir repo oluşturulmadı"
            }
        ),
        String::new(),
    ];
    let ok: Vec<&Ent> = ents.iter().filter(|e| e.status == Status::Ok).collect();
    let priv_: Vec<&Ent> = ents
        .iter()
        .filter(|e| e.status == Status::Private)
        .collect();
    out.push(format!(
        "{} {} {} {} PLAN",
        pad("PROJE", 28),
        pad("PRV", 10),
        pad("NEDEN", 18),
        pad("REMOTE", 8)
    ));
    for e in &ok {
        let plan = match &e.result {
            Some(r) if !r.is_empty() => r.clone(),
            _ if e.actions.is_empty() => "değişiklik yok".to_string(),
            _ => e.actions.join("; "),
        };
        out.push(format!(
            "{} {} {} {} {}",
            pad(e.name.as_deref().unwrap_or(""), 28),
            pad(&e.prv_state, 10),
            pad(&e.why, 18),
            pad(if e.company { "ŞİRKET" } else { "kişisel" }, 8),
            plan
        ));
    }
    if !priv_.is_empty() {
        let mut names: Vec<String> = priv_.iter().map(|e| roster_or_proj(e)).collect();
        names.sort();
        out.push(String::new());
        out.push(format!(
            "DOKUNULMAYAN private/yerel repolar ({}): {}",
            priv_.len(),
            names.join(", ")
        ));
    }
    let rest: Vec<&Ent> = ents
        .iter()
        .filter(|e| !matches!(e.status, Status::Ok | Status::Private))
        .collect();
    if !rest.is_empty() {
        out.push(String::new());
        out.push("ATLANAN / BİLDİRİLECEK:".into());
        for e in rest {
            let label: String = roster_or_proj(e).chars().take(60).collect();
            out.push(format!("  {} {}", pad(&label, 60), e.reason));
        }
    }
    let created: Vec<&str> = ok
        .iter()
        .flat_map(|e| e.creates.iter().filter(|c| !c.2).map(|c| c.1.as_str()))
        .collect();
    if !created.is_empty() {
        let uniq: BTreeSet<&str> = created.iter().copied().collect();
        out.push(String::new());
        out.push(format!(
            "OLUŞTURULACAK repo sayısı: {} ({})",
            created.len(),
            uniq.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    out.join("\n")
}
