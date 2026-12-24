//! C8d dilim 44 (G5): HTTP direktif girişi. Python `web_steward.py`: `http_directive` (+ `_brain_directive_defer`, `_upper_model_gate`,
//! `_brain_directive_blocks`, `_extension_park_note`, `_no_work_directive_reopen`, `_register_brain_outcome`, `_directive_trace`),
//! `_queue_directive` (+ arka plan gövdesi) ve teslim kaydı (`_deliveries_load/_save`, `_delivery_set`, `http_directive_status`,
//! `_todo_directive_state`), `http_restart` (+ `_restart_dialog_refusal`), `http_stop`, `human_stop_with_ho`, `http_handover`
//! (+ `_local_handover`) ve ortak kapı `_gate` (`_target` + `_brain_dry`/`_remember_dry`).
//!
//! TASARIM: karar çekirdekte (`cops_steward_core::{gates, generic, closing, notify, identity}`), hedef kapısı [`crate::gate::target`],
//! TODO satırı [`crate::tododoc::todo_record_directive`], direktifin kendisi motorun `_give_directive`i (`realfx/directive.rs`; burada
//! [`DirPorts::give_directive`] portu). Burası yalnız HTTP akışı + durum yazımı. Dış dünya PORTLAR ([`DirPorts`]): oturum/tmux/süreç
//! okuma, durdurma/devir (`_act`, `kill.py` yolu: süreç öldürme kodu BURADA YOK), uzak host eylemleri (`_remote_stop`,
//! `_remote_stop_and_wait`, `_remote_handover`, uzak soru denetimi: G6/uzak kol), `http_ask`, ntfy, `uuid4`, arka plan başlatma. Kimlik
//! başına bellek kilidi (`_ctx(sid).lock`, yeniden girişli) ve süreç içi durum ([`DirState`]: `_DELIVERIES`, `_DID_DONE`) ÇAĞIRANDA.
//! HTTP bağı `realports_ops.rs` (dilim 77; yalnız `cops-stewardd --apply --wire-sess`).
//!
//! Bilinçli farklar: Python istisnası `Err`; `_extension_park_note` TODO.md yazma hatasında `OSError` metni yerine Rust hata metni;
//! `human_stop_with_ho` Python'daki geniş `except Exception: None`u okuma hatalarında uygular (port hataları ayrıca `None`);
//! `statedocs.write_json` hatası (Python `except Exception: pass`) burada da yutulur; `_DELIVERIES` yalnız dict değerleri tutar.
use crate::apply::DirectiveReq;
use crate::gate::GateOwned;
use crate::localsess::LocalSess;
use crate::remotesess::RemoteIo;
use crate::storewrite::StoreWriter;
use crate::tododoc::{todo_record_directive, DocEnv, TodoReq};
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::consts_gen::{
    BRAIN_STOP_COOLDOWN_SECONDS, DIRECTIVE_MIN_GAP_SECONDS, GENERIC_EFFORT, GENERIC_MODEL,
    UPPER_MODEL_SOURCE,
};
use cops_steward_core::types::{Config, Project, Question};
use cops_steward_core::{closing, gates, generic, identity, notify, pyc};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// py `DELIVERY_KEEP`.
pub const DELIVERY_KEEP: usize = 200;
/// py `_DID_DONE_MAX`.
pub const DID_DONE_MAX: usize = 256;
/// py `_DRYABLE_REMOTE`.
const DRYABLE_REMOTE: [&str; 2] = ["remote_disabled", "host_down"];
/// py `_TODO_DIRECTIVE_SKIP_REASONS` dışında `todo_res`: sistem direktifinde yanıta `directive_id`/`todo` eklenmez.
const SKIPPED_SYSTEM: &str = "skipped:system";

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// py `str(data.get(key) or "")` (strip'siz).
fn s_or(data: &Value, key: &str) -> String {
    match data.get(key) {
        Some(v) if pyc::truthy(v) => pyc::str_of(v),
        _ => String::new(),
    }
}

/// py `str(data.get(key) or "").strip()`.
fn s_strip(data: &Value, key: &str) -> String {
    pyc::strip(&s_or(data, key)).to_string()
}

fn truthy_key(data: &Value, key: &str) -> bool {
    data.get(key).is_some_and(pyc::truthy)
}

fn f_of(v: Option<&Value>) -> f64 {
    v.and_then(pyc::to_float).unwrap_or(0.0)
}

#[derive(Debug, Default)]
struct DirMem {
    deliveries: IndexMap<String, Value>,
    deliveries_loaded: bool,
    /// (kimlik, istemci `_did`) -> son başarılı sonuç (yinelenme ayıklama)
    did_done: IndexMap<(String, String), Value>,
}

/// py `DELIVERIES_FILE` adı.
const DELIVERIES_FILE: &str = "deliveries.json";
/// `cops-stewardd`nin teslim kaydı: Python kendi belleğinin TAMAMINI yazar, ortak dosyada iki süreç birbirinin kaydını silerdi.
pub const ENGINE_DELIVERIES_FILE: &str = "deliveries-engine.json";

/// Süreç içi durum (Python modül globalleri `_DELIVERIES`, `_DELIVERIES_LOADED`, `_DID_DONE`). Tutamaçtır: klonlar aynı belleği
/// paylaşır, kilit yalnız okuma/yazma anında tutulur (süren teslim durum sorgusunu bekletmez).
#[derive(Debug, Clone)]
pub struct DirState {
    mem: Arc<Mutex<DirMem>>,
    file: &'static str,
}

impl Default for DirState {
    fn default() -> DirState {
        DirState {
            mem: Arc::default(),
            file: DELIVERIES_FILE,
        }
    }
}

impl DirState {
    /// Yeni (restart sonrası) süreç durumu.
    pub fn new() -> DirState {
        DirState::default()
    }

    /// `cops-stewardd` için ([`ENGINE_DELIVERIES_FILE`]).
    pub fn for_engine() -> DirState {
        DirState {
            file: ENGINE_DELIVERIES_FILE,
            ..DirState::default()
        }
    }

    fn mem(&self) -> MutexGuard<'_, DirMem> {
        self.mem.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Teslim kayıtları (sıralı) anlık görüntüsü: testler.
    pub fn deliveries(&self) -> IndexMap<String, Value> {
        self.mem().deliveries.clone()
    }

    /// `_DID_DONE` anahtarları (eskiden yeniye): testler.
    pub fn did_done_keys(&self) -> Vec<(String, String)> {
        self.mem().did_done.keys().cloned().collect()
    }

    fn done(&self, key: &(String, String)) -> Option<Value> {
        self.mem().did_done.get(key).cloned()
    }
}

/// İstek bağlamı.
pub struct DirCtx<'a> {
    /// `CLAUDEOPS_DIR`
    pub dir: &'a Path,
    /// istek kimliği (`?s=` / `-s`)
    pub sid: &'a str,
    /// `time.time()` (tek saat)
    pub now: f64,
    /// kimliğin kapı girdisi (`cfg`, `world`, host kayıtları/tazelik, blueprint'ler); tick anlık görüntüsü gibi istek başı kurulur
    pub gate: &'a GateOwned,
    /// uzak TODO kapıları (`_todo_record_directive`)
    pub env: &'a DocEnv<'a>,
    /// `_cwd_resolver()`
    pub cwd_of: &'a dyn Fn(&str) -> String,
}

