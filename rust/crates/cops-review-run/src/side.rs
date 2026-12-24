//! D6: tick yan işleri (YAZANLAR), Python `web_review.py`: `process_verdicts`, `auto_approve`, `before_tbd`, `auto_export` (+
//! `manual_export_needed`, `export_sensitive`, `_note_skipped_secret`, `_redacted_row`), `store_reports` (+ `_copy_masked`),
//! `store_commit`. Hepsi tek kimliğin `ReviewStore`u üzerinde çalışır; dış dünya [`SideHost`] kancasından gelir (okuyucu, bildirici,
//! sahiplik, yerel `export_findings`, sohbet maskesi, alt süreç kapısı). Yerel `export_findings` ZATEN `cops-ep-steward`ta vardır
//! (Cx'e bağlı, tokio çeker): buraya KOPYALANMAZ, [`SideHost::export_local`] kancasıdır (copsdev bağlar). `_export_remote` D9.
//!
//! Python'dan bilinçli farklar: (1) maskeleme Python ile kanıtlanamıyorsa (`redaction_matches_python` false) karar fail-closed:
//! `export_sensitive` true, `store_commit` dosyası `held`, `redacted_row` `None`; (2) `state.json` bozuksa Python yedek alıp `{}`
//! ile üstüne yazar, burada `review_auto_export_failed` olayı ve yazım YOK; (3) kopyalama hatasında geçici dosya silinir (Python
//! bırakır); (4) `is_sensitive` regex'i `regex` crate'i ile (Python `\b` yalnız `dsn` için elle: Unicode işaret/ek harf ayrıntısı
//! `char::is_alphanumeric` ile).
use crate::fsx::{ascii_json, uniq_tmp};
use crate::gitrun::Exec;
use crate::redact_guard::redaction_matches_python;
use crate::revstore::{
    self, commit_reviews, dest_guard, is_fable_path, write_fable_index, VisCache,
    STORE_COMMIT_INTERVAL,
};
use crate::selfverify::{os_repr, REMOTE_VERIFY_SESSION};
use crate::text::tail;
use cops_review_core::error::{Error, Result};
use cops_review_core::flow::{
    apply_verdicts, requeue_stale_verify, text_hash, VERIFY_REQUEUE_SECONDS,
};
use cops_review_core::parse::scan_verdicts;
use cops_review_core::py;
use cops_review_core::redact::redact_secrets;
use cops_review_core::store::ReviewStore;
use cops_state::json::{Json, Map};
use cops_state::statedocs::Read;
use cops_state::StateDocs;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// `AUTO_APPROVE_SEVERITIES`: `review_auto_approve` düzeyi -> önem kümesi (3 = HEPSİ).
pub fn auto_approve_severities(level: i64) -> &'static [&'static str] {
    match level {
        1 => &["P3"],
        2 => &["P2", "P3"],
        3 => &["P1", "P2", "P3"],
        _ => &[],
    }
}

/// `BEFORE_TBD_STATES`.
pub const BEFORE_TBD_STATES: [&str; 2] = ["unclear", "refuted"];
/// `STORE_SUFFIXES`.
const STORE_SUFFIXES: [&str; 2] = [".md", ".usage.jsonl"];

/// `steward.Config`in bu işlevlerin okuduğu alanlar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SideCfg {
    pub review_auto_approve: i64,
    pub review_before_tbd_dir: String,
    pub review_store_dir: String,
    pub review_store_commit: bool,
    pub review_store_git_dir: String,
    pub review_auto_export: bool,
}

/// `_VERDICT_READER`: sahibin oturumunun son asistan metni `(oturum, metin)` ya da `None` (sahip yok/uzak/oturum yok/çoklu).
pub trait VerdictReader: Send + Sync {
    fn read(&self, project: &str) -> Option<(String, String)>;
}

