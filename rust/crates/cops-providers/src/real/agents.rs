//! `ucli_agents.py` token yarısı: oturuma özel ajan token'ı (0600 dosya) ve kayıt defteri (yalnız SHA-256 özeti).
//!
//! Token hiçbir dönüşe, hata metnine, `Debug`a ya da günlüğe girmez; yalnız dosyaya yazılır.
//!
//! Kayıt defteri oku-değiştir-yazı iki dilde de `ucli_agents.json.lock` (`flock`) altındadır. Fark: kilit alınamazsa
//! Python süreç içi kilitle sürer, burada hata döner. Bozuk defter ezilmeden önce `.corrupt-<özet>` kopyası bırakılır.

use crate::probe::Paths;
use crate::pyjson::Py;
use crate::real::lock::{FileLock, LOCK_TIMEOUT};
use crate::real::{docs::DOC_MAX_BYTES, effects, fsio, oserr};
use crate::spawn_exec::DiagSink;
use crate::ucli::is_child_name;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::sync::{Arc, LazyLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// `_SAFE_NAME_RE` (`\A...\Z`, main `fcd2f242`: sondaki satır sonu artık kabul edilmez).
static SAFE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9_.-]{0,99}\z").expect("sabit desen"));

/// Nesne olmayan üst kayıt: spawn düşer (Python `TypeError`).
pub const BAD_PARENT_RECORD: &str = "ucli_agents: üst oturum kaydı nesne değil; defteri düzelt";

/// Token baytı sayısı (`secrets.token_hex(32)`).
const TOKEN_BYTES: usize = 32;
/// `parent_for_token`ın baktığı en uzun aday (karakter).
const TOKEN_MAX_CHARS: usize = 256;
/// `MAX_LIVE_CHILDREN`: üst başına en çok canlı çocuk.
pub const MAX_LIVE_CHILDREN: usize = 2;
/// `MAX_RECORDS_PER_PARENT`: durmuş çocuk kayıtlarından en yeni N tanesi tutulur.
pub const MAX_RECORDS_PER_PARENT: usize = 50;
/// `STARTING_GRACE_SECONDS`: "starting" kaydı oturum görünmese de bu kadar süre canlı sayılır.
pub const STARTING_GRACE_SECONDS: f64 = 120.0;

/// `reserve_child` reddi. `DepthLimit`/`LiveLimit` Python'da `(None, why)` (uç 429); `Failed` Python istisnası
/// (OSError sınıfı, bozuk kayıttan `ValueError`/`TypeError`/`AttributeError`...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveError {
    DepthLimit,
    LiveLimit,
    Failed(String),
}

impl ReserveError {
    /// Python'daki `why` metni (`Failed` için istisna sınıf adı).
    pub fn message(&self) -> String {
        match self {
            ReserveError::DepthLimit => "an agent cannot start agents (depth limit 1)".into(),
            ReserveError::LiveLimit => {
                format!("live agent limit reached ({MAX_LIVE_CHILDREN} per parent): stop one first")
            }
            ReserveError::Failed(class) => class.clone(),
        }
    }

    /// Uç durumu: sınırlar 429 (`handle_start`); istisna 429 DEĞİL (Python'da işlenmeden yayılır).
    pub fn is_limit(&self) -> bool {
        !matches!(self, ReserveError::Failed(_))
    }
}

/// Rastgele bayt ve saat kaynağı (testte sabitlenir).
#[derive(Debug, Clone, Copy)]
pub struct Sources {
    pub entropy: fn(&mut [u8]) -> io::Result<()>,
    /// `time.time()`.
    pub now: fn() -> f64,
}

