//! D9: uzak projenin bulgularını uzak `TODO.md`/`TOBEDECIDED.md` sonuna yazan dışa aktarım (Python `web_review._export_remote` 3612 ve
//! `export_findings` 3709'un uzak dalı). Yerel dal `cops-ep-steward`ta (`export_local` kancası); burası yalnız uzak dalı ve
//! `export_findings` başındaki doğrulamayı yapar, yerel projeyi [`ExportFlow::Local`] ile çağırana bırakır.
//!
//! Yerel `stale_reason`/`changed_after_review` uzak ağaca bakamaz: atlanır; yerine uzak dosya metniyle tanımlayıcı denetimi
//! (`read_rel` + `stale_reason_text`). Hassas bulgu YALNIZ `by == "auto"`da atlanır. Çift yazma yok: dosyada `(review <id>)` varsa
//! yeniden yazılmaz, yine `exported` sayılır. Python'dan bilinçli fark: maskeleme Python ile kanıtlanamıyorsa (`redacted_row` `None`)
//! ya da depo/kilit okunamıyorsa HİÇBİR şey yazılmaz ve [`ExportFlow::Python`] döner (istek Python'a).
use super::ops::RemoteOps;
use super::RemoteReviewDriver;
use crate::http::{obj, valid_name};
use crate::side::{export_sensitive, local_date, redacted_row};
use crate::text::tail;
use cops_review_core::export::{
    appended_export, has_quoted_names, stale_reason_text, where_relpath,
};
use cops_review_core::flow::keep_verdict_state;
use cops_review_core::py;
use cops_review_core::store::ReviewStore;
use cops_state::json::{Json, Map};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// Proje başına süreç içi dışa aktarım kilidi (Python `_EXPORT_LOCKS`; sıra: önce bu, sonra depo kilidi).
fn export_lock(project: &str) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(Mutex::default);
    let mut map = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    map.entry(project.to_string()).or_default().clone()
}

/// `export_findings`in dayandığı `cfg` alanları (`cfg.sid` + `getattr(cfg, "lang", "tr")`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExportCfg {
    pub sid: String,
    pub lang: String,
}

/// `export_findings` uzak kolunun sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportFlow {
    /// Python'un döneceği yanıt (başarı ya da hata).
    Done(Json),
    /// Proje uzak değil: yerel dal (`export_local`) işler.
    Local,
    /// Rust sürdüremez (depo/kilit okunamadı ya da maskeleme kanıtlanamadı): hiçbir şey yazılmadı, istek Python'a.
    Python,
}

fn err_json(msg: &str) -> Json {
    obj(vec![("ok", false.into()), ("error", msg.into())])
}

fn ids_json(v: &[String]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect())
}

fn state_in(rec: &Map, states: &[&str]) -> bool {
    py::str_in(rec.get("state"), states)
}

impl RemoteOps {
    /// `export_findings(cfg, project, fname, now, by, states, only, note)` başındaki doğrulama + uzak dal.
    /// `only` = Python `only(v)` süzgeci (kayıt, `id` EKLENMEDEN verilir). `t` = `time.time()` ya da verilen `now`.
    #[allow(clippy::too_many_arguments)]
    pub fn export_findings(
        &self,
        store: &ReviewStore,
        cfg: &ExportCfg,
        project: &str,
        fname: &str,
        t: f64,
        by: &str,
        states: &[&str],
        only: Option<&dyn Fn(&Map) -> bool>,
        note: &str,
    ) -> ExportFlow {
        let project = py::strip(project);
        if project.is_empty() || !valid_name(project) {
            return ExportFlow::Done(err_json("invalid project name"));
        }
        if fname.contains('/') || fname.contains("..") || fname.contains('\0') || fname.is_empty() {
            return ExportFlow::Done(err_json("invalid target file"));
        }
        if !self.ownership().index().hosts.contains_key(project) {
            return ExportFlow::Local;
        }
        match self.export_remote(store, cfg, project, fname, t, by, states, only, note) {
            Some(j) => ExportFlow::Done(j),
            None => ExportFlow::Python,
        }
    }

