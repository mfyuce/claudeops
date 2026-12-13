//! `web_steward` TODO/DONE/TOBEDECIDED okuyucuları (`_doc_path`, `_scan_todo`, `_doc_text_of`, `_todo_sha_of`,
//! `_open_tbd_of`, `_claim_check_of`, `_ready_check_of`, `_fresh_note_project`) için SALT OKUNUR dosya sistemi ucu (C8b dilim 3a).
//!
//! Saf kararlar `cops-steward-core`da (`todoscan`, `tickctx`, `idletext`, `markers`); burada yalnız G/Ç: proje adı -> cwd çözümü
//! (çağıran verir), git worktree ana klasörü (`.git` dosyası okunur, süreç AÇILMAZ), 2 MB sınırı, okuma. Hiçbir şey yazılmaz.
//! Uzak proje (`host` dolu) her yerde Python'daki gibi "bilinmiyor" döner (uzak okuma dilim 3c).
use cops_steward_core::markers::count_open_tbd;
use cops_steward_core::pyc;
use cops_steward_core::tickctx::{fresh_note_project, ReadyCheck, ReadyIo};
use cops_steward_core::todoscan::{
    claim_check, gated_open_work, oldest_open_text, owned_by_other, scan_todo_text,
};
use cops_steward_core::types::{Project, SessionView};
use indexmap::IndexMap;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// `steward_advance.TODO_MAX_BYTES`
pub const TODO_MAX_BYTES: u64 = 2_000_000;

pub type CwdOf<'a> = &'a dyn Fn(&str) -> String;

pub struct TodoFs<'a> {
    projects: &'a IndexMap<String, Project>,
    cwd_of: CwdOf<'a>,
    /// `(ad, çözülmüş klasör)` tüm projeler için BİR kez (her çağrıda 160 realpath yoktu).
    others: std::cell::OnceCell<Vec<(String, String)>>,
}

fn real(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}

/// `git rev-parse --git-common-dir` karşılığı, süreçsiz: `cwd` ve üst klasörlerde `.git` aranır; dosyaysa (worktree)
/// `gitdir:` + `commondir` izlenir. Sonuç `/.git` ile bitiyorsa ana worktree klasörü.
fn common_root(cwd: &Path) -> Option<PathBuf> {
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        let dot = d.join(".git");
        if dot.is_dir() {
            return Some(d.to_path_buf());
        }
        if dot.is_file() {
            let text = std::fs::read_to_string(&dot).ok()?;
            let gd = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
            let gd = d.join(gd);
            let common = std::fs::read_to_string(gd.join("commondir"))
                .ok()
                .map(|c| gd.join(c.trim()))
                .unwrap_or(gd);
            let common = real(&common)?;
            return (common.file_name()? == ".git")
                .then(|| common.parent().map(Path::to_path_buf))?;
        }
        dir = d.parent();
    }
    None
}

/// py: web_steward._doc_path
pub fn doc_path(cwd: &str, fname: &str) -> Option<PathBuf> {
    if cwd.is_empty() {
        return None;
    }
    let mut roots = vec![PathBuf::from(cwd)];
    if let Some(r) = common_root(Path::new(cwd)) {
        roots.push(r);
    }
    for root in roots {
        let (Some(rp), Some(rr)) = (real(&root.join(fname)), real(&root)) else {
            continue;
        };
        if rp.starts_with(&rr) && rp != rr && rp.is_file() {
            return Some(rp);
        }
    }
    None
}

fn sha_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// py: web_steward._pid_alive. Sinyal GÖNDERİLMEZ (clippy `libc::kill` yasağı): `/proc/<pid>/stat` yoklanır; yok = ölü,
/// durum `Z` = ölü, okunamayan = yaşıyor (Python'da yetki yok = yaşıyor).
pub fn pid_alive(pid: i64) -> Option<bool> {
    if pid <= 0 {
        return None;
    }
    let dir = format!("/proc/{pid}");
    if !Path::new(&dir).exists() {
        return Some(false);
    }
    match std::fs::read_to_string(format!("{dir}/stat")) {
        Ok(s) => Some(
            s.rsplit_once(')')
                .and_then(|(_, r)| r.trim_start().chars().next())
                != Some('Z'),
        ),
        Err(_) => Some(true),
    }
}

