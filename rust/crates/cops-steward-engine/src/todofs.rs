//! `web_steward` TODO/DONE/TOBEDECIDED okuyucuları (`_doc_path`, `_scan_todo`, `_doc_text_of`, `_todo_sha_of`,
//! `_open_tbd_of`, `_claim_check_of`, `_ready_check_of`, `_fresh_note_project`) için SALT OKUNUR dosya sistemi ucu (C8b dilim 3a).
//!
//! Saf kararlar `cops-steward-core`da (`todoscan`, `tickctx`, `idletext`, `markers`); burada yalnız G/Ç: proje adı -> cwd çözümü
//! (çağıran verir), git worktree ana klasörü (`.git` dosyası okunur, süreç AÇILMAZ), `TODO_MAX_BYTES` sınırı, okuma. Yazan tek işlev
//! [`write_doc`] (proje belgesi; `persist`/`realfx`/`ideaexport` çağırır).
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
pub const TODO_MAX_BYTES: u64 = cops_steward_core::advance::TODO_MAX_BYTES;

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
/// `gitdir:` + `commondir` izlenir. Sonuç `/.git` ile bitiyorsa ana worktree klasörü. `Ok(None)` = git deposu değil (ya da ana
/// klasörü yok); `Err` = BAKILAMADI (klasör yok/okunamıyor, `.git` okunamıyor ya da biçimi tanınmıyor).
fn common_root(cwd: &Path) -> Result<Option<PathBuf>, ()> {
    if !std::fs::metadata(cwd).map_err(drop)?.is_dir() {
        return Err(());
    }
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        let dot = d.join(".git");
        let meta = match std::fs::metadata(&dot) {
            Ok(m) => m,
            Err(e) if is_absent(&e) => {
                dir = d.parent();
                continue;
            }
            Err(_) => return Err(()),
        };
        if meta.is_dir() {
            return Ok(Some(d.to_path_buf()));
        }
        let text = std::fs::read_to_string(&dot).map_err(drop)?;
        let gd = text.lines().find_map(|l| l.strip_prefix("gitdir:"));
        let gd = d.join(gd.ok_or(())?.trim());
        let common = match std::fs::read_to_string(gd.join("commondir")) {
            Ok(c) => gd.join(c.trim()),
            Err(e) if is_absent(&e) => gd,
            Err(_) => return Err(()),
        };
        let common = match std::fs::canonicalize(&common) {
            Ok(c) => c,
            Err(e) if is_absent(&e) => return Ok(None), // git: "not a git repository: <yol>"
            Err(_) => return Err(()),
        };
        let main = common.file_name().is_some_and(|n| n == ".git");
        return Ok(common.parent().filter(|_| main).map(Path::to_path_buf));
    }
    Ok(None)
}

fn is_absent(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(e.kind(), NotFound | NotADirectory)
}

/// [`doc_lookup`] sonucu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocLookup {
    Found(PathBuf),
    /// Dosya gerçekten yok.
    Missing,
    /// BAKILAMADI (klasör bilinmiyor/yok, git bilgisi okunamadı): "yok" sayılmaz.
    Unknown,
}

/// py: web_steward._doc_lookup. Python git'i çalıştırır, burada `.git` okunur: git'in kendi reddi ("dubious ownership") burada yoktur.
pub fn doc_lookup(cwd: &str, fname: &str) -> DocLookup {
    if cwd.is_empty() {
        return DocLookup::Unknown;
    }
    let common = common_root(Path::new(cwd));
    let looked = common.is_ok();
    let mut roots = vec![PathBuf::from(cwd)];
    roots.extend(common.ok().flatten());
    for root in roots {
        let (Some(rp), Some(rr)) = (real(&root.join(fname)), real(&root)) else {
            continue;
        };
        if rp.starts_with(&rr) && rp != rr && rp.is_file() {
            return DocLookup::Found(rp);
        }
    }
    if looked {
        DocLookup::Missing
    } else {
        DocLookup::Unknown
    }
}

/// py: web_steward._doc_path. Bulunamadı ile bakılamadıyı ayırmayan çağıranlar için ikisi de `None`.
pub fn doc_path(cwd: &str, fname: &str) -> Option<PathBuf> {
    match doc_lookup(cwd, fname) {
        DocLookup::Found(p) => Some(p),
        DocLookup::Missing | DocLookup::Unknown => None,
    }
}