    /// `_export_remote(cfg, project, fname, t, by, states, only, note)`: uzak projenin `states` bulgularını uzak `fname` sonuna yazar.
    /// `None` = Python'a (hiçbir şey yazılmadı; uzak yazım olduysa tekrar koşu idempotent: `(review <id>)` zaten dosyada).
    #[allow(clippy::too_many_arguments)]
    pub fn export_remote(
        &self,
        store: &ReviewStore,
        cfg: &ExportCfg,
        project: &str,
        fname: &str,
        t: f64,
        by: &str,
        states: &[&str],
        only: Option<&dyn Fn(&Map) -> bool>,
        note: &str,
    ) -> Option<Json> {
        let host = self
            .ownership()
            .index()
            .hosts
            .get(project)
            .cloned()
            .unwrap_or_default();
        // review_where'den bağımsız: dışa aktarım host'a bakar
        if host.is_empty() || !self.wired() {
            return Some(err_json("remote export needs a wired remote driver"));
        }
        let drv = RemoteReviewDriver::new(self.io().clone(), project, &host);
        let gate = export_lock(project);
        let _serial = gate.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = local_date(t);
        let sid = cfg.sid.as_str();
        let log = |event: &str, f: Vec<(&str, Json)>| {
            self.io().log_event(
                sid,
                event,
                f.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            );
        };
        let (skipped_sensitive, mut rows) = {
            let _l = store.lock().ok()?;
            let data = store.load_findings().ok()?;
            let mut keys: Vec<&String> = data.keys().collect();
            keys.sort();
            let mut cand: Vec<Map> = Vec::new();
            for k in keys {
                let Json::Object(v) = &data[k] else { continue };
                if !py::is_str(v.get("project"), project)
                    || !state_in(v, states)
                    || only.is_some_and(|f| !f(v))
                {
                    continue;
                }
                let mut r = v.clone();
                r.insert("id".into(), k.as_str().into());
                cand.push(r);
            }
            // yereldeki gibi: hassas bulgu yalnız OTOMATİK yazımda atlanır
            let skipped: Vec<String> = cand
                .iter()
                .filter(|r| by == "auto" && export_sensitive(r))
                .map(|r| py::str_or_empty(r.get("id")))
                .collect();
            let mut rows: Vec<Map> = Vec::new();
            for r in &cand {
                if skipped.contains(&py::str_or_empty(r.get("id"))) {
                    continue;
                }
                rows.push(redacted_row(r, by)?);
            }
            if !note.is_empty() {
                // yerel dalla aynı: satıra durum notu (kayıttaki bulgu değişmez)
                for r in &mut rows {
                    let merged = if py::truthy(r.get("note")) {
                        format!("{}; {note}", py::str_or_empty(r.get("note")))
                    } else {
                        note.to_string()
                    };
                    r.insert("note".into(), merged.as_str().into());
                }
            }
            (skipped, rows)
        };
        // eskimiş bulgu uzak TODO'ya yazılmasın: tanımlayıcı denetimi uzak dosya metniyle
        if !rows.is_empty() {
            let mut stale: Vec<(String, String)> = Vec::new();
            let mut cache: HashMap<String, Option<String>> = HashMap::new();
            for r in &rows {
                // alıntılı ad yoksa karar verilemez: uzak okuma yok
                let rel = if has_quoted_names(r) {
                    where_relpath(r)
                } else {
                    String::new()
                };
                if rel.is_empty() {
                    continue;
                }
                let src = cache
                    .entry(rel.clone())
                    .or_insert_with(|| drv.read_rel(&rel));
                if let Some(why) = stale_reason_text(r, src.as_deref()) {
                    stale.push((py::str_or_empty(r.get("id")), why));
                }
            }
            if !stale.is_empty() {
                let _l = store.lock().ok()?;
                let mut data = store.load_findings().ok()?;
                for (fid, why) in &stale {
                    if let Some(Json::Object(rec)) = data.get_mut(fid) {
                        if state_in(rec, states) {
                            keep_verdict_state(rec);
                            rec.insert("state".into(), "rejected".into());
                            rec.insert("decided_by".into(), "stale-check".into());
                            rec.insert("decided_at".into(), t.into());
                            rec.insert("stale_reason".into(), why.as_str().into());
                        }
                    }
                }
                store.save_findings(data).ok()?;
                rows.retain(|r| {
                    !stale
                        .iter()
                        .any(|(f, _)| *f == py::str_or_empty(r.get("id")))
                });
            }
        }
        if rows.is_empty() {
            return Some(obj(vec![
                ("ok", false.into()),
                (
                    "error",
                    if states == ["approved"] {
                        "no approved findings to export"
                    } else {
                        "no findings to export"
                    }
                    .into(),
                ),
                ("project", project.into()),
                ("skipped_sensitive", ids_json(&skipped_sensitive)),
            ]));
        }
        let mut ids: Vec<String> = rows.iter().map(|r| py::str_or_empty(r.get("id"))).collect();
        let n = ids.len();
        let msg = if cfg.lang != "en" {
            format!("Review bulguları {fname} dosyasına eklendi ({n} madde, 'Review bulguları' başlığı); sırası geldiğinde bak.")
        } else {
            format!("Review findings were appended to {fname} ({n} items, 'Review bulguları' section); see it when convenient.")
        };
        let reviews = store.paths.reviews.to_string_lossy().into_owned();
        let mut unreadable = false;
        let mut build = |text: &str| -> (Option<String>, Vec<String>) {
            // yazımdan hemen önce durum yeniden okunur: arada reddedilen yazılmaz
            let cur = store.lock().ok().and_then(|_l| store.load_findings().ok());
            let Some(cur) = cur else {
                unreadable = true;
                return (None, Vec::new());
            };
            let live: Vec<Map> = rows
                .iter()
                .filter(|r| {
                    cur.get(&py::str_or_empty(r.get("id")))
                        .and_then(Json::as_object)
                        .is_some_and(|rec| state_in(rec, states))
                })
                .cloned()
                .collect();
            ids = live.iter().map(|r| py::str_or_empty(r.get("id"))).collect();
            appended_export(text, &live, &reviews, &stamp).unwrap_or((None, Vec::new()))
        };
        let res = drv.export_file(fname, &mut build, &msg);
        if unreadable {
            return None;
        }
        if !res.get("ok").is_some_and(Json::truthy) {
            log(
                "review_export_failed",
                vec![
                    ("project", project.into()),
                    ("file", fname.into()),
                    (
                        "error",
                        tail(&py::to_str(res.get("error").unwrap_or(&Json::Null)), &[])
                            .as_str()
                            .into(),
                    ),
                ],
            );
            let mut out = res.as_object().cloned().unwrap_or_default();
            out.insert("project".into(), project.into());
            return Some(Json::Object(out));
        }
        if ids.is_empty() {
            return Some(obj(vec![
                ("ok", false.into()),
                ("error", "no findings to export".into()),
                ("project", project.into()),
                ("skipped_sensitive", ids_json(&skipped_sensitive)),
            ]));
        }
        let written: Vec<String> = match res.get("written") {
            Some(Json::Array(a)) => a.iter().map(py::to_str).collect(),
            _ => Vec::new(),
        };
        let already: Vec<String> = ids
            .iter()
            .filter(|i| !written.contains(i))
            .cloned()
            .collect();
        let rhost = res.get("host").cloned().unwrap_or(Json::Null);
        let target = format!(
            "{}:{}",
            py::to_str(&rhost),
            py::to_str(res.get("path").unwrap_or(&Json::Null))
        );
        {
            let _l = store.lock().ok()?;
            let mut data = store.load_findings().ok()?;
            for fid in &ids {
                if let Some(Json::Object(rec)) = data.get_mut(fid) {
                    if state_in(rec, states) {
                        keep_verdict_state(rec);
                        rec.insert("state".into(), "exported".into());
                        rec.insert("exported_to".into(), target.as_str().into());
                        rec.insert("exported_at".into(), t.into());
                        if !by.is_empty() {
                            rec.insert("exported_by".into(), by.into());
                        }
                    }
                }
            }
            store.save_findings(data).ok()?;
        }
        let mut ev = vec![
            ("project", Json::from(project)),
            ("file", fname.into()),
            ("written", ids_json(&written)),
            ("already", ids_json(&already)),
            ("remote", rhost),
        ];
        if !by.is_empty() {
            ev.push(("by", by.into()));
        }
        log("review_export", ev);
        Some(obj(vec![
            ("ok", true.into()),
            ("project", project.into()),
            ("file", target.as_str().into()),
            ("written", ids_json(&written)),
            ("already", ids_json(&already)),
            ("skipped_sensitive", ids_json(&skipped_sensitive)),
            (
                "session_open",
                res.get("session_open").is_some_and(Json::truthy).into(),
            ),
            (
                "notified",
                res.get("notified").is_some_and(Json::truthy).into(),
            ),
            (
                "commit",
                if written.is_empty() {
                    ""
                } else {
                    "not done (no remote shell API); commit/push the remote repo manually"
                }
                .into(),
            ),
        ]))
    }
}
