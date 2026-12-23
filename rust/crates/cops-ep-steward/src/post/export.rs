//! D+ `/api/steward/review/export` (C9 üçüncü dilim, `docs/rs-ep-steward.md` §28): `web_steward.http_review_export` ->
//! `web_review.export_findings` (YEREL dal). Onaylı (ya da `rtodo`/`rtbd` için doğrulanmamış) bulgular projenin git deposundaki
//! `TODO.md`/`TOBEDECIDED.md`/`RTODO.md`/`RTBD.md` sonuna eklenir, `findings.json`da `exported` olur. Uzak proje (`_export_remote`)
//! HER hâlde Python'da kalır.
//!
//! GERİ ALINAMAZ yazım (yanlış klasör, yanlışlıkla `exported`) olduğu için tasarım şudur: önce HER ŞEY bellekte hesaplanır
//! (bulgular, eskime denetimi, hedef kökler, hedef dosya metinleri, geçici dosyalar); hesapta ya da hazırlıkta tek bir belirsizlik
//! `None` (= Python'a) döndürür ve diskte görünür HİÇBİR değişiklik bırakmaz. Ancak sonra: (1) hedef dosyalar yerine konur,
//! (2) `findings.json` TEK yazımla (eskimiş bulgular `rejected` + dışa aktarılanlar `exported`) kaydedilir, (3) günlük yazılır.
//! Python eskimiş-bulgu kaydını hedef dosyalardan ÖNCE ayrı yazar; son durum aynıdır, burada bulgu durumu hedef dosyadan SONRA
//! yazıldığı için araya giren bir hata bulguyu dosya yokken `exported` bırakamaz (yeniden denemede dosyada olan bulgu zaten
//! `already` sayılır).
use super::{brain, s, Clock, Cx};
use crate::digests::redaction_matches_python;
use crate::exportio::{self, strs, WritePath};
use crate::projdir::{live_fleet, live_scan, project_cwd, LiveCwd};
use crate::store;
use cops_ep_state::badge::valid_name;
use cops_review_core::export as rx;
use cops_review_core::py;
use cops_review_core::redact::redact_secrets;
use cops_state::{pycompat, Json, Map, StateDocs};
use std::cell::Cell;
use std::collections::HashSet;

/// `VERDICTS`.
const VERDICTS: [&str; 3] = ["verified", "refuted", "unclear"];

/// `_keep_verdict_state`.
fn keep_verdict_state(rec: &mut Map) {
    if let Some(Json::Str(st)) = rec.get("state") {
        if VERDICTS.contains(&st.as_str()) {
            let st = Json::from(st.as_str());
            rec.insert("verdict_state".into(), st);
        }
    }
}

/// `_redacted_row(r, by="")`: metin alanlarında gizli değer maskelenir. Maskeleme Python ile bire bir kanıtlanamıyorsa `None`.
fn redacted_row(r: &Map, auto: Option<&AutoRules>) -> Option<Map> {
    let mut out = r.clone();
    // `by="auto"` ve gövdede gizli desen varsa GÖVDE çıkarılır (TBD#268 c): yalnız başlık + yer yazılır
    if let Some(a) = auto {
        if (a.body_sensitive)(&out) {
            out.insert("body".into(), Json::from(""));
        }
    }
    for k in ["title", "body", "where", "note"] {
        if let Some(Json::Str(t)) = out.get(k) {
            if t.is_empty() {
                continue;
            }
            if !redaction_matches_python(t) {
                return None;
            }
            let masked = redact_secrets(t, &[]);
            out.insert(k.into(), Json::from(masked.as_str()));
        }
    }
    Some(out)
}

fn obj(fields: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in fields {
        m.insert(k.to_string(), v);
    }
    Json::Object(m)
}

