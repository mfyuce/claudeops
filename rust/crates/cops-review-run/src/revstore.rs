//! D6: rapor saklama koruması + repo görünürlüğü + `-prv` commit/push + Fable okuma dizini (Python `review_store.py`, TÜMÜ).
//! Git'e YALNIZ `commit_reviews` yazar ve yalnız `--git-dir` ile seçilen AYRI depoya (ana repo `.git`i reddedilir); push'tan önce
//! depo remote'ları TAZE olarak private doğrulanır (fail-closed). Alt süreçler [`Exec`] kapısından geçer.
//!
//! Python'dan bilinçli farklar: (1) `scan` kapanışı `Option<String>` döner, `None` = "Rust maskelemeyi Python ile bire bir
//! kanıtlayamıyor" (belirsiz Unicode) ve dosya `held` sayılır (fail-closed); (2) alt süreç çıktısı geçersiz UTF-8 ise `U+FFFD` ile
//! okunur (Python `text=True` istisna fırlatır); (3) `remote_visibility` JSON'u nesne olmayan `glab` yanıtı `unknown` (Python
//! `AttributeError`); (4) `expanduser` yalnız `~` ve `~/..` (başka kullanıcı biçimi olduğu gibi kalır); (5) `os.walk` sırası
//! belirsiz, burada ad sırasıyla (dosya kümesi aynı).
use crate::gitrun::{run_argv, run_cmd, Exec, GIT_TIMEOUT, PUSH_TIMEOUT, RUN_TIMEOUT};
use cops_review_core::error::{Error, Result};
use cops_review_core::py;
use cops_state::json::Json;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

pub const CACHE_SECONDS: f64 = 3600.0;
pub const CACHE_MAX: usize = 256;
pub const STORE_COMMIT_INTERVAL: f64 = 24.0 * 3600.0;
pub const FABLE_INDEX: &str = "FABLE-INDEX.md";

/// `_CACHE` (süreç içi görünürlük önbelleği; en eski girdi atılır). Ekleme sırası korunur (eşit zamanda ilk eklenen atılır).
#[derive(Default)]
pub struct VisCache(Mutex<Vec<(String, f64, String)>>);

impl VisCache {
    pub fn new() -> VisCache {
        VisCache::default()
    }
    pub fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
    pub fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

static URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:git@|ssh://git@|https?://(?:[^@/]+@)?)(?:ssh\.|altssh\.)?(github\.com|gitlab\.com)[:/](.+?)(?:\.git)?/?$")
        .expect("sabit kalıp")
});
static SSH_PORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(ssh://[^@/]+@[^:/]+):\d+/").expect("sabit kalıp"));

/// `parse_remote`: remote URL -> `(host, "sahip/ad")`; tanınmazsa `("", "")`.
pub fn parse_remote(url: &str) -> (String, String) {
    let u = py::strip(url);
    let u = SSH_PORT_RE.replace(u, "${1}/");
    match URL_RE.captures(&u) {
        Some(m) => (m[1].to_string(), m[2].to_string()),
        None => (String::new(), String::new()),
    }
}

/// `remote_visibility`: `private` | `public` | `unknown`.
pub fn remote_visibility(host: &str, slug: &str, ex: &dyn Exec) -> &'static str {
    if host == "github.com" {
        let (rc, out) = run_cmd(
            ex,
            &[
                "gh",
                "repo",
                "view",
                slug,
                "--json",
                "isPrivate",
                "-q",
                ".isPrivate",
            ],
            RUN_TIMEOUT,
        );
        return if rc == 0 && out == "true" {
            "private"
        } else if rc == 0 && out == "false" {
            "public"
        } else {
            "unknown"
        };
    }
    if host == "gitlab.com" {
        let enc = format!("projects/{}", slug.replace('/', "%2F"));
        let (rc, out) = run_cmd(ex, &["glab", "api", &enc], RUN_TIMEOUT);
        if rc != 0 {
            return "unknown";
        }
        let vis = match Json::parse(&out) {
            Ok(Json::Object(m)) => py::str_or_empty(m.get("visibility")),
            _ => return "unknown",
        };
        // `internal` = girişli herkese açık: private SAYILMAZ
        return match vis.as_str() {
            "public" => "public",
            "private" => "private",
            _ => "unknown",
        };
    }
    "unknown"
}