/// Dış dünya. Hepsi `Send + Sync`.
pub trait SideHost: Send + Sync {
    /// `sw.log_event(event, paths=<kimlik>, **fields)`; `root` = kimliğin `steward` kökü.
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>);
    /// `web_steward.notify_phone(text, title=...)`; `Err` = Python istisnası (çağıranlar yutar).
    fn notify_phone(&self, text: &str, title: Option<&str>) -> std::result::Result<bool, String>;
    /// `set_verdict_reader` ile kurulan okuyucu (yoksa `None`: `process_verdicts` hiçbir şey yapmaz).
    fn verdict_reader(&self) -> Option<&dyn VerdictReader>;
    /// `set(ownership().get("hosts") or {})`: uzak projeler. `Err` = Python istisnası (iletisi `repr`).
    fn remote_projects(&self) -> std::result::Result<HashSet<String>, String>;
    /// Yerel `export_findings(cfg, project, fname, now, by=, states=)` (copsdev'de `cops-ep-steward`a bağlanır). `Err` = istisna `repr`i.
    fn export_local(
        &self,
        project: &str,
        fname: &str,
        now: f64,
        by: &str,
        states: &[&str],
    ) -> std::result::Result<Json, String>;
    /// `periodic.redact(txt)[0]` (sohbet günlüğü maskesi); `None` = kanıtlanamadı (dosya kopyalanmaz, sonraki turda yeniden).
    fn mask_chat(&self, text: &str) -> Option<String>;
    /// git/gh/glab kapısı.
    fn exec(&self) -> &dyn Exec;
}

// ── gizli değer sözcük deseni (`steward_advance._SENSITIVE_RE`) ──────────────────────────────────────────────────

static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)parola|şifre|sifre|password|passwd|credential|secret|api[ _-]?key|gizli (?:değer|anahtar)")
        .expect("sabit kalıp")
});
static DSN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)dsn").expect("sabit kalıp"));

fn word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn sensitive(text: &str) -> bool {
    // Python `re.I`de `İ`/`ı` `i` ile denktir, Rust `(?i)`de değil (bayt konumları değişir, `dsn` denetimi folded metinde)
    let t = text.replace(['İ', 'ı'], "i");
    if SENSITIVE.is_match(&t) {
        return true;
    }
    DSN.find_iter(&t).any(|m| {
        !t[..m.start()].chars().next_back().is_some_and(word)
            && !t[m.end()..].chars().next().is_some_and(word)
    })
}

/// `steward_advance.is_sensitive(rec)`: başlık + yerde parola/gizli deseni.
pub fn is_sensitive(rec: &Map) -> bool {
    sensitive(&format!(
        "{} {}",
        py::str_or_empty(rec.get("title")),
        py::str_or_empty(rec.get("where"))
    ))
}

/// `steward_advance.body_sensitive(rec)`.
pub fn body_sensitive(rec: &Map) -> bool {
    sensitive(&py::str_or_empty(rec.get("body")))
}

/// `rv.redact_secrets(text)`; Python ile bire bir kanıtlanamıyorsa `None`.
pub fn mask(text: &str) -> Option<String> {
    redaction_matches_python(text).then(|| redact_secrets(text, &[]))
}

/// `export_sensitive(rec)`: OTOMATİK dışa aktarımı engelleyen "gizli" bulgu (metinde gerçek gizli DEĞER var).
pub fn export_sensitive(rec: &Map) -> bool {
    let txt = ["title", "where", "note"]
        .iter()
        .map(|k| py::str_or_empty(rec.get(*k)))
        .collect::<Vec<_>>()
        .join(" ");
    if !is_sensitive(rec) {
        return false;
    }
    match mask(&txt) {
        Some(m) => m != txt,
        None => true,
    }
}

/// `_redacted_row(r, by)`: metin alanlarında gizli değer maskelenir; `by == "auto"` ve gövdede gizli desen varsa gövde çıkarılır.
/// Maskeleme Python ile kanıtlanamıyorsa `None`.
pub fn redacted_row(r: &Map, by: &str) -> Option<Map> {
    let mut out = r.clone();
    if by == "auto" && body_sensitive(&out) {
        out.insert("body".into(), "".into());
    }
    for k in ["title", "body", "where", "note"] {
        if let Some(Json::Str(t)) = out.get(k) {
            if t.is_empty() {
                continue;
            }
            let m = mask(t)?;
            out.insert(k.into(), m.as_str().into());
        }
    }
    Some(out)
}

fn strs(v: &[String]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect())
}

pub(crate) fn local_date(t: f64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(t.floor() as i64, 0)
        .single()
        .map_or_else(String::new, |d| d.format("%Y-%m-%d").to_string())
}