fn urandom(buf: &mut [u8]) -> io::Result<()> {
    fs::File::open("/dev/urandom")?.read_exact(buf)
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl Default for Sources {
    fn default() -> Self {
        Sources {
            entropy: urandom,
            now: unix_now,
        }
    }
}

#[derive(Clone)]
pub struct AgentRegistry {
    state_file: String,
    token_dir: String,
    sources: Sources,
    diag: Option<Arc<dyn DiagSink>>,
}

impl std::fmt::Debug for AgentRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentRegistry")
            .field("state_file", &self.state_file)
            .field("token_dir", &self.token_dir)
            .finish_non_exhaustive()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// Sabit zamanlı eşitlik (`secrets.compare_digest`; uzunluk sızabilir).
fn same_digest(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn entry<'a>(object: &'a mut Vec<(String, Py)>, key: &str, empty: Py) -> &'a mut Py {
    let at = match object.iter().position(|(k, _)| k == key) {
        Some(i) => i,
        None => {
            object.push((key.to_string(), empty));
            object.len() - 1
        }
    };
    &mut object[at].1
}

fn object_mut(v: &mut Py) -> Option<&mut Vec<(String, Py)>> {
    match v {
        Py::Object(o) => Some(o),
        _ => None,
    }
}

/// `float(v or 0)`; hata Python istisna sınıf adı. (`"1_0"` gibi alt çizgili metin Rust'ta ValueError.)
fn py_float(v: Option<&Py>) -> Result<f64, String> {
    let Some(v) = v.filter(|v| v.truthy()) else {
        return Ok(0.0);
    };
    match v {
        Py::Bool(_) => Ok(1.0),
        Py::Int(i) => Ok(*i as f64),
        Py::Float(f) => Ok(*f),
        Py::BigInt(s) => s.parse().map_err(|_| "ValueError".to_string()),
        Py::Str(s) => s.trim().parse().map_err(|_| "ValueError".to_string()),
        _ => Err("TypeError".into()),
    }
}

/// `int(v or 0)`; i128'e sığmayan değer `OverflowError` (Python sınırsız tam sayıdır: bilinen fark).
fn py_int(v: Option<&Py>) -> Result<i128, String> {
    let Some(v) = v.filter(|v| v.truthy()) else {
        return Ok(0);
    };
    match v {
        Py::Bool(_) => Ok(1),
        Py::Int(i) => Ok(i128::from(*i)),
        Py::BigInt(s) => s.parse().map_err(|_| "OverflowError".to_string()),
        Py::Str(s) => s.trim().parse().map_err(|_| "ValueError".to_string()),
        Py::Float(f) if f.is_nan() => Err("ValueError".into()),
        Py::Float(f) if f.is_infinite() || f.abs() >= 1.0e38 => Err("OverflowError".into()),
        Py::Float(f) => Ok(f.trunc() as i128),
        _ => Err("TypeError".into()),
    }
}

fn int_py(n: i128) -> Py {
    i64::try_from(n).map_or_else(|_| Py::BigInt(n.to_string()), Py::Int)
}

/// `data[key]` nesne olarak (`load` zaten güvence eder).
fn section_mut<'a>(data: &'a mut Vec<(String, Py)>, key: &str) -> &'a mut Vec<(String, Py)> {
    let slot = entry(data, key, Py::Object(Vec::new()));
    if !slot.is_object() {
        *slot = Py::Object(Vec::new());
    }
    match slot {
        Py::Object(o) => o,
        _ => unreachable!("yukarıda nesneye çevrildi"),
    }
}

/// `dict.update(fields)`: var olan anahtar yerinde, yenisi sona.
fn update_fields(record: &mut Vec<(String, Py)>, fields: Vec<(String, Py)>) {
    for (k, v) in fields {
        *entry(record, &k, Py::Null) = v;
    }
}

/// `sorted((r.get("created") or 0, n))` anahtarı: sayı ya da metin; karışık ya da başka tür >=2 elemanda `TypeError`.
enum Created {
    Num(f64),
    Text(String),
    Other,
}

