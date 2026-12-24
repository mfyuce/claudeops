//! C8d dilim 4: kimlik deposu YAZIMI (soru/fikir/günlük), `steward.py` `add_question_ex`/`answer_question`/`escalate_routine`/
//! `mark_delivered`/`mark_undeliverable`/`add_idea` karşılığı. Karar `cops-steward-core::store` (Python ile parite); burası
//! yalnız G/Ç: `<kök>/.lock` (Python `steward_lock` ile AYNI flock, 10 sn), okuma `Reader` (store_backend'e uyar), yazım `StateDocs`
//! (files|dual|db, 0600). Anahtar KAPALI: bu modülü çağıran canlı yol yok (`Effects` gerçek bağlaması sonraki dilim).
//! Okuma/yazma hatasında hiçbir şey yazılmaz (`Err`); bozuk belge Python gibi yedeklenip ezilmez, hata döner.
use crate::reader::Reader;
use cops_state::fsutil::FileLock;
use cops_state::{Json, StateDocs};
use cops_steward_core::store::{self, AddKind, Added, Answered, Ask, Minted, Reply, UpsertContext};
use cops_steward_core::types::{Idea, Project, Question};
use indexmap::IndexMap;
use serde_json::Map;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LOCK_WAIT: Duration = Duration::from_secs(10);

/// py `JOURNAL_MAX_TRIES`: geçici hatada (kilit, disk) kayıt eylemi bu kadar kez denenir.
pub const JOURNAL_MAX_TRIES: i64 = 5;

/// Rastgele hex kaynağı (`secrets.token_hex(n)`): testte sabit dizi verilir.
pub type Hex<'a> = &'a mut dyn FnMut(usize) -> String;

/// Rastgele kaynak okunamadı: kayıt YAZILMAZ (tahmin edilebilir kimlik/`/q/` anahtarı üretmektense).
const NO_RANDOM: &str = "random source unavailable";