/// `by="auto"` kuralları (`web_review.export_sensitive` + `steward_advance.body_sensitive`). Bu crate review-run'a bağlı DEĞİL: kurallar
/// çağıranın (cops-review-wire) verdiği işlevlerdir. `by="auto"` iken kurallar yoksa dışa aktarım YAPILMAZ (`None`, kapalı yön).
pub struct AutoRules<'a> {
    /// OTOMATİK dışa aktarımı engelleyen "gizli" bulgu (kayıt, `id` olmadan).
    pub export_sensitive: &'a dyn Fn(&Map) -> bool,
    pub body_sensitive: &'a dyn Fn(&Map) -> bool,
}

/// `web_review.export_findings(cfg, project, fname, by=, states=)` YEREL dal, reviewer kimliği `sid` ile (`only`/`note` yok: otomatik
/// yol bunları vermez). `None` = Python'a (diskte hiçbir şey değişmedi). `by == "auto"` için `rules` ZORUNLU.
#[allow(clippy::too_many_arguments)]
pub fn export_findings_local(
    docs: &StateDocs,
    clock: &Clock,
    sid: &str,
    scan: Option<&cops_procscan::Config>,
    project: &str,
    fname: &str,
    states: &[&str],
    by: &str,
    rules: Option<&AutoRules>,
) -> Option<Json> {
    if fname.is_empty() || fname.contains('/') || fname.contains("..") || fname.contains('\0') {
        return Some(store::error("invalid target file"));
    }
    if by == "auto" && rules.is_none() {
        return None;
    }
    let cx = Cx {
        docs,
        clock,
        root: store::root(docs, sid),
        sid: sid.to_string(),
        scan,
    };
    cx.export_findings(project, fname, states, None, "", by, rules)
}

/// `kind` -> (dosya, durumlar, `rtodo`/`rtbd` süzgeci: `Some(karar mı)`, not).
type Kind = (
    &'static str,
    &'static [&'static str],
    Option<bool>,
    &'static str,
);

fn kind_of(kind: &str) -> Option<Kind> {
    const UNVERIFIED: &[&str] = &["new", "unclear"];
    const APPROVED: &[&str] = &["approved"];
    match kind {
        "rtodo" => Some(("RTODO.md", UNVERIFIED, Some(false), "doğrulanmamış")),
        "rtbd" => Some(("RTBD.md", UNVERIFIED, Some(true), "doğrulanmamış")),
        "todo" => Some(("TODO.md", APPROVED, None, "")),
        "tbd" => Some(("TOBEDECIDED.md", APPROVED, None, "")),
        _ => None,
    }
}

/// Tek hedef grubunun planı (grup sırası korunur: uyarı ve çözülemeyen listesi Python sırasıyla kurulur).
enum Plan {
    /// Beklenmeyen sembolik bağ: yazılmaz.
    Refused { root: String, ids: Vec<String> },
    Write {
        root: String,
        target: String,
        ids: Vec<String>,
        grp: Vec<Map>,
    },
}