fn is_local_remote(url: &str) -> bool {
    let u = py::strip(url);
    ["/", "./", "../", "~", "file://"]
        .iter()
        .any(|p| u.starts_with(p))
}

/// `git remote -v` çıktısından (tanınan uzaklar, tanınmayan ağ adresi var mı).
fn scan_remotes(out: &str) -> (BTreeSet<(String, String)>, bool) {
    let mut seen = BTreeSet::new();
    let mut unparsed = false;
    for ln in py::splitlines(out) {
        let parts: Vec<&str> = py::split_ws(ln).collect();
        if parts.len() >= 2 {
            let (h, slug) = parse_remote(parts[1]);
            if !h.is_empty() {
                seen.insert((h, slug));
            } else if !is_local_remote(parts[1]) {
                unparsed = true;
            }
        }
    }
    (seen, unparsed)
}

/// `repo_visibility`: klasörün git depo(lar)ının görünürlüğü (önbellekli, 1 saat). `public` > `unknown` > `private`.
pub fn repo_visibility(path: &str, ex: &dyn Exec, cache: &VisCache, now: f64) -> &'static str {
    {
        let g = cache.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, at, vis)) = g.iter().find(|(p, _, _)| p == path) {
            if now - *at < CACHE_SECONDS {
                return static_vis(vis);
            }
        }
    }
    let (_rc, out) = run_cmd(ex, &["git", "-C", path, "remote", "-v"], RUN_TIMEOUT);
    let (seen, unparsed) = scan_remotes(&out);
    let mut vis: Vec<&'static str> = seen
        .iter()
        .map(|(h, s)| remote_visibility(h, s, ex))
        .collect();
    if unparsed {
        vis.push("unknown");
    }
    let res = if vis.contains(&"public") {
        "public"
    } else if vis.is_empty() || vis.contains(&"unknown") {
        "unknown"
    } else {
        "private"
    };
    if res != "unknown" {
        let mut g = cache.0.lock().unwrap_or_else(PoisonError::into_inner);
        let pos = g.iter().position(|(p, _, _)| p == path);
        if g.len() >= CACHE_MAX && pos.is_none() {
            // en eski girdiyi at (eşitlikte ilk eklenen: Python `min` ilk bulduğunu verir)
            let mut oldest = 0usize;
            for (i, e) in g.iter().enumerate() {
                if e.1 < g[oldest].1 {
                    oldest = i;
                }
            }
            g.remove(oldest);
        }
        match g.iter().position(|(p, _, _)| p == path) {
            Some(i) => {
                g[i].1 = now;
                g[i].2 = res.to_string();
            }
            None => g.push((path.to_string(), now, res.to_string())),
        }
    }
    res
}

fn static_vis(s: &str) -> &'static str {
    match s {
        "public" => "public",
        "private" => "private",
        _ => "unknown",
    }
}

/// `gitdir_visibility`: ayrı `--git-dir` deposunun remote'larının görünürlüğü, HER ÇAĞRIDA taze (push öncesi kapı).
pub fn gitdir_visibility(git_dir: &str, ex: &dyn Exec) -> &'static str {
    let arg = format!("--git-dir={git_dir}");
    let (rc, out) = run_cmd(ex, &["git", &arg, "remote", "-v"], RUN_TIMEOUT);
    if rc != 0 {
        return "unknown";
    }
    let (seen, other_net) = scan_remotes(&out);
    let vis: Vec<&'static str> = seen
        .iter()
        .map(|(h, s)| remote_visibility(h, s, ex))
        .collect();
    if vis.contains(&"public") {
        "public"
    } else if other_net || vis.contains(&"unknown") {
        "unknown"
    } else {
        "private"
    }
}

