//! D+ `/api/steward/identity/transfer` (C4, `docs/rs-ep-steward.md` §30): `web_steward.http_identity_transfer` ->
//! `steward.transfer_project`. Projeyi bir kimliğin `projects.json`undan ötekine taşır (+ açık/teslim edilmemiş soruları +
//! `jobs.json`daki `project` alanlı işleri + `state.json`daki bekleyen izleri, [`split_project_state`]).
//!
//! Çok dosyalı ve GERİ ALINAMAZ sahiplik yazımı olduğu için tasarım: önce HER ŞEY bellekte hesaplanır (sahip taraması, iki
//! kimliğin projeleri, soruları ve işleri, yeni belge gövdeleri, eski gövdeler); hesapta tek bir belirsizlik `None` (= Python'a)
//! döndürür ve hiçbir belge yazılmaz. Yazım sırası Python'la AYNIDIR (hedef projects -> hedef jobs -> hedef questions -> kaynak
//! projects -> kaynak jobs -> kaynak questions; durum her iki yanda sorulardan sonra; yarıda kalan Python yazımında ad İKİ yerde olur = çakışma, güvenli başarısızlık),
//! kilit sırası da (`.ownership.lock`, sonra iki kimlik kilidi kimlik adına göre sıralı). Yazım ARA ADIMDA başarısız olursa
//! (disk/izin) yapılan yazımlar eski gövdeleriyle geri konur ve `None` döner (Python aynı istisnayı kendisi üretir).
use super::{brain, discover_ids, normalize_project, reviewer_ids, s, text, Cx, LOCK_WAIT};
use crate::lists::{records, QUESTION};
use crate::projdir::live_scan;
use crate::store;
use cops_ep_state::badge::{derived_of, valid_name};
use cops_state::fsutil::FileLock;
use cops_state::instances::Instances;
use cops_state::{pycompat, Backend, Json, Map};
use std::path::PathBuf;

/// py `_TRANSFER_SESSION_KEYS`: `{oturum: ...}`.
const SESSION_KEYS: [&str; 5] = [
    "ho_pending",
    "ho_close",
    "ho_pause",
    "ho_unsure",
    "ho_reasked",
];
/// py `_TRANSFER_PROJECT_KEYS`: `{proje: ...}`.
const PROJECT_KEYS: [&str; 2] = ["held_directives", "owned"];

/// py `_split_project_state` (`state`i değiştirir): devredilen projenin bekleyen işlerini ayırır: saklanan direktif, izlenen oturum,
/// taşınan soruların (`qids`) yeniden denenecek cevap yazımı, devir izleri. Python sırası.
fn split_project_state(
    state: &mut Map,
    name: &str,
    projects: &Map,
    qids: &std::collections::BTreeSet<String>,
) -> Vec<(&'static str, Map)> {
    let mut out = Vec::new();
    let mut take = |key: &'static str, mine: &dyn Fn(&str) -> bool| {
        let Some(Json::Object(cur)) = state.get(key) else {
            return;
        };
        let (got, rest): (Map, Map) = cur.clone().into_iter().partition(|(k, _)| mine(k));
        if !got.is_empty() {
            state.insert(key.into(), Json::Object(rest));
            out.push((key, got));
        }
    };
    for k in PROJECT_KEYS {
        take(k, &|x| x == name);
    }
    take("persist_retry", &|x| qids.contains(x));
    for k in SESSION_KEYS {
        take(k, &|x| project_key(x, projects).is_some_and(|p| p == name));
    }
    out
}

/// Yazım adımı: gövde + yazımdan ÖNCE okunmuş eski gövde (geri alma için; `None` = dosya yoktu).
struct Step {
    path: PathBuf,
    new: Json,
    old: Option<Json>,
}