/// `_prune`: üstün durmuş kayıtlarından en yeni `MAX_RECORDS_PER_PARENT` kalır.
fn prune(children: &mut Vec<(String, Py)>, parent: &str) -> Result<(), String> {
    let mut stopped: Vec<(Created, String)> = Vec::new();
    for (n, r) in children.iter() {
        let mine = r.is_object()
            && r.get("parent").and_then(Py::as_str) == Some(parent)
            && r.get("status").and_then(Py::as_str) == Some("stopped");
        if !mine {
            continue;
        }
        let key = match r.get("created").filter(|v| v.truthy()) {
            Some(Py::Str(s)) => Created::Text(s.clone()),
            Some(Py::Array(_) | Py::Object(_)) => Created::Other,
            other => Created::Num(py_float(other)?),
        };
        stopped.push((key, n.clone()));
    }
    if stopped.len() < 2 {
        return Ok(());
    }
    let texts = stopped
        .iter()
        .filter(|(k, _)| matches!(k, Created::Text(_)))
        .count();
    let nums = stopped
        .iter()
        .filter(|(k, _)| matches!(k, Created::Num(_)))
        .count();
    if nums != stopped.len() && texts != stopped.len() {
        return Err("TypeError".into());
    }
    stopped.sort_by(|(a, an), (b, bn)| {
        let order = match (a, b) {
            (Created::Num(x), Created::Num(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
            (Created::Text(x), Created::Text(y)) => x.cmp(y),
            _ => Ordering::Equal,
        };
        order.then_with(|| an.cmp(bn))
    });
    let drop = stopped.len().saturating_sub(MAX_RECORDS_PER_PARENT);
    for (_, n) in stopped.iter().take(drop) {
        children.retain(|(k, _)| k != n);
    }
    Ok(())
}

impl AgentRegistry {
    pub fn new(paths: &Paths) -> AgentRegistry {
        AgentRegistry {
            state_file: paths.ucli_agents_json(),
            token_dir: paths.ucli_agent_token_dir(),
            sources: Sources::default(),
            diag: None,
        }
    }

    /// Reddedilen kilidin (`file_lock_refused`) yazılacağı günlük.
    pub fn with_diag(mut self, diag: Arc<dyn DiagSink>) -> AgentRegistry {
        self.diag = Some(diag);
        self
    }

    pub fn with_sources(mut self, sources: Sources) -> AgentRegistry {
        self.sources = sources;
        self
    }

    pub fn token_file(&self, session: &str) -> String {
        format!("{}/{session}", self.token_dir)
    }

    fn lock(&self) -> io::Result<FileLock> {
        FileLock::acquire_logged(&self.state_file, "/", LOCK_TIMEOUT, self.diag.as_deref())
    }

    /// `_load`: yok/bozuk/nesne olmayan belge boş defter; `parents`/`children` nesne değilse boşaltılır.
    fn load(&self) -> Vec<(String, Py)> {
        let parsed = fsio::read_bytes(&self.state_file, DOC_MAX_BYTES)
            .and_then(|b| Py::parse(std::str::from_utf8(&b).ok()?));
        let mut data = match parsed {
            Some(Py::Object(o)) => o,
            _ => Vec::new(),
        };
        for key in ["parents", "children"] {
            let slot = entry(&mut data, key, Py::Object(Vec::new()));
            if !slot.is_object() {
                *slot = Py::Object(Vec::new());
            }
        }
        data
    }

    /// `get_child(name)["parent_caps"]`: çocuk kaydı nesne değilse ya da alan yoksa None (kilitsiz okuma).
    pub fn child_parent_caps(&self, name: &str) -> Option<Py> {
        let data = Py::Object(self.load());
        data.get("children")?.get(name)?.get("parent_caps").cloned()
    }

    /// `get_child`: kayıt yok ya da nesne değilse None (kilitsiz okuma; kopya).
    pub fn get_child(&self, name: &str) -> Option<Py> {
        let data = Py::Object(self.load());
        data.get("children")?
            .get(name)
            .filter(|r| r.is_object())
            .cloned()
    }

    /// `children_of`: `parent` alanı `parent`a eşit nesne kayıtları (defter sırasıyla).
    pub fn children_of(&self, parent: &str) -> Vec<(String, Py)> {
        self.all_children()
            .into_iter()
            .filter(|(_, r)| r.get("parent").and_then(Py::as_str) == Some(parent))
            .collect()
    }

    /// `all_children`: nesne olan bütün çocuk kayıtları (defter sırasıyla).
    pub fn all_children(&self) -> Vec<(String, Py)> {
        match self.load().into_iter().find(|(k, _)| k == "children") {
            Some((_, Py::Object(ch))) => ch.into_iter().filter(|(_, r)| r.is_object()).collect(),
            _ => Vec::new(),
        }
    }

    /// `is_live`: durdurulmamış ve (oturum çalışıyor ya da "starting" tazesi). `now` yoksa saat kaynağı. Hata: Python
    /// istisna sınıf adı (kayıt nesne değilse `AttributeError`, `created` sayıya çevrilemezse `ValueError`/`TypeError`).
    pub fn is_live(
        &self,
        rec: &Py,
        running: &HashSet<String>,
        name: &str,
        now: Option<f64>,
    ) -> Result<bool, String> {
        if !rec.is_object() {
            return Err("AttributeError".into());
        }
        if rec.get("status").and_then(Py::as_str) == Some("stopped") {
            return Ok(false);
        }
        if running.contains(name) {
            return Ok(true);
        }
        let t = now.unwrap_or_else(|| (self.sources.now)());
        if rec.get("status").and_then(Py::as_str) != Some("starting") {
            return Ok(false);
        }
        Ok(t - py_float(rec.get("created"))? < STARTING_GRACE_SECONDS)
    }

    /// `reserve_child`: kilit altında üst başına canlı çocuk sınırını denetler ve `<üst>_aj<N>` adını "starting" olarak
    /// ayırır. `exists(ad)`: ad başka yerde kullanılıyorsa N atlanır. Kilit dönmeden bırakılır (çağıran spawn kilidini
    /// SONRA alır; iç içe tutma yok).
    pub fn reserve_child(
        &self,
        parent: &str,
        running: &HashSet<String>,
        exists: &dyn Fn(&str) -> bool,
        fields: Vec<(String, Py)>,
    ) -> Result<String, ReserveError> {
        if is_child_name(parent) {
            return Err(ReserveError::DepthLimit);
        }
        let failed = |class: String| ReserveError::Failed(class);
        let os = |e: io::Error| failed(oserr::class_name(&e).to_string());
        let _lock = self.lock().map_err(os)?;
        let mut data = self.load();
        let mut live = 0usize;
        for (n, r) in section_mut(&mut data, "children").iter() {
            if r.is_object()
                && r.get("parent").and_then(Py::as_str) == Some(parent)
                && self.is_live(r, running, n, None).map_err(failed)?
            {
                live += 1;
            }
        }
        if live >= MAX_LIVE_CHILDREN {
            return Err(ReserveError::LiveLimit);
        }
        // `setdefault(parent, {"seq": 0})`; nesne olmayan kayıtta `.get` AttributeError
        let parents = section_mut(&mut data, "parents");
        if !parents.iter().any(|(k, _)| k == parent) {
            parents.push((
                parent.to_string(),
                Py::Object(vec![("seq".into(), Py::Int(0))]),
            ));
        }
        let prec = parents
            .iter_mut()
            .find(|(k, _)| k == parent)
            .map(|(_, v)| v);
        let Some(Py::Object(prec)) = prec else {
            return Err(failed("AttributeError".into()));
        };
        let mut n =
            py_int(prec.iter().find(|(k, _)| k == "seq").map(|(_, v)| v)).map_err(failed)?;
        let name = loop {
            n += 1;
            let name = format!("{parent}_aj{n}");
            let taken = section_mut(&mut data, "children")
                .iter()
                .any(|(k, _)| *k == name);
            if !taken && !exists(&name) {
                break name;
            }
        };
        let parents = section_mut(&mut data, "parents");
        if let Some(Py::Object(prec)) = parents
            .iter_mut()
            .find(|(k, _)| k == parent)
            .map(|(_, v)| v)
        {
            *entry(prec, "seq", Py::Null) = int_py(n);
        }
        let mut rec = vec![
            ("parent".to_string(), Py::Str(parent.to_string())),
            ("status".to_string(), Py::Str("starting".into())),
            ("created".to_string(), Py::Float((self.sources.now)())),
        ];
        update_fields(&mut rec, fields);
        let children = section_mut(&mut data, "children");
        children.push((name.clone(), Py::Object(rec)));
        prune(children, parent).map_err(failed)?;
        self.save(data).map_err(os)?;
        Ok(name)
    }

    /// `update_child`: kayıt nesneyse alanları günceller (yoksa/nesne değilse hiçbir şey yazılmaz).
    pub fn update_child(&self, name: &str, fields: Vec<(String, Py)>) -> Result<(), String> {
        let os = |e: io::Error| oserr::class_name(&e).to_string();
        let _lock = self.lock().map_err(os)?;
        let mut data = self.load();
        let rec = section_mut(&mut data, "children")
            .iter_mut()
            .find(|(k, _)| k == name)
            .and_then(|(_, v)| object_mut(v));
        let Some(rec) = rec else { return Ok(()) };
        update_fields(rec, fields);
        self.save(data).map_err(os)
    }

    /// `mark_stopped(name, reason)`: `status=stopped`, `stopped_at`, `reason` (yalnız boş değilse).
    pub fn mark_stopped(&self, name: &str, reason: &str) -> Result<(), String> {
        let mut fields = vec![
            ("status".to_string(), Py::Str("stopped".into())),
            ("stopped_at".to_string(), Py::Float((self.sources.now)())),
        ];
        if !reason.is_empty() {
            fields.push(("reason".to_string(), Py::Str(reason.into())));
        }
        self.update_child(name, fields)
    }

    /// `_keep_corrupt_copy`: defter bozuksa üzerine yazmadan ÖNCE 0600 kopya. Okunamayan (ya da sınırı aşan) defter
    /// ya da yazılamayan kopya hata: üzerine yazılmaz.
    fn keep_corrupt_copy(&self) -> io::Result<()> {
        let (file, size) = match fsio::open_regular(&self.state_file) {
            Ok(opened) => opened,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if size > DOC_MAX_BYTES {
            return Err(io::Error::other("defter çok büyük"));
        }
        let mut raw = Vec::new();
        file.take(DOC_MAX_BYTES).read_to_end(&mut raw)?;
        let healthy = std::str::from_utf8(&raw)
            .ok()
            .and_then(Py::parse)
            .is_some_and(|data| {
                data.is_object()
                    && ["parents", "children"]
                        .iter()
                        .all(|k| data.get(k).is_none_or(Py::is_object))
            });
        if healthy {
            return Ok(());
        }
        let copy = format!(
            "{}.corrupt-{}",
            self.state_file,
            &hex(&Sha256::digest(&raw))[..12]
        );
        let opened = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(copy);
        match opened {
            Ok(mut out) => out.write_all(&raw),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// `_save`: dizin 0700 (yoksa), dosya 0600 atomik.
    fn save(&self, data: Vec<(String, Py)>) -> io::Result<()> {
        self.keep_corrupt_copy()?;
        if let Some((dir, _)) = self.state_file.rsplit_once('/') {
            effects::makedirs(dir, 0o700).map_err(|(_, e)| e)?;
        }
        effects::atomic_write_text(
            &self.state_file,
            &Py::Object(data).dumps_pretty(),
            Some(0o600),
        )
    }

    fn write_token_file(&self, session: &str, token: &str) -> io::Result<String> {
        effects::makedirs(&self.token_dir, 0o700).map_err(|(_, e)| e)?;
        fs::set_permissions(&self.token_dir, Permissions::from_mode(0o700))?;
        let path = self.token_file(session);
        effects::atomic_write_text(&path, token, Some(0o600))?;
        Ok(path)
    }

    /// `issue_token`: yeni token (eskisi geçersizleşir). Dönen DOSYA YOLU. Hata: Python istisna SINIF ADI
    /// (`ValueError` çocuk/güvensiz ad; `PermissionError` vb.).
    pub fn issue_token(&self, session: &str) -> Result<String, String> {
        if is_child_name(session) {
            return Err("ValueError".into());
        }
        let os = |e: io::Error| oserr::class_name(&e).to_string();
        let mut raw = [0u8; TOKEN_BYTES];
        (self.sources.entropy)(&mut raw).map_err(os)?;
        let token = hex(&raw);
        // dosya adı olacak: yan etkiden (kilit dosyası, dizin) ÖNCE denetlenir
        if !SAFE_NAME.is_match(session) {
            return Err("ValueError".into());
        }
        // dosya + özet TEK kilitte: eşzamanlı çağrılarda ayrışmasın
        let _lock = self.lock().map_err(os)?;
        // defter kopyalanamıyorsa token dosyasına da dokunma
        self.keep_corrupt_copy().map_err(os)?;
        let mut data = self.load();
        // nesne olmayan eski üst kayıt: token yazılmadan ÖNCE ret
        let bad = data
            .iter()
            .find(|(k, _)| k == "parents")
            .and_then(|(_, p)| p.get(session));
        if bad.is_some_and(|r| !r.is_object()) {
            return Err("TypeError".into());
        }
        let path = self.write_token_file(session, &token).map_err(os)?;
        let parents = object_mut(entry(&mut data, "parents", Py::Object(Vec::new())));
        let record = parents.map(|p| entry(p, session, Py::Object(Vec::new())));
        let Some(record) = record.and_then(object_mut) else {
            return Err("TypeError".into());
        };
        *entry(record, "sha256", Py::Null) = Py::Str(digest(&token));
        *entry(record, "issued", Py::Null) = Py::Float((self.sources.now)());
        entry(record, "seq", Py::Int(0));
        self.save(data).map_err(os)?;
        Ok(path)
    }

    /// Bearer token -> üst oturum adı; geçerli değilse None. Bütün kayıtlar karşılaştırılır.
    pub fn parent_for_token(&self, token: &str) -> Option<String> {
        if token.is_empty() || token.chars().count() > TOKEN_MAX_CHARS {
            return None;
        }
        let wanted = digest(token);
        let data = self.load();
        let Some((_, Py::Object(parents))) = data.iter().find(|(k, _)| k == "parents") else {
            return None;
        };
        let mut found = None;
        for (name, record) in parents {
            if record
                .get("sha256")
                .and_then(Py::as_str)
                .is_some_and(|d| same_digest(&wanted, d))
            {
                found = Some(name.clone());
            }
        }
        found
    }

    /// Üst oturum kapandı: token dosyası silinir (güvensiz adda dosyaya dokunulmaz), özet düşer.
    pub fn revoke_parent(&self, session: &str) -> Result<(), String> {
        let os = |e: io::Error| oserr::class_name(&e).to_string();
        let _lock = self.lock().map_err(os)?;
        if SAFE_NAME.is_match(session) {
            let _ = fs::remove_file(self.token_file(session));
        }
        let mut data = self.load();
        let record = object_mut(entry(&mut data, "parents", Py::Object(Vec::new())))
            .and_then(|p| p.iter_mut().find(|(k, _)| k == session))
            .and_then(|(_, v)| object_mut(v));
        let Some(record) = record else { return Ok(()) };
        let before = record.len();
        record.retain(|(k, _)| k != "sha256");
        if record.len() != before {
            self.save(data).map_err(os)?;
        }
        Ok(())
    }
}