impl DirCtx<'_> {
    fn cfg(&self) -> &Config {
        &self.gate.cfg
    }

    fn store(&self) -> StoreWriter {
        StoreWriter::new(self.dir, self.sid)
    }

    fn log(&self, event: &str, fields: Vec<(&str, Value)>) {
        let f: Vec<(&str, Json)> = fields.iter().map(|(k, v)| (*k, jv(v))).collect();
        self.store().log(event, f, self.now);
    }

    fn projects(&self) -> Result<IndexMap<String, Project>, String> {
        self.store().reader().projects(self.sid)
    }

    fn questions(&self) -> Vec<Question> {
        self.store()
            .reader()
            .questions(self.sid)
            .unwrap_or_default()
    }

    /// py `_project_for_session(name, projects, _world(sid))`.
    fn project_for(&self, projects: &IndexMap<String, Project>, name: &str) -> Option<Project> {
        self.gate.with_env(projects, self.now, |env| {
            crate::gate::project_for_session(env, name).cloned()
        })
    }
}

/// Dış dünya kapıları. Gerçek bağ (copsd): oturum taraması/tmux/`kill.py` yolu/uzak vekil; testte sahte.
pub trait DirPorts {
    /// `_act("status_payload") or {}`.
    fn status_payload(&mut self) -> Value;
    /// `_live_sessions(name, sid)` (`Err` = fırlatılan istisna).
    fn live_sessions(&mut self, name: &str) -> Result<Vec<LocalSess>, String>;
    /// `subagent_active_for(...) and not _shell_only_stale(...)` (`Err` = istisna).
    fn subagent_active(&mut self, s: &LocalSess) -> Result<bool, String>;
    /// `long_bg_shells(live)`: `[(oturum, komut, yaş sn)]`.
    fn long_bg_shells(&mut self, live: &[LocalSess]) -> Vec<(String, String, f64)>;
    /// `_running(name) is not None`.
    fn running_exists(&mut self, name: &str) -> bool;
    /// `inst_mod.get_instance(name)` var mı.
    fn instance_exists(&mut self, name: &str) -> bool;
    /// `name in (_act("fleet_status") or {})`.
    fn fleet_has(&mut self, name: &str) -> bool;
    /// `_name_host(name)` ("" = yerel).
    fn name_host(&mut self, name: &str) -> String;
    /// `quota_blocks_target(name, cfg)`.
    fn quota_blocks(&mut self, name: &str) -> bool;
    /// `http_ask(data, sid)`.
    fn ask(&mut self, data: &Value) -> Result<Value, String>;
    /// `_give_directive(project, text, model=, effort=, start_if_stopped=, reason=, session_name=, cfg=, actor=, verify=)`.
    /// `project` kayıtsız (ad hoc) olabilir (`sw.Project(name=name)`). `Err` = fırlatılan istisnanın `f"{type(e).__name__}: {e}"` metni
    /// (kuyruklu yolda `error` alanına aynen girer).
    fn give_directive(
        &mut self,
        project: &Project,
        req: &DirectiveReq,
        model: &str,
        effort: &str,
    ) -> Result<Value, String>;
    /// `ctx.recent.insert(0, entry)` (`_remember_dry`): bellekteki son eylemler listesi.
    fn recent_dry(&mut self, entry: Value);
    /// `_notify(steward_config(sid), text)`.
    fn notify(&mut self, text: &str) -> bool;
    /// `uuid.uuid4().hex[:12]` için `n` bayt hex (`hex(6)` = 12 hane).
    fn hex(&mut self, n: usize) -> String;
    /// `threading.Thread(target=run, daemon=True).start()`: çağıran sonra [`run_queued`]ı koşturur (kilidi tutmadan).
    fn start_queued(&mut self, did: &str, data: &Value);
    /// `RemoteIo` (uzak TODO satırı için).
    fn remote_io(&mut self) -> &mut dyn RemoteIo;
    /// `_DIALOG_STUCK.get(name)` -> (`kind`, `head`).
    fn dialog_stuck(&mut self, name: &str) -> Option<(String, String)>;
    /// `_dialog_still_open(name)` (pane'i yeniden okur; kapandıysa kaydı siler).
    fn dialog_still_open(&mut self, name: &str) -> bool;
    /// `open_dialog_reason(...)` yerel oturum için ("" = diyalog yok).
    fn dialog_reason(&mut self, s: &LocalSess) -> String;
    /// Uzak oturum kutuda mı bekliyor (`_remote_session` + `_probe_facts` + `_remote_waiting`): `Some(gerçek ad)` = bekliyor.
    fn remote_question_open(&mut self, host: &str, name: &str, actor: &str) -> Option<String>;
    /// Uzak oturumun beklediği kutu (`_remote_session(kind="stop")` + `_probe_facts` + `_remote_waiting`): `Some((gerçek ad, kutu))`.
    fn remote_waiting(&mut self, host: &str, name: &str, actor: &str) -> Option<(String, String)>;
    /// `_session_waiting(s)` ("" = beklemiyor).
    fn session_waiting(&mut self, s: &LocalSess) -> String;
    /// `_act("stop", name, lang=)`.
    fn act_stop(&mut self, name: &str) -> Value;
    /// `_act("handover", real, lang=[, extra=])` (`extra` boşsa anahtarsız çağrı).
    fn act_handover(&mut self, name: &str, extra: &str) -> Value;
    /// `_remote_stop(name, host, world, sid, actor)`.
    fn remote_stop(&mut self, name: &str, host: &str, actor: &str) -> Value;
    /// `_remote_stop_and_wait(name, host, world, sid, actor)`: `Some` = başarısızlık.
    fn remote_stop_and_wait(&mut self, name: &str, host: &str, actor: &str) -> Option<Value>;
    /// `_remote_handover(name, host, sid=, actor=)`.
    fn remote_handover(&mut self, name: &str, host: &str, actor: &str) -> Value;
}

// ── yardımcılar ──────────────────────────────────────────────────────────────────────────────────────────────────────

/// py `_directive_trace(text, delivered)`: `text_sha1` (metin boş değilse) + `delivered`.
pub fn directive_trace(text: &str, delivered: bool) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    if !text.is_empty() {
        out.push(("text_sha1", json!(&pyc::sha1_hex(text.as_bytes())[..16])));
    }
    out.push(("delivered", json!(delivered)));
    out
}

/// py `_waiting_error(name, waiting, **extra)`.
pub fn waiting_error(name: &str, waiting: &str, host: &str) -> Value {
    let mut v = json!({"ok": false, "code": "waiting_for", "name": name, "waiting_for": waiting,
        "error": format!("waiting_for: {name} is waiting on a dialog ({waiting}); not closed or restarted. \
The owner has to answer it in the session's terminal.")});
    if !host.is_empty() {
        v["host"] = json!(host);
    }
    v
}

fn data_map(data: &Value) -> Map<String, Value> {
    data.as_object().cloned().unwrap_or_default()
}

/// py `dict(data, k=v, ...)`: var olan anahtar yerinde, yeni anahtar sona.
fn with(data: &Value, extra: &[(&str, Value)]) -> Value {
    let mut m = data_map(data);
    for (k, v) in extra {
        m.insert((*k).to_string(), v.clone());
    }
    Value::Object(m)
}

// ── kapı: `_target` + `_brain_dry` ─────────────────────────────────────────────────────────────────────────────────────