/// py: web_steward._gate_ahead (`git rev-list --count main..HEAD`; salt okuma)
pub fn gate_ahead(cwd: &str) -> Option<i64> {
    let out = std::process::Command::new("git")
        .args(["-C", cwd, "rev-list", "--count", "main..HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

impl<'a> TodoFs<'a> {
    pub fn new(projects: &'a IndexMap<String, Project>, cwd_of: CwdOf<'a>) -> Self {
        TodoFs {
            projects,
            cwd_of,
            others: std::cell::OnceCell::new(),
        }
    }

    fn local(&self, proj: &str) -> Option<&Project> {
        self.projects.get(proj).filter(|p| p.host.is_empty())
    }

    /// `_todo_owned_by_other` G/Ç kısmı.
    fn shared(&self, proj: &str, cwd: &str, file: &Path) -> bool {
        let own = real(Path::new(cwd))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| cwd.to_string());
        let home = file
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let others = self.others.get_or_init(|| {
            self.projects
                .keys()
                .map(|n| {
                    let oc = (self.cwd_of)(n);
                    let r = if oc.is_empty() {
                        String::new()
                    } else {
                        real(Path::new(&oc))
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or(oc)
                    };
                    (n.clone(), r)
                })
                .collect()
        });
        owned_by_other(proj, &own, &home, others)
    }

    fn read(&self, proj: &str, fname: &str) -> Option<(String, String, PathBuf)> {
        self.local(proj)?;
        let cwd = (self.cwd_of)(proj);
        let path = doc_path(&cwd, fname)?;
        if std::fs::metadata(&path).ok()?.len() > TODO_MAX_BYTES {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        Some((String::from_utf8_lossy(&bytes).into_owned(), cwd, path))
    }

    /// py: web_steward._scan_todo
    pub fn scan_todo(&self, proj: &str, skip_cila: bool) -> Option<(i64, i64)> {
        let (text, cwd, path) = self.read(proj, "TODO.md")?;
        scan_todo_text(&text, proj, self.shared(proj, &cwd, &path), skip_cila)
    }

    /// py: web_steward._doc_text_of ("" = uzak/başkasının/okunamayan)
    pub fn doc_text(&self, proj: &str, fname: &str) -> String {
        match self.read(proj, fname) {
            Some((t, cwd, path)) if !self.shared(proj, &cwd, &path) => t,
            _ => String::new(),
        }
    }

    pub fn open_work(&self, proj: &str, skip_cila: bool) -> Option<i64> {
        self.scan_todo(proj, skip_cila).map(|r| r.0)
    }

    pub fn owner_todo(&self, proj: &str) -> Option<i64> {
        self.scan_todo(proj, false).map(|r| r.1)
    }

    /// py: web_steward._open_tbd_of
    pub fn open_tbd(&self, proj: &str) -> Option<i64> {
        let (text, ..) = self.read(proj, "TOBEDECIDED.md")?;
        Some(count_open_tbd(&text) as i64)
    }

    /// py: web_steward._open_work_gated_of
    pub fn open_work_gated(&self, proj: &str) -> Option<i64> {
        let real_n = self.open_work(proj, true);
        if !matches!(real_n, Some(r) if r <= 0) {
            return real_n;
        }
        let all = self.open_work(proj, false);
        let tbd = self.open_tbd(proj);
        gated_open_work(real_n, all, tbd)
    }

    /// py: web_steward._oldest_open_of ("" = yok)
    pub fn oldest_open(&self, proj: &str) -> String {
        self.read(proj, "TODO.md")
            .map(|(t, ..)| oldest_open_text(&t))
            .unwrap_or_default()
    }

    /// py: web_steward._todo_sha_of (başkasının dosyası/uzak/okunamayan = "")
    pub fn todo_sha(&self, proj: &str) -> String {
        match self.read(proj, "TODO.md") {
            Some((_, cwd, path)) if !self.shared(proj, &cwd, &path) => std::fs::read(&path)
                .map(|b| sha_hex(&b))
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// py: web_steward._claim_check_of
    pub fn claim_check(&self, proj: &str) -> Vec<String> {
        let Some(p) = self.local(proj) else {
            return Vec::new();
        };
        if pyc::strip(&p.notes).is_empty() {
            return Vec::new();
        }
        let (todo, done) = (
            self.doc_text(proj, "TODO.md"),
            self.doc_text(proj, "DONE.md"),
        );
        let cwd = (self.cwd_of)(proj);
        claim_check(&p.notes, &todo, &done, &pid_alive, &|| {
            if cwd.is_empty() {
                None
            } else {
                gate_ahead(&cwd)
            }
        })
    }

    /// py: web_steward._fresh_note_project (planlama kopyası; Err = `stale_note_check_failed` günlüğü, burada yutulur)
    pub fn fresh_note(&self, p: &Project, lang: &str) -> Project {
        let (cow, _err) = fresh_note_project(
            p,
            lang,
            || Ok(self.doc_text(&p.name, "TODO.md")),
            || Ok(self.doc_text(&p.name, "DONE.md")),
        );
        cow.into_owned()
    }

    /// py: web_steward._ready_check_of (yerel kol; uzak host = uzak okuma dilim 3c, boş döner)
    pub fn ready_check(&self) -> impl Fn(&SessionView, &[String]) -> Vec<String> + '_ {
        let state = RefCell::new(ReadyCheck::new());
        move |view, paths| {
            let mut io = FsReady {
                cwd_of: self.cwd_of,
            };
            state
                .borrow_mut()
                .check(view, self.projects.get(view.project()), paths, &mut io)
                .0
        }
    }
}

struct FsReady<'a> {
    cwd_of: CwdOf<'a>,
}

impl ReadyIo for FsReady<'_> {
    fn resolve_cwd(&mut self, project: &str) -> Result<String, String> {
        Ok((self.cwd_of)(project))
    }
    fn realpath(&mut self, p: &str) -> Result<String, String> {
        Ok(real(Path::new(p))
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.to_string()))
    }
    fn is_file(&mut self, p: &str) -> bool {
        Path::new(p).is_file()
    }
    fn files_gate(&mut self, _host: &str) -> Result<bool, String> {
        Ok(false)
    }
    fn remote_ref(&mut self, _host: &str, _name: &str) -> Result<(String, String), String> {
        Ok((String::new(), String::new()))
    }
    fn file_head(&mut self, _h: &str, _t: &str, _p: &str, _b: f64) -> Result<bool, String> {
        Ok(false)
    }
    fn monotonic(&mut self) -> f64 {
        0.0
    }
}