/// `dest_guard`: `dst_root` (…/reviews) git deposu içinde mi; değilse ya da `.gitignore` ile yok sayılıyorsa güvenli; izlenebilirse ve
/// depo public/unknown ise REDDEDİLİR. Dönen `(izin, neden)`.
pub fn dest_guard(dst_root: &str, ex: &dyn Exec, cache: &VisCache, now: f64) -> (bool, String) {
    let probe = py::path_join(dst_root, &["x", "x.md"]);
    let mut d = dst_root.to_string();
    while !d.is_empty() && !Path::new(&d).is_dir() {
        d = py::dirname(&d).to_string();
    }
    let at = if d.is_empty() { "/" } else { d.as_str() };
    let (rc, top) = run_cmd(
        ex,
        &["git", "-C", at, "rev-parse", "--show-toplevel"],
        RUN_TIMEOUT,
    );
    if rc != 0 || top.is_empty() {
        if top.to_lowercase().contains("not a git repository") {
            return (true, String::new());
        }
        return (
            false,
            "git durumu belirlenemedi (zaman aşımı/hata): güvenli tarafta reddedildi".into(),
        );
    }
    let (rc, _) = run_cmd(
        ex,
        &["git", "-C", &top, "check-ignore", "-q", &probe],
        RUN_TIMEOUT,
    );
    if rc == 0 {
        return (true, String::new());
    }
    if rc != 1 {
        return (
            false,
            "git check-ignore belirlenemedi (hata/zaman aşımı): güvenli tarafta reddedildi".into(),
        );
    }
    let vis = repo_visibility(&top, ex, cache, now);
    if vis == "private" {
        return (true, String::new());
    }
    (
        false,
        format!("hedef git deposu ({top}) izlenebilir ve görünürlük {vis}: public repoya review çıktısı girmez"),
    )
}

// ── -prv repoya günlük commit+push ────────────────────────────────────────────────────────────────────────────

static USAGE_COUNTER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"("[A-Za-z_]*(?:tokens|_count|count)"\s*:\s*)-?\d+(?:\.\d+)?"#)
        .expect("sabit kalıp")
});

/// Maskeleme kapanışı: `Some(maskeli)`, `None` = belirsiz (çağıran bunu "gizli değer olabilir" sayar).
pub type Scan<'a> = &'a dyn Fn(&str) -> Option<String>;

/// `scan_text`: gizli değer taraması (maskelenmiş metin). `.usage.jsonl` sayaç değerleri önce nötrlenir.
pub fn scan_text(rel: &str, txt: &str, scan: Scan) -> Option<String> {
    if !rel.ends_with(".usage.jsonl") {
        return scan(txt);
    }
    let neutral = USAGE_COUNTER_RE.replace_all(txt, "${1}0").into_owned();
    if scan(&neutral).as_deref() == Some(neutral.as_str()) {
        Some(txt.to_string())
    } else {
        scan(txt)
    }
}

/// `commit_reviews` sonucu (Python sözlüğü).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommitRes {
    pub ok: bool,
    pub would: Vec<String>,
    pub held: Vec<String>,
    pub committed: usize,
    pub pushed: Vec<String>,
    pub error: String,
}

impl CommitRes {
    pub fn to_json(&self) -> Json {
        let strs = |v: &[String]| Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect());
        let mut m = cops_state::json::Map::new();
        m.insert("ok".into(), Json::Bool(self.ok));
        m.insert("would".into(), strs(&self.would));
        m.insert("held".into(), strs(&self.held));
        m.insert("committed".into(), Json::Int(self.committed as i64));
        m.insert("pushed".into(), strs(&self.pushed));
        m.insert("error".into(), self.error.as_str().into());
        Json::Object(m)
    }
}

fn expanduser(p: &str) -> String {
    if p == "~" || p.starts_with("~/") {
        if let Ok(h) = std::env::var("HOME") {
            let h = h.trim_end_matches('/');
            return format!("{h}{}", &p[1..]);
        }
    }
    p.to_string()
}