/// py `_remember_dry(Action(kind, name, "brain: ..."), host=)` + `_brain_dry`: yalnız `actor: brain` ve observe kipinde
/// ya da PANIC açıkken.
fn brain_dry(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    kind: &str,
    data: &Value,
    name: &str,
    host: &str,
) -> Option<Value> {
    if data.get("actor").and_then(Value::as_str) != Some("brain") {
        return None;
    }
    let panic = c.store().reader().panic_active();
    if !panic && c.cfg().mode != "observe" {
        return None;
    }
    let mode = if panic {
        "PANIC (emergency stop)"
    } else {
        "observe mode"
    };
    let reason = format!("brain: {}", pyc::head(&s_or(data, "reason"), 200));
    let detail = pyc::head(&s_or(data, "text"), 200).to_string();
    let mut entry = json!({"ts": c.now, "kind": kind, "name": name, "reason": reason, "ok": true, "dry": true,
        "detail": detail});
    let mut fields: Vec<(&str, Value)> = vec![
        ("name", json!(name)),
        ("reason", json!(reason)),
        ("detail", json!(detail)),
    ];
    if !host.is_empty() {
        entry["host"] = json!(host);
        fields.push(("host", json!(host)));
    }
    p.recent_dry(entry);
    c.log(&format!("would:{kind}"), fields);
    let mut out = json!({"ok": true, "dry": true,
        "note": format!("{mode}: recorded as would:{kind}, not applied")});
    if !host.is_empty() {
        out["host"] = json!(host);
    }
    Some(out)
}

/// py `_gate(name, data, kind, sid)`: `None` = izinli (hedef kapısı geçti, kuru kayıt da yok).
pub fn gate(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    name: &str,
    data: &Value,
    kind: &str,
) -> Result<Option<Value>, String> {
    let actor = s_or(data, "actor");
    let projects = c.projects()?;
    let host_arg: Option<String> = match data.get("host") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::String(s)) => Some(s.clone()),
        // py `host == ""` yalnız "" için doğru; öteki değerler `normalize_host`a girer (sahte yerel: 0, false...)
        Some(v) if pyc::truthy(v) => Some(pyc::str_of(v)),
        Some(_) => Some("local".to_string()),
    };
    let denied = c.gate.with_env(&projects, c.now, |env| {
        crate::gate::target_live(
            env,
            name,
            &actor,
            kind,
            host_arg.as_deref(),
            None,
            &mut |n| p.running_exists(n),
        )
    });
    if let Some(d) = denied {
        if let Some((ev, f)) = &d.event {
            let f: Vec<(&str, Json)> = f.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
            c.store().log(ev, f, c.now);
        }
        let code = d.result.get("code").and_then(Value::as_str).unwrap_or("");
        if DRYABLE_REMOTE.contains(&code) && actor == "brain" {
            let host = s_or(&d.result, "host");
            if let Some(dry) = brain_dry(c, p, kind, data, name, &host) {
                return Ok(Some(dry));
            }
        }
        return Ok(Some(d.result));
    }
    let host = if actor == "brain" {
        let h = identity::normalize_host(data.get("host").unwrap_or(&Value::Null));
        if h.is_empty() {
            p.name_host(name)
        } else {
            h
        }
    } else {
        String::new()
    };
    Ok(brain_dry(c, p, kind, data, name, &host))
}

// ── teslim kaydı ─────────────────────────────────────────────────────────────────────────────────────────────────────────

fn deliveries_path(dir: &Path, file: &str) -> PathBuf {
    StoreWriter::new(dir, "default")
        .reader()
        .root("default")
        .join(file)
}

/// py `_deliveries_load`: ilk erişimde son kaydı belleğe al; `queued` kalan kayıt `failed` + `restart_lost`.
fn deliveries_load(dir: &Path, now: f64, file: &str, st: &mut DirMem) {
    if st.deliveries_loaded {
        return;
    }
    st.deliveries_loaded = true;
    let docs = StateDocs::new(StateDir::at(dir));
    let path = deliveries_path(dir, file);
    let Some(Some(j)) = cops_ep_steward::store::load(&docs, &path) else {
        return;
    };
    let Ok(Value::Object(saved)) = crate::convert::to_value(&j) else {
        return;
    };
    for (did, d) in saved {
        let Value::Object(mut d) = d else { continue };
        if st.deliveries.contains_key(&did) {
            continue;
        }
        if d.get("status").and_then(Value::as_str) == Some("queued") {
            d.insert("status".into(), json!("failed"));
            d.insert("reason".into(), json!("restart_lost"));
            d.insert("done_at".into(), json!(now));
        }
        st.deliveries.insert(did, Value::Object(d));
    }
}

fn deliveries_save(dir: &Path, file: &str, st: &DirMem) {
    let v = Value::Object(
        st.deliveries
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    let _ = StoreWriter::new(dir, "default").save_root_json(file, &v);
}

/// py `_delivery_set(did, **kw)`: kaydı oluştur/güncelle (en çok [`DELIVERY_KEEP`]), yaz, kopyasını dön.
pub fn delivery_set(c: &DirCtx<'_>, st: &mut DirState, did: &str, kw: &[(&str, Value)]) -> Value {
    delivery_put(c.dir, c.now, st, did, kw)
}

/// [`delivery_set`], istek bağlamı kurulamadığında da (arka plan işi başlayamadı).
pub fn delivery_put(dir: &Path, now: f64, st: &DirState, did: &str, kw: &[(&str, Value)]) -> Value {
    let mut m = st.mem();
    deliveries_load(dir, now, st.file, &mut m);
    let entry = m
        .deliveries
        .entry(did.to_string())
        .or_insert_with(|| json!({"id": did, "status": "queued", "at": now}));
    if let Value::Object(e) = entry {
        for (k, v) in kw {
            e.insert((*k).to_string(), v.clone());
        }
    }
    let out = entry.clone();
    while m.deliveries.len() > DELIVERY_KEEP {
        m.deliveries.shift_remove_index(0);
    }
    deliveries_save(dir, st.file, &m);
    out
}

/// py `_todo_directive_state(name, did, "default")`: `open` | `closed` | `missing`.
pub fn todo_directive_state(
    dir: &Path,
    cwd_of: &dyn Fn(&str) -> String,
    name: &str,
    did: &str,
) -> &'static str {
    let projects = StoreWriter::new(dir, "default")
        .reader()
        .projects("default")
        .ok();
    let pname = projects
        .as_ref()
        .and_then(|p| p.get(name))
        .map_or(name, |p| p.name.as_str());
    let cwd = cwd_of(pname);
    let Some(real) = (!cwd.is_empty())
        .then(|| crate::todofs::doc_path(&cwd, "TODO.md"))
        .flatten()
    else {
        return "missing";
    };
    let Ok(bytes) = std::fs::read(&real) else {
        return "missing";
    };
    let text = pyc::universal_newlines(&String::from_utf8_lossy(&bytes));
    let needle = format!("direktif {did})");
    for ln in text.split_inclusive('\n') {
        if ln.contains(&needle) {
            return if ln.starts_with("- [ ]") {
                "open"
            } else {
                "closed"
            };
        }
    }
    "missing"
}

/// py `http_directive_status(qs)`: `did` boş = son 20 kayıt.
pub fn http_directive_status(c: &DirCtx<'_>, st: &mut DirState, did: &str) -> Value {
    directive_status(c.dir, c.now, c.cwd_of, st, did)
        .unwrap_or_else(|| json!({"ok": false, "error": "unknown delivery id"}))
}