static STORE_TS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{14}$").expect("sabit kalıp"));
static FINDING_FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.f\d{2}\.md$").expect("sabit kalıp"));

/// Yan işler: tek kimliğin deposu + kancalar + süreç içi belleği (`_HELD_SENSITIVE_NOTIFIED`, `_STORE_DENIED`, görünürlük önbelleği).
pub struct Side {
    store: Arc<ReviewStore>,
    docs: Arc<StateDocs>,
    host: Arc<dyn SideHost>,
    vis: VisCache,
    held_notified: Mutex<HashSet<String>>,
    store_denied: Mutex<HashMap<String, String>>,
}

impl Side {
    pub fn new(store: Arc<ReviewStore>, docs: Arc<StateDocs>, host: Arc<dyn SideHost>) -> Side {
        Side {
            store,
            docs,
            host,
            vis: VisCache::new(),
            held_notified: Mutex::default(),
            store_denied: Mutex::default(),
        }
    }

    /// Görünürlük önbelleği (testler sıfırlar).
    pub fn vis_cache(&self) -> &VisCache {
        &self.vis
    }

    fn root(&self) -> String {
        self.store.paths.root.to_string_lossy().into_owned()
    }

    fn log(&self, event: &str, fields: Vec<(&str, Json)>) {
        self.host.log_event(
            &self.root(),
            event,
            fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        );
    }

    /// `process_verdicts(cfg, now)`: `verify_sent` bulguların projeleri için sahibin oturumunun son yanıtındaki
    /// `STEWARD-REVIEW-VERDICT` satırlarını işler. Uygulanan fid'ler döner.
    pub fn process_verdicts(&self, now: f64) -> Result<Vec<String>> {
        let Some(reader) = self.host.verdict_reader() else {
            return Ok(Vec::new());
        };
        let data = self.store.load_findings()?;
        let mut projects: Vec<String> = data
            .values()
            .filter_map(Json::as_object)
            .filter(|v| {
                py::is_str(v.get("state"), "verify_sent")
                    && py::truthy(v.get("project"))
                    && !py::str_in(v.get("verify_session"), &["self", REMOTE_VERIFY_SESSION])
            })
            .map(|v| py::str_or_empty(v.get("project")))
            .collect();
        projects.sort();
        projects.dedup();
        let mut applied: Vec<String> = Vec::new();
        let requeued = {
            // cevapsız kalan oturum doğrulaması yeniden sıraya (karar yalnız son mesajdan okunur)
            let _g = self.store.lock()?;
            let mut cur0 = self.store.load_findings()?;
            let requeued = requeue_stale_verify(&mut cur0, now, VERIFY_REQUEUE_SECONDS)?;
            if !requeued.is_empty() {
                self.store.save_findings(cur0)?;
            }
            requeued
        };
        if !requeued.is_empty() {
            self.log(
                "review_verify_requeued",
                vec![("findings", strs(&requeued))],
            );
        }
        for proj in projects {
            let Some((session, text)) = reader.read(&proj) else {
                continue;
            };
            let verdicts = scan_verdicts(&text);
            if verdicts.is_empty() {
                continue;
            }
            let h = text_hash(&text);
            let (done, states) = {
                let _g = self.store.lock()?;
                let mut cur = self.store.load_findings()?;
                let done = apply_verdicts(&mut cur, &proj, &verdicts, &h, &session, now, "", "");
                let mut states = Map::new();
                for f in &done {
                    let st = cur
                        .get(f)
                        .and_then(Json::as_object)
                        .and_then(|r| r.get("state"))
                        .cloned()
                        .unwrap_or(Json::Null);
                    states.insert(f.clone(), st);
                }
                if !done.is_empty() {
                    self.store.save_findings(cur)?;
                }
                (done, states)
            };
            if !done.is_empty() {
                self.log(
                    "review_verdicts",
                    vec![
                        ("project", proj.as_str().into()),
                        ("session", session.as_str().into()),
                        ("findings", strs(&done)),
                        ("verdicts", Json::Object(states)),
                    ],
                );
                applied.extend(done);
            }
        }
        Ok(applied)
    }