/// Python metin kipi okuması: `open(..., encoding="utf-8", errors="replace").read()` (evrensel satır sonu).
pub fn read_text_replace(path: &Path) -> std::io::Result<String> {
    let b = std::fs::read(path)?;
    Ok(String::from_utf8_lossy(&b)
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

/// `os.walk` benzeri (aşağıdan değil yukarıdan; `follow_links=False`): `(dizin, alt dizinler, dosyalar)` ad sırasıyla.
/// `prune` alt dizin adlarından atılacakları seçer (Python `dirs[:] = ...`).
pub fn walk(
    root: &Path,
    prune: &dyn Fn(&str) -> bool,
) -> Vec<(std::path::PathBuf, Vec<String>, Vec<String>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let (mut dirs, mut files): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // `DirEntry.is_dir()` sembolik bağı izler (bağ dizine çıkıyorsa `dirs`te sayılır ama içine inilmez)
            if std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()) {
                dirs.push(name);
            } else {
                files.push(name);
            }
        }
        dirs.sort();
        files.sort();
        dirs.retain(|d| !prune(d));
        for d in dirs.iter().rev() {
            let p = dir.join(d);
            if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
                stack.push(p);
            }
        }
        out.push((dir, dirs, files));
    }
    out
}

fn rel_of(full: &Path, root: &Path) -> String {
    py::relpath(&full.to_string_lossy(), &root.to_string_lossy())
}

fn char_tail(s: &str, n: usize) -> &str {
    py::tail(s, n)
}