/// [`http_directive_status`], istek bağlamı olmadan; `None` = bu kimlikle kayıt yok.
pub fn directive_status(
    dir: &Path,
    now: f64,
    cwd_of: &dyn Fn(&str) -> String,
    st: &DirState,
    did: &str,
) -> Option<Value> {
    let rows: Vec<Value> = {
        let mut m = st.mem();
        deliveries_load(dir, now, st.file, &mut m);
        if did.is_empty() {
            let skip = m.deliveries.len().saturating_sub(20);
            m.deliveries.values().skip(skip).cloned().collect()
        } else {
            vec![m.deliveries.get(did)?.clone()]
        }
    };
    let state_of = |v: &Value, id: &str| {
        let name = v.get("name").map(pyc::str_of).unwrap_or_default();
        json!(todo_directive_state(dir, cwd_of, &name, id))
    };
    if did.is_empty() {
        let rows: Vec<Value> = rows
            .iter()
            .map(|v| {
                let id = v.get("id").map(pyc::str_of).unwrap_or_default();
                with(v, &[("todo_state", state_of(v, &id))])
            })
            .collect();
        return Some(json!({"ok": true, "deliveries": rows}));
    }
    let d = rows.first()?;
    let mut m = Map::new();
    m.insert("ok".into(), json!(true));
    for (k, v) in data_map(d) {
        m.insert(k, v);
    }
    m.insert("todo_state".into(), state_of(d, did));
    Some(Value::Object(m))
}

// ── `iş yok` yeniden açılışı ─────────────────────────────────────────────────────────────────────────────────────────────

/// py `_no_work_directive_reopen(p, sid)`: paused + `no_work_paused` kayıtlı projeye direktif = `planned` + sonraki başlatma `--new`.
pub fn no_work_directive_reopen(c: &DirCtx<'_>, p: &Project) -> bool {
    let store = c.store();
    let go = (|| -> Result<bool, String> {
        if p.phase != "paused" {
            return Ok(false);
        }
        let st = store.reader().state(c.sid)?;
        let listed = st
            .get("no_work_paused")
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(&p.name));
        if !listed {
            return Ok(false);
        }
        store.reopen_state(&p.name, c.now)?;
        c.log(
            "no_work_reopen",
            vec![
                ("name", json!(p.name)),
                ("project", json!(p.name)),
                ("trigger", json!("directive")),
            ],
        );
        Ok(true)
    })();
    go.unwrap_or(false)
}

// ── beyin direktifi kapıları ─────────────────────────────────────────────────────────────────────────────────────────────

/// py `_brain_directive_defer(name, sid, text)`: oturum meşgul ya da az önce direktif/cevap gittiyse `session_busy`.
pub fn brain_directive_defer(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    name: &str,
    text: &str,
) -> Result<Option<Value>, String> {
    let projects = c.projects()?;
    let proj = c.project_for(&projects, name);
    let payload = p.status_payload();
    let state = c.store().reader().state(c.sid)?;
    let lda = state
        .get("last_directive_at")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut busy: Option<bool> = None;
    let mut last = 0.0_f64;
    if let Some(rows) = payload.get("sessions").and_then(Value::as_array) {
        for r in rows {
            let rn = s_or(r, "name");
            if !r.get("running").is_some_and(pyc::truthy)
                || !identity::normalize_host(r.get("host").unwrap_or(&Value::Null)).is_empty()
            {
                continue;
            }
            let mut mine = rn == name;
            if !mine {
                if let Some(pr) = &proj {
                    mine = c
                        .project_for(&projects, &rn)
                        .is_some_and(|q| q.name == pr.name);
                }
            }
            if !mine {
                continue;
            }
            if r.get("busy") == Some(&Value::Bool(true)) {
                busy = Some(true);
            }
            last = last.max(f_of(lda.get(&rn)));
        }
    }
    last = last.max(f_of(lda.get(name)));
    let live = p.live_sessions(name).unwrap_or_default();
    let mut sub = false;
    for x in &live {
        match p.subagent_active(x) {
            Ok(true) => {
                sub = true;
                break;
            }
            Ok(false) => {}
            Err(_) => {
                sub = false;
                break;
            }
        }
    }
    let why: &str = if sub {
        "subagent_active"
    } else {
        gates::directive_defer_reason(busy, last, c.now, DIRECTIVE_MIN_GAP_SECONDS)
    };
    if why.is_empty() {
        return Ok(None);
    }
    let long_shells = p.long_bg_shells(&live);
    for (sn, cmd, age) in &long_shells {
        c.log(
            "bg_shell_long",
            vec![
                ("name", json!(sn)),
                ("cmd", json!(cmd)),
                ("age_min", json!(pyc::floor_div(*age, 60.0) as i64)),
            ],
        );
    }
    // `LockTimeout` yutulur (Python): kilit alınamazsa işaret yazılmaz
    let _ = c.store().edit_state(|st| {
        st.insert("tour_deferred".into(), json!(true));
    });
    let mut f: Vec<(&str, Value)> = vec![("name", json!(name)), ("reason", json!(why))];
    f.extend(directive_trace(text, false));
    c.log("directive_deferred", f);
    let extra: String = long_shells
        .iter()
        .take(3)
        .map(|(sn, cmd, age)| {
            format!(
                "; long background shell in {sn}: {} ({} min)",
                pyc::repr_str(cmd),
                pyc::floor_div(*age, 60.0) as i64
            )
        })
        .collect();
    Ok(Some(json!({"ok": false, "code": "session_busy",
        "error": format!("session_busy ({why}): directive not sent; retried on the next tour{extra}")})))
}

/// py `_upper_model_gate(name, model, effort, sid, actor, project_name)`: generic kimlikte beynin üst kademe isteği.
pub fn upper_model_gate(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    name: &str,
    model: &str,
    effort: &str,
    actor: &str,
    project_name: &str,
) -> Result<Option<Value>, String> {
    if actor != "brain" || !generic::is_upper_tier(model, effort) {
        return Ok(None);
    }
    let cfg = c.cfg();
    if !generic::is_generic(cfg) {
        return Ok(None);
    }
    let pname = if project_name.is_empty() {
        let projects = c.projects()?;
        c.project_for(&projects, name)
            .map_or_else(|| name.to_string(), |pr| pr.name)
    } else {
        project_name.to_string()
    };
    if generic::upper_tier_approved(&c.questions(), &pname, model, effort) {
        return Ok(None);
    }
    let options: Vec<&str> = if cfg.lang != "en" {
        vec!["onayla", "reddet"]
    } else {
        vec!["approve", "reject"]
    };
    let asked = p.ask(&json!({"project": "",
        "text": generic::upper_tier_question_text(&pname, model, effort, &cfg.lang),
        "options": options, "source": UPPER_MODEL_SOURCE}))?;
    let qid = s_or(&asked, "id");
    let mut rejected = false;
    if !qid.is_empty() {
        rejected = c
            .questions()
            .iter()
            .find(|q| q.id == qid)
            .is_some_and(|q| q.status == "answered");
    }
    c.log(
        "upper_model_denied",
        vec![
            ("name", json!(name)),
            ("project", json!(pname)),
            ("model", json!(model)),
            ("effort", json!(effort)),
            ("question", json!(qid)),
            ("rejected", json!(rejected)),
        ],
    );
    let why = if rejected {
        "the owner rejected this model/effort for the main session"
    } else {
        "owner approval required; an approval question is open"
    };
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    Ok(Some(
        json!({"ok": false, "code": "upper_model_needs_approval", "question": qid,
        "error": format!("upper_model_needs_approval: {}/{} for {}: {why}. Continue on {GENERIC_MODEL} + {GENERIC_EFFORT} \
(send without model/effort).", dash(model), dash(effort), pyc::repr_str(&pname))}),
    ))
}