impl Cx<'_> {
    /// `http_identity_transfer`. `None` = Python'a (hiçbir belge yazılmadı ya da yazılanlar geri alındı).
    pub(super) fn identity_transfer(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "transfer a project") {
            return Some(d);
        }
        let name = pycompat::strip(&text(data, "project")).to_string();
        let to = pycompat::strip(&text(data, "to")).to_string();
        let settings = store::settings(self.docs)?;
        let ids = settings.steward_ids();
        if name.is_empty() || !ids.contains(&to) {
            return Some(store::error(&format!(
                "project and a known target steward required (known: {})",
                ids.join(", ")
            )));
        }
        if name.contains('\n') {
            return None;
        }
        if !data.get("force").is_some_and(Json::truthy) {
            if let Some(refusal) = self.transfer_running(&name)? {
                return Some(refusal);
            }
        }
        self.transfer_project(&name, &to, &ids, &reviewer_ids(&settings))
    }

    // ── okuyucular (Python `load_projects` / `load_questions` / `project_owner`) ─────────────────────────────────

    /// `load_projects(sid)`: geçerli adlı nesne kayıtları, `Project`e göre normalleşmiş, dosya sırasıyla. `None` = okunamadı ya da
    /// Python'un farklı yazacağı alan türü.
    fn transfer_projects(&self, sid: &str) -> Option<Map> {
        let path = store::root(self.docs, sid).join("projects.json");
        let mut out = Map::new();
        if let Some(Json::Object(m)) = self.load(&path)? {
            for (n, rec) in &m {
                let Some(rec) = rec.as_object().filter(|_| valid_name(n)) else {
                    continue;
                };
                out.insert(n.clone(), Json::Object(normalize_project(n, rec)?));
            }
        }
        Some(out)
    }

    /// `project_owner(name)`: ilk (varsayılan, sonra sıralı) reviewer olmayan kimlik ki `projects.json`unda `name` anahtarı var.
    /// `Some("")` = yok. Python `glob("stewards/*/projects.json")` gibi dosyası olmayan kimlik atlanır. Tembel ve aynı sırada:
    /// Python bulunan kimlikten sonrakilere hiç bakmaz (bozuk dosya orada görünmez).
    fn transfer_owner(&self, name: &str) -> Option<String> {
        let reviewers = reviewer_ids(&store::settings(self.docs)?);
        for sid in discover_ids(&self.docs.dir().join("steward")) {
            if reviewers.contains(&sid) {
                continue;
            }
            let path = store::root(self.docs, &sid).join("projects.json");
            if sid != "default" && std::fs::symlink_metadata(&path).is_err() {
                continue;
            }
            if let Some(Json::Object(m)) = self.load(&path)? {
                if m.contains_key(name) {
                    return Some(sid);
                }
            }
        }
        Some(String::new())
    }

    // ── canlı oturum reddi ─────────────────────────────────────────────────────────────────────────────────────────

    /// `force` yokken: `sw.project_owner(name)` + `load_projects(src)` + `find_sessions(measure_cpu=False)` taraması;
    /// `Some(Some(yanıt))` = "oturum çalışıyor" reddi, `Some(None)` = devam, `None` = Python'a (tarama kurulu değil/düştü,
    /// okunamayan belge, Python'un farklı çözeceği örnek kaydı).
    fn transfer_running(&self, name: &str) -> Option<Option<Json>> {
        let cfg = self.scan?;
        let src = self.transfer_owner(name)?;
        let projects = if src.is_empty() {
            Map::new()
        } else {
            self.transfer_projects(&src)?
        };
        if remote(&projects, name) {
            return None; // uzak oturumun durumu bu uçta bilinmez (`_project_running_anywhere`): Python'a
        }
        let live = live_scan(cfg)()?;
        if live.iter().any(|l| l.name.contains('\n')) {
            return None;
        }
        let mut instances: Option<Map> = None;
        for l in &live {
            let p = if projects.is_empty() {
                None
            } else {
                if instances.is_none() {
                    instances = Some(self.transfer_instances()?);
                }
                project_for_session(&l.name, &projects, instances.as_ref()?)?
            };
            if p.is_some_and(|p| p == name) || l.name == name {
                return Some(Some(store::object([
                    ("ok", Json::Bool(false)),
                    (
                        "error",
                        s(&format!(
                            "session {} is running; stop it first",
                            pycompat::repr_str(&l.name)
                        )),
                    ),
                    ("running", s(&l.name)),
                ])));
            }
        }
        Some(None)
    }

    /// CLI: proje uzak host'lu mu (sahibinin kaydından). `None` = okunamadı.
    pub(super) fn transfer_is_remote(&self, name: &str) -> Option<bool> {
        let src = self.transfer_owner(name)?;
        Some(!src.is_empty() && remote(&self.transfer_projects(&src)?, name))
    }

    /// `instances.get_instance` okuyucu görünümü (nesne olmayan kayıt atılır). Bozuk belge `None` (Python `{}` yutardı).
    fn transfer_instances(&self) -> Option<Map> {
        match Instances::new(self.docs).read_strict().ok()? {
            Json::Object(mut m) => match m.swap_remove("instances") {
                Some(Json::Object(i)) => Some(
                    i.into_iter()
                        .filter(|(_, v)| matches!(v, Json::Object(_)))
                        .collect(),
                ),
                _ => None,
            },
            _ => None,
        }
    }

    // ── transfer_project ───────────────────────────────────────────────────────────────────────────────────────────

    pub(super) fn transfer_project(
        &self,
        name: &str,
        to: &str,
        ids: &[String],
        reviewers: &std::collections::BTreeSet<String>,
    ) -> Option<Json> {
        let err = |m: String| Some(store::error(&m));
        if reviewers.contains(to) {
            return err(format!(
                "steward {} is a reviewer: projects cannot be transferred to it",
                pycompat::repr_str(to)
            ));
        }
        let lock = self.docs.dir().join("steward/.ownership.lock");
        let _o = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
        let src = self.transfer_owner(name)?;
        if src.is_empty() {
            return err(format!(
                "project {} not found in any steward",
                pycompat::repr_str(name)
            ));
        }
        if src == to {
            return err(format!(
                "project {} already belongs to steward {}",
                pycompat::repr_str(name),
                pycompat::repr_str(to)
            ));
        }
        if !ids.contains(&src) {
            return None; // ayarda tanımsız (elle açılmış) kaynak dizin: Python'a
        }
        let (first, second) = if src.as_str() < to {
            (src.as_str(), to)
        } else {
            (to, src.as_str())
        };
        let _a = Self::lock_of(&store::root(self.docs, first))?;
        let _b = Self::lock_of(&store::root(self.docs, second))?;

        let dst_projects = self.transfer_projects(to)?;
        if dst_projects.contains_key(name) {
            return err(format!(
                "project {} already exists in steward {}",
                pycompat::repr_str(name),
                pycompat::repr_str(to)
            ));
        }
        let src_projects = self.transfer_projects(&src)?;
        let Some(moved) = src_projects.get(name).cloned() else {
            return err(format!(
                "project {} not found in steward {}",
                pycompat::repr_str(name),
                pycompat::repr_str(&src)
            ));
        };
        let all_projects = src_projects.clone();
        let mut dst_out = dst_projects;
        dst_out.insert(name.to_string(), moved);
        let src_out: Map = src_projects
            .into_iter()
            .filter(|(n, _)| n != name)
            .collect();

        // sorular: açık ya da teslim edilmemiş olanlar taşınır
        let (src_root, to_root) = (store::root(self.docs, &src), store::root(self.docs, to));
        let (sq_path, dq_path) = (
            src_root.join("questions.json"),
            to_root.join("questions.json"),
        );
        let src_old_q = self.load(&sq_path)?;
        let dst_old_q = self.load(&dq_path)?;
        let src_q = records(src_old_q.clone(), QUESTION)?;
        let mut dst_q = records(dst_old_q.clone(), QUESTION)?;
        let want = Json::from(name);
        let mut keep: Vec<Map> = Vec::new();
        let mut moved_q = 0i64;
        for q in src_q {
            let mine = q.get("project").is_some_and(|p| p.py_eq(&want));
            let open = q.get("status").is_some_and(|v| v.py_eq(&s("open")));
            let undelivered = !q.get("delivered_at").is_some_and(Json::truthy);
            if mine && (open || undelivered) {
                dst_q.push(q);
                moved_q += 1;
            } else {
                keep.push(q);
            }
        }

        // durumdaki bekleyen izler (saklanan direktif, cevap yazımı, devir)
        let (ss_path, ds_path) = (src_root.join("state.json"), to_root.join("state.json"));
        let (src_old_s, dst_old_s) = (self.load(&ss_path)?, self.load(&ds_path)?);
        let as_map = |v: &Option<Json>| match v {
            Some(Json::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let (mut src_state, mut dst_state) = (as_map(&src_old_s), as_map(&dst_old_s));
        let qids = dst_q
            .iter()
            .filter_map(|q| q.get("id").and_then(Json::as_str).map(str::to_string))
            .collect();
        let traces = split_project_state(&mut src_state, name, &all_projects, &qids);
        let moved_state = !traces.is_empty();
        for (key, got) in traces {
            let mut cur = match dst_state.get(key) {
                Some(Json::Object(m)) => m.clone(),
                Some(v) if v.truthy() => return None, // Python `{**5}` fırlatır
                _ => Map::new(),
            };
            cur.extend(got);
            dst_state.insert(key.into(), Json::Object(cur));
        }

        // işler: yalnız İKİ belge de liste ise taşınır
        let (sj_path, dj_path) = (src_root.join("jobs.json"), to_root.join("jobs.json"));
        let src_old_j = self.load(&sj_path)?;
        let dst_old_j = self.load(&dj_path)?;
        let as_list = |v: &Option<Json>| match v {
            None => Some(Vec::new()),
            Some(Json::Array(a)) => Some(a.clone()),
            Some(_) => None,
        };
        let is_mine = |j: &Json| {
            j.as_object()
                .is_some_and(|m| m.get("project").is_some_and(|p| p.py_eq(&want)))
        };
        let (mut moved_jobs, mut jobs_out): (i64, Option<(Json, Json)>) = (0, None);
        if let (Some(sj), Some(dj)) = (as_list(&src_old_j), as_list(&dst_old_j)) {
            let mine: Vec<Json> = sj.iter().filter(|j| is_mine(j)).cloned().collect();
            if !mine.is_empty() {
                moved_jobs = mine.len() as i64;
                let mut dnew = dj;
                dnew.extend(mine);
                let snew: Vec<Json> = sj.into_iter().filter(|j| !is_mine(j)).collect();
                jobs_out = Some((Json::Array(dnew), Json::Array(snew)));
            }
        }

        // yazım adımları (Python sırası) + eski gövdeler
        let rows = |v: Vec<Map>| Json::Array(v.into_iter().map(Json::Object).collect());
        let (sp_path, dp_path) = (
            src_root.join("projects.json"),
            to_root.join("projects.json"),
        );
        let mut steps = vec![Step {
            old: self.load(&dp_path)?,
            path: dp_path,
            new: Json::Object(dst_out),
        }];
        if let Some((dnew, _)) = &jobs_out {
            steps.push(Step {
                path: dj_path,
                new: dnew.clone(),
                old: dst_old_j,
            });
        }
        steps.push(Step {
            path: dq_path,
            new: rows(dst_q),
            old: dst_old_q,
        });
        if moved_state {
            steps.push(Step {
                path: ds_path,
                new: Json::Object(dst_state),
                old: dst_old_s,
            });
        }
        steps.push(Step {
            old: self.load(&sp_path)?,
            path: sp_path,
            new: Json::Object(src_out),
        });
        if let Some((_, snew)) = jobs_out {
            steps.push(Step {
                path: sj_path,
                new: snew,
                old: src_old_j,
            });
        }
        steps.push(Step {
            path: sq_path,
            new: rows(keep),
            old: src_old_q,
        });
        if moved_state {
            steps.push(Step {
                path: ss_path,
                new: Json::Object(src_state),
                old: src_old_s,
            });
        }

        for i in 0..steps.len() {
            if self.save(&steps[i].path, &steps[i].new).is_none() {
                self.transfer_rollback(&steps[..i], &steps[i]);
                return None;
            }
        }
        self.log(
            &src_root,
            "transfer",
            vec![
                ("name", s(name)),
                ("to", s(to)),
                ("questions", Json::Int(moved_q)),
                ("jobs", Json::Int(moved_jobs)),
            ],
        );
        self.log(
            &to_root,
            "transfer",
            vec![
                ("name", s(name)),
                ("frm", s(&src)),
                ("questions", Json::Int(moved_q)),
                ("jobs", Json::Int(moved_jobs)),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("project", s(name)),
            ("from", s(&src)),
            ("to", s(to)),
        ]))
    }

    /// Yazılmış adımları (`done`) ters sırayla eski hallerine döndürür: eski gövde geri yazılır, yoktan yaratılan belge silinir (DB
    /// satırı + dosya). `failed` = yazımı düşen adım: `dual` kipte satırı dosyadan önce yazıldığı için o da eski haline alınır.
    /// Geri alınamayan adım `diag.log`a yazılır.
    fn transfer_rollback(&self, done: &[Step], failed: &Step) {
        if self
            .docs
            .effective_backend(&self.docs.name_for(&failed.path))
            == Backend::Dual
        {
            self.rollback_result(failed, self.restore_row(failed));
        }
        for st in done.iter().rev() {
            self.rollback_result(st, self.restore(st));
        }
    }

    fn rollback_result(&self, st: &Step, r: Result<(), String>) {
        if let Err(e) = r {
            let mut m = Map::new();
            m.insert("path".into(), s(&st.path.to_string_lossy()));
            m.insert("error".into(), s(&e));
            self.docs
                .diag_log_with("steward_transfer_rollback_failed", m);
        }
    }

    fn restore(&self, st: &Step) -> Result<(), String> {
        let name = self.docs.name_for(&st.path);
        if let Some(old) = &st.old {
            return self
                .docs
                .write(&name, &st.path, old, Some(0o600))
                .map(|_| ())
                .map_err(|e| e.to_string());
        }
        // önce dosya: satır silinip dosya kalırsa `db` kipinde sonraki okuma onu yeniden içe alır
        let file = match std::fs::remove_file(&st.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
        if self.docs.effective_backend(&name) != Backend::Files {
            self.restore_row(st)?;
        }
        file
    }

    /// Yalnız DB satırı: eski gövde ya da (yoktuysa) silme.
    fn restore_row(&self, st: &Step) -> Result<(), String> {
        let name = self.docs.name_for(&st.path);
        let store = self.docs.store().map_err(|e| e.to_string())?;
        match &st.old {
            Some(old) => store.set_doc(&name, old).map(|_| ()),
            None => store.delete_doc(&name).map(|_| ()),
        }
        .map_err(|e| e.to_string())
    }
}

/// `_project_for_session(name, projects)` (`world=None`): tam ad ya da instance `blueprint` ya da `_project_key` ile proje adı.
/// Uzak (host'lu) projeye çözülen ad yerel instance kaydına bakmaz. `None` = Python'a (dize olmayan `blueprint`);
/// `Some(None)` = proje değil.
fn project_for_session(name: &str, projects: &Map, instances: &Map) -> Option<Option<String>> {
    let key = project_key(name, projects);
    if let Some(k) = &key {
        if remote(projects, k) {
            return Some(Some(k.clone()));
        }
    }
    if projects.contains_key(name) {
        return Some(Some(name.to_string()));
    }
    if let Some(rec) = instances.get(name).and_then(Json::as_object) {
        match rec.get("blueprint") {
            None | Some(Json::Null) => {}
            Some(Json::Str(b)) => {
                if projects.contains_key(b) {
                    return Some(Some(b.clone()));
                }
            }
            Some(_) => return None,
        }
    }
    Some(key)
}

/// `sw._project_key(name, projects)`: `derived_of` tutan en uzun proje adı.
fn project_key(name: &str, projects: &Map) -> Option<String> {
    let mut best: Option<&String> = None;
    for p in projects.keys() {
        if derived_of(name, p) && best.is_none_or(|b| p.len() > b.len()) {
            best = Some(p);
        }
    }
    best.cloned()
}

/// Projenin normalleşmiş `host` alanı dolu mu.
fn remote(projects: &Map, key: &str) -> bool {
    projects
        .get(key)
        .and_then(Json::as_object)
        .and_then(|m| m.get("host"))
        .and_then(Json::as_str)
        .is_some_and(|h| !h.is_empty())
}