/// `commit_reviews(root, git_dir, scan, dry)`: `root/reviews/` altındaki, `-prv` deposunda HENÜZ izlenmeyen dosyaları açık yol
/// listesiyle ekleyip commit + her remote'a push eder. `dry`: yalnız `would`.
pub fn commit_reviews(
    root: &str,
    git_dir: &str,
    scan: Scan,
    dry: bool,
    ex: &dyn Exec,
) -> CommitRes {
    let mut res = CommitRes::default();
    let rroot = py::realpath(root);
    let gd = expanduser(git_dir);
    if git_dir.is_empty()
        || !Path::new(&gd).is_dir()
        || py::realpath(&gd) == py::realpath(&py::path_join(&rroot, &[".git"]))
    {
        res.error =
            "git_dir yok ya da ana repo .git'i (yalnız ayrı -prv git-dir kabul edilir)".into();
        return res;
    }
    // GERÇEK bariyer: remote'lar TAZE olarak private doğrulanmadan hiçbir şey eklenmez/itilmez (fail-closed)
    let vis = gitdir_visibility(&gd, ex);
    if vis != "private" {
        res.error = format!(
            "-prv git-dir remote'larının görünürlüğü {vis}: private doğrulanamadı, review çıktısı itilmez"
        );
        return res;
    }
    let base: Vec<String> = vec![
        "git".into(),
        "--literal-pathspecs".into(),
        "-C".into(),
        rroot.clone(),
        format!("--git-dir={gd}"),
        format!("--work-tree={rroot}"),
    ];
    let git = |args: &[&str], timeout| -> (i32, String) {
        let mut v = base.clone();
        v.extend(args.iter().map(|s| (*s).to_string()));
        run_argv(ex, &v, timeout)
    };
    let git_paths = |args: &[&str], paths: &[String], timeout| -> (i32, String) {
        let mut v = base.clone();
        v.extend(args.iter().map(|s| (*s).to_string()));
        v.extend(paths.iter().cloned());
        run_argv(ex, &v, timeout)
    };
    let (rc, out) = git(&["ls-files", "-z", "--", "reviews/"], GIT_TIMEOUT);
    if rc != 0 {
        res.error = "git ls-files başarısız".into();
        return res;
    }
    let tracked: std::collections::HashSet<&str> =
        out.split('\0').filter(|x| !x.is_empty()).collect();
    let mut would: Vec<String> = Vec::new();
    let mut held: Vec<String> = Vec::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    let rdir = py::path_join(&rroot, &["reviews"]);
    let index_rel = format!("reviews/{FABLE_INDEX}");
    for (dirpath, _dirs, files) in walk(Path::new(&rdir), &|d| d.ends_with("_files")) {
        for name in files {
            let full = dirpath.join(&name);
            let rel = rel_of(&full, Path::new(&rroot));
            let is_link =
                std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink());
            let mut skip = false;
            if rel == index_rel && tracked.contains(rel.as_str()) {
                let (rcs, stat) = git(&["status", "--porcelain", "--", &rel], GIT_TIMEOUT);
                if rcs != 0 || py::strip(&stat).is_empty() {
                    skip = true;
                }
            } else if tracked.contains(rel.as_str()) || is_link || !rel.starts_with("reviews/") {
                skip = true;
            }
            if skip {
                continue;
            }
            if name.starts_with('.')
                || [".tmp", ".lock", "~", ".swp", ".swo"]
                    .iter()
                    .any(|s| name.ends_with(s))
            {
                continue; // crash kalıntısı geçici/kilit/editör yedeği commit+push edilmez
            }
            let Ok(txt) = read_text_replace(&full) else {
                held.push(rel);
                continue;
            };
            if scan_text(&rel, &txt, scan).as_deref() != Some(txt.as_str()) {
                held.push(rel);
            } else {
                seen.insert(rel.clone(), txt);
                would.push(rel);
            }
        }
    }
    res.ok = true;
    if dry {
        res.would = would;
        res.held = held;
        return res;
    }
    // tarama ile ekleme arasında dosya değişmiş olabilir (TOCTOU): değişen dosya yeniden taranır
    for rel in would.clone() {
        let Ok(now_txt) = read_text_replace(&Path::new(&rroot).join(&rel)) else {
            would.retain(|w| *w != rel);
            held.push(rel);
            continue;
        };
        if seen.get(&rel) != Some(&now_txt)
            && scan_text(&rel, &now_txt, scan).as_deref() != Some(now_txt.as_str())
        {
            would.retain(|w| *w != rel);
            held.push(rel);
        }
    }
    if !would.is_empty() {
        let (rc, out) = git_paths(&["add", "-f", "--"], &would, GIT_TIMEOUT);
        if rc != 0 {
            git_paths(&["reset", "-q", "--"], &would, GIT_TIMEOUT); // kısmi add: -prv index'i kirli kalmasın
            res.ok = false;
            res.error = format!("git add başarısız: {}", char_tail(&out, 200));
            res.would = would;
            res.held = held;
            return res;
        }
        // index'e giren BLOB taranır (çalışma kopyası değil); gizli değer varsa o yol index'ten çıkar ve dışarıda kalır
        for rel in would.clone() {
            let (rcb, blob) = git(&["show", &format!(":{rel}")], GIT_TIMEOUT);
            if rcb != 0 || scan_text(&rel, &blob, scan).as_deref() != Some(blob.as_str()) {
                git(&["reset", "-q", "--", &rel], GIT_TIMEOUT);
                would.retain(|w| *w != rel);
                held.push(rel);
            }
        }
        if would.is_empty() {
            res.would = would;
            res.held = held;
            return push_pending(res, &base, ex);
        }
        let msg = format!("reviews: {} yeni dosya (otomatik)", would.len());
        let (rc, out) = git_paths(&["commit", "-m", &msg, "--only", "--"], &would, GIT_TIMEOUT);
        if rc != 0 {
            git_paths(&["reset", "-q", "--"], &would, GIT_TIMEOUT); // index'te takılı kalmasın
            res.ok = false;
            res.error = format!("git commit başarısız: {}", char_tail(&out, 200));
            res.would = would;
            res.held = held;
            return res;
        }
        res.committed = would.len();
    } else {
        // yeni dosya yok: önceki koşudan commit'lenmiş ama push edilmemiş iş kalmış olabilir -> yine push dene
        let (rc, _o) = git(&["rev-parse", "--verify", "-q", "HEAD"], GIT_TIMEOUT);
        if rc != 0 {
            res.would = would;
            res.held = held;
            return res; // hiç commit yok, itilecek bir şey yok
        }
    }
    res.would = would;
    res.held = held;
    push_pending(res, &base, ex)
}