/// py `_brain_directive_blocks(name, data, sid, projects)`: yalnız `actor: brain`. `None` = izinli.
pub fn brain_directive_blocks(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    name: &str,
    data: &Value,
) -> Result<Option<Value>, String> {
    if data.get("actor").map(pyc::str_of).unwrap_or_default() != "brain" {
        return Ok(None);
    }
    let reader_panic = c.store().reader().panic_active();
    if c.cfg().drain || p.quota_blocks(name) || reader_panic {
        return Ok(Some(
            json!({"ok": false, "error": "draining: the steward takes no new work (human turned 'drain' on)",
            "code": "draining"}),
        ));
    }
    let projects = c.projects()?;
    let proj = c.project_for(&projects, name);
    let pname = proj
        .as_ref()
        .map_or_else(|| name.to_string(), |pr| pr.name.clone());
    let own: Option<&Project> = match &proj {
        Some(pr) => projects.get(&pr.name),
        None => {
            let key = identity::project_key(name, projects.keys().map(String::as_str));
            (!key.is_empty()).then(|| projects.get(key)).flatten()
        }
    };
    if let Some(o) = own.filter(|o| o.only_task) {
        c.log(
            "directive_denied",
            vec![
                ("name", json!(name)),
                ("project", json!(o.name)),
                ("reason", json!("only_task")),
            ],
        );
        return Ok(Some(json!({"ok": false, "code": "only_task",
            "error": format!("only_task: project {} runs only its periodic task; the brain cannot send it directives \
(the owner can; owner answers are delivered by the engine)", o.name)})));
    }
    if p.name_host(name).is_empty() {
        if let Some(why) = brain_directive_defer(c, p, name, &s_or(data, "text"))? {
            return Ok(Some(why));
        }
    }
    let denied = c
        .store()
        .reader()
        .state(c.sid)?
        .get("brain_denied")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if !denied.is_empty() {
        let keys: BTreeSet<String> = [name.to_string(), pname.clone()].into_iter().collect();
        let qs = c.questions();
        if let Some(q) = gates::owner_pending_block(&keys, &qs, &denied) {
            c.log(
                "directive_denied",
                vec![
                    ("name", json!(name)),
                    ("project", json!(pname)),
                    ("question", json!(q.id)),
                    ("reason", json!("owner_pending")),
                ],
            );
            return Ok(Some(json!({"ok": false, "code": "owner_pending",
                "error": format!("owner_pending: question {} for {pname} was rejected for you (owner_only) and is still open; \
do not route it via directive, the owner answers it", q.id)})));
        }
    }
    Ok(None)
}

/// py `_extension_park_note(name, text, p, sid)`: kapalı oturum / paused-done projede notu TODO.md'ye yazar.
pub fn extension_park_note(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    name: &str,
    text: &str,
    proj: Option<&Project>,
) -> Result<Option<Value>, String> {
    let halted = proj.is_some_and(|x| x.phase == "paused" || x.phase == "done");
    if !halted && !p.live_sessions(name)?.is_empty() {
        return Ok(None);
    }
    let closed = |msg: String| json!({"ok": false, "code": "closed", "error": msg});
    let Some(proj) = proj.filter(|x| x.host.is_empty()) else {
        return Ok(Some(closed(format!(
            "{name}: oturum kapalı ve yerel proje klasörü yok; direktif açılmadı"
        ))));
    };
    let cwd = (c.cwd_of)(&proj.name);
    let real = (!cwd.is_empty())
        .then(|| crate::todofs::doc_path(&cwd, "TODO.md"))
        .flatten();
    let Some(real) = real else {
        return Ok(Some(closed(format!(
            "{name}: oturum kapalı ve TODO.md bulunamadı; direktif açılmadı"
        ))));
    };
    let line = format!(
        "- [ ] (uzantı direktifi, oturum kapalıydı) {}",
        pyc::collapse_ws(text)
    );
    let write = || -> std::io::Result<()> {
        let body = pyc::universal_newlines(&String::from_utf8_lossy(&std::fs::read(&real)?));
        if !body.contains(&line) {
            use std::io::Write;
            let pre = if body.ends_with('\n') || body.is_empty() {
                ""
            } else {
                "\n"
            };
            let mut f = std::fs::OpenOptions::new().append(true).open(&real)?;
            f.write_all(format!("{pre}{line}\n").as_bytes())?;
        }
        Ok(())
    };
    if let Err(e) = write() {
        return Ok(Some(closed(format!("TODO.md yazılamadı: {e}"))));
    }
    c.log(
        "directive_parked",
        vec![
            ("name", json!(name)),
            ("project", json!(proj.name)),
            ("phase", json!(proj.phase)),
            ("actor", json!("extension")),
        ],
    );
    let skipped = if halted {
        format!("phase {}", proj.phase)
    } else {
        "session closed".to_string()
    };
    Ok(Some(
        json!({"ok": true, "name": name, "parked": "todo", "skipped": skipped}),
    ))
}

/// py `_register_brain_outcome(res, name, sid)`: beynin başarılı direktifi doğrulama kuyruğuna (`via: brain`).
fn register_brain_outcome(c: &DirCtx<'_>, res: &Value, name: &str) -> Result<(), String> {
    let ok = res.get("ok").is_some_and(pyc::truthy);
    if !res.is_object()
        || !ok
        || res.get("skipped").is_some_and(pyc::truthy)
        || res.get("dry").is_some_and(pyc::truthy)
    {
        return Ok(());
    }
    let rname = res
        .get("name")
        .filter(|v| pyc::truthy(v))
        .map_or_else(|| name.to_string(), pyc::str_of);
    let mut rec = Map::new();
    rec.insert("kind".into(), json!("directive"));
    rec.insert("name".into(), json!(rname));
    rec.insert("at".into(), json!(c.now));
    rec.insert("sigs".into(), json!({}));
    rec.insert("via".into(), json!("brain"));
    // py `_register_outcomes` istisnayı `diag_log`la yutar
    let _ = c.store().register_outcomes(&[rec]);
    Ok(())
}

// ── `http_directive` ─────────────────────────────────────────────────────────────────────────────────────────────────────

