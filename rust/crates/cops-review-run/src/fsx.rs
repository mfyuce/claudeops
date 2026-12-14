//! D4 dosya/süreç yardımcıları (Python `web_review.py`): izole agy HOME'u, claude güven dosyası, agy günlük taraması,
//! `/proc/<pid>/stat` başlangıç saati, artımlı UTF-8 çözücü, Python-biçimli `OSError` metni. Canlı durum dizinine DOKUNMAZ:
//! tüm yollar çağıranın verdiği köktedir.
use cops_review_core::agy::agy_settings;
use cops_state::fsutil::atomic_write_json;
use cops_state::json::{Json, Map};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub const AGY_TMP_KEEP_SECONDS: f64 = 86400.0;

pub fn wall_now() -> f64 {
    cops_state::now()
}

/// `/proc/<pid>/stat` alanları (`root` genellikle "/proc"; testte sahte kök): (durum harfi, süreç grubu, başlangıç saati tiki).
/// Süreç yok/okunamaz/ayrıştırılamaz = ("", "", ""). `comm` parantez içinde boşluk/parantez taşıyabilir: SON `)`den sonrası.
/// (`/proc/<pid>/fd` bağlarına dokunulmaz.)
pub fn proc_stat_in(root: &str, pid: i64) -> (String, String, String) {
    let none = || (String::new(), String::new(), String::new());
    if pid < 0 {
        return none();
    }
    let Ok(raw) = fs::read(format!("{root}/{pid}/stat")) else {
        return none();
    };
    let s = String::from_utf8_lossy(&raw);
    let Some(i) = s.rfind(')') else {
        return none();
    };
    let rest: Vec<&str> = s[i + 1..].split_whitespace().collect();
    match (rest.first(), rest.get(2), rest.get(19)) {
        (Some(st), Some(pg), Some(start)) => (st.to_string(), pg.to_string(), start.to_string()),
        _ => none(),
    }
}

/// `proc_start(pid)`: `/proc/<pid>/stat` `starttime` (tik); süreç yoksa "".
pub fn proc_start(pid: u32) -> String {
    proc_start_in("/proc", i64::from(pid))
}

pub fn proc_start_in(root: &str, pid: i64) -> String {
    proc_stat_in(root, pid).2
}

/// `proc_stat_fields` durum harfi (`Z`/`X` ölü sayılır); yok = "".
pub fn proc_state(pid: u32) -> String {
    proc_stat_in("/proc", i64::from(pid)).0
}

/// `_read_rc`: sarmalayıcının `<ts>.rc` dosyası (çıkış kodu); yok/bozuk = `None`.
pub fn read_rc(path: &str) -> Option<i64> {
    fs::read(path)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| t.trim().parse().ok())
}

static TMP_N: AtomicU64 = AtomicU64::new(0);

/// `_uniq_tmp`: pid + iş parçacığı + sayaç + zaman ekli (eşzamanlı yazarlar aynı `.tmp`yi ezmesin).
pub fn uniq_tmp(path: &str) -> String {
    let n = TMP_N.fetch_add(1, Ordering::Relaxed);
    let t = format!("{:?}", std::thread::current().id());
    let t: String = t.chars().filter(char::is_ascii_digit).collect();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("{path}.{}.{t}.{nanos:08x}{n:04x}.tmp", std::process::id())
}