/// py: web_steward._doc_write_path. Belgenin YAZILACAK gerçek yolu: symlink (worktree belge bağı) çözülür ki atomik yazım bağı kopyayla
/// değiştirmesin. Dosya hiçbir yerde yoksa klasördeki yeni yol; var ama proje kökü dışına çıkıyorsa (ya da kırık bağ) `None` = yazma.
pub fn doc_write_path(cwd: &str, fname: &str) -> Option<PathBuf> {
    doc_path(cwd, fname).or_else(|| {
        let p = Path::new(cwd).join(fname);
        std::fs::symlink_metadata(&p).is_err().then_some(p)
    })
}

/// UTF-8 olmayan `0x80..=0xFF` baytının metindeki karşılığı (Python `surrogateescape` U+DC80.. kullanır, Rust `String` taşıyamaz):
/// özel kullanım alanının sonundaki `ESC + bayt`. Belgede bu karakterler ZATEN varsa okuma `Err` (belirsiz geri yazım yapılmaz).
const ESC: u32 = 0x10_F700;

fn escaped_byte(c: char) -> Option<u8> {
    let b = (c as u32).checked_sub(ESC)?;
    u8::try_from(b).ok().filter(|b| *b >= 0x80)
}

/// py: web_steward._read_doc. TAMAMI geri yazılacak belgenin metni (yoksa ""): UTF-8 olmayan baytlar [`write_doc`]ta aynen geri
/// yazılır; satır sonları Python metin kipi gibi (`\r\n`/`\r` -> `\n`).
pub fn read_doc(path: &Path) -> Result<String, String> {
    let raw = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        if chunk.valid().chars().any(|c| escaped_byte(c).is_some()) {
            return Err("ambiguous private-use characters in document".into());
        }
        out.push_str(chunk.valid());
        out.extend(
            chunk
                .invalid()
                .iter()
                .filter_map(|b| char::from_u32(ESC + u32::from(*b))),
        );
    }
    Ok(out.replace("\r\n", "\n").replace('\r', "\n"))
}

/// py: web_steward._write_doc.
pub fn write_doc(path: &Path, text: &str) -> Result<(), String> {
    let mut raw: Vec<u8> = Vec::with_capacity(text.len());
    let mut buf = [0u8; 4];
    for c in text.chars() {
        match escaped_byte(c) {
            Some(b) => raw.push(b),
            None => raw.extend_from_slice(c.encode_utf8(&mut buf).as_bytes()),
        }
    }
    cops_state::fsutil::atomic_write_bytes(path, &raw, None).map_err(|e| e.to_string())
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
    crate::persist::git_line(
        cwd,
        &["rev-list", "--count", "main..HEAD"],
        std::time::Duration::from_secs(10),
    )?
    .trim()
    .parse()
    .ok()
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

    /// py: web_steward._open_work_close_of. "İş yok" kapatmasının sayısı: `None` = TODO.md var ama okunamıyor (sınır üstü, izin,
    /// kırık bağ) ya da bakılamadı (klasör bilinmiyor, git bilgisi okunamadı); dosya gerçekten yoksa ya da paylaşılan dosyada bu
    /// projeye etiketli satır yoksa 0.
    pub fn open_work_close(&self, proj: &str) -> Option<i64> {
        if let Some(n) = self.open_work_gated(proj) {
            return Some(n);
        }
        let cwd = (self.cwd_of)(proj);
        let path = match doc_lookup(&cwd, "TODO.md") {
            DocLookup::Found(p) => p,
            DocLookup::Unknown => return None,
            DocLookup::Missing => {
                let there = std::fs::symlink_metadata(Path::new(&cwd).join("TODO.md")).is_ok();
                return (!there).then_some(0);
            }
        };
        let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= TODO_MAX_BYTES);
        // okunabilir dosyada `open_work_gated` `None` = paylaşılan dosyada etiketli satır yok; değilse ilk bakış geçici bir hatayla düştü
        (small && std::fs::File::open(&path).is_ok() && self.shared(proj, &cwd, &path)).then_some(0)
    }

    /// py: web_steward._oldest_open_of ("" = yok)
    pub fn oldest_open(&self, proj: &str) -> String {
        let Some((text, cwd, path)) = self.read(proj, "TODO.md") else {
            return String::new();
        };
        oldest_open_text(&text, proj, self.shared(proj, &cwd, &path))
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