fn is_did(s: &str) -> bool {
    s.len() == 12
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn draining() -> Value {
    json!({"ok": false, "error": "draining: the steward takes no new work (human turned 'drain' on)",
        "code": "draining"})
}

/// py `http_directive(data, sid)`. Çağıran kimliğin bellek kilidini (`_ctx(sid).lock`) tutar.
pub fn http_directive(
    c: &DirCtx<'_>,
    st: &mut DirState,
    p: &mut dyn DirPorts,
    data: &Value,
) -> Result<Value, String> {
    directive_with(c, st, p, data, false)
}

/// `checked` (istek gövdesinden OKUNMAZ): [`http_restart`] beyin denetimlerini yaptı ve oturumu durdurdu; burada yeniden
/// reddedilirse oturum kapalı kalırdı.
fn directive_with(
    c: &DirCtx<'_>,
    st: &mut DirState,
    p: &mut dyn DirPorts,
    data: &Value,
    checked: bool,
) -> Result<Value, String> {
    let name = s_strip(data, "name");
    let text = s_strip(data, "text");
    if !identity::valid_name(&name) {
        return Ok(json!({"ok": false, "error": "invalid name"}));
    }
    let actor = s_or(data, "actor");
    if !checked
        && (actor == "brain" || actor == "extension")
        && (c.cfg().drain || p.quota_blocks(&name) || c.store().reader().panic_active())
    {
        return Ok(draining());
    }
    if let Some(g) = gate(c, p, &name, data, "directive")? {
        return Ok(g);
    }
    let model = s_or(data, "model");
    let effort = s_or(data, "effort");
    if let Some(u) = upper_model_gate(c, p, &name, &model, &effort, &actor, "")? {
        return Ok(u);
    }
    if !checked {
        if let Some(b) = brain_directive_blocks(c, p, &name, data)? {
            return Ok(b);
        }
    }
    if actor.is_empty()
        && data.get("queue") == Some(&Value::Bool(true))
        && data.get("start_if_stopped").is_none_or(pyc::truthy)
        && p.name_host(&name).is_empty()
        && p.live_sessions(&name)?.is_empty()
    {
        return queue_directive(c, st, p, data);
    }
    let cdid = s_or(data, "_did");
    if !cdid.is_empty() && !is_did(&cdid) {
        return Ok(json!({"ok": false, "error": "bad _did (12 hex)"}));
    }
    let key = (c.sid.to_string(), cdid.clone());
    if !cdid.is_empty() {
        if let Some(prev) = st.done(&key) {
            return Ok(with(&prev, &[("duplicate", json!(true))]));
        }
    }
    let projects = c.projects()?;
    let mut proj = c.project_for(&projects, &name);
    if actor == "extension" {
        if let Some(parked) = extension_park_note(c, p, &name, &text, proj.as_ref())? {
            return Ok(parked);
        }
    }
    let mut proj = match proj.take() {
        Some(x) => x,
        None => {
            if !p.running_exists(&name) && !p.instance_exists(&name) && !p.fleet_has(&name) {
                return Ok(json!({"ok": false, "error": "unknown session/project"}));
            }
            Project {
                name: name.clone(),
                ..Project::default()
            }
        }
    };
    let did = if cdid.is_empty() {
        p.hex(6)
    } else {
        cdid.clone()
    };
    let todo_res = {
        let date = pyc::localtime(c.now).format("%Y-%m-%d").to_string();
        let cwd = (c.cwd_of)(&proj.name);
        let reason = s_or(data, "reason");
        let req = TodoReq {
            project: Some(&proj),
            text: &text,
            did: &did,
            actor: &actor,
            reason: &reason,
            date: &date,
            cwd: &cwd,
        };
        todo_record_directive(c.env, p.remote_io(), &req)
    };
    let keep_phase = closing::directive_keeps_phase(&text, data.as_object());
    if keep_phase && (proj.phase == "done" || proj.phase == "paused") {
        c.log(
            "phase_keep",
            vec![
                ("name", json!(proj.name)),
                ("project", json!(proj.name)),
                ("phase", json!(proj.phase)),
                ("trigger", json!("directive")),
            ],
        );
    }
    if !keep_phase {
        no_work_directive_reopen(c, &proj);
    }
    if !keep_phase
        && (proj.phase == "done" || proj.phase == "paused")
        && actor != "brain"
        && actor != "extension"
        && identity::valid_name(&proj.name)
        && projects.contains_key(&proj.name)
    {
        // insan/okuma/CLI direktifi done/paused projeye yeni iş demektir: phase=planned
        c.store().set_phase(&proj.name, "planned", c.now)?;
        c.log(
            "phase_reopen",
            vec![
                ("name", json!(proj.name)),
                ("project", json!(proj.name)),
                ("was", json!(proj.phase)),
                ("trigger", json!("directive")),
            ],
        );
        if let Some(fresh) = c.projects()?.get(&proj.name) {
            proj = fresh.clone();
        }
    }
    let host = p.name_host(&name);
    let req = DirectiveReq {
        project: proj.name.clone(),
        text: text.clone(),
        answer: None,
        more: vec![],
        start_if_stopped: data.get("start_if_stopped").is_none_or(pyc::truthy),
        reason: if truthy_key(data, "reason") {
            s_or(data, "reason")
        } else {
            "brain".to_string()
        },
        session_name: name.clone(),
        host,
        actor: actor.clone(),
        verify: truthy_key(data, "_bg"),
    };
    let mut res = p.give_directive(&proj, &req, &model, &effort)?;
    if res.is_object() && todo_res != SKIPPED_SYSTEM {
        res = with(
            &res,
            &[("directive_id", json!(did)), ("todo", json!(todo_res))],
        );
    }
    if !cdid.is_empty() && res.is_object() && res.get("ok").is_some_and(pyc::truthy) {
        let mut m = st.mem();
        m.did_done.insert(key, res.clone());
        while m.did_done.len() > DID_DONE_MAX {
            m.did_done.shift_remove_index(0);
        }
    }
    if actor == "brain" {
        register_brain_outcome(c, &res, &name)?;
    }
    Ok(res)
}

/// py `_queue_directive(data, sid)`: HEMEN `queued` + arka planda teslim ([`run_queued`], zaman aşımı yok).
pub fn queue_directive(
    c: &DirCtx<'_>,
    st: &mut DirState,
    p: &mut dyn DirPorts,
    data: &Value,
) -> Result<Value, String> {
    let cdid = s_or(data, "_did");
    if !cdid.is_empty() && !is_did(&cdid) {
        return Ok(json!({"ok": false, "error": "bad _did (12 hex)"}));
    }
    if !cdid.is_empty() {
        if let Some(prev) = st.done(&(c.sid.to_string(), cdid.clone())) {
            return Ok(with(&prev, &[("duplicate", json!(true))]));
        }
    }
    let did = if cdid.is_empty() { p.hex(6) } else { cdid };
    let name = s_or(data, "name");
    delivery_set(
        c,
        st,
        &did,
        &[
            ("name", json!(name)),
            ("status", json!("queued")),
            ("reason", json!("")),
            ("attempts", json!(0)),
        ],
    );
    p.start_queued(&did, data);
    Ok(json!({"ok": true, "status": "queued", "id": did, "name": name}))
}

/// py `_queue_directive.run`: arka plan gövdesi (en çok 2 deneme; kalıcı redde durur); sonuç `directive/status?id=`.
/// Çağıran bunu kendi iş parçacığında, kimlik kilidini TUTMADAN koşturur (içeride [`http_directive`] kilidi kendisi alır).
pub fn run_queued(
    c: &DirCtx<'_>,
    st: &mut DirState,
    p: &mut dyn DirPorts,
    did: &str,
    data: &Value,
) {
    let name = s_or(data, "name");
    let mut res = json!({});
    for attempt in [1_i64, 2] {
        delivery_set(c, st, did, &[("attempts", json!(attempt))]);
        let d2 = with(
            data,
            &[
                ("queue", json!(false)),
                ("_bg", json!(true)),
                ("_did", json!(did)),
            ],
        );
        res = match http_directive(c, st, p, &d2) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": e}),
        };
        let code = res.get("code").and_then(Value::as_str).unwrap_or("");
        if res.get("ok").is_some_and(pyc::truthy)
            || matches!(
                code,
                "draining" | "start_backoff" | "manual_session_running" | "owner_pending"
            )
        {
            break;
        }
    }
    if res.get("ok").is_some_and(pyc::truthy) {
        delivery_set(
            c,
            st,
            did,
            &[
                ("status", json!("delivered")),
                ("done_at", json!(c.now)),
                ("skipped", json!(s_or(&res, "skipped"))),
                ("todo", json!(s_or(&res, "todo"))),
            ],
        );
    } else {
        let reason = if truthy_key(&res, "code") {
            s_or(&res, "code")
        } else if truthy_key(&res, "error") {
            s_or(&res, "error")
        } else {
            "unknown".to_string()
        };
        let err: String = s_or(&res, "error").chars().take(300).collect();
        delivery_set(
            c,
            st,
            did,
            &[
                ("status", json!("failed")),
                ("reason", json!(reason)),
                ("error", json!(err)),
                ("done_at", json!(c.now)),
            ],
        );
        c.log(
            "directive_failed",
            vec![("name", json!(name)), ("reason", json!(reason))],
        );
        let _ = p.notify(&format!(
            "[{}/{name}] direktif teslim EDİLEMEDİ: {reason}",
            c.sid
        ));
    }
}

// ── `http_restart` ───────────────────────────────────────────────────────────────────────────────────────────────────────

