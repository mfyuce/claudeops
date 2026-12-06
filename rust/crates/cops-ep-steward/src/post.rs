//! C4 (dalga 3): `/api/steward/*` POST uçlarından BELGE sınıfı (D) Rust işleyicisi. UYGULANDI ama `copsd`e BAĞLI DEĞİL
//! (bağlama C0 `RouteTable::post` + C3 sonrası). Parite: `tests/post_d.rs` (gerçek `web_steward.http_post` ile bayt bayt).
//! Sınıflama: `docs/rs-ep-steward.md` bölüm 12-14. Çalışma zamanı ilkeleri (Y1-Y6, `docs/rust-wave3-plan.md`): Python
//! `steward_lock` ile AYNI `flock` dosyası (`<kök>/.lock`, 10 sn), yazım `StateDocs` (files|dual|db) üzerinden, `log_event`
//! satırı Python biçiminde ([`crate::logwrite`]). Emin olunamayan her durum `None` (= Python'a, hiçbir şey yazılmadan ya da
//! tekrarlanabilir yazımla): bilinmeyen kimlik, bozuk/eşlenmemiş depo, `i64` dışı sayı, kilit zaman aşımı, yazım hatası,
//! Python'un `TypeError` vereceği kayıt.

/// Belge sınıfı POST yolları (bölüm 12 D sınıfı; `service/add` D+ olarak ayrıldı: sahiplik indeksi ister).
pub const D_PATHS: [&str; 8] = [
    "/api/steward/loop-reset",
    "/api/steward/idea",
    "/api/steward/job/ack",
    "/api/steward/service/rm",
    "/api/steward/review/finding",
    "/api/steward/review/bulk",
    "/api/steward/review/lesson",
    "/api/steward/panic",
];

/// D+ (saf kısım): belge yazar ama dış dünyaya (canlı oturum taraması) bağımlı yollar. [`handle_plus`] çağıranın verdiği
/// çözücüyü (`web_steward._resolved_local_name`) kullanır. `service/add` sonraki adım.
pub const D_PLUS_PATHS: [&str; 1] = ["/api/steward/skip"];

/// Belirlenimli saat/kimlik kaynağı: Python tarafında `time.time`, `time.strftime`, `steward._new_id` aynı değerlere sabitlenir.
#[derive(Debug, Clone)]
pub struct Clock {
    /// `time.time()`.
    pub now: f64,
    /// `time.strftime("%Y-%m-%dT%H:%M:%S")` (günlük satırı `ts`, PANIC dosyası).
    pub stamp: String,
    /// `_new_id(prefix)` = `prefix + id_suffix`.
    pub id_suffix: String,
}

use crate::lists::{records, IDEA};
use crate::logwrite::log_event;
use crate::store;
use cops_state::fsutil::FileLock;
use cops_state::{pycompat, Json, Map, StateDocs};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `steward.LOCK_TIMEOUT`.
const LOCK_WAIT: Duration = Duration::from_secs(10);
const MAX_IDEA_CHARS: usize = 2000;

/// `Some(yanıt)` = Rust cevapladı ve yazdı; `None` = Python'a bırak.
pub fn handle(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
) -> Option<Json> {
    if !D_PATHS.contains(&path) {
        return None;
    }
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    let sid = resolve_sid(docs, data, raw_query)?;
    let cx = Cx {
        docs,
        clock,
        root: store::root(docs, &sid),
        sid,
    };
    match path {
        "/api/steward/loop-reset" => cx.loop_reset(data),
        "/api/steward/idea" => cx.idea(data),
        "/api/steward/job/ack" => cx.job_ack(data),
        "/api/steward/service/rm" => cx.service_rm(data),
        "/api/steward/review/finding" => cx.review_finding(data),
        "/api/steward/review/bulk" => cx.review_bulk(data),
        "/api/steward/review/lesson" => cx.review_lesson(data),
        "/api/steward/panic" => cx.panic(data),
        _ => None,
    }
}