impl Cx<'_> {
    /// `project_cwd` dördüncü kaynağı: kurulu taramadan ([`live_scan`]), yoksa bilinmiyor (`None` = Python'a).
    fn live(&self) -> Box<dyn FnOnce() -> Option<Vec<LiveCwd>> + '_> {
        match self.scan {
            Some(cfg) => Box::new(live_scan(cfg)),
            None => Box::new(|| None),
        }
    }

    /// `http_review_export`. `None` = Python'a (hiçbir şey yazılmadı).
    pub(super) fn review_export(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "export review findings") {
            return Some(d);
        }
        if let Some(e) = self.not_reviewer()? {
            return Some(e);
        }
        let kind = {
            let k = pycompat::str_or_empty(data.get("kind"));
            if k.is_empty() {
                "todo".to_string()
            } else {
                k
            }
        };
        let Some((fname, states, only, note)) = kind_of(&kind) else {
            return Some(store::error("kind must be todo, tbd, rtodo or rtbd"));
        };
        let project = pycompat::str_or_empty(data.get("project"));
        self.export_findings(&project, fname, states, only, note, "", None)
    }

    /// `web_review.export_findings(cfg, project, fname, states=, only=, note=)` (`by=""`, yerel dal).
    #[allow(clippy::too_many_arguments)]
    fn export_findings(
        &self,
        project: &str,
        fname: &str,
        states: &[&str],
        only: Option<bool>,
        note: &str,
        by: &str,
        rules: Option<&AutoRules>,
    ) -> Option<Json> {
        let auto = (by == "auto").then_some(rules).flatten();
        let project = pycompat::strip(project).to_string();
        if project.is_empty() || !valid_name(&project) {
            return Some(store::error("invalid project name"));
        }
        let (_, hosts) = crate::resolver::owners_hosts(self.docs, &self.sid)?;
        if hosts.contains_key(&project) {
            return None; // `_export_remote`: uzak sürücü, her hâlde Python
        }
        // `project_cwd(project)`: fleet + instances + canlı süreç taraması (tarama kurulu değilse ya da düştüyse Python'a)
        let cwd = project_cwd(self.docs, &project, live_fleet(self.docs), self.live())?;
        if cwd.is_empty() || !std::fs::metadata(&cwd).is_ok_and(|m| m.is_dir()) {
            if !cwd.is_empty() && !cwd.starts_with('/') {
                return None;
            }
            return Some(store::error(&format!(
                "project folder not found: {project}"
            )));
        }
        if !cwd.starts_with('/') {
            return None; // göreli klasör süreç dizinine göre çözülür (copsd ile panel farklı olabilir)
        }
        let stamp = self.clock.stamp.get(..10)?.to_string();
        let t = self.clock.now;
        let path = self.file("findings.json");
        // bozuk depo kilit dosyası bile yaratmadan Python'a (kanıt yedeğini o alır)
        self.load(&path)?;
        let _l = Self::lock_of(&self.root)?;
        let mut data = match self.load(&path)? {
            None => Map::new(),
            Some(Json::Object(m)) => m,
            Some(_) => return None, // `_refuse_corrupt`
        };
        let mut keys: Vec<&String> = data.keys().collect();
        keys.sort();
        let mut rows: Vec<Map> = Vec::new();
        for k in keys {
            let Json::Object(v) = &data[k] else { continue };
            let proj_ok = matches!(v.get("project"), Some(Json::Str(p)) if *p == project);
            let state_ok =
                matches!(v.get("state"), Some(Json::Str(st)) if states.contains(&st.as_str()));
            if !proj_ok || !state_ok {
                continue;
            }
            if let Some(want) = only {
                if rx::is_decision(v) != want {
                    continue;
                }
            }
            if let Some(a) = auto {
                if (a.export_sensitive)(v) {
                    continue; // otomatik yazımda hassas bulgu atlanır (elle `review export` yazar)
                }
            }
            let mut r = v.clone();
            r.insert("id".into(), Json::from(k.as_str()));
            rows.push(redacted_row(&r, auto)?);
        }
        if !note.is_empty() {
            for r in &mut rows {
                let merged = if py::truthy(r.get("note")) {
                    format!("{}; {note}", py::str_or_empty(r.get("note")))
                } else {
                    note.to_string()
                };
                r.insert("note".into(), Json::from(merged.as_str()));
            }
        }

        // hedef kök çözücüsü: başka proje klasörleri (`claudeops/...` öneki) Python'un `project_cwd`i gibi çözülür; belirsizlik = None
        let failed = Cell::new(false);
        let resolve = |name: &str| -> String {
            match project_cwd(self.docs, name, live_fleet(self.docs), self.live()) {
                Some(d) if d.is_empty() || d.starts_with('/') => d,
                _ => {
                    failed.set(true);
                    String::new()
                }
            }
        };
        let root_of = |r: &Map| -> Option<String> {
            let root = rx::export_root(r, &project, &cwd, resolve).ok()?;
            (!failed.get() && (root.is_empty() || root.starts_with('/'))).then_some(root)
        };

        // koddaki duruma karşı denetim (yalnız bellekte): eskimiş bulgu yazılmaz, değişen dosya işaretlenir
        let mut dropped = false;
        let mut kept: Vec<Map> = Vec::new();
        for mut r in rows {
            let root = root_of(&r)?;
            let (chk, chk_root) = rx::row_in_repo(&r, &root, &cwd);
            let id = py::to_str(r.get("id")?);
            if let Some(why) = rx::stale_reason(&chk, &chk_root) {
                let Some(Json::Object(rec)) = data.get_mut(&id) else {
                    return None;
                };
                keep_verdict_state(rec);
                rec.insert("state".into(), s("rejected"));
                rec.insert("decided_by".into(), s("stale-check"));
                rec.insert("decided_at".into(), Json::Float(t));
                rec.insert("stale_reason".into(), Json::from(why.as_str()));
                dropped = true;
            } else {
                if exportio::changed_after_review(&chk, &chk_root)? {
                    let prev = if py::truthy(r.get("note")) {
                        format!("{}; ", py::str_or_empty(r.get("note")))
                    } else {
                        String::new()
                    };
                    let n =
                        format!("{prev}dosya incelemeden sonra değişti, hâlâ geçerli mi doğrula");
                    r.insert("note".into(), Json::from(n.as_str()));
                }
                kept.push(r);
            }
        }
        let rows = kept;
        if rows.is_empty() {
            if dropped {
                self.save(&path, &Json::Object(data))?;
            }
            let msg = if states == ["approved"] {
                "no approved findings to export"
            } else {
                "no findings to export"
            };
            return Some(obj(vec![
                ("ok", Json::Bool(false)),
                ("error", s(msg)),
                ("project", s(&project)),
            ]));
        }

        // hedef köke göre gruplama (kök çözülemezse YAZMA)
        let mut groups: Vec<(String, Vec<Map>)> = Vec::new();
        let mut unresolved: Vec<String> = Vec::new();
        for r in &rows {
            let root = root_of(r)?;
            if root.is_empty() {
                unresolved.push(py::to_str(r.get("id")?));
            } else if let Some(g) = groups.iter_mut().find(|(k, _)| *k == root) {
                g.1.push(r.clone());
            } else {
                groups.push((root, vec![r.clone()]));
            }
        }
        let mut warn = String::new();
        let no_target_ids = unresolved.clone();
        if !unresolved.is_empty() {
            warn = format!(
                "{} bulgu için hedef git deposu bulunamadı (review-combo dizinine yazılmaz): {}",
                unresolved.len(),
                unresolved
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let log_no_target = || {
            if !no_target_ids.is_empty() {
                self.log(
                    &self.root,
                    "review_export_no_target",
                    vec![
                        ("project", s(&project)),
                        ("file", s(fname)),
                        ("ids", strs(&no_target_ids)),
                    ],
                );
            }
        };
        if groups.is_empty() {
            // Python: eskimiş bulgu kaydı (varsa) zaten yazılmıştı; başka bulgu yazımı yok
            if dropped {
                self.save(&path, &Json::Object(data))?;
            }
            log_no_target();
            return Some(obj(vec![
                ("ok", Json::Bool(false)),
                ("error", s("no git repo target for findings")),
                ("project", s(&project)),
                ("warning", s(&warn)),
                ("unresolved", strs(&unresolved)),
            ]));
        }
        let reviews = self.file("reviews").to_string_lossy().into_owned();
        // her grup için hedef yol (diske yazım YOK)
        let build = |grp: &[Map], text: &str| -> exportio::Built {
            rx::appended_export(text, grp, &reviews, &stamp).ok()
        };
        let mut plans: Vec<Plan> = Vec::new();
        let mut seen: HashSet<(std::path::PathBuf, String)> = HashSet::new();
        for (root, grp) in groups {
            let ids: Vec<String> = grp
                .iter()
                .map(|r| r.get("id").map(py::to_str))
                .collect::<Option<_>>()?;
            let target = match exportio::write_path(&root, fname) {
                WritePath::Defer => return None,
                WritePath::Refused => {
                    plans.push(Plan::Refused { root, ids });
                    continue;
                }
                WritePath::Path(p) => p,
            };
            // iki grup AYNI dosyaya çıkarsa Python ikinciyi birincinin yazdığı metinle okur: hazırlıkla modellenemez
            let parent = std::fs::canonicalize(py::dirname(&target)).ok()?;
            if !seen.insert((parent, py::basename(&target).to_string())) {
                return None;
            }
            if ids
                .iter()
                .any(|id| !data.get(id).is_some_and(|r| r.as_object().is_some()))
            {
                return None;
            }
            match std::fs::metadata(&target) {
                Ok(m) if !m.is_file() => return None,
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return None,
                _ => {}
            }
            plans.push(Plan::Write {
                root,
                target,
                ids,
                grp,
            });
        }

        // ── yazım: önce hedef dosyalar, sonra bulgu durumu, sonra günlük ──────────────────────────────────────────
        let mut targets: Vec<String> = Vec::new();
        let mut written: Vec<String> = Vec::new();
        let mut already: Vec<String> = Vec::new();
        let mut refused: Vec<(&str, String, Vec<String>)> = Vec::new(); // (olay, kök, bulgu kimlikleri)
        for plan in plans {
            let add_warn = |warn: &mut String, text: String| {
                if !warn.is_empty() {
                    warn.push_str("; ");
                }
                warn.push_str(&text);
            };
            match plan {
                Plan::Refused { root, ids } => {
                    add_warn(
                        &mut warn,
                        format!(
                            "{} beklenmeyen bir sembolik bağ, yazılmadı",
                            py::path_join(&root, &[fname])
                        ),
                    );
                    unresolved.extend(ids.iter().cloned());
                    refused.push(("review_export_symlink_refused", root, ids));
                }
                Plan::Write {
                    root,
                    target,
                    ids,
                    grp,
                } => {
                    let w = match exportio::append_export(&target, &mut |text| build(&grp, text)) {
                        exportio::Append::Done(w) => w,
                        // Python yeniden koşar; dosyada olan bulgu `already` sayılır
                        exportio::Append::Failed => return None,
                        exportio::Append::Conflict => {
                            add_warn(
                                &mut warn,
                                format!("{target} yazılırken sürekli değişti, yazılmadı"),
                            );
                            unresolved.extend(ids.iter().cloned());
                            refused.push(("review_export_conflict", root, ids));
                            continue;
                        }
                    };
                    for id in &ids {
                        if !w.contains(id) {
                            already.push(id.clone());
                        }
                        let Some(Json::Object(rec)) = data.get_mut(id) else {
                            return None;
                        };
                        keep_verdict_state(rec);
                        rec.insert("state".into(), s("exported"));
                        rec.insert("exported_to".into(), s(&target));
                        rec.insert("exported_at".into(), Json::Float(t));
                        if !by.is_empty() {
                            rec.insert("exported_by".into(), s(by));
                        }
                    }
                    written.extend(w);
                    targets.push(target);
                }
            }
        }
        self.save(&path, &Json::Object(data))?;
        log_no_target();
        for (event, root, ids) in &refused {
            self.log(
                &self.root,
                event,
                vec![
                    ("project", s(&project)),
                    ("file", s(fname)),
                    ("root", s(root)),
                    ("ids", strs(ids)),
                ],
            );
        }
        if targets.is_empty() {
            return Some(obj(vec![
                ("ok", Json::Bool(false)),
                ("error", s("no writable target for findings")),
                ("project", s(&project)),
                ("warning", s(&warn)),
                ("unresolved", strs(&unresolved)),
            ]));
        }
        let mut ev = vec![
            ("project", s(&project)),
            ("file", s(fname)),
            ("written", strs(&written)),
            ("already", strs(&already)),
        ];
        if !by.is_empty() {
            ev.push(("by", s(by)));
        }
        self.log(&self.root, "review_export", ev);
        let mut res = obj(vec![
            ("ok", Json::Bool(true)),
            ("project", s(&project)),
            ("file", s(&targets[0])),
            ("files", strs(&targets)),
            ("written", strs(&written)),
            ("already", strs(&already)),
        ]);
        if !warn.is_empty() {
            if let Json::Object(m) = &mut res {
                m.insert("warning".into(), s(&warn));
                m.insert("unresolved".into(), strs(&unresolved));
            }
        }
        Some(res)
    }
}