/// py `_restart_dialog_refusal(name, host, data, sid)`: durdurma açık diyaloğu (soru) kaybettirmesin. `None` = engel yok.
fn restart_dialog_refusal(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    name: &str,
    host: &str,
    data: &Value,
) -> Result<Option<Value>, String> {
    let actor = s_or(data, "actor");
    if truthy_key(data, "force") && actor != "brain" {
        return Ok(None);
    }
    let mut blocked: Option<Value> = None;
    if !host.is_empty() {
        if let Some(real) = p.remote_question_open(host, name, &actor) {
            blocked = Some(
                json!({"ok": false, "error": "question_open", "code": "question_open", "name": real,
                "host": host}),
            );
        }
    } else {
        for s in p.live_sessions(name)? {
            let reason = p.dialog_reason(&s);
            if !reason.is_empty() {
                c.log(
                    "send_refused_dialog",
                    vec![("name", json!(s.name)), ("reason", json!(reason))],
                );
                blocked = Some(
                    json!({"ok": false, "error": "question_open", "code": "question_open", "name": s.name}),
                );
                break;
            }
        }
    }
    let Some(b) = blocked else {
        return Ok(None);
    };
    let mut f: Vec<(&str, Value)> = vec![("name", json!(name)), ("kind", json!("question_open"))];
    if !host.is_empty() {
        f.push(("host", json!(host)));
    }
    c.log("restart_refused_dialog", f);
    Ok(Some(with(
        &b,
        &[(
            "detail",
            json!("oturum bir diyalogda cevap bekliyor; durdurulursa soru kaybolur. Sahip cevaplasın ya da insan \
`steward restart --force` ile zorlasın"),
        )],
    )))
}

/// py `http_restart(data, sid)`: durdur + `start_if_stopped` direktifi. Çağıran kimlik kilidini tutar (yeniden girişli).
pub fn http_restart(
    c: &DirCtx<'_>,
    st: &mut DirState,
    p: &mut dyn DirPorts,
    data: &Value,
) -> Result<Value, String> {
    let name = s_strip(data, "name");
    if !identity::valid_name(&name) {
        return Ok(json!({"ok": false, "error": "invalid name"}));
    }
    if let Some(g) = gate(c, p, &name, data, "restart")? {
        return Ok(g);
    }
    let actor = s_or(data, "actor");
    if let Some(u) = upper_model_gate(
        c,
        p,
        &name,
        &s_or(data, "model"),
        &s_or(data, "effort"),
        &actor,
        "",
    )? {
        return Ok(u);
    }
    if let Some(b) = brain_directive_blocks(c, p, &name, data)? {
        return Ok(b);
    }
    let host = p.name_host(&name);
    if host.is_empty()
        && actor == "brain"
        && p.dialog_stuck(&name).is_some()
        && p.dialog_still_open(&name)
    {
        let (kind, head) = p.dialog_stuck(&name).unwrap_or_default();
        c.log(
            "restart_refused_dialog",
            vec![
                ("name", json!(name)),
                ("kind", json!(kind)),
                ("head", json!(pyc::head(&head, 160))),
            ],
        );
        let kind_or = if kind.is_empty() {
            "unknown_dialog".to_string()
        } else {
            kind
        };
        return Ok(
            json!({"ok": false, "error": format!("dialog_blocked:{kind_or}"), "code": "dialog_blocked",
            "detail": "oturum bir diyalogda bekliyor; restart bunu çözmez, sahibe bildirildi (panelden terminali açıp geçin)"}),
        );
    }
    if let Some(asking) = restart_dialog_refusal(c, p, &name, &host, data)? {
        return Ok(asking);
    }
    let reason = s_or(data, "reason");
    let next = with(
        data,
        &[
            ("start_if_stopped", json!(true)),
            ("queue", json!(false)),
            ("reason", json!(format!("restart: {reason}"))),
        ],
    );
    if !host.is_empty() {
        // Uzak restart = durdurma (+ kapanma beklemesi) + yönerge; durdurma doğrulanmadıysa yönerge GİTMEZ
        if let Some(stopped) = p.remote_stop_and_wait(&name, &host, &actor) {
            c.log(
                "restart",
                vec![
                    ("name", json!(name)),
                    ("host", json!(host)),
                    ("ok", json!(false)),
                    ("step", json!("stop")),
                    ("error", json!(s_or(&stopped, "error"))),
                    ("reason", json!(reason)),
                ],
            );
            return Ok(stopped);
        }
        c.log(
            "restart",
            vec![
                ("name", json!(name)),
                ("host", json!(host)),
                ("reason", json!(reason)),
            ],
        );
        return directive_with(c, st, p, &next, true);
    }
    let live = p.live_sessions(&name)?;
    if !live.is_empty() {
        let target = if live.len() == 1 {
            live[0].name.clone()
        } else {
            name.clone()
        };
        let res = p.act_stop(&target);
        if !res.get("ok").is_some_and(pyc::truthy) {
            return Ok(res);
        }
    }
    c.log(
        "restart",
        vec![("name", json!(name)), ("reason", json!(reason))],
    );
    directive_with(c, st, p, &next, true)
}

// ── `http_stop` / `http_handover` ───────────────────────────────────────────────────────────────────────────────────────

/// py `_resolved_local_name(name, sid)`.
fn resolved_local_name(p: &mut dyn DirPorts, name: &str) -> Result<String, String> {
    let live = p.live_sessions(name)?;
    Ok(if live.len() == 1 {
        live[0].name.clone()
    } else {
        name.to_string()
    })
}

/// py `_waiting_refusal(sessions, sid, kind)`.
fn waiting_refusal(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    sessions: &[LocalSess],
    kind: &str,
) -> Option<Value> {
    for s in sessions {
        let waiting = p.session_waiting(s);
        if !waiting.is_empty() {
            c.log(
                "close_refused_waiting",
                vec![
                    ("name", json!(s.name)),
                    ("reason", json!(waiting)),
                    ("kind", json!(kind)),
                ],
            );
            return Some(waiting_error(&s.name, &waiting, ""));
        }
    }
    None
}

/// py `_local_handover(name, sid, lang)`: açık sorular devir mesajına eklenir.
pub fn local_handover(c: &DirCtx<'_>, p: &mut dyn DirPorts, name: &str) -> Result<Value, String> {
    let real = resolved_local_name(p, name)?;
    let extra = (|| -> Result<String, String> {
        let projects = c.projects()?;
        let pr = c.project_for(&projects, &real);
        let qs = c.store().reader().questions(c.sid)?;
        Ok(notify::handover_questions_note(
            &qs,
            &real,
            &c.cfg().lang,
            pr.as_ref().map_or(name, |x| x.name.as_str()),
        ))
    })()
    .unwrap_or_default();
    Ok(p.act_handover(&real, &extra))
}

/// py `_brain_stop_has_work`: işi olan (planned/planning/idea) projeyi beyin kapatamaz.
fn stop_has_work(pr: &Project) -> Value {
    json!({"ok": false, "error": format!("{} faz '{}': işi var, kapatılamaz. Bitti ise önce \
steward_set_project phase=done|paused; kalan iş sahip kararıysa steward_ask_user ile sor.", pr.name, pr.phase)})
}