/// `_push_pending`: her remote'a push (tek yeniden deneme).
fn push_pending(mut res: CommitRes, base: &[String], ex: &dyn Exec) -> CommitRes {
    let run = |args: &[&str], timeout| -> (i32, String) {
        let mut v = base.to_vec();
        v.extend(args.iter().map(|s| (*s).to_string()));
        run_argv(ex, &v, timeout)
    };
    let (rc, remotes) = run(&["remote"], GIT_TIMEOUT);
    let names: Vec<&str> = py::split_ws(&remotes).collect();
    if rc != 0 || names.is_empty() {
        res.ok = false;
        res.error = if rc == 0 {
            "remote yok ya da `git remote` başarısız".into()
        } else {
            format!("git remote başarısız: {}", char_tail(&remotes, 200))
        };
        return res;
    }
    let mut errs: Vec<String> = Vec::new();
    for rem in names {
        let mut last = String::new();
        let mut done = false;
        for _attempt in 0..2 {
            let (rc, out) = run(&["push", rem, "HEAD"], PUSH_TIMEOUT);
            if rc == 0 {
                res.pushed.push(rem.to_string());
                done = true;
                break;
            }
            last = out;
        }
        if !done {
            errs.push(format!("push {rem} başarısız: {}", char_tail(&last, 200)));
        }
    }
    res.error = errs.join("; ");
    res.ok = !res.pushed.is_empty() && errs.is_empty();
    res
}

// ── Fable review dizini ────────────────────────────────────────────────────────────────────────────────────────

static FABLE_TS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{14}$").expect("sabit kalıp"));
static FINDING_HEAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?m)^##[{s}]+R-\d+[{s}]*\|[{s}]*(P[0-4])",
        s = py::S
    ))
    .expect("sabit kalıp")
});
static INDEX_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?m)^- \[(.)\] .*?\]\(([^)]+)\)[{s}]*$",
        s = py::S
    ))
    .expect("sabit kalıp")
});

/// `is_fable_path`: `<proje>/claude|anthropic/claude-fable-*/...` biçimindeki (reviews/ altı göreli) yol bir Fable çıktısı mı.
pub fn is_fable_path(rel: &str) -> bool {
    format!("/{rel}").contains("/claude-fable")
}

/// Python `\w` (Unicode alfasayısal + `_`); `\b` denetimi için.
fn is_word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// `severity_counts`: `## R-<n> | P<0-4>` başlıklarının önem sayıları.
pub fn severity_counts(text: &str) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for m in FINDING_HEAD_RE.captures_iter(text) {
        let g = m.get(1).expect("grup");
        if text[g.end()..].chars().next().is_some_and(is_word) {
            continue; // `\b`: P1 sonrası sözcük karakteri
        }
        *out.entry(g.as_str().to_string()).or_insert(0) += 1;
    }
    out
}

/// Fable raporu satırı.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FableReport {
    pub rel: String,
    pub project: String,
    pub model: String,
    pub effort: String,
    pub ts: String,
}