    /// `auto_approve(cfg, now)`: `review_auto_approve` > 0 ise `verified` bulguları KENDİLİĞİNDEN onaylar (`decided_by=auto`); `unclear`
    /// HİÇBİR düzeyde, başlık/yerinde parola/gizli sözcük geçen bulgu HER düzeyde sahibe kalır. Dosyaya YAZMAZ (export ayrı adım).
    pub fn auto_approve(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>> {
        let sev = auto_approve_severities(cfg.review_auto_approve);
        if sev.is_empty() {
            return Ok(Vec::new());
        }
        let mut items: Vec<(String, Json)> = self.store.load_findings()?.into_iter().collect();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        let mut done: Vec<String> = Vec::new();
        let mut held: Vec<(String, Map)> = Vec::new();
        for (fid, rec) in items {
            let Json::Object(rec) = rec else { continue };
            let sv = py::str_or_empty(rec.get("severity"));
            if !py::is_str(rec.get("state"), "verified") || !sev.contains(&sv.as_str()) {
                continue;
            }
            if is_sensitive(&rec) {
                held.push((fid, rec));
                continue;
            }
            let r = self.store.decide_finding(&fid, "approve", now, "auto")?;
            if r.get("ok").is_some_and(Json::truthy) {
                done.push(fid);
            }
        }
        let new_held: Vec<&(String, Map)> = {
            let g = self
                .held_notified
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            held.iter().filter(|(f, _)| !g.contains(f)).collect()
        };
        if !new_held.is_empty() {
            // tutulan bulgu SESSİZ beklemesin; proje+başlık tek olayla log'a, tek özetle telefona (fid başına bir kez)
            self.held_notified
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(new_held.iter().map(|(f, _)| f.clone()));
            let ids: Vec<String> = new_held.iter().take(20).map(|(f, _)| f.clone()).collect();
            self.log(
                "review_auto_approve_held",
                vec![
                    ("findings", strs(&ids)),
                    ("n", Json::Int(new_held.len() as i64)),
                ],
            );
            let lines = new_held
                .iter()
                .take(3)
                .map(|(_, r)| {
                    let p = if py::truthy(r.get("project")) {
                        py::str_or_empty(r.get("project"))
                    } else {
                        "?".to_string()
                    };
                    format!("{p}: {}", py::head(&py::str_or_empty(r.get("title")), 50))
                })
                .collect::<Vec<_>>()
                .join("; ");
            let _ = self.host.notify_phone(
                &format!(
                    "review: {} doğrulanmış bulgu başlık/yerinde parola/gizli sözcüğü geçtiği için otomatik onaylanmadı, onayını sen ver ({lines}).",
                    new_held.len()
                ),
                None,
            );
        }
        if !done.is_empty() {
            self.log(
                "review_auto_approve",
                vec![
                    ("findings", strs(&done)),
                    ("level", Json::Int(cfg.review_auto_approve)),
                ],
            );
        }
        Ok(done)
    }

    /// `before_tbd(cfg, now)`: `review_before_tbd_dir` doluysa `unclear`/`refuted` bulguları `<klasör>/BEFORETBD-<tarih>.md` sonuna
    /// ekler (commit/push OTOMATİK DEĞİL). Tek yazım: başlıktaki bulgu kimliği herhangi bir `BEFORETBD*.md`te varsa atlanır.
    pub fn before_tbd(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>> {
        let root = py::strip(&cfg.review_before_tbd_dir).to_string();
        if root.is_empty() || !Path::new(&root).is_dir() {
            return Ok(Vec::new());
        }
        let mut rows: Vec<(String, Map)> = self
            .store
            .load_findings()?
            .into_iter()
            .filter_map(|(k, v)| match v {
                Json::Object(m) if py::str_in(m.get("state"), &BEFORE_TBD_STATES) => Some((k, m)),
                _ => None,
            })
            .collect();
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let mut seen = String::new();
        let mut names: Vec<String> = std::fs::read_dir(&root)?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            if name.starts_with("BEFORETBD") && name.ends_with(".md") {
                if let Ok(b) = std::fs::read(Path::new(&root).join(&name)) {
                    let t = String::from_utf8(b).map_err(|_| {
                        Error::Value("UnicodeDecodeError: BEFORETBD dosyası UTF-8 değil".into())
                    })?;
                    seen.push_str(&t.replace("\r\n", "\n").replace('\r', "\n"));
                }
            }
        }
        let mut blocks: Vec<String> = Vec::new();
        let mut done: Vec<String> = Vec::new();
        for (fid, rec) in &rows {
            if seen.contains(&format!("## {fid} |")) {
                continue;
            }
            let mut probe = rec.clone();
            probe.insert(
                "title".into(),
                format!(
                    "{} {}",
                    py::str_or_empty(rec.get("title")),
                    py::str_or_empty(rec.get("body"))
                )
                .as_str()
                .into(),
            );
            let body = if is_sensitive(&probe) {
                "(parola/gizli değer geçtiği için gövde yazılmadı)".to_string()
            } else {
                py::head(&py::collapse_ws(&py::str_or_empty(rec.get("body"))), 1500).to_string()
            };
            let or_q = |k: &str| {
                if py::truthy(rec.get(k)) {
                    py::str_or_empty(rec.get(k))
                } else {
                    "?".to_string()
                }
            };
            let verdict = py::collapse_ws(&py::str_or_empty(rec.get("verdict")));
            blocks.push(format!(
                "## {fid} | {} | {}\n- Yer: `{}`\n- Başlık: {}\n- Doğrulama: {}\n- Bulgu gövdesi: {body}\n",
                or_q("severity"),
                py::to_str(rec.get("state").unwrap_or(&Json::Null)),
                or_q("where"),
                py::collapse_ws(&py::str_or_empty(rec.get("title"))),
                if verdict.is_empty() { "-".to_string() } else { verdict },
            ));
            done.push(fid.clone());
        }
        if blocks.is_empty() {
            return Ok(Vec::new());
        }
        let path = py::path_join(&root, &[&format!("BEFORETBD-{}.md", local_date(now))]);
        let head = if Path::new(&path).exists() {
            ""
        } else {
            "# BEFORETBD: reviewer bulguları, başka yerde kalıcı olmayanlar (belirsiz / çürütülen)\n> Otomatik yazıldı (review_before_tbd_dir). Sahip karar verir: karar verilemedi / saçma / TBD'ye taşı.\n"
        };
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        f.write_all(format!("{head}\n{}", blocks.join("\n")).as_bytes())?;
        self.log(
            "review_before_tbd",
            vec![("file", path.as_str().into()), ("findings", strs(&done))],
        );
        Ok(done)
    }

    /// `manual_export_needed(cfg)`: otomatik dışa aktarımın ATLADIĞI bulgular (yerel proje, onaylı/doğrulanamayan, gerçek gizli
    /// değer içeriyor). Okuma hatası = boş.
    pub fn manual_export_needed(&self) -> Vec<Json> {
        let Ok(remote) = self.host.remote_projects() else {
            return Vec::new();
        };
        let Ok(allf) = self.store.load_findings() else {
            return Vec::new();
        };
        let mut items: Vec<(&String, &Json)> = allf.iter().collect();
        items.sort_by(|a, b| a.0.cmp(b.0));
        let mut out = Vec::new();
        for (fid, v) in items {
            let Json::Object(v) = v else { continue };
            let proj = py::str_or_empty(v.get("project"));
            if py::str_in(v.get("state"), &["approved", "unclear"])
                && !remote.contains(&proj)
                && export_sensitive(v)
            {
                let title = mask(&py::str_or_empty(v.get("title"))).unwrap_or_default();
                let mut m = Map::new();
                m.insert("id".into(), fid.as_str().into());
                m.insert("project".into(), proj.as_str().into());
                m.insert(
                    "state".into(),
                    v.get("state").cloned().unwrap_or(Json::Null),
                );
                m.insert(
                    "severity".into(),
                    py::str_or_empty(v.get("severity")).as_str().into(),
                );
                m.insert("title".into(), py::head(&title, 140).into());
                out.push(Json::Object(m));
            }
        }
        out
    }

    fn state_path(&self) -> std::path::PathBuf {
        self.store.paths.root.join("state.json")
    }

    /// `sw.load_state`: bozuk dosya `Err` (Python yedek alıp `{}` döner; burada üstüne yazılmaz).
    fn load_state(&self) -> Result<Map> {
        let path = self.state_path();
        let name = self.docs.name_for(&path);
        match self.docs.read(&name, &path) {
            Read::Value(Json::Object(m)) | Read::Lossy(Json::Object(m)) => Ok(m),
            Read::Value(_) | Read::Lossy(_) | Read::Missing => Ok(Map::new()),
            Read::Corrupt => Err(Error::Value(format!("{}: bozuk", path.display()))),
        }
    }

    fn save_state(&self, st: Map) -> Result<()> {
        let path = self.state_path();
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let name = self.docs.name_for(&path);
        self.docs
            .write(&name, &path, &Json::Object(st), Some(0o600))
            .map(|_| ())
            .map_err(|e| Error::State(e.to_string()))
    }

    /// `_note_skipped_secret`: atlanan her bulgu için `review_auto_export_skipped_secret` olayı BİR kez (state'te `export_secret_noted`).
    pub fn note_skipped_secret(&self, now: f64) {
        let need = self.manual_export_needed();
        if need.is_empty() {
            return;
        }
        let res = (|| -> Result<Option<(Vec<String>, Vec<String>)>> {
            let _g = self.store.lock()?;
            let mut st = self.load_state()?;
            let mut noted = match st.get("export_secret_noted") {
                Some(Json::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            let fresh: Vec<&Json> = need
                .iter()
                .filter(|r| {
                    r.get("id")
                        .and_then(Json::as_str)
                        .is_some_and(|i| !noted.contains_key(i))
                })
                .collect();
            if fresh.is_empty() {
                return Ok(None);
            }
            let ids: Vec<String> = fresh
                .iter()
                .filter_map(|r| r.get("id").and_then(Json::as_str).map(str::to_string))
                .collect();
            let mut projects: Vec<String> = fresh
                .iter()
                .filter_map(|r| r.get("project").and_then(Json::as_str).map(str::to_string))
                .collect();
            projects.sort();
            projects.dedup();
            for i in &ids {
                noted.insert(i.clone(), Json::Float(now));
            }
            st.insert("export_secret_noted".into(), Json::Object(noted));
            self.save_state(st)?;
            Ok(Some((ids, projects)))
        })();
        match res {
            Ok(None) => {}
            Ok(Some((ids, projects))) => {
                let n = ids.len();
                let first: Vec<String> = ids.into_iter().take(20).collect();
                self.log(
                    "review_auto_export_skipped_secret",
                    vec![
                        ("findings", strs(&first)),
                        ("n", Json::Int(n as i64)),
                        ("projects", strs(&projects)),
                        ("hint", "elle export gerekiyor: py/cops steward -s reviewer review export <proje> --kind todo".into()),
                    ],
                );
            }
            Err(e) => self.log(
                "review_auto_export_failed",
                vec![("error", tail(&format!("{e}"), &[]).as_str().into())],
            ),
        }
    }

    /// `auto_export(cfg, now)`: `review_auto_export` açıksa YEREL projelerin `approved` bulgularını `TODO.md`'ye, `unclear` bulgularını
    /// `TOBEDECIDED.md`'ye yazar (`exported_by=auto`); tick başına EN ÇOK 1 proje. Yazım [`SideHost::export_local`] kancasıyla.
    pub fn auto_export(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>> {
        if !cfg.review_auto_export {
            return Ok(Vec::new());
        }
        let remote = self.host.remote_projects().map_err(Error::Value)?;
        let allf = self.store.load_findings()?;
        self.note_skipped_secret(now);
        for (fname, st) in [("TODO.md", "approved"), ("TOBEDECIDED.md", "unclear")] {
            let mut projects: Vec<String> = allf
                .values()
                .filter_map(Json::as_object)
                .filter(|v| py::is_str(v.get("state"), st))
                .map(|v| py::str_or_empty(v.get("project")))
                .filter(|p| !p.is_empty() && !remote.contains(p))
                .collect();
            projects.sort();
            projects.dedup();
            for proj in projects {
                let res = match self.host.export_local(&proj, fname, now, "auto", &[st]) {
                    Ok(r) => r,
                    Err(e) => {
                        self.log(
                            "review_auto_export_failed",
                            vec![
                                ("project", proj.as_str().into()),
                                ("file", fname.into()),
                                ("error", tail(&e, &[]).as_str().into()),
                            ],
                        );
                        continue;
                    }
                };
                if res.get("ok").is_some_and(Json::truthy) {
                    self.log(
                        "review_auto_export",
                        vec![
                            ("project", proj.as_str().into()),
                            ("file", fname.into()),
                            ("written", res.get("written").cloned().unwrap_or(Json::Null)),
                            ("already", res.get("already").cloned().unwrap_or(Json::Null)),
                        ],
                    );
                    return Ok(vec![proj]);
                }
            }
        }
        Ok(Vec::new())
    }

    /// `_copy_masked(src, dst)`: sohbet günlüğünü sır örüntüleri maskelenmiş kopyalar. `Ok(false)` = maskeleme kanıtlanamadı.
    fn copy_masked(&self, src: &Path, dst: &str) -> Result<bool> {
        let txt = revstore::read_text_replace(src)?;
        let Some(m) = self.host.mask_chat(&txt) else {
            return Ok(false);
        };
        std::fs::write(dst, m.as_bytes())?;
        Ok(true)
    }

    /// `store_reports(cfg)`: `review_store_dir` (sahibin ÖZEL klasörü) doluysa biten koşuların raporu ve sayaç günlüğü
    /// `<klasör>/reviews/...` altına AYNI göreli yolla kopyalanır (var olan dosya yeniden yazılmaz). Git komutu ÇALIŞTIRILMAZ
    /// (görünürlük sorgusu hariç). Dönen: kopyalanan göreli yollar. `now`: görünürlük önbelleği saati.
    pub fn store_reports(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>> {
        let root = py::strip(&cfg.review_store_dir).to_string();
        if root.is_empty() || !Path::new(&root).is_dir() {
            return Ok(Vec::new());
        }
        let src_root = self.store.paths.reviews.to_string_lossy().into_owned();
        let dst_root = py::path_join(&py::realpath(&root), &["reviews"]);
        if py::realpath(&dst_root).starts_with(&format!("{}/", py::realpath(&src_root))) {
            return Ok(Vec::new()); // hedef kaynağın içinde: özyineleme
        }
        let (ok, why) = dest_guard(&dst_root, self.host.exec(), &self.vis, now);
        if !ok {
            let first = {
                let mut g = self
                    .store_denied
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if g.get(&root) != Some(&why) {
                    g.insert(root.clone(), why.clone());
                    true
                } else {
                    false
                }
            };
            if first {
                self.log(
                    "review_store_denied",
                    vec![
                        ("root", root.as_str().into()),
                        ("reason", why.as_str().into()),
                    ],
                );
            }
            return Ok(Vec::new());
        }
        let mut copied: Vec<String> = Vec::new();
        for (dirpath, _dirs, files) in revstore::walk(Path::new(&src_root), &|_| false) {
            let ts = dirpath
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !STORE_TS.is_match(&ts) {
                continue;
            }
            for name in files {
                let full = dirpath.join(&name);
                let rel = py::relpath(&full.to_string_lossy(), &src_root);
                let fable_io = name == format!("{ts}.io.jsonl");
                if !(name.starts_with(&ts)
                    && (STORE_SUFFIXES.iter().any(|s| name.ends_with(s)) || fable_io))
                    || name.ends_with(".model.md")
                    || name.contains(".err")
                    || FINDING_FILE.is_match(&name)
                {
                    continue;
                }
                let dst = py::path_join(&dst_root, &[&rel]);
                if Path::new(&dst).exists()
                    || std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink())
                {
                    continue;
                }
                std::fs::create_dir_all(py::dirname(&dst))?;
                let tmp = uniq_tmp(&dst);
                let res: Result<bool> = if name.ends_with(".io.jsonl") {
                    self.copy_masked(&full, &tmp)
                } else {
                    std::fs::File::open(&full)
                        .and_then(|mut s| {
                            std::fs::File::create(&tmp)
                                .and_then(|mut d| std::io::copy(&mut s, &mut d))
                        })
                        .map(|_| true)
                        .map_err(Error::from)
                };
                match res {
                    Ok(true) => {
                        if let Err(e) = std::fs::rename(&tmp, &dst) {
                            let _ = std::fs::remove_file(&tmp);
                            return Err(e.into());
                        }
                        copied.push(rel);
                    }
                    Ok(false) => {
                        let _ = std::fs::remove_file(&tmp);
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(e);
                    }
                }
            }
        }
        if !copied.is_empty() {
            self.log(
                "review_store",
                vec![
                    ("root", root.as_str().into()),
                    ("n", Json::Int(copied.len() as i64)),
                ],
            );
            if copied
                .iter()
                .any(|c| is_fable_path(c) && c.ends_with(".md"))
            {
                if let Err(e) = write_fable_index(&dst_root) {
                    let msg = match &e {
                        Error::Io(io) => os_repr(io),
                        other => format!("{other}"),
                    };
                    self.log(
                        "review_fable_index_failed",
                        vec![("error", tail(&msg, &[]).as_str().into())],
                    );
                }
            }
        }
        Ok(copied)
    }

    /// `store_commit(cfg, now, force)`: `review_store_commit` açıksa günde bir `review_store_dir/reviews/` altındaki yeni dosyalar -prv
    /// depoya commit+push edilir. İlk çalışma KURU. Gizli değer taramasını geçemeyen dosyalar dışarıda kalır ve tek bildirimle
    /// duyurulur. Dönen: commit edilen dosya sayısı.
    pub fn store_commit(&self, cfg: &SideCfg, now: f64, force: bool) -> Result<usize> {
        let root = py::strip(&cfg.review_store_dir).to_string();
        if !cfg.review_store_commit || root.is_empty() || !Path::new(&root).is_dir() {
            return Ok(0);
        }
        let sp = py::path_join(&self.root(), &["review_store_commit.json"]);
        let mut st: Map = std::fs::read(&sp)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| Json::parse(&t).ok())
            .and_then(|j| match j {
                Json::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        if !force {
            if let Some(last) = st.get("last_at").filter(|v| **v != Json::Null) {
                let last = py::float(last).ok_or_else(|| {
                    Error::Value("TypeError/ValueError: last_at float değil".into())
                })?;
                if now - last < STORE_COMMIT_INTERVAL {
                    return Ok(0);
                }
            }
        }
        let dry = !py::truthy(st.get("dry_done"));
        let scan = |t: &str| mask(t);
        let res = commit_reviews(
            &root,
            &cfg.review_store_git_dir,
            &scan,
            dry,
            self.host.exec(),
        );
        st.insert("last_at".into(), Json::Float(now));
        let dry_done = if res.ok {
            Json::Bool(true)
        } else {
            st.get("dry_done").cloned().unwrap_or(Json::Null)
        };
        st.insert("dry_done".into(), dry_done);
        let write_state = |st: &Map| -> std::io::Result<()> {
            let tmp = uniq_tmp(&sp);
            std::fs::write(&tmp, ascii_json(&Json::Object(st.clone())).as_bytes())?;
            std::fs::rename(&tmp, &sp)
        };
        write_state(&st)?;
        self.log(
            "review_store_commit",
            vec![
                ("dry", Json::Bool(dry)),
                ("ok", Json::Bool(res.ok)),
                ("would", strs(&res.would)),
                ("held", strs(&res.held)),
                ("committed", Json::Int(res.committed as i64)),
                ("pushed", strs(&res.pushed)),
                ("error", res.error.as_str().into()),
            ],
        );
        let mut held = res.held.clone();
        held.sort();
        if !held.is_empty() {
            // soru DEĞİL bildirim: olay günlüğe + AYNI dosya kümesi için tek telefon bildirimi (küme değişmeden tekrar gitmez)
            let key: String = cops_review_core::flow::sha1_hex(held.join("\n").as_bytes())
                .chars()
                .take(12)
                .collect();
            self.log(
                "review_store_held",
                vec![
                    ("n", Json::Int(held.len() as i64)),
                    ("files", strs(&held[..held.len().min(5)])),
                ],
            );
            if st.get("held_notified").and_then(Json::as_str) != Some(key.as_str()) {
                let text = format!(
                    "review saklama: gizli değer taramasını geçemeyen {} dosya -prv commit'inin DIŞINDA kaldı: {}",
                    held.len(),
                    held[..held.len().min(3)].join(", ")
                );
                if let Ok(true) = self.host.notify_phone(&text, Some("claudeops review")) {
                    st.insert("held_notified".into(), key.as_str().into());
                }
            }
        } else {
            st.shift_remove("held_notified");
        }
        let _ = write_state(&st);
        Ok(res.committed)
    }
}