/// py `_record_stop_handover`: devir mesajı GİTTİ; bitince motorun kapatması için izler yazılır (iki deneme). Yazılamazsa
/// `handover_failed`: motor kapatmaz, oturum açık kalır; çağıran düz öldürmeye düşmez.
fn record_stop_handover(c: &DirCtx<'_>, res: &Value, session: &str, project: &str) -> Value {
    let mut last = String::new();
    for _ in 0..2 {
        let wrote = c.store().edit_state(|st| {
            for (key, val) in [("ho_pending", json!(c.now)), ("ho_close", json!(project))] {
                let mut m = st
                    .get(key)
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                m.insert(session.to_string(), val);
                st.insert(key.into(), Value::Object(m));
            }
        });
        match wrote {
            Ok(()) => {
                return with(
                    res,
                    &[(
                        "note",
                        json!(
                            "devir gönderildi; devir bitince oturum kapanır (anında öldürülmedi)"
                        ),
                    )],
                )
            }
            Err(e) => last = e,
        }
    }
    c.log(
        "delivery_unrecorded",
        vec![
            ("what", json!("stop_handover")),
            ("id", json!(session)),
            ("error", json!(last)),
        ],
    );
    with(
        res,
        &[
            ("ok", json!(false)),
            ("code", json!("handover_failed")),
            ("suggest", json!("force")),
            (
                "error",
                json!("devir gönderildi ama kapatma kaydı yazılamadı; oturum açık kaldı. Devir bitince yeniden deneyin ya da zorla kapatın"),
            ),
        ],
    )
}

/// py `_brain_remote_stop`: beynin UZAK proje oturumunu durdurması yereldeki kurallarla: kutuda bekleyene dokunulmaz, işi olan proje
/// kapatılmaz, done/paused projede önce devir (bitince motor kapatır).
fn brain_remote_stop(
    c: &DirCtx<'_>,
    p: &mut dyn DirPorts,
    name: &str,
    host: &str,
) -> Result<Value, String> {
    let projects = c.projects()?;
    let Some(pr) = c.project_for(&projects, name) else {
        return Ok(p.remote_stop(name, host, "brain"));
    };
    if let Some((real, waiting)) = p.remote_waiting(host, name, "brain") {
        c.log(
            "close_refused_waiting",
            vec![
                ("name", json!(real)),
                ("host", json!(host)),
                ("reason", json!(waiting)),
                ("kind", json!("stop")),
            ],
        );
        return Ok(waiting_error(&real, &waiting, host));
    }
    if pr.phase != "done" && pr.phase != "paused" {
        return Ok(stop_has_work(&pr));
    }
    let res = p.remote_handover(name, host, "brain");
    if !res.get("ok").is_some_and(pyc::truthy) {
        return Ok(res);
    }
    let real = if truthy_key(&res, "name") {
        s_or(&res, "name")
    } else {
        name.to_string()
    };
    Ok(record_stop_handover(c, &res, &real, &pr.name))
}

/// py `http_stop(data, sid)`: kayıtlı proje oturumunda GÜM yok, önce devir (`ho_pending` + `ho_close`). Çağıran kimlik kilidini tutar.
pub fn http_stop(c: &DirCtx<'_>, p: &mut dyn DirPorts, data: &Value) -> Result<Value, String> {
    let name = s_strip(data, "name");
    if let Some(g) = gate(c, p, &name, data, "stop")? {
        return Ok(g);
    }
    let actor = s_or(data, "actor");
    let host = p.name_host(&name);
    let res = if !host.is_empty() && actor == "brain" {
        brain_remote_stop(c, p, &name, &host)?
    } else if !host.is_empty() {
        p.remote_stop(&name, &host, &actor)
    } else {
        let real = resolved_local_name(p, &name)?;
        let force = truthy_key(data, "force");
        let held = if actor == "brain" {
            let live = p.live_sessions(&name)?;
            waiting_refusal(c, p, &live, "stop")
        } else {
            None
        };
        let mut proj: Option<Project> = None;
        if held.is_none() && real != c.cfg().brain_name && (actor == "brain" || !force) {
            proj = c.projects().ok().and_then(|pr| c.project_for(&pr, &real));
        }
        if let Some(h) = held {
            h
        } else if let Some(pr) = proj
            .as_ref()
            .filter(|pr| actor == "brain" && pr.phase != "done" && pr.phase != "paused")
        {
            stop_has_work(pr)
        } else if let Some(pr) = &proj {
            let res = local_handover(c, p, &name)?;
            if res.get("ok").is_some_and(pyc::truthy) {
                record_stop_handover(c, &res, &real, &pr.name)
            } else {
                res
            }
        } else {
            p.act_stop(&real)
        }
    };
    let ok = res.get("ok").is_some_and(pyc::truthy);
    let mut f: Vec<(&str, Value)> = vec![
        ("name", json!(name)),
        ("reason", json!(s_or(data, "reason"))),
        ("ok", json!(ok)),
    ];
    if !host.is_empty() {
        f.push(("host", json!(host)));
    }
    c.log("stop", f);
    if ok && actor == "brain" {
        // beyin durdurdu: cadence bu projeyi `BRAIN_STOP_COOLDOWN_SECONDS` boyunca yeniden açmaz (faz değişmez)
        c.store().edit_state(|st| {
            let mut bs: Map<String, Value> = st
                .get("brain_stopped")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter(|(_, v)| c.now - f_of(Some(v)) < BRAIN_STOP_COOLDOWN_SECONDS as f64)
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect()
                })
                .unwrap_or_default();
            bs.insert(name.clone(), json!(c.now));
            st.insert("brain_stopped".into(), Value::Object(bs));
        })?;
    }
    Ok(res)
}

/// py `human_stop_with_ho(name, sid)`: panel Durdur; uygulanmazsa `None` (çağıran düz `_stop`a düşer). `http_stop` başladıktan sonraki
/// hata `None` DEĞİL `handover_failed`dir: devir gitmiş olabilir, oturum öldürülmez.
pub fn human_stop_with_ho(c: &DirCtx<'_>, p: &mut dyn DirPorts, name: &str) -> Option<Value> {
    let cfg = c.cfg();
    if !(cfg.enabled && cfg.mode == "act") || !p.name_host(name).is_empty() {
        return None;
    }
    let real = resolved_local_name(p, name).ok()?;
    if real == cfg.brain_name {
        return None;
    }
    c.project_for(&c.projects().ok()?, &real)?;
    let res = http_stop(
        c,
        p,
        &json!({"name": name, "actor": "human", "reason": "panel"}),
    );
    Some(res.unwrap_or_else(
        |e| json!({"ok": false, "error": e, "code": "handover_failed", "suggest": "force"}),
    ))
}

/// py `http_handover(data, sid)`: canlı devir mesajı; `ho_pending` izi. Çağıran kimlik kilidini tutar.
pub fn http_handover(c: &DirCtx<'_>, p: &mut dyn DirPorts, data: &Value) -> Result<Value, String> {
    let name = s_strip(data, "name");
    if let Some(g) = gate(c, p, &name, data, "handover")? {
        return Ok(g);
    }
    let actor = s_or(data, "actor");
    let host = p.name_host(&name);
    let res = if host.is_empty() {
        local_handover(c, p, &name)?
    } else {
        p.remote_handover(&name, &host, &actor)
    };
    if res.get("ok").is_some_and(pyc::truthy) {
        let key = if host.is_empty() {
            resolved_local_name(p, &name)?
        } else if truthy_key(&res, "name") {
            s_or(&res, "name")
        } else {
            name.clone()
        };
        c.store().edit_state(|st| {
            let mut m = st
                .get("ho_pending")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            m.insert(key.clone(), json!(c.now));
            st.insert("ho_pending".into(), Value::Object(m));
        })?;
    }
    let sess = if truthy_key(&res, "name") {
        s_or(&res, "name")
    } else {
        name.clone()
    };
    let mut f: Vec<(&str, Value)> = vec![
        ("name", json!(name)),
        ("session", json!(sess)),
        ("ok", json!(res.get("ok").is_some_and(pyc::truthy))),
    ];
    if !host.is_empty() {
        f.push(("host", json!(host)));
    }
    c.log("handover", f);
    Ok(res)
}