/// `fable_reports(reviews_root)`: `<proje>/<mode>/<claude-fable-*>[/<effort>]/<ts>/<ts>.md` raporları ((proje, ts) artan).
pub fn fable_reports(reviews_root: &str) -> Vec<FableReport> {
    let mut rows = Vec::new();
    let root = Path::new(reviews_root);
    for (dirpath, _dirs, files) in walk(root, &|_| false) {
        let ts = dirpath
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !FABLE_TS_RE.is_match(&ts) || !files.contains(&format!("{ts}.md")) {
            continue;
        }
        let rel = rel_of(&dirpath.join(format!("{ts}.md")), root);
        if !is_fable_path(&rel) {
            continue;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        let model_i = parts.iter().position(|x| x.starts_with("claude-fable"));
        let effort = match model_i {
            Some(i) if parts.len() - i > 3 => parts[i + 1].to_string(),
            _ => String::new(),
        };
        rows.push(FableReport {
            project: parts[0].to_string(),
            model: model_i.map_or(String::new(), |i| parts[i].to_string()),
            effort,
            ts,
            rel,
        });
    }
    rows.sort_by(|a, b| (&a.project, &a.ts, &a.rel).cmp(&(&b.project, &b.ts, &b.rel)));
    rows
}

/// `build_fable_index(reviews_root, previous)`: okuma dizini (markdown); `previous`taki `[x]` işaretleri yoluna göre korunur.
pub fn build_fable_index(reviews_root: &str, previous: &str) -> String {
    let done: std::collections::HashSet<String> = INDEX_LINE_RE
        .captures_iter(previous)
        .filter(|m| m[1].to_lowercase() == "x")
        .map(|m| m[2].to_string())
        .collect();
    let mut by_proj: BTreeMap<String, Vec<FableReport>> = BTreeMap::new();
    for r in fable_reports(reviews_root) {
        by_proj.entry(r.project.clone()).or_default().push(r);
    }
    let mut out: Vec<String> = vec![
        "# Fable review'ları (okuma dizini)".into(),
        String::new(),
        "Otomatik üretilir (claudeops, her yeni Fable raporunda). Her satır bir rapor; bağlantı raporun kendisi. Rapor ve `.io.jsonl` dosyaları ASLA silinmez; dup/refuted/rejected bulgular da raporda durur. `[x]` = okundu (elle işaretle, yeniden üretimde korunur).".into(),
        String::new(),
    ];
    for (proj, rows) in &mut by_proj {
        out.push(format!("## {proj}"));
        out.push(String::new());
        rows.sort_by(|a, b| b.ts.cmp(&a.ts)); // kararlı: eşit ts'de (proje, ts, rel) artan sırası kalır
        for r in rows.iter() {
            let sev = read_text_replace(&Path::new(reviews_root).join(&r.rel))
                .map(|t| severity_counts(&t))
                .unwrap_or_default();
            let ts = &r.ts;
            let when = format!(
                "{}-{}-{} {}:{}",
                &ts[0..4],
                &ts[4..6],
                &ts[6..8],
                &ts[8..10],
                &ts[10..12]
            );
            let sevs = if sev.is_empty() {
                "bulgu yok".to_string()
            } else {
                sev.iter()
                    .map(|(k, v)| format!("{k}:{v}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let mark = if done.contains(&r.rel) { "x" } else { " " };
            out.push(format!(
                "- [{mark}] {when} · {} {} · {sevs} · [{ts}.md]({})",
                r.model.replace("claude-", ""),
                r.effort,
                r.rel
            ));
        }
        out.push(String::new());
    }
    out.join("\n") + "\n"
}

/// `write_fable_index(reviews_root)`: `<reviews_root>/FABLE-INDEX.md`yi yeniden üretir (içerik aynıysa yazmaz). Fable raporu yoksa
/// yazmaz. Dönen: yazıldı mı. Geçersiz UTF-8 mevcut dizin Python'da `UnicodeDecodeError` (istisna) = burada `Err`.
pub fn write_fable_index(reviews_root: &str) -> Result<bool> {
    if fable_reports(reviews_root).is_empty() {
        return Ok(false);
    }
    let path = py::path_join(reviews_root, &[FABLE_INDEX]);
    let prev = match std::fs::read(&path) {
        Ok(b) => String::from_utf8(b)
            .map_err(|_| Error::Value("UnicodeDecodeError: dizin dosyası UTF-8 değil".into()))?
            .replace("\r\n", "\n")
            .replace('\r', "\n"),
        Err(_) => String::new(),
    };
    let new = build_fable_index(reviews_root, &prev);
    if new == prev {
        return Ok(false);
    }
    let tmp = format!("{path}.{}.tmp", std::process::id());
    std::fs::write(&tmp, new.as_bytes())?;
    std::fs::rename(&tmp, &path)?;
    Ok(true)
}