/// D+ yolları. `resolve(sid, ad)` = `_resolved_local_name(ad, sid)` (tek canlı yerel oturum adı, yoksa `ad`).
pub fn handle_plus(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    resolve: &dyn Fn(&str, &str) -> String,
) -> Option<Json> {
    if !D_PLUS_PATHS.contains(&path) {
        return None;
    }
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    let sid = resolve_sid(docs, data, raw_query)?;
    let cx = Cx {
        docs,
        clock,
        root: store::root(docs, &sid),
        sid,
    };
    match path {
        "/api/steward/skip" => cx.skip(data, resolve),
        _ => None,
    }
}

/// `_ctx_for(data if data.get("steward") not in (None, "") else qs).sid`. Bilinmeyen/geçersiz kimlik `None`.
fn resolve_sid(docs: &StateDocs, data: &Map, raw_query: &str) -> Option<String> {
    match data.get("steward") {
        None | Some(Json::Null) => store::sid(docs, raw_query),
        Some(Json::Str(s)) if s.is_empty() => store::sid(docs, raw_query),
        Some(Json::Str(s)) => {
            let sid = pycompat::strip(s);
            if sid != "default"
                && !store::settings(docs)?
                    .steward_ids()
                    .iter()
                    .any(|i| i == sid)
            {
                return None;
            }
            Some(sid.to_string())
        }
        Some(_) => None, // liste/sayı: Python `unknown steward` ya da ilk öğe
    }
}

fn s(v: &str) -> Json {
    Json::from(v)
}

fn brain(data: &Map, what: &str) -> Option<Json> {
    (data.get("actor").and_then(Json::as_str) == Some("brain"))
        .then(|| store::error(&format!("brain cannot {what}")))
}

/// `str(data.get(k) or "")`.
fn text(data: &Map, k: &str) -> String {
    pycompat::str_or_empty(data.get(k))
}

fn rows_json(rows: Vec<Map>) -> Json {
    Json::Array(rows.into_iter().map(Json::Object).collect())
}

/// Python'un farklı okuyacağı/yazacağı sayı içeren belge.
fn unsafe_doc(v: &Option<Json>) -> bool {
    v.as_ref().is_some_and(store::unsafe_number)
}

struct Cx<'a> {
    docs: &'a StateDocs,
    clock: &'a Clock,
    sid: String,
    root: PathBuf,
}