/// `json.dump` varsayılanı: `ensure_ascii=True` (ASCII dışı `\uXXXX`, BMP dışı vekil çifti).
pub(crate) fn ascii_json(j: &Json) -> String {
    let mut out = String::new();
    for c in j.to_compact().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

/// `_ensure_claude_trust`: izole `.claude.json`a bu cwd için güven onayı (zaten onaylıysa yazmaz).
pub fn ensure_claude_trust(cj: &str, cwd: &str) -> io::Result<()> {
    let mut data = fs::read(cj)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| Json::parse(&t).ok())
        .and_then(|j| match j {
            Json::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default();
    data.entry("hasCompletedOnboarding".into())
        .or_insert(Json::Bool(true));
    data.entry("theme".into()).or_insert_with(|| "dark".into());
    if !matches!(data.get("projects"), Some(Json::Object(_))) {
        data.insert("projects".into(), Json::Object(Map::new()));
    }
    let Some(Json::Object(projects)) = data.get_mut("projects") else {
        unreachable!("projects nesne yapıldı")
    };
    if !matches!(projects.get(cwd), Some(Json::Object(_))) {
        projects.insert(cwd.into(), Json::Object(Map::new()));
    }
    let Some(Json::Object(ent)) = projects.get_mut(cwd) else {
        unreachable!("ent nesne yapıldı")
    };
    if ent.get("hasTrustDialogAccepted") == Some(&Json::Bool(true)) {
        return Ok(());
    }
    ent.insert("hasTrustDialogAccepted".into(), Json::Bool(true));
    let tmp = uniq_tmp(cj);
    let body = ascii_json(&Json::Object(data));
    let res = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(body.as_bytes())?;
        drop(f);
        fs::rename(&tmp, cj)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// `_copy_private`: gizli dosyayı gevşek izinle HİÇ görünmeden kopyala (0600 geçici dosya -> rename; hedef symlink ise
/// yerine yeni dosya konur).
pub fn copy_private(src: &str, dst: &str) -> io::Result<()> {
    let data = fs::read(src)?;
    let tmp = uniq_tmp(dst);
    let _ = fs::remove_file(&tmp);
    let res = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&data)?;
        drop(f);
        fs::rename(&tmp, dst)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// `os.makedirs(path, mode=m, exist_ok=True)`: Python 3.7+ yalnız YAPRAK dizine `mode` verir, ara dizinler öntanımlı.
pub fn makedirs_leaf_mode(path: &str, mode: u32) -> io::Result<()> {
    let p = Path::new(path);
    if p.is_dir() {
        return Ok(());
    }
    if let Some(parent) = p.parent().filter(|x| !x.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    match fs::DirBuilder::new().mode(mode).create(p) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

/// `agy_home`: review'a özel izole HOME (`<root>/agy_home[_n]`): kendi `settings.json`ı + gerçek HOME'dan KOPYALANAN belirteç.
/// Dönen yol `job::agy_home_path` ile aynı.
pub fn agy_home(
    root: &str,
    cwd: &str,
    allow: &[String],
    real_home: &str,
    slot: i64,
    now: f64,
) -> io::Result<String> {
    let real = format!("{real_home}/.gemini/antigravity-cli");
    let home = crate::job::agy_home_path(root, slot);
    let cfg = format!("{home}/.gemini/antigravity-cli");
    makedirs_leaf_mode(&cfg, 0o700)?;
    for name in ["antigravity-oauth-token", "installation_id"] {
        let _ = copy_private(&format!("{real}/{name}"), &format!("{cfg}/{name}"));
    }
    atomic_write_json(
        Path::new(&format!("{cfg}/settings.json")),
        &agy_settings(cwd, allow),
        None,
    )?;
    prune_agy_tmp(&format!("{home}/tmp"), now)?;
    Ok(home)
}

/// `_prune_agy_tmp`: yazılabilir `TMPDIR`; 1 günden eski kalıntılar silinir, hata yutulur.
pub fn prune_agy_tmp(tmp: &str, now: f64) -> io::Result<()> {
    makedirs_leaf_mode(tmp, 0o700)?;
    let cut = now - AGY_TMP_KEEP_SECONDS;
    let Ok(rd) = fs::read_dir(tmp) else {
        return Ok(());
    };
    for e in rd.flatten() {
        let fp = e.path();
        let old = fs::metadata(&fp)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|d| d.as_secs_f64() < cut);
        if old {
            let is_dir = fs::symlink_metadata(&fp).is_ok_and(|m| m.is_dir());
            let _ = if is_dir {
                fs::remove_dir_all(&fp)
            } else {
                fs::remove_file(&fp)
            };
        }
    }
    Ok(())
}

/// `_agy_log_names`: `cli-*.log` adları.
pub fn agy_log_names(dir: &str) -> BTreeSet<String> {
    fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.starts_with("cli-") && n.ends_with(".log"))
                .collect()
        })
        .unwrap_or_default()
}

/// `_first_new_agy_log`: koşu başlangıcından (`mtime >= since - 1`) sonraki ilk yeni `cli-*.log` içeriği; yoksa "".
pub fn first_new_agy_log(dir: &str, since: f64, exclude: &BTreeSet<String>) -> String {
    let go = || -> io::Result<String> {
        let mut cands: Vec<(f64, String)> = Vec::new();
        for e in fs::read_dir(dir)? {
            let e = e?;
            let Ok(n) = e.file_name().into_string() else {
                continue;
            };
            if n.starts_with("cli-") && n.ends_with(".log") && !exclude.contains(&n) {
                let mt = fs::metadata(e.path())?
                    .modified()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64());
                if mt >= since - 1.0 {
                    cands.push((mt, e.path().to_string_lossy().into_owned()));
                }
            }
        }
        cands.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        match cands.first() {
            Some((_, fp)) => Ok(String::from_utf8_lossy(&fs::read(fp)?).into_owned()),
            None => Ok(String::new()),
        }
    };
    go().unwrap_or_default()
}

/// Python `OSError` iletisi: `[Errno N] <strerror>[: 'dosya']`.
pub fn py_oserror(e: &io::Error, filename: Option<&str>) -> String {
    match e.raw_os_error() {
        Some(n) => {
            let full = e.to_string();
            let msg = full
                .strip_suffix(&format!(" (os error {n})"))
                .unwrap_or(&full);
            match filename {
                Some(f) => format!("[Errno {n}] {msg}: '{f}'"),
                None => format!("[Errno {n}] {msg}"),
            }
        }
        None => e.to_string(),
    }
}

/// `codecs.getincrementaldecoder("utf-8")("replace")`: parça sınırına düşen yarım çok baytlı dizi bir sonraki parçaya kalır.
#[derive(Debug, Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, chunk: &[u8]) -> String {
        let mut buf = std::mem::take(&mut self.pending);
        buf.extend_from_slice(chunk);
        let mut out = String::new();
        let mut i = 0;
        while i < buf.len() {
            match std::str::from_utf8(&buf[i..]) {
                Ok(s) => {
                    out.push_str(s);
                    break;
                }
                Err(e) => {
                    let v = e.valid_up_to();
                    out.push_str(std::str::from_utf8(&buf[i..i + v]).unwrap_or(""));
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{FFFD}');
                            i += v + n;
                        }
                        None => {
                            self.pending = buf[i + v..].to_vec();
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    /// `decode(b"", final=True)`: kalan yarım dizi tek U+FFFD.
    pub fn finish(&mut self) -> String {
        if std::mem::take(&mut self.pending).is_empty() {
            String::new()
        } else {
            "\u{FFFD}".to_string()
        }
    }
}