/// `/dev/urandom`dan `n` bayt, hex. Okunamazsa BOŞ metin: `StoreWriter` bunu hata sayar (`NO_RANDOM`), sıfır/saat türevi değer yok.
pub fn urandom_hex(n: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_err()
    {
        return String::new();
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub struct StoreWriter {
    reader: Reader,
    docs: StateDocs,
    sid: String,
    root: PathBuf,
    dir: PathBuf,
}

fn io<T>(r: Option<T>, what: &str) -> Result<T, String> {
    r.ok_or_else(|| what.to_string())
}

impl StoreWriter {
    pub fn new(dir: &Path, sid: &str) -> StoreWriter {
        let reader = Reader::new(dir);
        let root = reader.root(sid);
        StoreWriter {
            reader,
            docs: StateDocs::new(cops_state::StateDir::at(dir)),
            sid: sid.to_string(),
            root,
            dir: dir.to_path_buf(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Kimlik kökü (metin; tekrar bastırma anahtarı).
    pub fn root_str(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    pub fn reader(&self) -> &Reader {
        &self.reader
    }

    fn lock(&self) -> Result<FileLock, String> {
        let _ = std::fs::create_dir_all(&self.root);
        io(
            FileLock::exclusive_within(&self.root.join(".lock"), LOCK_WAIT).ok(),
            "steward lock timeout",
        )
    }

    fn save(&self, file: &str, v: &Value) -> Result<(), String> {
        let path = self.root.join(file);
        let j = Json::parse(&v.to_string()).map_err(|e| format!("json: {e:?}"))?;
        let name = self.docs.name_for(&path);
        self.docs
            .write(&name, &path, &j, Some(0o600))
            .map(|_| ())
            .map_err(|e| format!("write {file}: {e:?}"))
    }

    fn save_questions(&self, qs: &[Question]) -> Result<(), String> {
        self.save(
            "questions.json",
            &serde_json::to_value(qs).map_err(|e| e.to_string())?,
        )
    }

    fn save_ideas(&self, is: &[Idea]) -> Result<(), String> {
        self.save(
            "ideas.json",
            &serde_json::to_value(is).map_err(|e| e.to_string())?,
        )
    }

    /// `_unique_question_key`: öteki kimliklerin anahtarlarıyla çakışmayan 16 hex.
    /// Kaynak boş dönerse ya da hep aynı (kullanılmış) değeri verirse hata: kilit altında sonsuz dönmez.
    fn unique_key(&self, hex: Hex) -> Result<String, String> {
        let mut taken = std::collections::HashSet::new();
        let steward_dir = self.reader.root("default");
        for other in cops_ep_steward::post::discover_ids(&steward_dir) {
            if other != self.sid {
                if let Ok(qs) = self.reader.questions(&other) {
                    taken.extend(qs.into_iter().map(|q| q.key).filter(|k| !k.is_empty()));
                }
            }
        }
        for _ in 0..64 {
            let k = hex(8);
            if k.is_empty() {
                break;
            }
            if !taken.contains(&k) {
                return Ok(k);
            }
        }
        Err(NO_RANDOM.into())
    }

    /// `_new_id(prefix)`: `<prefix><yyyymmdd_HHMMSS>_<4 hex>` (yerel saat).
    fn new_id(prefix: &str, now: f64, hex: Hex) -> String {
        use chrono::TimeZone;
        let stamp = chrono::Local
            .timestamp_opt(now as i64, 0)
            .single()
            .map(|d| d.format("%Y%m%d_%H%M%S").to_string())
            .unwrap_or_default();
        format!("{prefix}{stamp}_{}", hex(2))
    }

    /// `add_question_ex`: (kayıt, `new|reasked|same|merged|promoted`). Boş metin `Err("empty question")`.
    pub fn add_question_ex(
        &self,
        ask: Ask<'_>,
        now: f64,
        hex: Hex,
    ) -> Result<(Question, AddKind), String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let mut mint = || Minted {
            id: Self::new_id("q", now, &mut *hex),
            key: String::new(),
        };
        // anahtar yalnız YENİ soruda gerekir: çekirdek `mint`i o zaman çağırır; ikinci geçişte anahtarı doldur
        let before = qs.len();
        let Added { index, kind, dirty } =
            store::add_question_ex(&mut qs, ask, now, &mut mint).map_err(|e| e.to_string())?;
        if kind == AddKind::New && qs.len() > before {
            qs[index].key = self.unique_key(hex)?;
        }
        if dirty {
            self.save_questions(&qs)?;
        }
        Ok((qs[index].clone(), kind))
    }

    /// `answer_question`: `None` = soru yok / `only_open` iken açık değil. Boş cevap `Err("empty answer")`, sınırı aşan `Err("answer too long ...")`.
    pub fn answer_question(
        &self,
        reply: Reply<'_>,
        now: f64,
        hex: Hex,
    ) -> Result<Option<Question>, String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let mut mint = || Minted {
            id: Self::new_id("q", now, &mut *hex),
            key: String::new(),
        };
        let before = qs.len();
        let res =
            store::answer_question(&mut qs, reply, now, &mut mint).map_err(|e| e.to_string())?;
        let index = match res {
            Answered::Missing => return Ok(None),
            Answered::Deferred(i) => i,
            Answered::Done { index, .. } => index,
        };
        for q in qs.iter_mut().skip(before) {
            q.key = self.unique_key(&mut *hex)?;
        }
        self.save_questions(&qs)?;
        Ok(Some(qs[index].clone()))
    }

    fn mutate<F: FnOnce(&mut Vec<Question>) -> bool>(&self, f: F) -> Result<bool, String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let hit = f(&mut qs);
        if hit {
            self.save_questions(&qs)?;
        }
        Ok(hit)
    }

    /// `escalate_routine`: bulunan soru.
    pub fn escalate_routine(&self, id: &str) -> Result<Option<Question>, String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let Some(i) = store::escalate_routine(&mut qs, id) else {
            return Ok(None);
        };
        self.save_questions(&qs)?;
        Ok(Some(qs[i].clone()))
    }

    pub fn mark_delivered(&self, id: &str, now: f64) -> Result<bool, String> {
        self.mutate(|qs| store::mark_delivered(qs, id, now))
    }

    /// py `mark_notified`: sorunun `notified_at`ı.
    pub fn mark_notified(&self, id: &str, now: f64) -> Result<bool, String> {
        self.mutate(|qs| store::mark_notified(qs, id, now))
    }

    pub fn mark_undeliverable(&self, id: &str, why: &str, now: f64) -> Result<bool, String> {
        self.mutate(|qs| store::mark_undeliverable(qs, id, why, now))
    }

    /// `add_idea`: yeni fikir. Boş metin `Err("empty idea")`.
    pub fn add_idea(
        &self,
        text: &str,
        source: &str,
        project: &str,
        now: f64,
        hex: Hex,
    ) -> Result<Idea, String> {
        let _l = self.lock()?;
        let mut ideas = self.reader.ideas(&self.sid)?;
        let mut new_id = || Self::new_id("i", now, &mut *hex);
        let i = store::add_idea(&mut ideas, text, source, project, now, &mut new_id)
            .map_err(|e| e.to_string())?;
        self.save_ideas(&ideas)?;
        Ok(ideas[i].clone())
    }

    /// `record_idea_export`: fikri `exported` yapar + aktarım kaydı; fikir yoksa `Ok(false)`.
    pub fn record_idea_export(&self, idea_id: &str, record: &Value) -> Result<bool, String> {
        let _l = self.lock()?;
        let mut ideas = self.reader.ideas(&self.sid)?;
        if store::record_idea_export(&mut ideas, idea_id, record).is_none() {
            return Ok(false);
        }
        self.save_ideas(&ideas)?;
        Ok(true)
    }

    /// `log_event`: `now` epoch (damga yerel saat).
    pub fn log(&self, event: &str, fields: Vec<(&str, Json)>, now: f64) {
        self.reader.append_log(&self.sid, event, fields, now);
    }

    // ── state.json ────────────────────────────────────────────────────────────────

    /// Kilitsiz okuma-değiştir-yaz (çağıran `.lock`u tutar). `f` true dönerse yazılır.
    fn rmw_state<F: FnOnce(&mut Map<String, Value>) -> bool>(&self, f: F) -> Result<bool, String> {
        let mut st = self.reader.state(&self.sid)?;
        let dirty = f(&mut st);
        if dirty {
            self.save("state.json", &Value::Object(st))?;
        }
        Ok(dirty)
    }

    fn with_state<F: FnOnce(&mut Map<String, Value>) -> bool>(&self, f: F) -> Result<bool, String> {
        let _l = self.lock()?;
        self.rmw_state(f)
    }

    /// `int(state.get("tour_fail") or 0)`.
    pub fn tour_fail_get(&self) -> Result<i64, String> {
        let st = self.reader.state(&self.sid)?;
        Ok(st.get("tour_fail").and_then(Value::as_i64).unwrap_or(0))
    }

    pub fn tour_fail_set(&self, n: i64) -> Result<(), String> {
        self.with_state(|st| {
            st.insert("tour_fail".into(), Value::from(n));
            true
        })
        .map(|_| ())
    }

    /// `state.lessons_sent` (metin listesi).
    pub fn lessons_sent(&self) -> Result<Vec<String>, String> {
        let st = self.reader.state(&self.sid)?;
        Ok(st
            .get("lessons_sent")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// `steward_lessons.mark_sent`.
    pub fn lesson_mark_sent(&self, hashes: &[String], now: f64) -> Result<(), String> {
        self.lesson_mark_sent_lines(hashes, &[], now)
    }

    /// `mark_sent(..., lines=...)`: `lines` (özetlerle aynı sırada) verilirse imzaları da saklanır (`lessons_sent_sig`).
    pub fn lesson_mark_sent_lines(
        &self,
        hashes: &[String],
        lines: &[String],
        now: f64,
    ) -> Result<(), String> {
        self.with_state(|st| {
            let cur: Vec<String> = st
                .get("lessons_sent")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let mut sent: Vec<String> = cur.into_iter().filter(|h| !hashes.contains(h)).collect();
            sent.extend(hashes.iter().cloned());
            let max = cops_steward_core::lessons::SENT_MAX as usize;
            if sent.len() > max {
                sent = sent.split_off(sent.len() - max);
            }
            st.insert("lessons_sent".into(), Value::from(sent.clone()));
            let mut at: Map<String, Value> = st
                .get("lessons_sent_at")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for h in hashes {
                at.insert(h.clone(), Value::from(now));
            }
            at.retain(|k, _| sent.contains(k));
            st.insert("lessons_sent_at".into(), Value::Object(at));
            let mut sig: Map<String, Value> = st
                .get("lessons_sent_sig")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (h, ln) in hashes.iter().zip(lines) {
                let g = cops_steward_core::lessons::signature(ln);
                sig.insert(h.clone(), Value::from(g));
            }
            if !sig.is_empty() {
                sig.retain(|k, _| sent.contains(k));
                st.insert("lessons_sent_sig".into(), Value::Object(sig));
            }
            let mut fails: Map<String, Value> = st
                .get("lessons_fail")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for h in hashes {
                fails.shift_remove(h);
            }
            st.insert("lessons_fail".into(), Value::Object(fails));
            true
        })
        .map(|_| ())
    }

    /// `steward_lessons.mark_failed`.
    pub fn lesson_mark_failed(&self, hashes: &[String]) -> Result<(), String> {
        self.with_state(|st| {
            let mut fails: Map<String, Value> = st
                .get("lessons_fail")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for h in hashes {
                let n = fails.get(h).and_then(Value::as_i64).unwrap_or(0) + 1;
                fails.insert(h.clone(), Value::from(n));
            }
            st.insert("lessons_fail".into(), Value::Object(fails));
            true
        })
        .map(|_| ())
    }

    /// `steward_lessons.mark_done`: yeni kayıt yazıldı mı.
    pub fn lesson_mark_done(
        &self,
        hid: &str,
        status: &str,
        note: &str,
        session: &str,
        now: f64,
    ) -> Result<bool, String> {
        self.with_state(|st| {
            let sent = st
                .get("lessons_sent")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(hid)));
            if !sent {
                return false;
            }
            let mut done: Map<String, Value> = st
                .get("lessons_done")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if done.contains_key(hid) {
                return false;
            }
            done.insert(
                hid.to_string(),
                serde_json::json!({"at": now, "status": status, "note": note, "session": session}),
            );
            let max = cops_steward_core::lessons::DONE_MAX as usize;
            while done.len() > max {
                let first = done.keys().next().cloned().unwrap_or_default();
                done.shift_remove(&first);
            }
            st.insert("lessons_done".into(), Value::Object(done));
            true
        })
    }

    fn drop_no_work(st: &mut Map<String, Value>, name: &str) -> bool {
        let mut npz = st
            .get("no_work_paused")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if npz.shift_remove(name).is_none() {
            return false;
        }
        if npz.is_empty() {
            st.shift_remove("no_work_paused");
        } else {
            st.insert("no_work_paused".into(), Value::Object(npz));
        }
        true
    }

    // ── projects.json ─────────────────────────────────────────────────────────────

    /// `project_owner(name, exclude=sid)`: yalnız dosyalara bakar, reviewer sayılmaz.
    fn owner_elsewhere(
        &self,
        name: &str,
        reviewers: &std::collections::BTreeSet<String>,
    ) -> Option<String> {
        for other in cops_ep_steward::post::discover_ids(&self.reader.root("default")) {
            if other == self.sid || reviewers.contains(&other) {
                continue;
            }
            if let Ok(p) = self.reader.projects(&other) {
                if p.contains_key(name) {
                    return Some(other);
                }
            }
        }
        None
    }

    /// `upsert_project(project, phase=phase)` + `_drop_no_work_record`. `Err` hiçbir şey yazmadan döner. Faz `paused|done` ->
    /// `planned|planning` geçişinde projenin `stuck`/`waiting-owner` etiketleri kalkar (`auto_remove_labels`).
    pub fn set_phase(&self, project: &str, phase: &str, now: f64) -> Result<(), String> {
        let mut fields = Map::new();
        fields.insert("phase".into(), Value::from(phase));
        self.upsert_project_fields(project, fields, now)
    }

    /// py `upsert_project(name, **fields)` (sahiplik kilidi + etiket denetimi); `phase` verildiyse `no_work_paused` izi düşer.
    pub fn upsert_project_fields(
        &self,
        project: &str,
        fields: Map<String, Value>,
        now: f64,
    ) -> Result<(), String> {
        let up = self.with_upsert(now, |projects, ctx| {
            // dry-run kopya: etiket denetimi yazımdan ÖNCE
            let mut probe = projects.clone();
            let up = store::upsert_project(&mut probe, project, &fields, ctx)
                .map_err(|e| e.to_string())?;
            self.save_projects(&probe)?;
            if fields.contains_key("phase") {
                self.rmw_state(|st| Self::drop_no_work(st, project))?;
            }
            Ok(up)
        })?;
        if let Some(via) = up.auto_label_via {
            self.auto_remove_labels(project, &via, now);
        }
        Ok(())
    }

    fn save_projects(&self, projects: &IndexMap<String, Project>) -> Result<(), String> {
        self.save(
            "projects.json",
            &serde_json::to_value(projects).map_err(|e| e.to_string())?,
        )
    }

    /// `f`: sahiplik kilidi + kimlik kilidi altında, `upsert_project` bağlamıyla.
    fn with_upsert<R>(
        &self,
        now: f64,
        f: impl FnOnce(&IndexMap<String, Project>, &UpsertContext<'_>) -> Result<R, String>,
    ) -> Result<R, String> {
        let settings = self.reader.settings()?;
        let reviewers = cops_ep_steward::post::reviewer_ids(&settings);
        let _ = std::fs::create_dir_all(self.reader.root("default"));
        let _o = io(
            FileLock::exclusive_within(
                &self.reader.root("default").join(".ownership.lock"),
                LOCK_WAIT,
            )
            .ok(),
            "ownership lock timeout",
        )?;
        let _l = self.lock()?;
        let projects = self.reader.projects(&self.sid)?;
        let index = self.reader.ownership_index(&settings)?;
        let owner = |n: &str| self.owner_elsewhere(n, &reviewers);
        let host_known = |_: &str| true;
        let ident = |p: &str| p.to_string();
        let ctx = UpsertContext {
            sid: &self.sid,
            reviewers: &reviewers,
            host_known: &host_known,
            owner_elsewhere: &owner,
            index: &|| index.clone(),
            running: None,
            expanduser: &ident,
            force: false,
            now,
        };
        f(&projects, &ctx)
    }

    /// py `apply_review_where_answer`: `reviewer-where` sorusunun cevabı projeye yazılır, soru `delivered_at` alır (oturuma İLETİLMEZ).
    /// `parsed` = `parse_answer(q.answer)`. Proje yazılamazsa cevap kayıtta kalır (`review_where_failed`). `Err` = soru işaretlenemedi.
    pub fn apply_review_where(
        &self,
        q: &Question,
        parsed: (&str, &str),
        find_local_copy: &dyn Fn(&str) -> String,
        now: f64,
    ) -> Result<(), String> {
        let applied = self.with_upsert(now, |projects, ctx| {
            let (mut projects, mut qs) = (projects.clone(), self.reader.questions(&self.sid)?);
            let r = store::apply_review_where_answer(
                q,
                parsed,
                find_local_copy,
                &mut projects,
                ctx,
                &mut qs,
            );
            if r.upserted.is_some() {
                self.save_projects(&projects)?;
            }
            Ok(r)
        });
        let (event, failed) = match applied {
            Ok(r) => (r.event, r.failed),
            Err(e) => (Map::new(), Some(e)),
        };
        let text = |k: &str| Json::from(event.get(k).and_then(Value::as_str).unwrap_or(""));
        if let Some(e) = failed {
            self.log(
                "review_where_failed",
                vec![
                    ("project", Json::from(q.project.as_str())),
                    ("error", Json::from(e.as_str())),
                ],
                now,
            );
        }
        self.mark_delivered(&q.id, now)?;
        self.log(
            "review_where",
            vec![
                ("project", Json::from(q.project.as_str())),
                ("where", text("where")),
                ("path", text("path")),
                (
                    "answer",
                    Json::from(cops_steward_core::pyc::head(&q.answer, 80)),
                ),
            ],
            now,
        );
        Ok(())
    }

    /// py: `auto_remove_labels` (`label_auto_removed` olayı; hata yutulur). `labels.json` durum köküne yazılır.
    pub fn auto_remove_labels(&self, project: &str, via: &str, now: f64) -> Vec<String> {
        let docs = StateDocs::new(cops_state::StateDir::at(self.reader.state_root()));
        let gone = cops_ep_registry::labels::auto_remove(
            &docs,
            project,
            &cops_ep_registry::labels::AUTO_REMOVE_ON_ENTER,
        );
        if !gone.is_empty() {
            self.log(
                "label_auto_removed",
                vec![
                    ("project", Json::from(project)),
                    (
                        "labels",
                        Json::Array(gone.iter().cloned().map(Json::from).collect()),
                    ),
                    ("via", Json::from(via)),
                ],
                now,
            );
        }
        gone
    }

    /// `_no_work_reopen` durum bloğu: `no_work_paused`dan sil, `fresh_start[project]=now`, sonra faz `planned`.
    pub fn reopen_state(&self, project: &str, now: f64) -> Result<(), String> {
        self.with_state(|st| {
            Self::drop_no_work(st, project);
            let mut fs = st
                .get("fresh_start")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            fs.insert(project.to_string(), Value::from(now));
            st.insert("fresh_start".into(), Value::Object(fs));
            true
        })?;
        self.set_phase(project, "planned", now)
    }

    /// py: `steward_jobs.mark_delivered`: `approval` -> `notified`a `awaiting_approval` (sıralı küme), diğer -> `delivered`+`delivered_at`;
    /// sayaç sıfırlanır. İş yoksa `false` (yazım yok).
    pub fn job_mark_delivered(
        &self,
        jid: &Value,
        svc: &str,
        stage: &str,
        now: f64,
    ) -> Result<bool, String> {
        let _l = self.lock()?;
        let mut jobs: Vec<Map<String, Value>> = self.reader.jobs(&self.sid)?;
        let key = py_str(jid);
        let Some(j) = jobs.iter_mut().find(|j| {
            j.get("id").map(py_str).unwrap_or_else(|| "None".into()) == key
                && (svc.is_empty() || j.get("service").and_then(Value::as_str) == Some(svc))
        }) else {
            return Ok(false);
        };
        if stage == "approval" {
            let mut set: Vec<String> = j
                .get("notified")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(py_str).collect())
                .unwrap_or_default();
            set.push("awaiting_approval".into());
            set.sort();
            set.dedup();
            j.insert("notified".into(), Value::from(set));
        } else {
            j.insert("delivered".into(), Value::Bool(true));
            j.insert("delivered_at".into(), Value::from(now));
        }
        j.insert("attempts".into(), Value::from(0));
        self.save(
            "jobs.json",
            &Value::Array(jobs.into_iter().map(Value::Object).collect()),
        )?;
        Ok(true)
    }

    /// py: `steward_advance.mark_sent`: bulgu başına `{at, n}` (`state.advance_sent`), en çok 1000 (en eski `at` atılır).
    pub fn advance_mark_sent(&self, fids: &[String], now: f64) -> Result<(), String> {
        const SENT_KEEP: usize = 1000;
        self.with_state(|st| {
            let mut sent: Map<String, Value> = st
                .get("advance_sent")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for f in fids {
                let n = sent
                    .get(f)
                    .and_then(|v| v.get("n"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    + 1;
                sent.insert(f.clone(), serde_json::json!({"at": now, "n": n}));
            }
            if sent.len() > SENT_KEEP {
                let at = |m: &Map<String, Value>, k: &String| {
                    m.get(k)
                        .and_then(|v| v.get("at"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                };
                let mut keys: Vec<String> = sent.keys().cloned().collect();
                keys.sort_by(|a, b| at(&sent, a).total_cmp(&at(&sent, b)));
                for k in keys.into_iter().take(sent.len() - SENT_KEEP) {
                    sent.shift_remove(&k);
                }
            }
            st.insert("advance_sent".into(), Value::Object(sent));
            true
        })?;
        Ok(())
    }

    /// py `tbd_questions.sync` kilit altındaki yarı: proje TOBEDECIDED belgelerinden soru aç/kapat. Dönen: açılan soru sayısı.
    /// `shared`: içeriği `docs`takiyle aynı projeler (`tbd::split_docs`): yeni soru açılmaz, kapanan maddesinin sorusu kapanır.
    pub fn sync_tbd(
        &self,
        docs: &[(String, String)],
        shared: &[(String, String)],
        now: f64,
        hex: Hex,
    ) -> Result<usize, String> {
        if docs.is_empty() {
            return Ok(0);
        }
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let mut no_key: Option<String> = None;
        let mut mint = || Minted {
            id: Self::new_id("q", now, &mut *hex),
            key: self.unique_key(&mut *hex).unwrap_or_else(|e| {
                no_key = Some(e);
                String::new()
            }),
        };
        let mut res = cops_steward_core::tbd::sync_apply(docs, &mut qs, now, &mut mint)
            .map_err(|e| e.to_string())?;
        res.changed |= cops_steward_core::tbd::close_shared(shared, &mut qs, now)
            .map_err(|e| e.to_string())?;
        if let Some(e) = no_key {
            return Err(e);
        }
        if res.changed {
            self.save_questions(&qs)?;
        }
        Ok(res.added)
    }

    /// TBD biçim okuyucusu anahtarı (`<durum dizini>/front_tbd_formats` var mı). Varsayılan KAPALI.
    pub fn tbd_fmt_enabled(&self) -> bool {
        self.dir.join("front_tbd_formats").is_file()
    }

    /// `tbd_bridge::sync_fmt`: yalnız `Strong` açık maddeler `tbd-fmt:` sorusu olur; `Weak/Section/strong-backlog` ayrı listeye
    /// (`tbd_fmt_list.json`) yazılır, soru DEĞİL. Anahtar kapalıysa hiçbir şey yapmaz. Dönen: açılan soru sayısı.
    pub fn sync_tbd_fmt(
        &self,
        docs: &[(String, String)],
        now: f64,
        hex: Hex,
    ) -> Result<usize, String> {
        if docs.is_empty() || !self.tbd_fmt_enabled() {
            return Ok(0);
        }
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let mut no_key: Option<String> = None;
        let mut mint = || Minted {
            id: Self::new_id("q", now, &mut *hex),
            key: self.unique_key(&mut *hex).unwrap_or_else(|e| {
                no_key = Some(e);
                String::new()
            }),
        };
        let res = cops_steward_core::tbd_bridge::sync_fmt(docs, &mut qs, now, &mut mint);
        if let Some(e) = no_key {
            return Err(e);
        }
        if res.changed {
            self.save_questions(&qs)?;
        }
        // ayrı liste: eşitlenen projelerin kayıtları yenisiyle değişir, öteki projelerinki kalır
        let path = self.root.join("tbd_fmt_list.json");
        let mut list: Vec<Value> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let synced: std::collections::BTreeSet<&str> = docs.iter().map(|d| d.0.as_str()).collect();
        list.retain(|e| {
            !e.get("project")
                .and_then(Value::as_str)
                .is_some_and(|p| synced.contains(p))
        });
        for w in &res.weak {
            list.push(serde_json::json!({
                "project": w.project, "id": w.id, "kind": w.kind, "shape": w.shape,
                "title": w.title, "line": w.line,
            }));
        }
        self.save("tbd_fmt_list.json", &Value::Array(list))?;
        Ok(res.added)
    }

    /// py `_check_outcomes` durum yarısı: bekleyen doğrulamaları sonuçlandır, kalanı yaz. Dönen: sonuçlananlar.
    pub fn outcomes_step(
        &self,
        views: &[cops_steward_core::types::SessionView],
        now: f64,
    ) -> Result<Vec<Map<String, Value>>, String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let pend = st
            .get("outcome_pending")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if pend.is_empty() {
            return Ok(vec![]);
        }
        let (done, rest) = cops_steward_core::recovery::check_outcomes(&pend, views, now)
            .map_err(|e| e.to_string())?;
        if done.is_empty() {
            return Ok(done);
        }
        if rest.is_empty() {
            st.shift_remove("outcome_pending");
        } else {
            st.insert("outcome_pending".into(), Value::Object(rest));
        }
        self.save("state.json", &Value::Object(st))?;
        Ok(done)
    }

    /// py `_maintain_owned`: tek seferlik tohumlama isteği bekliyor mu (`owned_seed.request` var, `owned_seeded` yok).
    pub fn seed_pending(&self) -> bool {
        let seeded = self
            .reader
            .state(&self.sid)
            .ok()
            .and_then(|st| st.get("owned_seeded").cloned())
            .is_some_and(|v| truthy(&v));
        !seeded && self.root.join("owned_seed.request").exists()
    }

    /// py `_maintain_owned`: sahiplik kaydı olmayan projelere kayıt. `None` = tohumlama isteği var
    /// (`owned_seed.request`, `owned_seeded` yok): bu adım Python'a bırakılır.
    pub fn owned_step(
        &self,
        views: &[cops_steward_core::types::SessionView],
        world: &cops_steward_core::types::World,
        projects: &IndexMap<String, cops_steward_core::types::Project>,
    ) -> Result<Option<Vec<cops_steward_core::world::OwnedChange>>, String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let seeded = st.get("owned_seeded").is_some_and(truthy);
        let req = self.root.join("owned_seed.request");
        let seeding = !seeded && req.exists();
        let events: Vec<Map<String, Value>> = if seeding {
            tail_log_events(&self.root.join("log.jsonl"), 20000)
        } else {
            Vec::new()
        };
        let owned: IndexMap<String, String> = st
            .get("owned")
            .and_then(Value::as_object)
            .map(|o| {
                o.iter()
                    .map(|(k, v)| (k.clone(), py_str_plain(v)))
                    .collect()
            })
            .unwrap_or_default();
        let evidence =
            |n: &str, p: &str, t: f64| cops_steward_core::world::owned_evidence(&events, n, p, t);
        let (new, changes) = cops_steward_core::world::update_owned(
            &owned,
            views,
            world,
            projects,
            seeding,
            if seeding { Some(&evidence) } else { None },
        );
        if !changes.is_empty() || seeding {
            st.insert(
                "owned".into(),
                Value::Object(new.into_iter().map(|(k, v)| (k, Value::from(v))).collect()),
            );
            if seeding {
                st.insert("owned_seeded".into(), Value::Bool(true));
            }
            self.save("state.json", &Value::Object(st))?;
        }
        if seeding {
            let _ = std::fs::remove_file(&req);
        }
        Ok(Some(changes))
    }

    /// py `_maintain_manual_hold` durum yarısı (kilit altında): `manual_hold_step`, değişen `manual_hold` kaydı yazılır.
    /// Dönen: (sorulacaklar, çözülenler). Bozuk `since` (Python `float()` istisnası) `Err`: hiçbir şey yazılmaz.
    pub fn hold_step(
        &self,
        views: &[cops_steward_core::types::SessionView],
        world: &cops_steward_core::types::World,
        projects: &IndexMap<String, cops_steward_core::types::Project>,
        now: f64,
        lang: &str,
    ) -> Result<
        (
            Vec<cops_steward_core::world::HoldAsk>,
            Vec<cops_steward_core::world::HoldResolved>,
        ),
        String,
    > {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let cur: Map<String, Value> = match st.get("manual_hold") {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        let qs = self.reader.questions(&self.sid)?;
        let (hold, asks, resolved) = cops_steward_core::world::manual_hold_step(
            &cur, views, world, projects, &qs, now, lang,
        )
        .map_err(|e| format!("{e:?}"))?;
        if hold != cur {
            st.insert("manual_hold".into(), Value::Object(hold));
            self.save("state.json", &Value::Object(st))?;
        }
        Ok((asks, resolved))
    }

    /// py `_maintain_manual_adopt` durum yarısı (kilit altında): `manual_adopt_step`, değişen durum yazılır.
    /// Dönen: (uygulananlar, kuru eylemler, geri almalar). Bozuk belge (Python istisnası) `Err`: hiçbir şey yazılmaz.
    #[allow(clippy::too_many_arguments)]
    pub fn adopt_step(
        &self,
        views: &[cops_steward_core::types::SessionView],
        world: &cops_steward_core::types::World,
        projects: &IndexMap<String, cops_steward_core::types::Project>,
        now: f64,
        mode: &str,
        drain: bool,
        open_work: cops_steward_core::tour::OpenWork<'_>,
        idle_confirmed: cops_steward_core::world::Confirm<'_>,
    ) -> Result<cops_steward_core::world::AdoptStep, String> {
        let _l = self.lock()?;
        let st = self.reader.state(&self.sid)?;
        let qs = self.reader.questions(&self.sid)?;
        let input = cops_steward_core::world::AdoptInput {
            state: &st,
            views,
            world,
            questions: &qs,
            now,
            open_work: Some(open_work),
            idle_confirmed: Some(idle_confirmed),
        };
        let out = cops_steward_core::world::manual_adopt_step(&input, projects, mode, drain)
            .map_err(|e| format!("{e:?}"))?;
        if out.0 != st {
            self.save("state.json", &Value::Object(out.0.clone()))?;
        }
        Ok(out)
    }

    /// py `_tick_once_inner` kilit altı yarısı: planlayıcının state'i kaydedilir. Planlamadan sonra state başka yazarla
    /// değiştiyse (Python kilidi plan boyunca tutar, burada tutulmaz) `Err`: hiçbir şey yazılmaz, eylem uygulanmaz.
    pub fn commit_plan(
        &self,
        before: &Map<String, Value>,
        after: &Map<String, Value>,
    ) -> Result<(), String> {
        let _l = self.lock()?;
        let cur = self.reader.state(&self.sid)?;
        if &cur != before {
            return Err("state planlamadan sonra değişti".into());
        }
        if after != before {
            self.save("state.json", &Value::Object(after.clone()))?;
        }
        Ok(())
    }

    /// py `_journal_done`: tamamlanan eylemin 'bekliyor' girdisini sil (kalmadıysa anahtarı kaldır).
    pub fn journal_done(&self, jid: &str) -> Result<(), String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let left: Vec<Value> = st
            .get("act_journal")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|e| e.get("id").and_then(Value::as_str) != Some(jid))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if left.is_empty() {
            st.shift_remove("act_journal");
        } else {
            st.insert("act_journal".into(), Value::Array(left));
        }
        self.save("state.json", &Value::Object(st))
    }

    /// py `_journal_settle`: başarı ya da kalıcı hata = girdi silinir. Geçici hatada (`transient` = hata metni: kilit, disk)
    /// girdi KALIR ve `tries` artar; `JOURNAL_MAX_TRIES`te `action_journal_dropped` ile bırakılır. Kalan girdiyi bir sonraki
    /// tick oynatır (`tickside::replay_journal`).
    pub fn journal_settle(
        &self,
        a: &cops_steward_core::types::Action,
        jid: &str,
        transient: Option<&str>,
        now: f64,
    ) -> Result<(), String> {
        let Some(error) = transient else {
            return self.journal_done(jid);
        };
        let mut dropped: Option<i64> = None;
        {
            let _l = self.lock()?;
            let mut st = self.reader.state(&self.sid)?;
            let mut left: Vec<Value> = Vec::new();
            for e in st
                .get("act_journal")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let mut e = e;
                if e.get("id").and_then(Value::as_str) == Some(jid) {
                    let tries = e.get("tries").and_then(Value::as_i64).unwrap_or(0) + 1;
                    if tries >= JOURNAL_MAX_TRIES {
                        dropped = Some(tries);
                        continue;
                    }
                    e["tries"] = Value::from(tries);
                }
                left.push(e);
            }
            if left.is_empty() {
                st.shift_remove("act_journal");
            } else {
                st.insert("act_journal".into(), Value::Array(left));
            }
            self.save("state.json", &Value::Object(st))?;
        }
        if let Some(tries) = dropped {
            let payload = Json::parse(&Value::Object(a.payload.clone()).to_string());
            self.log(
                "action_journal_dropped",
                vec![
                    ("kind", Json::from(a.kind.as_str())),
                    ("name", Json::from(a.name.as_str())),
                    ("tries", Json::from(tries)),
                    (
                        "error",
                        Json::from(error.chars().take(200).collect::<String>().as_str()),
                    ),
                    ("payload", payload.unwrap_or(Json::Null)),
                ],
                now,
            );
        }
        Ok(())
    }

    /// py `_undo_failed_tour`: tur beyne GİTMEDİ; `plan_tick`in gönderimden önce yazdığı sayaçlar (`blocked_tours`, `ask_seen`,
    /// `reviewed_at`) bu turun maddeleri için `prev`e döner. `blocked` kaydı yoksa 0 yazılır (denendi, "acil" değil).
    pub fn undo_failed_tour(
        &self,
        items: &[Value],
        prev: &Map<String, Value>,
    ) -> Result<(), String> {
        let text = |it: &Value, k: &str| {
            it.get(k)
                .map(cops_steward_core::pyc::str_of)
                .unwrap_or_else(|| "None".into())
        };
        let kind = |it: &Value, k: &str| it.get("kind").and_then(Value::as_str) == Some(k);
        let truthy = |it: &Value| it.get("id").is_some_and(cops_steward_core::pyc::truthy);
        let pick = |f: &dyn Fn(&Value) -> bool, k: &str| -> std::collections::BTreeSet<String> {
            items
                .iter()
                .filter(|it| f(it))
                .map(|it| text(it, k))
                .collect()
        };
        let sets = [
            ("blocked_tours", pick(&|it| kind(it, "blocked"), "id")),
            ("ask_seen", pick(&truthy, "id")),
            ("reviewed_at", pick(&|it| kind(it, "review"), "name")),
        ];
        let obj = |v: Option<&Value>| v.and_then(Value::as_object).cloned().unwrap_or_default();
        self.edit_state(|st| {
            for (field, names) in &sets {
                let old = obj(prev.get(*field));
                let mut cur = obj(st.get(*field));
                for n in names {
                    cur.shift_remove(n);
                    if let Some(v) = old.get(n) {
                        cur.insert(n.clone(), v.clone());
                    } else if *field == "blocked_tours" {
                        cur.insert(n.clone(), Value::from(0));
                    }
                }
                if !cur.is_empty() || *field == "reviewed_at" {
                    st.insert((*field).into(), Value::Object(cur));
                } else {
                    st.shift_remove(*field);
                }
            }
        })
    }

    /// py `_mark_human_off`: insan değnekçiyi KAPALI istedi (`state.human_off`); kota bekçisi o kimliği kendiliğinden açmaz.
    /// `off=false`: bekçi kimliği kendisi kapattı, iz silinir (iz yoksa dosyaya dokunulmaz).
    pub fn mark_human_off(&self, off: bool, now: f64) -> Result<bool, String> {
        self.edit_state_if(|st| {
            if off {
                st.insert("human_off".into(), Value::from(now));
                return true;
            }
            st.shift_remove("human_off").is_some()
        })
    }

    /// py `_defer_destructive` (kilit altı): host'un yıkıcı bütçesine takılan eylemi bir SONRAKİ tick'e bırak. `project` =
    /// `world.project_key(name)` (boşsa ad); `prev` = planlamadan ÖNCEKİ state: devri bitmiş kapanış (`ho_close`) aynı izlerle
    /// geri döner. `remote_deferred` olayı yalnız iz yazıldıysa. Dönen: iz yazıldı mı.
    pub fn defer_destructive(
        &self,
        kind: &str,
        name: &str,
        reason: &str,
        project: &str,
        prev: &Map<String, Value>,
        now: f64,
    ) -> bool {
        let wrote = (|| -> Result<bool, String> {
            let _l = self.lock()?;
            let mut st = self.reader.state(&self.sid)?;
            let sub = |st: &mut Map<String, Value>, k: &str| -> Map<String, Value> {
                let _ = st;
                match st.get(k) {
                    Some(Value::Object(o)) => o.clone(),
                    _ => Map::new(),
                }
            };
            if kind == "respawn" {
                let mut m = sub(&mut st, "ho_pending");
                m.insert(name.into(), Value::from(0.0));
                st.insert("ho_pending".into(), Value::Object(m));
            } else if kind == "stop"
                && prev
                    .get("ho_close")
                    .and_then(Value::as_object)
                    .is_some_and(|m| m.contains_key(name))
            {
                let mut m = sub(&mut st, "ho_pending");
                m.insert(name.into(), Value::from(0.0));
                st.insert("ho_pending".into(), Value::Object(m));
                for key in ["ho_close", "ho_pause"] {
                    if let Some(v) = prev.get(key).and_then(|m| m.get(name)) {
                        let mut m = sub(&mut st, key);
                        m.insert(name.into(), v.clone());
                        st.insert(key.into(), Value::Object(m));
                    }
                }
            } else if kind == "stop" && reason.starts_with("STEWARD-DONE") {
                let mut m = sub(&mut st, "done_pending");
                let p = if project.is_empty() { name } else { project };
                m.insert(name.into(), Value::from(p));
                st.insert("done_pending".into(), Value::Object(m));
            } else {
                return Ok(false);
            }
            self.save("state.json", &Value::Object(st))?;
            Ok(true)
        })();
        let (requeued, err) = match wrote {
            Ok(false) => return false,
            Ok(true) => (true, None),
            Err(e) => (false, Some(e)),
        };
        let mut f: Vec<(&str, Json)> = vec![
            ("kind", Json::from(kind)),
            ("name", Json::from(name)),
            ("requeued", Json::from(requeued)),
        ];
        if let Some(e) = err.as_deref() {
            f.push(("error", Json::from(e)));
        }
        self.log("remote_deferred", f, now);
        requeued
    }

    /// py `_requeue_waiting` (kilit altı): `waiting_for` ile geri çevrilen stop/respawn'ın izini geri yaz. `prev` = planlamadan
    /// ÖNCEKİ state.
    pub fn requeue_waiting(
        &self,
        kind: &str,
        name: &str,
        prev: &Map<String, Value>,
        project: &str,
        now: f64,
    ) -> Result<(), String> {
        if kind != "stop" && kind != "respawn" {
            return Ok(());
        }
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let obj = |v: Option<&Value>| match v {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        if obj(prev.get("ho_pending")).contains_key(name) {
            let mut hp = obj(st.get("ho_pending"));
            hp.insert(name.into(), Value::from(now));
            st.insert("ho_pending".into(), Value::Object(hp));
            for key in ["ho_close", "ho_pause"] {
                let pv = obj(prev.get(key));
                if let Some(v) = pv.get(name) {
                    let mut m = obj(st.get(key));
                    m.insert(name.into(), v.clone());
                    st.insert(key.into(), Value::Object(m));
                }
            }
        } else if kind == "stop" {
            let p = if project.is_empty() { name } else { project };
            cops_steward_core::closing::request_pause_close(&mut st, p, now)
                .map_err(|e| format!("{e:?}"))?;
        }
        self.save("state.json", &Value::Object(st))
    }

    /// `state[key] = value` (metin), kilit altında okuma-değiştir-yaz (py `maybe_*` işaretleri).
    pub fn set_state_str(&self, key: &str, value: &str) -> Result<(), String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        st.insert(key.into(), Value::from(value));
        self.save("state.json", &Value::Object(st))
    }

    /// state'i kilit altında düzenle (py: `with steward_lock: load_state; ...; save_state`).
    pub fn edit_state<F: FnOnce(&mut Map<String, Value>)>(&self, f: F) -> Result<(), String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        f(&mut st);
        self.save("state.json", &Value::Object(st))
    }

    /// state'i kilit altında düzenle; `f` `false` dönerse hiçbir şey yazılmaz (py `_persist_queue`: kayıt yokken silme dosyaya
    /// dokunmaz). Dönen: yazıldı mı.
    pub fn edit_state_if<F: FnOnce(&mut Map<String, Value>) -> bool>(
        &self,
        f: F,
    ) -> Result<bool, String> {
        self.with_state(f)
    }

    /// py `_fresh_start_wanted`: bayrak duruyor mu (okur, silmez; okunamayan durum = yok).
    pub fn fresh_start_wanted(&self, project: &str) -> bool {
        self.reader.state(&self.sid).is_ok_and(|st| {
            st.get("fresh_start")
                .and_then(Value::as_object)
                .is_some_and(|m| m.contains_key(project))
        })
    }

    /// py `_hold_directive` yazımı: `ho_on_open`da gönderilmeyen direktif `state.held_directives[project]`e eklenir (aynı metin
    /// ikinci kez eklenmez).
    pub fn hold_directive(&self, project: &str, text: &str, now: f64) -> Result<(), String> {
        self.with_state(|st| {
            let mut all: Map<String, Value> = st
                .get("held_directives")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut held: Vec<Value> = all
                .get(project)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if held
                .iter()
                .any(|h| h.get("text").and_then(Value::as_str) == Some(text))
            {
                return false;
            }
            let mut rec = Map::new();
            rec.insert("text".into(), Value::from(text));
            rec.insert("at".into(), Value::from(now));
            held.push(Value::Object(rec));
            all.insert(project.into(), Value::Array(held));
            st.insert("held_directives".into(), Value::Object(all));
            true
        })
        .map(|_| ())
    }

    /// py `_held_directives` okuması: metinler; oturum hâlâ devir yazıyorsa (`ho_pending`) boş.
    pub fn held_directives(&self, project: &str, session: &str) -> Vec<String> {
        let Ok(st) = self.reader.state(&self.sid) else {
            return Vec::new();
        };
        if st
            .get("ho_pending")
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(session))
        {
            return Vec::new();
        }
        st.get("held_directives")
            .and_then(|m| m.get(project))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|h| h.get("text").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// py `_drop_held_directive`.
    pub fn drop_held_directive(&self, project: &str, text: &str) -> Result<(), String> {
        self.edit_state(|st| {
            let mut all: Map<String, Value> = st
                .get("held_directives")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let left: Vec<Value> = all
                .get(project)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter(|h| h.get("text").and_then(Value::as_str) != Some(text))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if left.is_empty() {
                all.shift_remove(project);
            } else {
                all.insert(project.into(), Value::Array(left));
            }
            if all.is_empty() {
                st.shift_remove("held_directives");
            } else {
                st.insert("held_directives".into(), Value::Object(all));
            }
        })
    }

    /// py `_consume_fresh_start`: `no_work_reopen` bayrağı (bir SONRAKİ yerel başlatma `--new`); tüketilir. Dönen: bayrak vardı mı.
    pub fn consume_fresh_start(&self, project: &str) -> Result<bool, String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let mut fs: Map<String, Value> = st
            .get("fresh_start")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if fs.shift_remove(project).is_none() {
            return Ok(false);
        }
        if fs.is_empty() {
            st.shift_remove("fresh_start");
        } else {
            st.insert("fresh_start".into(), Value::Object(fs));
        }
        self.save("state.json", &Value::Object(st))?;
        Ok(true)
    }

    /// Kimlik kökünde adlı JSON belgeyi yaz (0600; `StateDocs` yolu: db/dual aynası).
    pub fn save_root_json(&self, file: &str, v: &Value) -> Result<(), String> {
        self.save(file, v)
    }

    /// `steward.save_card(name, card)`: `<default kök>/cards/<ad>.json` (kartlar kimlikler arasında ORTAK), 0600. Python gibi KİLİTSİZ
    /// (tek yazar: kart işi, `CardLock` ile tek koşu).
    pub fn save_card(&self, name: &str, card: &Map<String, Value>) -> Result<(), String> {
        let path = self.reader.card_path(name);
        let j = Json::parse(&Value::Object(card.clone()).to_string())
            .map_err(|e| format!("json: {e:?}"))?;
        let docname = self.docs.name_for(&path);
        self.docs
            .write(&docname, &path, &j, Some(0o600))
            .map(|_| ())
            .map_err(|e| format!("write card {name}: {e:?}"))
    }

    /// Kimlik adı.
    pub fn sid_str(&self) -> String {
        self.sid.clone()
    }

    /// `state[key] = value` (kilit altında okuma-değiştir-yaz).
    pub fn set_state_value(&self, key: &str, value: Value) -> Result<(), String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        st.insert(key.into(), value);
        self.save("state.json", &Value::Object(st))
    }

    /// `state[key] = sayı` (kilit altında okuma-değiştir-yaz).
    pub fn set_state_num(&self, key: &str, value: f64) -> Result<(), String> {
        self.set_state_value(key, Value::from(value))
    }

    /// `state[key] = değerler` (kümeye birleşik, sıralı): py `sorted(set(state.get(key) or []) | set(add))`.
    pub fn merge_state_set(&self, key: &str, add: &[String]) -> Result<(), String> {
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let mut all: std::collections::BTreeSet<String> = st
            .get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        all.extend(add.iter().cloned());
        st.insert(
            key.into(),
            Value::Array(all.into_iter().map(Value::from).collect()),
        );
        self.save("state.json", &Value::Object(st))
    }

    /// py `_register_outcomes`: doğrulama kuyruğuna (`state.outcome_pending`) yaz.
    pub fn register_outcomes(&self, recs: &[Map<String, Value>]) -> Result<(), String> {
        if recs.is_empty() {
            return Ok(());
        }
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let mut pend: Map<String, Value> = match st.get("outcome_pending") {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        for r in recs {
            let g = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let at = r.get("at").and_then(Value::as_f64).unwrap_or(0.0) as i64;
            pend.insert(
                format!("{}|{}|{}", g("kind"), g("name"), at),
                Value::Object(r.clone()),
            );
        }
        st.insert("outcome_pending".into(), Value::Object(pend));
        self.save("state.json", &Value::Object(st))
    }

    /// py `set_question_detail`: soruya detay yaz (dolu detay ezilmez). Yazıldıysa `true`.
    pub fn set_question_detail(&self, id: &str, detail: &str) -> Result<bool, String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        if !store::set_question_detail(&mut qs, id, detail) {
            return Ok(false);
        }
        self.save_questions(&qs)?;
        Ok(true)
    }

    /// py `ensure_async` ön koşulu: açık, sahibe giden (rutin değil), detaysız soru. (metin, proje, seçenekler).
    pub fn detail_candidate(&self, id: &str) -> Option<(String, String, Vec<String>)> {
        let q = self
            .reader
            .questions(&self.sid)
            .ok()?
            .into_iter()
            .find(|q| q.id == id)?;
        (q.detail.is_empty() && !q.routine && q.status == "open")
            .then(|| (q.text.clone(), q.project.clone(), q.options.clone()))
    }

    /// py `_record_owned`: `state.owned[project] = name` (değişmediyse yazmaz). Dönen: önceki kayıt (yazıldıysa).
    pub fn record_owned(&self, project: &str, name: &str) -> Result<Option<String>, String> {
        if project.is_empty() || name.is_empty() {
            return Ok(None);
        }
        let _l = self.lock()?;
        let mut st = self.reader.state(&self.sid)?;
        let mut owned: Map<String, Value> = match st.get("owned") {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        let prev = owned.get(project).map(py_str_plain);
        if prev.as_deref() == Some(name) {
            return Ok(None);
        }
        owned.insert(project.to_string(), Value::from(name));
        st.insert("owned".into(), Value::Object(owned));
        self.save("state.json", &Value::Object(st))?;
        Ok(Some(prev.unwrap_or_default()))
    }

    /// py `submit_job` yerel tekilleştirme (kilit altında): aynı servis + anahtar (ya da `anahtar:r<n>`) kaydı; `failed`/`lost`
    /// olanlar sayılır (`tried`), yeniden denemeyi engellemez. Dönen: (tekilleştirilen kayıt | None, tried).
    pub fn job_dedup(
        &self,
        service: &str,
        key: &str,
    ) -> Result<(Option<Map<String, Value>>, usize), String> {
        let _l = self.lock()?;
        let mut tried = 0;
        for j in self.reader.jobs(&self.sid)? {
            let jk = j
                .get("idempotency_key")
                .map(|v| {
                    if v.is_null() {
                        String::new()
                    } else {
                        py_str(v)
                    }
                })
                .unwrap_or_default();
            if j.get("service").and_then(Value::as_str) == Some(service)
                && (jk == key || jk.starts_with(&format!("{key}:r")))
            {
                let st = j.get("state").and_then(Value::as_str).unwrap_or("");
                if cops_steward_core::jobs::RETRYABLE_STATES.contains(&st) {
                    tried += 1;
                    continue;
                }
                return Ok((Some(j), tried));
            }
        }
        Ok((None, tried))
    }

    /// py `save_record`: (servis, id) varsa mevcut kaydı koru, yoksa ekle. Dönen: saklanan kayıt.
    pub fn job_save_record(&self, rec: Map<String, Value>) -> Result<Map<String, Value>, String> {
        let _l = self.lock()?;
        let mut jobs: Vec<Map<String, Value>> = self.reader.jobs(&self.sid)?;
        let id = rec.get("id").map(py_str).unwrap_or_default();
        let svc = rec.get("service").and_then(Value::as_str).unwrap_or("");
        if let Some(cur) = jobs.iter().find(|j| {
            j.get("id").map(py_str).unwrap_or_else(|| "None".into()) == id
                && j.get("service").and_then(Value::as_str) == Some(svc)
        }) {
            return Ok(cur.clone());
        }
        jobs.push(rec.clone());
        self.save(
            "jobs.json",
            &Value::Array(jobs.into_iter().map(Value::Object).collect()),
        )?;
        Ok(rec)
    }

    /// py `steward_jobs.update_records`: `{(servis, str(id)): alan güncellemesi}`; kilit altında yeniden okur, artık olmayan kayıt atlanır.
    /// Dönen: güncellenen kayıt sayısı.
    pub fn update_jobs(&self, updates: &[JobUpdate]) -> Result<usize, String> {
        if updates.is_empty() {
            return Ok(0);
        }
        let _l = self.lock()?;
        let mut jobs: Vec<Map<String, Value>> = self.reader.jobs(&self.sid)?;
        let mut n = 0;
        for j in jobs.iter_mut() {
            let svc = py_str(j.get("service").unwrap_or(&Value::Null));
            let id = py_str(j.get("id").unwrap_or(&Value::Null));
            // Python sözlüğü: aynı anahtar son güncellemeyi tutar
            if let Some((_, u)) = updates
                .iter()
                .rev()
                .find(|((s, i), _)| *s == svc && *i == id)
            {
                if !u.is_empty() {
                    for (k, v) in u {
                        j.insert(k.clone(), v.clone());
                    }
                    n += 1;
                }
            }
        }
        if n > 0 {
            self.save(
                "jobs.json",
                &Value::Array(jobs.into_iter().map(Value::Object).collect()),
            )?;
        }
        Ok(n)
    }

    /// `steward_jobs.mark_attempt`: yeni sayaç (iş yoksa 0).
    pub fn job_mark_attempt(&self, jid: &Value, svc: &str) -> Result<i64, String> {
        let _l = self.lock()?;
        let mut jobs: Vec<Map<String, Value>> = self.reader.jobs(&self.sid)?;
        let key = py_str(jid);
        let Some(j) = jobs.iter_mut().find(|j| {
            j.get("id").map(py_str).unwrap_or_else(|| "None".into()) == key
                && (svc.is_empty() || j.get("service").and_then(Value::as_str) == Some(svc))
        }) else {
            return Ok(0);
        };
        let n = j.get("attempts").and_then(Value::as_i64).unwrap_or(0) + 1;
        j.insert("attempts".into(), Value::from(n));
        self.save(
            "jobs.json",
            &Value::Array(jobs.into_iter().map(Value::Object).collect()),
        )?;
        Ok(n)
    }
}