impl Cx<'_> {
    fn file(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    /// `steward_lock(sid)` (`<kök>/.lock`); alınamazsa `None` (Python `LockTimeout` üretir).
    fn lock_of(root: &Path) -> Option<FileLock> {
        FileLock::exclusive_within(&root.join(".lock"), LOCK_WAIT).ok()
    }

    /// `_load_json` + sayı denetimi: `Some(None)` = yok.
    fn load(&self, path: &Path) -> Option<Option<Json>> {
        let v = store::load(self.docs, path)?;
        (!unsafe_doc(&v)).then_some(v)
    }

    /// Sözlük belge (yok ya da sözlük olmayan = boş).
    fn load_map(&self, path: &Path) -> Option<Map> {
        Some(match self.load(path)? {
            Some(Json::Object(m)) => m,
            _ => Map::new(),
        })
    }

    /// Liste belge (yok ya da liste olmayan = boş).
    fn load_list(&self, path: &Path) -> Option<Vec<Json>> {
        Some(match self.load(path)? {
            Some(Json::Array(a)) => a,
            _ => Vec::new(),
        })
    }

    /// `_save_json`: dosya 0600, DB kipinde satır. Hata `None`.
    fn save(&self, path: &Path, obj: &Json) -> Option<()> {
        let name = self.docs.name_for(path);
        self.docs
            .write(&name, path, obj, Some(0o600))
            .ok()
            .map(|_| ())
    }

    fn log(&self, root: &Path, event: &str, fields: Vec<(&str, Json)>) {
        log_event(
            self.docs,
            root,
            event,
            fields,
            &self.clock.stamp,
            self.clock.now,
        );
    }

    // ── loop-reset ───────────────────────────────────────────────────────────────

    fn loop_reset(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "reset the loop guard") {
            return Some(d);
        }
        let key = text(data, "key");
        let gone: Vec<String>;
        {
            let _l = Self::lock_of(&self.root)?;
            let path = self.file("state.json");
            let mut st = self.load_map(&path)?;
            let mut guard = match st.get("loop_guard") {
                None | Some(Json::Null) => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(v) if !v.truthy() => Map::new(),
                Some(_) => return None,
            };
            gone = guard
                .keys()
                .filter(|k| key.is_empty() || **k == key)
                .cloned()
                .collect();
            if !key.is_empty() && gone.is_empty() {
                return Some(store::error(&format!("no loop guard entry: {key}")));
            }
            for k in &gone {
                guard.shift_remove(k);
            }
            if guard.is_empty() {
                st.shift_remove("loop_guard");
            } else {
                st.insert("loop_guard".into(), Json::Object(guard));
            }
            self.save(&path, &Json::Object(st))?;
        }
        let keys = Json::Array(gone.iter().map(|k| s(k)).collect());
        self.log(
            &self.root,
            "loop_guard_reset",
            vec![("keys", keys.clone()), ("source", s("ui"))],
        );
        Some(store::object([("ok", Json::Bool(true)), ("cleared", keys)]))
    }

    // ── skip (D+) ────────────────────────────────────────────────────────────────

    /// `http_skip`: `last_directive_at[ad, çözülmüş ad] = now`, durum imzası varsa `skip_seen[ad]`. Python'un `TypeError`/
    /// `AttributeError` vereceği şekilsiz belge `None` (hiçbir şey yazılmadan). Anahtar sırası: Python küme kullanır (sıra
    /// süreç başına değişir), Rust `ad` sonra çözülmüş ad; sözlük anlamı aynı.
    fn skip(&self, data: &Map, resolve: &dyn Fn(&str, &str) -> String) -> Option<Json> {
        let name = pycompat::strip(&text(data, "name")).to_string();
        let reason = text(data, "reason");
        {
            let _l = Self::lock_of(&self.root)?;
            let path = self.file("state.json");
            let mut st = self.load_map(&path)?;
            let mut lda = match st.get("last_directive_at") {
                None => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(_) => return None,
            };
            let sig = match st.get("tour_sig") {
                None | Some(Json::Null) => None,
                Some(Json::Object(m)) => m.get(&name).cloned(),
                Some(v) if !v.truthy() => None,
                Some(_) => return None,
            };
            let mut seen = None;
            if sig.as_ref().is_some_and(Json::truthy) {
                seen = Some(match st.get("skip_seen") {
                    None => Map::new(),
                    Some(Json::Object(m)) => m.clone(),
                    Some(_) => return None,
                });
            }
            let resolved = resolve(&self.sid, &name);
            let now = Json::Float(self.clock.now);
            lda.insert(name.clone(), now.clone());
            lda.insert(resolved, now.clone());
            st.insert("last_directive_at".into(), Json::Object(lda));
            if let (Some(mut m), Some(sig)) = (seen, sig) {
                m.insert(name.clone(), store::object([("at", now), ("sig", sig)]));
                st.insert("skip_seen".into(), Json::Object(m));
            }
            self.save(&path, &Json::Object(st))?;
        }
        self.log(
            &self.root,
            "skip",
            vec![("name", s(&name)), ("reason", s(&reason))],
        );
        Some(store::object([("ok", Json::Bool(true))]))
    }

    // ── idea ─────────────────────────────────────────────────────────────────────

    fn ideas_load(&self) -> Option<Vec<Map>> {
        records(self.load(&self.file("ideas.json"))?, IDEA)
    }

    fn idea(&self, data: &Map) -> Option<Json> {
        if data.get("id").is_some_and(Json::truthy) {
            return self.idea_update(data);
        }
        let proj = pycompat::strip(&text(data, "project")).to_string();
        if !proj.is_empty() {
            let projects = self.load(&self.file("projects.json"))?;
            let known = projects
                .as_ref()
                .and_then(Json::as_object)
                .is_some_and(|m| {
                    m.get(&proj).is_some_and(|v| v.as_object().is_some())
                        && cops_ep_state::badge::valid_name(&proj)
                });
            if !known {
                return Some(store::error("unknown project"));
            }
        }
        let t = text(data, "text");
        let t = pycompat::prefix_chars(pycompat::strip(&t), MAX_IDEA_CHARS).to_string();
        if t.is_empty() {
            return Some(store::error("empty idea"));
        }
        let src = {
            let v = pycompat::str_or_empty(data.get("source"));
            if v.is_empty() {
                "api".to_string()
            } else {
                v
            }
        };
        let id = format!("i{}", self.clock.id_suffix);
        let mut idea = Map::new();
        idea.insert("id".into(), s(&id));
        idea.insert("text".into(), s(&t));
        idea.insert("created_at".into(), Json::Float(self.clock.now));
        idea.insert("status".into(), s("new"));
        idea.insert("project".into(), s(&proj));
        idea.insert("source".into(), s(&src));
        idea.insert("exported".into(), Json::Array(vec![]));
        idea.insert("reason".into(), s(""));
        {
            let _l = Self::lock_of(&self.root)?;
            let mut rows = self.ideas_load()?;
            rows.push(idea.clone());
            self.save(&self.file("ideas.json"), &rows_json(rows))?;
        }
        self.log(&self.root, "idea", vec![("id", s(&id))]);
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("idea", Json::Object(idea)),
        ]))
    }

    fn idea_update(&self, data: &Map) -> Option<Json> {
        let want = pycompat::str_of(data.get("id")?);
        let done: Map;
        {
            let _l = Self::lock_of(&self.root)?;
            let mut rows = self.ideas_load()?;
            let Some(pos) = rows
                .iter()
                .position(|r| r.get("id").and_then(Json::as_str) == Some(want.as_str()))
            else {
                return Some(store::error("unknown idea id"));
            };
            let row = &mut rows[pos];
            if let Some(Json::Str(st)) = data.get("status") {
                if ["new", "project", "dropped", "later", "exported"].contains(&st.as_str()) {
                    row.insert("status".into(), s(st));
                }
            }
            match data.get("project") {
                None | Some(Json::Null) => {}
                Some(v) => {
                    row.insert("project".into(), s(&pycompat::str_of(v)));
                }
            }
            match data.get("reason") {
                None | Some(Json::Null) => {}
                Some(v) => {
                    let one = pycompat::str_of(v)
                        .split(pycompat::is_space)
                        .filter(|w| !w.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    row.insert("reason".into(), s(pycompat::prefix_chars(&one, 300)));
                }
            }
            done = row.clone();
            self.save(&self.file("ideas.json"), &rows_json(rows))?;
        }
        let g = |k: &str| done.get(k).cloned().unwrap_or(Json::Null);
        self.log(
            &self.root,
            "idea_update",
            vec![
                ("id", g("id")),
                ("status", g("status")),
                ("project", g("project")),
                ("reason", g("reason")),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("idea", Json::Object(done)),
        ]))
    }

    // ── job/ack ──────────────────────────────────────────────────────────────────

    /// `find_job(jobs, job_id, service)`: ilk eşleşmenin indeksi.
    fn find_job(jobs: &[Json], id: &str, service: &Json) -> Option<usize> {
        let svc_any = !service.truthy();
        jobs.iter().position(|j| {
            j.as_object().is_some_and(|m| {
                pycompat::str_opt(m.get("id")) == id
                    && (svc_any || m.get("service").is_some_and(|v| v.py_eq(service)))
            })
        })
    }

    fn jobs_of(&self, root: &Path) -> Option<Vec<Json>> {
        let all = self.load_list(&root.join("jobs.json"))?;
        Some(
            all.into_iter()
                .filter(|j| j.as_object().is_some())
                .collect(),
        )
    }

    fn job_ack(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "ack a job") {
            return Some(d);
        }
        let id = text(data, "id");
        let svc_s = text(data, "service");
        let jobs = self.jobs_of(&self.root)?;
        let Some(pos) = Self::find_job(&jobs, &id, &s(&svc_s)) else {
            return Some(store::error("job not found"));
        };
        let j = jobs[pos].as_object()?;
        let state = j.get("state");
        let terminal = matches!(state, Some(Json::Str(x)) if ["done", "failed", "cancelled", "lost"].contains(&x.as_str()));
        if !terminal {
            let shown = match state {
                Some(v) if v.truthy() => pycompat::str_of(v),
                _ => "?".to_string(),
            };
            return Some(store::error(&format!("job is still open ({shown})")));
        }
        // mark_delivered(j["id"], j.get("service") or "", "result"): kilit altında yeniden okur
        let job_id = pycompat::str_opt(j.get("id"));
        let service = match j.get("service") {
            Some(v) if v.truthy() => v.clone(),
            _ => s(""),
        };
        {
            let _l = Self::lock_of(&self.root)?;
            let mut jobs = self.jobs_of(&self.root)?;
            if let Some(p) = Self::find_job(&jobs, &job_id, &service) {
                let m = jobs[p].as_object_mut()?;
                m.insert("delivered".into(), Json::Bool(true));
                m.insert("delivered_at".into(), Json::Float(self.clock.now));
                m.insert("attempts".into(), Json::Int(0));
                self.save(&self.file("jobs.json"), &Json::Array(jobs))?;
            }
        }
        Some(store::object([("ok", Json::Bool(true))]))
    }

    // ── service/rm ───────────────────────────────────────────────────────────────

    fn service_rm(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "remove a service") {
            return Some(d);
        }
        let name = pycompat::strip(&text(data, "name")).to_string();
        let svc_path = self.docs.dir().join("steward/services.json");
        let registered = |m: &Map| -> Map {
            m.iter()
                .filter(|(n, v)| cops_ep_state::badge::valid_name(n) && v.as_object().is_some())
                .map(|(n, v)| (n.clone(), v.clone()))
                .collect()
        };
        let svcs = match self.load(&svc_path)? {
            Some(Json::Object(m)) => registered(&m),
            _ => Map::new(),
        };
        if svcs.contains_key(&name) {
            let mut open = 0usize;
            for k in store::settings(self.docs)?.steward_ids() {
                for j in self.jobs_of(&store::root(self.docs, &k))? {
                    let m = j.as_object()?;
                    let st = m.get("state");
                    let is_open = match st {
                        Some(Json::Str(x)) => {
                            ["awaiting_approval", "queued", "running"].contains(&x.as_str())
                                || (!x.is_empty()
                                    && !["done", "failed", "cancelled", "lost"]
                                        .contains(&x.as_str()))
                        }
                        _ => false,
                    };
                    if is_open && pycompat::str_or_empty(m.get("service")) == name {
                        open += 1;
                    }
                }
            }
            if open > 0 {
                return Some(store::error(&format!(
                    "service {} has {open} open job(s); wait for them to finish",
                    pycompat::repr_str(&name)
                )));
            }
        }
        {
            let lock = self.docs.dir().join("steward/.ownership.lock");
            let _l = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
            let mut svcs = match self.load(&svc_path)? {
                Some(Json::Object(m)) => registered(&m),
                _ => Map::new(),
            };
            if !svcs.contains_key(&name) {
                return Some(store::error(&format!(
                    "service {} is not registered",
                    pycompat::repr_str(&name)
                )));
            }
            svcs.shift_remove(&name);
            self.save(&svc_path, &Json::Object(svcs))?;
        }
        let default_root = store::root(self.docs, "default");
        self.log(
            &default_root,
            "service_rm",
            vec![("name", s(&name)), ("source", s("ui"))],
        );
        Some(store::object([("ok", Json::Bool(true))]))
    }

    // ── review ───────────────────────────────────────────────────────────────────

    /// `_reviewer_cfg(sid)`: `Some(Some(hata))` = Python'un red yanıtı.
    fn not_reviewer(&self) -> Option<Option<Json>> {
        if crate::digests::is_reviewer(self.docs, &self.sid)? {
            Some(None)
        } else {
            Some(Some(store::error(&format!(
                "steward {} is not a reviewer",
                self.sid
            ))))
        }
    }

    /// `review.decide_finding(paths, fid, action, now, by="owner")` sonucu; `None` = Python'a.
    fn decide_finding(&self, fid: &str, action: &str) -> Option<Json> {
        if !["approve", "reject", "undup"].contains(&action) {
            return Some(store::error("action must be approve, reject or undup"));
        }
        let path = self.file("findings.json");
        // bozuk depoyu kilit dosyası bile yaratmadan Python'a bırak (kanıt yedeğini o alır)
        self.load(&path)?;
        let _l = Self::lock_of(&self.root)?;
        let mut data = match self.load(&path)? {
            None => Map::new(),
            Some(Json::Object(m)) => m,
            Some(_) => return None, // `_refuse_corrupt`: sözlük olmayan depo Python'da
        };
        let Some(Json::Object(rec)) = data.get_mut(fid) else {
            return Some(store::error(&format!("unknown finding: {fid}")));
        };
        let st = rec.get("state").cloned();
        let shown = pycompat::repr(st.as_ref().unwrap_or(&Json::Null));
        let state_json = st.clone().unwrap_or(Json::Null);
        let in_set = |set: &[&str]| matches!(&st, Some(Json::Str(x)) if set.contains(&x.as_str()));
        let new_state = if action == "undup" {
            if !in_set(&["dup"]) {
                return Some(store::object([
                    ("ok", Json::Bool(false)),
                    (
                        "error",
                        s(&format!(
                            "cannot undup a finding in state {shown} (allowed: dup)"
                        )),
                    ),
                    ("state", state_json),
                ]));
            }
            rec.shift_remove("dup_of");
            "new"
        } else {
            let allowed: &[&str] = if action == "approve" {
                &["verified", "unclear"]
            } else {
                &["new", "verify_sent", "verified", "refuted", "unclear"]
            };
            if !in_set(allowed) {
                return Some(store::object([
                    ("ok", Json::Bool(false)),
                    (
                        "error",
                        s(&format!(
                            "cannot {action} a finding in state {shown} (allowed: {})",
                            allowed.join(", ")
                        )),
                    ),
                    ("state", state_json),
                ]));
            }
            if in_set(&["verified", "refuted", "unclear"]) {
                rec.insert("verdict_state".into(), state_json);
            }
            if action == "approve" {
                "approved"
            } else {
                "rejected"
            }
        };
        rec.insert("state".into(), s(new_state));
        rec.insert("decided_by".into(), s("owner"));
        rec.insert("decided_at".into(), Json::Float(self.clock.now));
        self.save(&path, &Json::Object(data))?;
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("id", s(fid)),
            ("state", s(new_state)),
        ]))
    }

    fn review_finding(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "decide on a review finding") {
            return Some(d);
        }
        if let Some(e) = self.not_reviewer()? {
            return Some(e);
        }
        let fid = pycompat::strip(&text(data, "id")).to_string();
        if fid.is_empty() {
            return Some(store::error("finding id required"));
        }
        let action = text(data, "action");
        let r = self.decide_finding(&fid, &action)?;
        if r.get("ok").is_some_and(Json::truthy) {
            let state = r.get("state").cloned().unwrap_or(Json::Null);
            self.log(
                &self.root,
                "review_decide",
                vec![
                    ("id", s(&fid)),
                    ("action", s(&action)),
                    ("state", state),
                    ("by", s("owner")),
                ],
            );
        }
        Some(r)
    }

    fn review_bulk(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "decide on review findings in bulk") {
            return Some(d);
        }
        if let Some(e) = self.not_reviewer()? {
            return Some(e);
        }
        let strs = |k: &str| -> Option<Vec<String>> {
            match data.get(k) {
                Some(Json::Array(a)) => Some(a.iter().map(pycompat::str_of).collect()),
                _ => None,
            }
        };
        let (fids, sev) = (strs("fids"), strs("severities"));
        let (action, project) = (text(data, "action"), text(data, "project"));
        if action != "approve" && action != "reject" {
            return Some(store::error("action must be approve or reject"));
        }
        let targets: Vec<String> = match fids.filter(|f| !f.is_empty()) {
            Some(f) => f,
            None => {
                let all = match self.load(&self.file("findings.json"))? {
                    Some(Json::Object(m)) => m,
                    _ => Map::new(),
                };
                let mut keys: Vec<&String> = all.keys().collect();
                keys.sort();
                keys.into_iter()
                    .filter(|k| {
                        let Some(v) = all[*k].as_object() else {
                            return false;
                        };
                        v.get("state").and_then(Json::as_str) == Some("verified")
                            && (project.is_empty()
                                || v.get("project").and_then(Json::as_str) == Some(&project))
                            && sev.as_ref().is_none_or(|sv| {
                                sv.is_empty()
                                    || sv.contains(&pycompat::str_or_empty(v.get("severity")))
                            })
                    })
                    .cloned()
                    .collect()
            }
        };
        let (mut done, mut skipped) = (Vec::new(), Vec::new());
        for fid in targets {
            let r = self.decide_finding(&fid, &action)?;
            if r.get("ok").is_some_and(Json::truthy) {
                done.push(s(&fid));
            } else {
                skipped.push(s(&fid));
            }
        }
        if !done.is_empty() {
            self.log(
                &self.root,
                "review_bulk_decide",
                vec![
                    ("action", s(&action)),
                    ("project", s(&project)),
                    ("findings", Json::Array(done.clone())),
                ],
            );
        }
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("action", s(&action)),
            ("done", Json::Array(done)),
            ("skipped", Json::Array(skipped)),
        ]))
    }

    fn review_lesson(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "resend a lesson") {
            return Some(d);
        }
        if let Some(e) = self.not_reviewer()? {
            return Some(e);
        }
        let hid = pycompat::lower(pycompat::strip(&text(data, "id")));
        if text(data, "action") != "resend" || hid.chars().count() != 12 {
            return Some(store::error("action=resend and 12-char id required"));
        }
        let mut n = 0;
        for k in store::settings(self.docs)?.steward_ids() {
            if self.resend(&k, &hid)? {
                n += 1;
            }
        }
        self.log(
            &self.root,
            "lesson_resend",
            vec![("id", s(&hid)), ("n", Json::Int(n))],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("resent", Json::Int(n)),
        ]))
    }

    /// `steward_lessons.resend(hid, paths_for(sid))`; `None` = Python'a.
    fn resend(&self, sid: &str, hid: &str) -> Option<bool> {
        let root = store::root(self.docs, sid);
        let _l = Self::lock_of(&root)?;
        let path = root.join("state.json");
        let mut st = self.load_map(&path)?;
        let hid_j = s(hid);
        // `hid in (x or [])` / `hid in (x or {})`: yalnız liste/sözlük/boş kabul edilir
        let has = |st: &Map, k: &str, dict: bool| -> Option<bool> {
            match st.get(k) {
                None | Some(Json::Null) => Some(false),
                Some(Json::Array(a)) if !dict => Some(a.iter().any(|x| x.py_eq(&hid_j))),
                Some(Json::Object(m)) if dict => Some(m.contains_key(hid)),
                Some(v) if !v.truthy() => Some(false),
                Some(_) => None,
            }
        };
        let had = has(&st, "lessons_sent", false)?
            || has(&st, "lessons_fail", true)?
            || has(&st, "lessons_done", true)?;
        if !had {
            return Some(false);
        }
        let sent: Vec<Json> = match st.get("lessons_sent") {
            Some(Json::Array(a)) => a.iter().filter(|x| !x.py_eq(&hid_j)).cloned().collect(),
            _ => vec![],
        };
        st.insert("lessons_sent".into(), Json::Array(sent));
        for k in ["lessons_fail", "lessons_done", "lessons_sent_at"] {
            let mut d = match st.get(k) {
                None | Some(Json::Null) => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(v) if !v.truthy() => Map::new(),
                Some(_) => return None,
            };
            d.shift_remove(hid);
            st.insert(k.into(), Json::Object(d));
        }
        self.save(&path, &Json::Object(st))?;
        Some(true)
    }

    // ── panic ────────────────────────────────────────────────────────────────────

    fn panic(&self, data: &Map) -> Option<Json> {
        if data.get("actor").and_then(Json::as_str) == Some("brain") {
            return Some(store::error("brain cannot change the panic flag"));
        }
        let flag = self.docs.dir().join("steward/PANIC");
        if let Some(on) = data.get("on") {
            let on = on.truthy();
            let reason = pycompat::prefix_chars(&text(data, "reason"), 200).to_string();
            if on {
                std::fs::create_dir_all(flag.parent()?).ok()?;
                std::fs::write(&flag, format!("{} {reason}\n", self.clock.stamp)).ok()?;
            } else {
                match std::fs::remove_file(&flag) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
            self.log(
                &self.root,
                "panic",
                vec![("on", Json::Bool(on)), ("reason", s(&reason))],
            );
        }
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("panic", Json::Bool(flag.exists())),
        ]))
    }
}