/// `str(v)` (kimlik karşılaştırması): metin olduğu gibi, sayı yazıldığı gibi.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => other.to_string(),
    }
}

/// Python doğruluk değeri (`bool(v)`).
fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Null => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(t) => !t.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `((servis, str(id)), alan güncellemesi)`.
pub type JobUpdate = ((String, String), Map<String, Value>);

/// py `tail_log(n)`: son `n` satırın nesne kayıtları; bozuk (UTF-8/JSON/nesne olmayan) satır atlanır, okunamayan dosya boş.
fn tail_log_events(path: &Path, n: usize) -> Vec<Map<String, Value>> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let lines: Vec<&[u8]> = bytes.split_inclusive(|b| *b == b'\n').collect();
    let from = lines.len().saturating_sub(n);
    lines[from..]
        .iter()
        .filter_map(|l| std::str::from_utf8(l).ok())
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .collect()
}

/// `str(v)` metin değerleri için (sahiplik kaydı değerleri metindir).
fn py_str_plain(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| py_str(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_is_not_saved_without_randomness() {
        let d = tempfile::tempdir().unwrap();
        let w = StoreWriter::new(d.path(), "default");
        let opts = Value::Null;
        let ask = Ask {
            project: "p",
            text: "Hangi biçim?",
            source: "s",
            options: &opts,
            routine: false,
            detail: "",
        };
        let got = w.add_question_ex(ask, 1.0, &mut |_| String::new());
        assert_eq!(got.map(|_| ()), Err(NO_RANDOM.to_string()));
        assert!(w
            .reader()
            .questions("default")
            .unwrap_or_default()
            .is_empty());
        assert_eq!(urandom_hex(8).len(), 16);
    }
}
