//! C8d dilim 6: [`Effects`] gerçek uygulaması (`RealEffects`). Bağlanan: kimlik deposu (soru/fikir/proje/state/iş sayacı, [`StoreWriter`]),
//! günlük, ntfy ([`crate::ntfy`]) ve süreç içi sayaçlar (cevap iletim hatası, yazılamayan iletim işareti). BAĞLANMAYAN (C5b/C5c start/stop + `give_directive`; dilim 24-28 bağları: `with_local`/`with_gate`/`with_remote`/`with_tour`, `_give_directive`, uzak host, tur, TBD dosyası, iş kapısı) yöntemler GÜVENLİ TARAFA düşer: gönderim/başlatma
//! başarısız, kapılar reddeder, sorgular "yok/boş" der; her biri [`UNBOUND`] listesinde. Anahtar KAPALI: canlı çağıran yok.
use crate::apply::{AnswerQ, DirectiveReq, Effects, QuestionRec, QuestionReq, SentMark};
use crate::jobport::{self, JobSubmit, KindsCache, Varaka};
use crate::ntfy;
use crate::storewrite::{py_str, StoreWriter};
use cops_state::Json;
use cops_steward_core::store::Ask;
use cops_steward_core::types::Project;
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

mod directive;
mod sessact;
pub use directive::DirectivePorts;
pub use sessact::SessOps;

/// Henüz gerçek bağlaması olmayan [`Effects`] yöntemleri (hepsi güvenli tarafa düşer).
pub const UNBOUND: &[&str] = &[];

const ANSWER_FAIL_ALERT: i64 = 3;
const PERSIST_NOTIFY_SECONDS: f64 = 1800.0;

/// Tick'ler ARASI iletim hafızası (Python'da modül geneli sözlükler). `RealEffects` her tick'te yeniden kurulduğu için canlı bağ
/// [`RealEffects::with_process_memory`] ile süreç genelini verir; yoksa yalnız o nesnenin ömrü (R1-03).
#[derive(Default)]
pub struct DeliveryMem {
    /// py `_ANSWER_FAILS`
    fails: HashMap<String, i64>,
    /// py `_ANSWER_FAIL_SINCE`
    fail_since: HashMap<String, f64>,
    /// py `_SENT_UNMARKED`: gitti ama işareti yazılamadı (kimlik, tür, id)
    unmarked: HashSet<(String, String, String)>,
    /// py `_JOB_KINDS_CACHE`
    kinds: KindsCache,
    /// py `_JOB_NOTE_SENT`: oturum -> not zamanı (oturum başına BİR kez).
    note_sent: HashMap<String, f64>,
}

type SharedMem = Arc<Mutex<DeliveryMem>>;

/// Durum dizini başına süreç geneli [`DeliveryMem`].
fn process_memory(dir: &Path) -> SharedMem {
    static M: OnceLock<Mutex<HashMap<PathBuf, SharedMem>>> = OnceLock::new();
    let mut m = M
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    m.entry(dir.to_path_buf()).or_default().clone()
}

pub struct RealEffects {
    w: StoreWriter,
    dir: PathBuf,
    sid: String,
    ntfy_topic: String,
    projects: IndexMap<String, Project>,
    clock: Box<dyn FnMut() -> f64>,
    /// `time.sleep` (teslim doğrulaması); testte sahte.
    sleeper: Box<dyn FnMut(f64)>,
    hex: Box<dyn FnMut(usize) -> String>,
    /// `Some` = bildirim bu işlevle (test); `None` = ntfy ([`ntfy::plan`] + [`ntfy::send`]).
    notifier: Option<Notifier>,
    mem: SharedMem,
    lang: String,
    /// Proje adı -> yerel klasör (`_cwd_resolver`; uzak/bilinmeyen = "").
    cwd_of: Box<dyn Fn(&str) -> String>,
    /// Sahiplik indeksindeki uzak host eşlemesi (`_ownership_index()["hosts"]`).
    hosts: HashMap<String, String>,
    varaka: Option<Box<dyn Varaka>>,
    /// `cfg.mode == "act"` (hızlı yol yalnız act kipinde).
    act: bool,
    /// `question_detail` çalıştırıcısı (varsayılan `claude -p` Haiku).
    detail_runner: crate::question_detail::Runner,
    /// test: üretimi çağıran iş parçacığında yap.
    detail_sync: bool,
    /// yerel oturum/pane okuma bağı (yoksa üç okuma yöntemi güvenli tarafa: yok/`false`/`None`)
    local: Option<Box<dyn crate::localsess::Local>>,
    /// kimlik/uzak kapıları (`_target`, `_remote_denied`, `_locate`); yoksa üçü güvenli tarafa (yerel/RED)
    gate: Option<crate::gate::GateOwned>,
    /// uzak host G/Ç bağı (dilim 27; gerçek HTTP bağı copsd vekilinde: yoksa uzak yöntemler RED)
    remote: Option<Box<dyn crate::remotesess::RemoteIo>>,
    /// beyin turu bağı (dilim 28; beyin açma/durdurma C5b/C5c: yoksa tur/yeniden açma RED)
    tour: Option<Box<dyn crate::tourrun::TourPorts>>,
    /// `_give_directive` yerel kol bağı (dilim 29; spawn C5b/C5c: yoksa RED)
    dports: Option<Box<dyn DirectivePorts>>,
    /// HTTP direktifinin AÇIK model/effort isteği (dilim 77, [`RealEffects::give_directive_as`]); yalnız oturum açılırken sorulur.
    model_of: Option<ModelOf>,
    /// yerel oturum eylemleri bağı (dilim 30: handover/respawn/start/stop; spawn/kill C5b/C5c: yoksa RED)
    sess: Option<Box<dyn SessOps>>,
}

fn unbound(what: &str) -> Value {
    json!({"ok": false, "error": format!("unbound: {what} (Rust Effects)")})
}

/// Açılışta kullanılacak (model, effort).
pub type ModelOf = Box<dyn FnMut() -> (String, String)>;

/// Test bildirim işlevi (metin -> gönderildi mi).
pub type Notifier = Box<dyn FnMut(&str) -> bool>;

/// Uzak host bağı yokken `_persist_retry_step`in kapısı: host hiç taze değil, yazım `remote_denied` olur ve kuyrukta kalır.
struct NoRemote;

impl crate::remotesess::RemoteIo for NoRemote {
    fn rows(&mut self, _host: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
        (json!({"ok": false, "error": "remote io unbound"}), 0)
    }
}

/// `_notify(cfg, text)`: test bildirimi varsa o, yoksa ntfy.
fn notify_via(
    notifier: &mut Option<Notifier>,
    dir: &Path,
    sid: &str,
    topic: &str,
    text: &str,
) -> bool {
    if let Some(n) = notifier.as_mut() {
        return n(text);
    }
    match ntfy::plan(dir, sid, topic, text, "") {
        Some(p) => ntfy::send(&p),
        None => false,
    }
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

impl RealEffects {
    pub fn new(
        dir: &Path,
        sid: &str,
        ntfy_topic: &str,
        projects: IndexMap<String, Project>,
        clock: Box<dyn FnMut() -> f64>,
        hex: Box<dyn FnMut(usize) -> String>,
    ) -> RealEffects {
        RealEffects {
            w: StoreWriter::new(dir, sid),
            dir: dir.to_path_buf(),
            sid: sid.to_string(),
            ntfy_topic: ntfy_topic.to_string(),
            projects,
            clock,
            sleeper: Box::new(|s| std::thread::sleep(std::time::Duration::from_secs_f64(s))),
            hex,
            notifier: None,
            mem: SharedMem::default(),
            lang: "tr".into(),
            cwd_of: Box::new(|_| String::new()),
            hosts: HashMap::new(),
            varaka: None,
            act: false,
            detail_runner: std::sync::Arc::new(crate::question_detail::claude_runner),
            detail_sync: false,
            local: None,
            gate: None,
            remote: None,
            tour: None,
            dports: None,
            model_of: None,
            sess: None,
        }
    }

    /// İletim hafızası süreç geneli olsun (canlı döngü: nesne her tick'te yeniden kurulur).
    pub fn with_process_memory(mut self) -> RealEffects {
        self.mem = process_memory(&self.dir);
        self
    }

    /// py `_give_directive(p, ...)` HTTP yolundan: `project` çağıranın TAZE kaydıdır (faz az önce açılmış olabilir) ya da kayıtsız
    /// (ad hoc) oturumdur; ikinci hâlde yalnız gönderilir, proje kaydı açılmaz. `model_of` = `None` ise fazın değeri.
    pub fn give_directive_as(
        &mut self,
        project: &Project,
        req: &DirectiveReq,
        model_of: Option<ModelOf>,
    ) -> Value {
        self.projects.insert(project.name.clone(), project.clone());
        self.model_of = model_of;
        let out = self.give_directive_impl(req);
        self.model_of = None;
        out
    }

    /// py `_job_kinds_list`: kayıtlı servislerin iş türleri; servis yoksa ya da ulaşılamazsa boş.
    pub fn job_kinds(&mut self) -> Vec<String> {
        let now = (self.clock)();
        let Some(port) = self.varaka.as_mut() else {
            return Vec::new();
        };
        let mut mem = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        mem.kinds
            .registered(port.as_mut(), now)
            .1
            .unwrap_or_default()
    }

    fn mem(&self) -> MutexGuard<'_, DeliveryMem> {
        self.mem.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Yerel oturum eylemleri bağı.
    pub fn with_sess(mut self, o: Box<dyn SessOps>) -> RealEffects {
        self.sess = Some(o);
        self
    }

    /// Bekleme kancası (`_send_verified` yoklama aralığı); varsayılan gerçek uyku.
    pub fn with_sleeper(mut self, s: Box<dyn FnMut(f64)>) -> RealEffects {
        self.sleeper = s;
        self
    }

    /// `_give_directive` bağı (oturum çözümü/başlatma/durdurma kapıları).
    pub fn with_directive(mut self, d: Box<dyn DirectivePorts>) -> RealEffects {
        self.dports = Some(d);
        self
    }

    /// Beyin turu bağı (`brain_start`/zenginleştirme/durdurma portları).
    pub fn with_tour(mut self, t: Box<dyn crate::tourrun::TourPorts>) -> RealEffects {
        self.tour = Some(t);
        self
    }

    /// Uzak host G/Ç bağı.
    pub fn with_remote(mut self, r: Box<dyn crate::remotesess::RemoteIo>) -> RealEffects {
        self.remote = Some(r);
        self
    }

    /// `_send` gövdesi: yerel oturum bağı çağıranca verilir (tur gönderimi de aynı yolu kullanır).
    pub fn send_with(
        &mut self,
        l: &mut dyn crate::localsess::Local,
        name: &str,
        text: &str,
    ) -> bool {
        use cops_providers::Cli;
        let now = (self.clock)();
        let en = self.lang == "en";
        let Some(s) = l.session(name) else {
            return false;
        };
        let cli = Cli::parse(&s.cli);
        if !cli.has_conversation() {
            return false;
        }
        let mut outs: Vec<crate::sendfx::Out> = vec![];
        let mut go = true;
        if s.cli == "claude" {
            let pane = l.capture_plain(name).unwrap_or_default();
            match crate::sendfx::classify(&pane) {
                Some((kind, head)) => {
                    let recovered = kind == "trust" && l.recover_trust(name);
                    if recovered {
                        crate::sendfx::clear_stuck(name);
                    } else {
                        outs.push(crate::sendfx::block_on_dialog(name, &kind, &head, now, en));
                        outs.push(crate::sendfx::note_send_result(
                            name,
                            false,
                            &format!("dialog:{kind}"),
                            now,
                            en,
                        ));
                        go = false;
                    }
                }
                None => crate::sendfx::clear_stuck(name),
            }
        }
        let mut ok = false;
        if go {
            let prepared = cli.prepare_input(text).into_owned();
            ok = l.send_text(name, &prepared, cli.input_settle_delay());
            outs.push(crate::sendfx::note_send_result(
                name,
                ok,
                if ok { "" } else { "send failed" },
                now,
                en,
            ));
        }
        for o in outs {
            for (ev, f) in o.events {
                let f: Vec<(&str, Json)> = f.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
                self.w.log(&ev, f, now);
            }
            for t in o.notify {
                Effects::notify(self, &t);
            }
        }
        ok
    }

    /// Kimlik/uzak kapı bağı (dilim 26).
    pub fn with_gate(mut self, g: crate::gate::GateOwned) -> RealEffects {
        self.gate = Some(g);
        self
    }

    fn gate_call(&mut self, name: &str, kind: &str, host: Option<&str>) -> Option<Option<Value>> {
        let now = (self.clock)();
        let g = self.gate.as_ref()?;
        // kayıt tick içinde değişebilir (az önce başlatılan oturum): kapı anlık görüntüsündeki `owned` bayat olabilir
        let owned = self.w.reader().state(&self.sid).ok().map(|st| {
            st.get("owned")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                        .collect::<IndexMap<String, String>>()
                })
                .unwrap_or_default()
        });
        let local = &mut self.local;
        let denied = g.with_env(&self.projects, now, |env| {
            crate::gate::target_live(env, name, "engine", kind, host, owned, &mut |n| {
                local.as_mut().is_some_and(|l| l.session(n).is_some())
            })
        });
        let sid = self.sid.clone();
        Some(denied.map(|d| {
            if let Some((ev, f)) = d.event {
                let f: Vec<(&str, Json)> = f.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
                // py: `paths=sid` (kimliğin KENDİ günlüğü)
                StoreWriter::new(&self.dir, &sid).log(&ev, f, now);
            }
            d.result
        }))
    }

    /// Yerel oturum/tmux okuma bağı (`LiveFacts` ya da test sahtesi).
    pub fn with_local(mut self, l: Box<dyn crate::localsess::Local>) -> RealEffects {
        self.local = Some(l);
        self
    }

    /// Detay çalıştırıcısını değiştir (test: sahte, eşzamanlı).
    pub fn with_detail_runner(
        mut self,
        r: crate::question_detail::Runner,
        sync: bool,
    ) -> RealEffects {
        self.detail_runner = r;
        self.detail_sync = sync;
        self
    }

    /// Varaka kapısı (gerçek HTTP YOK; testte sahte depo). Verilmezse iş kapıları eski güvenli yola (`None`) düşer.
    pub fn with_varaka(mut self, v: Box<dyn Varaka>) -> RealEffects {
        self.varaka = Some(v);
        self
    }

    pub fn with_act(mut self, act: bool) -> RealEffects {
        self.act = act;
        self
    }

    pub fn with_lang(mut self, lang: &str) -> RealEffects {
        self.lang = lang.to_string();
        self
    }

    pub fn with_cwd_resolver(mut self, f: Box<dyn Fn(&str) -> String>) -> RealEffects {
        self.cwd_of = f;
        self
    }

    pub fn with_hosts(mut self, hosts: HashMap<String, String>) -> RealEffects {
        self.hosts = hosts;
        self
    }

    /// py: `_preserve_undelivered_answer` gövdesi (günlük + bildirim dışı). Sonuç: written|already|remote|no_folder|failed.
    fn preserve(&mut self, q: &cops_steward_core::types::Question) -> String {
        let host = self
            .projects
            .get(&q.project)
            .map(|p| p.host.clone())
            .filter(|h| !h.is_empty())
            .or_else(|| {
                self.hosts
                    .get(&q.project)
                    .cloned()
                    .filter(|h| !h.is_empty())
            })
            .unwrap_or_default();
        if !host.is_empty() {
            return "remote".into();
        }
        let cwd = (self.cwd_of)(&q.project);
        if cwd.is_empty() || !Path::new(&cwd).is_dir() {
            return "no_folder".into();
        }
        let Some(real) = crate::todofs::doc_write_path(&cwd, "TOBEDECIDED.md") else {
            return "failed".into();
        };
        let Ok(before) = crate::todofs::read_doc(&real) else {
            return "failed".into();
        };
        let now = (self.clock)();
        let date = self.fmt_day(now);
        let Some(new) = cops_steward_core::inserts::tbd_insert_answer(
            &before, &q.id, &q.text, &q.answer, &date,
        ) else {
            return "already".into();
        };
        if crate::todofs::write_doc(&real, &new).is_err() {
            return "failed".into();
        }
        // Python ile aynı süreler (20/30 sn): takılan commit kancası tick'i asmaz
        let git = |args: &[&str], secs: u64| {
            crate::persist::run_git(&cwd, args, std::time::Duration::from_secs(secs))
                .unwrap_or(false)
        };
        let rp = real.to_string_lossy().into_owned();
        if git(&["add", "--", &rp], 20) {
            let msg = format!("TOBEDECIDED: sahip cevabı [{}] (değnekçi iletemedi)", q.id);
            git(&["commit", "-q", "-m", &msg, "--", &rp], 30);
        }
        "written".into()
    }

    pub fn with_notifier(mut self, f: Notifier) -> RealEffects {
        self.notifier = Some(f);
        self
    }

    fn rec(q: &cops_steward_core::types::Question) -> QuestionRec {
        QuestionRec {
            id: q.id.clone(),
            project: q.project.clone(),
            text: q.text.clone(),
            status: q.status.clone(),
            routine: q.routine,
            extra: q.extra_texts.last().cloned().unwrap_or_default(),
        }
    }

    fn transient(res: &Value) -> bool {
        let err = res.get("error").and_then(Value::as_str).unwrap_or("");
        matches!(
            res.get("code").and_then(Value::as_str),
            Some("host_down" | "host_unreachable")
        ) || err.contains(" unreachable: ")
            || err.contains("Connection reset by peer")
    }

    /// `_mark_after_send`.
    fn mark(&mut self, mark: &SentMark, kind: &str, ident: &str, attempts: usize) -> bool {
        let key = (self.sid.clone(), kind.to_string(), ident.to_string());
        let now = (self.clock)();
        let mut last = String::new();
        for _ in 0..attempts.max(1) {
            let r = match mark {
                SentMark::Lesson { hashes, lines } => {
                    self.w.lesson_mark_sent_lines(hashes, lines, now)
                }
                SentMark::Job { id, service, stage } => self
                    .w
                    .job_mark_delivered(id, service, stage, now)
                    .map(|_| ()),
                SentMark::Advance { ids } => self.w.advance_mark_sent(ids, now),
            };
            match r {
                Ok(()) => {
                    self.mem().unmarked.remove(&key);
                    return true;
                }
                Err(e) => last = e,
            }
        }
        self.mem().unmarked.insert(key);
        self.w.log(
            "delivery_unrecorded",
            vec![
                ("what", Json::from(kind)),
                ("id", Json::from(ident)),
                ("error", Json::from(last.as_str())),
            ],
            now,
        );
        false
    }
}

impl Effects for RealEffects {
    fn log_event(&mut self, event: &str, fields: Vec<(String, Value)>) {
        let now = (self.clock)();
        let f: Vec<(&str, Json)> = fields.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
        self.w.log(event, f, now);
    }
    fn notify(&mut self, text: &str) -> bool {
        notify_via(
            &mut self.notifier,
            &self.dir,
            &self.sid,
            &self.ntfy_topic,
            text,
        )
    }
    fn answer_question(&mut self, id: &str, answer: &str, by: &str) -> Option<String> {
        let now = (self.clock)();
        let r = cops_steward_core::store::Reply {
            question_id: id,
            answer,
            by,
            only_open: false,
            prefix: "",
        };
        self.w
            .answer_question(r, now, &mut *self.hex)
            .ok()
            .flatten()
            .map(|q| q.id)
    }
    fn mark_delivered(&mut self, id: &str) {
        let now = (self.clock)();
        let _ = self.w.mark_delivered(id, now);
    }
    fn add_question(&mut self, project: &str, text: &str, source: &str, routine: bool) {
        let now = (self.clock)();
        let opts = Value::Null;
        let ask = Ask {
            project,
            text,
            source,
            options: &opts,
            routine,
            detail: "",
        };
        let _ = self.w.add_question_ex(ask, now, &mut *self.hex);
    }
    fn add_idea(&mut self, text: &str, source: &str) -> String {
        let now = (self.clock)();
        self.w
            .add_idea(text, source, "", now, &mut *self.hex)
            .map(|i| i.id)
            .unwrap_or_default()
    }
    fn set_phase(&mut self, project: &str, phase: &str) -> Result<(), String> {
        let now = (self.clock)();
        let res = self.w.set_phase(project, phase, now);
        if let Err(e) = &res {
            self.w.log(
                "set_phase_failed",
                vec![
                    ("project", Json::from(project)),
                    ("error", Json::from(e.as_str())),
                ],
                now,
            );
        }
        res
    }
    fn local_tmux_session(&mut self, name: &str) -> bool {
        match self.local.as_mut() {
            Some(l) => crate::localsess::local_tmux_session(l.as_mut(), name),
            None => false,
        }
    }
    fn dialog_refusal(&mut self, name: &str) -> Option<Value> {
        let (reason, res) = crate::localsess::dialog_refusal(self.local.as_mut()?.as_mut(), name)?;
        let now = (self.clock)();
        self.w.log(
            "send_refused_dialog",
            vec![
                ("name", Json::from(name)),
                ("reason", Json::from(reason.as_str())),
            ],
            now,
        );
        Some(res)
    }
    fn box_has_typed_input(&mut self, name: &str) -> bool {
        match self.local.as_mut() {
            Some(l) => crate::localsess::box_has_typed_input(l.as_mut(), name),
            None => false,
        }
    }
    fn send(&mut self, name: &str, text: &str) -> bool {
        let Some(mut l) = self.local.take() else {
            return false;
        };
        let ok = self.send_with(l.as_mut(), name, text);
        self.local = Some(l);
        ok
    }
    fn send_fail_result(&mut self, name: &str) -> Value {
        crate::sendfx::fail_result(name)
    }
    fn add_question_ex(&mut self, req: &QuestionReq) -> (QuestionRec, String) {
        let now = (self.clock)();
        let ask = Ask {
            project: &req.project,
            text: &req.text,
            source: &req.source,
            options: &req.options,
            routine: req.routine,
            detail: &req.detail,
        };
        match self.w.add_question_ex(ask, now, &mut *self.hex) {
            Ok((q, kind)) => (Self::rec(&q), kind.as_str().to_string()),
            Err(e) => (
                QuestionRec {
                    id: String::new(),
                    project: req.project.clone(),
                    text: e,
                    status: "error".into(),
                    routine: req.routine,
                    extra: String::new(),
                },
                "error".into(),
            ),
        }
    }
    fn auto_detail(&mut self, id: &str) {
        // py `_auto_detail` -> `question_detail.ensure_async`: arka planda üret, soruya yaz; her hata sessiz.
        let Some((text, project, options)) = self.w.detail_candidate(id) else {
            return;
        };
        let (dir, sid, id) = (self.dir.clone(), self.sid.clone(), id.to_string());
        let runner = self.detail_runner.clone();
        let sync = self.detail_sync;
        let now = (self.clock)();
        let work = move || {
            let w = StoreWriter::new(&dir, &sid);
            let cache = w.root().join("question_detail_cache.json");
            let det = crate::question_detail::generate_detail(
                &text,
                &project,
                &options,
                &*runner,
                &cache,
                crate::question_detail::DAILY_CAP,
                now,
            );
            if !det.is_empty() {
                let _ = w.set_question_detail(&id, &det);
            }
        };
        if sync {
            work();
        } else {
            let _ = std::thread::Builder::new()
                .name("qdetail".into())
                .spawn(work);
        }
    }
    fn job_marker_gate(
        &mut self,
        action: &cops_steward_core::types::Action,
        host: &str,
    ) -> Option<Value> {
        use cops_steward_core::consts_gen::{JOB_NOTE_TEXT, JOB_REQUEST_PREFIX};
        let name = action.name.clone();
        let text = action.payload.get("text").map(py_str).unwrap_or_default();
        let body: String = text
            .chars()
            .skip(JOB_REQUEST_PREFIX.chars().count())
            .collect();
        let now = (self.clock)();
        let port = self.varaka.as_mut()?;
        let (registered, kinds) = self
            .mem
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .kinds
            .registered(port.as_mut(), now);
        let kv: Option<Vec<Value>> = kinds
            .as_ref()
            .map(|k| k.iter().cloned().map(Value::from).collect());
        let (ok, why) =
            cops_steward_core::gates::job_marker_verdict(&body, kv.as_deref(), registered);
        if ok {
            return None;
        }
        let mut noted = false;
        let mut note = format!(
            "{JOB_NOTE_TEXT} {}; {}.",
            cops_steward_core::jobs2::KINDS_HINT,
            cops_steward_core::jobs2::file_rule_text(cops_steward_core::jobs::MAX_FILES as i64)
        );
        if why == "unknown_kind" {
            if let Some(k) = kv.as_ref().filter(|k| !k.is_empty()) {
                let bad = body
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches('`')
                    .to_string();
                note.push_str(&format!(
                    " `{bad}` geçerli bir tür değil; en yakın 3: {}.",
                    cops_steward_core::jobs2::closest_kinds(&bad, k, 3).join(", ")
                ));
            }
        }
        let already_noted = self.mem().note_sent.contains_key(&name);
        if !already_noted
            && host.is_empty()
            && self.local_tmux_session(&name)
            && self.dialog_refusal(&name).is_none()
            && !self.box_has_typed_input(&name)
        {
            let line = cops_steward_core::idletext::one_line(&note, 1200);
            noted = self.send(&name, &line);
            if noted {
                self.mem().note_sent.insert(name.clone(), now);
            }
        }
        let head: String = body.chars().take(160).collect();
        self.log_event(
            "job_marker_rejected",
            vec![
                ("name".into(), json!(name)),
                (
                    "project".into(),
                    action
                        .payload
                        .get("project")
                        .cloned()
                        .unwrap_or(Value::Null),
                ),
                ("reason".into(), json!(why)),
                ("text".into(), json!(head)),
                ("noted".into(), json!(noted)),
            ],
        );
        Some(json!({"ok": true, "skipped": format!("job_marker_{why}"), "noted": noted}))
    }
    fn job_fast_path(
        &mut self,
        action: &cops_steward_core::types::Action,
        q: &QuestionRec,
    ) -> Option<Value> {
        use cops_steward_core::consts_gen::JOB_REQUEST_PREFIX;
        let text = action.payload.get("text").map(py_str).unwrap_or_default();
        if !self.act || !text.starts_with(JOB_REQUEST_PREFIX) {
            return None;
        }
        let body: String = text
            .chars()
            .skip(JOB_REQUEST_PREFIX.chars().count())
            .collect();
        let mut req = cops_steward_core::jobs2::parse_auto_request(
            &body,
            &cops_steward_core::jobs2::JOB_AUTO_KINDS,
        )
        .ok()??;
        let proj = match action.payload.get("project").map(py_str) {
            Some(p) if !p.is_empty() && p != "None" => p,
            _ => action.name.clone(),
        };
        let now = (self.clock)();
        let port = self.varaka.as_mut()?;
        let (registered, kinds) = self
            .mem
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .kinds
            .registered(port.as_mut(), now);
        let kind = req.get("kind").map(py_str).unwrap_or_default();
        let kinds = kinds.unwrap_or_default();
        if !registered || kinds.is_empty() || !kinds.contains(&kind) {
            return None;
        }
        if let Some(sql_file) = req.remove("sql_file") {
            let cwd = (self.cwd_of)(&proj);
            let sql = jobport::resolve_local_files(&cwd, &[py_str(&sql_file)])
                .ok()
                .and_then(|v| v.into_iter().next())
                .and_then(|p| jobport::read_chars(&p, 70000).ok())
                .and_then(|t| cops_steward_core::jobs2::sql_from_file_text(&t, 65536))?;
            req.insert("params".into(), json!({"sql": sql}));
        }
        let sub = JobSubmit {
            project: proj.clone(),
            kind: kind.clone(),
            params: req.get("params").cloned().unwrap_or_else(|| json!({})),
            spec_text: req.get("spec_text").map(py_str).unwrap_or_default(),
            files: req
                .get("files")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(py_str).collect())
                .unwrap_or_default(),
            actor: "engine".into(),
        };
        let res = self.varaka.as_mut()?.submit(&sub);
        let get = |k: &str| res.get(k).cloned().unwrap_or(Value::Null);
        if res.get("ok").map(|v| v.as_bool() == Some(true)) != Some(true) {
            let err: String = res
                .get("error")
                .map(py_str)
                .filter(|e| e != "None")
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            self.log_event(
                "job_auto_failed",
                vec![
                    ("project".into(), json!(proj)),
                    ("kind".into(), json!(kind)),
                    ("error".into(), json!(err)),
                ],
            );
            return None;
        }
        let (id, state) = (py_str(&get("id")), py_str(&get("state")));
        let msg = if res.get("will_deliver") == Some(&Value::Bool(false)) {
            // kapanmış eski kayıt döndü: servise istek gitmedi, sonuç da gelmeyecek (P5-01)
            let made = res
                .get("job")
                .and_then(|j| j.get("created_at"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let at = cops_steward_core::pyc::localtime(made).format("%Y-%m-%d %H:%M");
            format!(
                "{kind} isteği YENİDEN GÖNDERİLMEDİ: aynı istek {at} tarihinde #{id} olarak gönderilmişti ve kapandı ({state}). \
                 Yeni sonuç GELMEYECEK, bekleme; eski sonuçla ilerle, yeniden koşması şartsa sahibine sor."
            )
        } else {
            format!(
                "{kind} işi varaka'ya GÖNDERİLDİ: #{id} ({state}); sonuç hazır olunca bu oturuma otomatik iletilir, polling/bekleme yazma."
            )
        };
        self.answer_question(&q.id, &msg, "motor");
        self.log_event(
            "job_auto_submit",
            vec![
                ("project".into(), json!(proj)),
                ("kind".into(), json!(kind)),
                ("id".into(), get("id")),
                ("state".into(), get("state")),
                ("question".into(), json!(q.id)),
            ],
        );
        Some(
            json!({"ok": true, "id": q.id, "notified": false, "routine": true, "auto_job": get("id")}),
        )
    }
    fn ask_prefix(&mut self, project: &str) -> String {
        let host = self
            .projects
            .get(project)
            .map(|p| p.host.clone())
            .unwrap_or_default();
        cops_steward_core::notify::ask_prefix(project, &self.sid, &host)
    }
    fn escalate_routine(&mut self, id: &str) -> Option<QuestionRec> {
        self.w
            .escalate_routine(id)
            .ok()
            .flatten()
            .map(|q| Self::rec(&q))
    }
    fn undelivered_answer(&mut self, id: &str) -> bool {
        self.w
            .reader()
            .questions(&self.sid)
            .ok()
            .and_then(|qs| qs.into_iter().find(|q| q.id == id))
            .is_some_and(|q| !q.answer.is_empty() && q.delivered_at == 0.0)
    }
    fn preserve_undelivered_answer(&mut self, id: &str) -> String {
        let Some(q) = self
            .w
            .reader()
            .questions(&self.sid)
            .ok()
            .and_then(|qs| qs.into_iter().find(|q| q.id == id))
        else {
            return "failed".into();
        };
        let out = self.preserve(&q);
        let now = (self.clock)();
        self.w.log(
            "answer_preserved",
            vec![
                ("id", Json::from(q.id.as_str())),
                ("project", Json::from(q.project.as_str())),
                ("result", Json::from(out.as_str())),
            ],
            now,
        );
        if matches!(out.as_str(), "remote" | "no_folder" | "failed") {
            let head: String = q.answer.chars().take(200).collect();
            let text = if self.lang != "en" {
                let why = match out.as_str() {
                    "remote" => "uzak proje",
                    "failed" => "dosya yazılamadı",
                    _ => "proje klasörü bilinmiyor",
                };
                format!("[{}] Cevabın {} projesine İLETİLEMEDİ ve hiçbir dosyaya YAZILMADI ({why}): [{}] {head}", self.sid, q.project, q.id)
            } else {
                let why = match out.as_str() {
                    "remote" => "remote project",
                    "failed" => "the file could not be written",
                    _ => "project folder unknown",
                };
                format!("[{}] Your answer to {} could NOT be delivered and was NOT written anywhere ({why}): [{}] {head}", self.sid, q.project, q.id)
            };
            self.notify(&text);
        }
        out
    }
    fn mark_undeliverable(&mut self, id: &str, why: &str) {
        let now = (self.clock)();
        let _ = self.w.mark_undeliverable(id, why, now);
    }
    fn lesson_mark_done(&mut self, id: &str, status: &str, note: &str, session: &str) -> bool {
        let now = (self.clock)();
        self.w
            .lesson_mark_done(id, status, note, session, now)
            .unwrap_or(false)
    }
    fn locate_host(&mut self, name: &str) -> String {
        match &self.gate {
            Some(g) => crate::gate::locate(name, &self.projects, &g.world),
            None => String::new(),
        }
    }
    fn remote_denied(&mut self, name: &str, kind: &str, host: &str) -> Option<Value> {
        match self.gate_call(name, kind, Some(host)) {
            Some(d) => d,
            None => Some(unbound("remote")),
        }
    }
    fn remote_nudge(&mut self, action: &cops_steward_core::types::Action, host: &str) -> Value {
        let now = (self.clock)();
        let (Some(io), Some(g)) = (self.remote.as_mut(), self.gate.as_ref()) else {
            return unbound("remote_nudge");
        };
        let pl = &action.payload;
        let (res, events) = crate::remotesess::remote_nudge(
            io.as_mut(),
            &g.world,
            &self.sid,
            &action.name,
            host,
            pl.get("text").and_then(Value::as_str),
            pl.get("confirm").is_some_and(|v| v.as_bool() == Some(true)),
            pl.get("n").unwrap_or(&Value::Null),
            &action.reason,
            now,
        );
        for (ev, f) in events {
            let f: Vec<(&str, Json)> = f.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
            self.w.log(&ev, f, now);
        }
        res
    }
    fn project_exists(&mut self, name: &str) -> bool {
        self.projects.contains_key(name)
    }
    fn job_find(&mut self, jid: &Value, svc: &str) -> Option<Map<String, Value>> {
        let key = py_str(jid);
        self.w.reader().jobs(&self.sid).ok()?.into_iter().find(|j| {
            j.get("id").map(py_str).unwrap_or_else(|| "None".into()) == key
                && (svc.is_empty() || j.get("service").and_then(Value::as_str) == Some(svc))
        })
    }
    fn already_sent(&mut self, mark: &SentMark, kind: &str, ident: &str) -> bool {
        let key = (self.sid.clone(), kind.to_string(), ident.to_string());
        if !self.mem().unmarked.contains(&key) {
            return false;
        }
        self.mark(mark, kind, ident, 1);
        true
    }
    fn mark_after_send(&mut self, mark: &SentMark, kind: &str, ident: &str) {
        self.mark(mark, kind, ident, 2);
    }
    fn give_directive(&mut self, req: &DirectiveReq) -> Value {
        self.give_directive_impl(req)
    }
    fn session_kind(&mut self, action: &cops_steward_core::types::Action) -> Value {
        self.session_kind_impl(action)
    }
    fn job_mark_attempt(&mut self, jid: &Value, svc: &str) -> i64 {
        self.w.job_mark_attempt(jid, svc).unwrap_or(0)
    }
    fn lessons_sent(&mut self) -> Vec<String> {
        self.w.lessons_sent().unwrap_or_default()
    }
    fn lesson_mark_failed(&mut self, hashes: &[String]) {
        let _ = self.w.lesson_mark_failed(hashes);
    }
    fn question(&mut self, id: &str) -> Option<AnswerQ> {
        self.w
            .reader()
            .questions(&self.sid)
            .ok()?
            .into_iter()
            .find(|q| q.id == id)
            .map(|q| AnswerQ {
                id: q.id,
                project: q.project,
                answer: q.answer,
                delivered_at: q.delivered_at,
                answered_at: q.answered_at,
            })
    }
    fn now(&mut self) -> f64 {
        (self.clock)()
    }
    fn fmt_day(&mut self, ts: f64) -> String {
        use chrono::TimeZone;
        chrono::Local
            .timestamp_opt(ts as i64, 0)
            .single()
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    }
    fn answer_fail_note(&mut self, id: &str, res: &Value) -> (i64, bool) {
        let now = (self.clock)();
        let mut mem = self.mem();
        let n = mem.fails.get(id).copied().unwrap_or(0) + 1;
        mem.fails.insert(id.to_string(), n);
        let mut alert = n == ANSWER_FAIL_ALERT;
        if Self::transient(res) {
            let since = *mem.fail_since.entry(id.to_string()).or_insert(now);
            alert = now - since >= PERSIST_NOTIFY_SECONDS;
            if alert {
                mem.fail_since.insert(id.to_string(), f64::INFINITY);
            }
        }
        (n, alert)
    }
    fn answer_fail_clear(&mut self, id: &str) {
        let mut mem = self.mem();
        mem.fails.remove(id);
        mem.fail_since.remove(id);
    }
    fn reopen_state(&mut self, project: &str) {
        let now = (self.clock)();
        if let Err(e) = self.w.reopen_state(project, now) {
            self.w.log(
                "reopen_state_failed",
                vec![
                    ("project", Json::from(project)),
                    ("error", Json::from(e.as_str())),
                ],
                now,
            );
        }
    }
    fn remote_tick_begin(&mut self, now: f64) {
        let (Some(io), Some(g)) = (self.remote.as_mut(), self.gate.as_ref()) else {
            return;
        };
        let hosts: std::collections::BTreeSet<String> = g.world.hosts.values().cloned().collect();
        io.tick_begin(&hosts.into_iter().collect::<Vec<_>>(), now);
    }
    fn remote_tick_end(&mut self, now: f64) {
        let Some(io) = self.remote.as_mut() else {
            return;
        };
        for d in io.tick_end() {
            let f: Vec<(&str, Json)> = d.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
            self.w.log("remote_unreachable", f, now);
        }
    }
    fn persist_retry_step(&mut self) {
        use crate::persist::{persist_retry_step, GitCli, PersistCtx, PersistPorts};
        let now = (self.clock)();
        let Some(g) = self.gate.as_ref() else {
            return;
        };
        let state = self.w.reader().state(&self.sid).unwrap_or_default();
        if !state
            .get("persist_retry")
            .is_some_and(cops_steward_core::pyc::truthy)
        {
            return;
        }
        let owned = state
            .get("owned")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let env = crate::tododoc::DocEnv {
            world: &g.world,
            remote_actions: g.cfg.remote_actions,
            known_hosts: &g.known_hosts,
            owned: &owned,
        };
        let index_host = |p: &str| g.world.host_of(p).to_string();
        let ctx = PersistCtx {
            store: &self.w,
            cfg: &g.cfg,
            env: &env,
            cwd_of: &*self.cwd_of,
            index_host: &index_host,
            now,
        };
        let mut none = NoRemote;
        let io: &mut dyn crate::remotesess::RemoteIo = match self.remote.as_mut() {
            Some(r) => r.as_mut(),
            None => &mut none,
        };
        let (notifier, dir, sid, topic) =
            (&mut self.notifier, &self.dir, &self.sid, &self.ntfy_topic);
        let mut notify = |t: &str| notify_via(notifier, dir, sid, topic, t);
        let mut diag = |ev: &str, v: Value| eprintln!("cops-stewardd: {ev}: {v}");
        let res = persist_retry_step(
            &ctx,
            &mut PersistPorts {
                io,
                git: &mut GitCli,
                notify: &mut notify,
                diag: &mut diag,
            },
        );
        if let Err(e) = res {
            self.w.log(
                "persist_retry_failed",
                vec![("error", Json::from(e.as_str()))],
                now,
            );
        }
    }
    fn run_tour(&mut self, items: &Value) -> Value {
        let now = (self.clock)();
        let cfg = self.gate.as_ref().map(|g| g.cfg.clone());
        let (Some(mut ports), Some(mut local), Some(cfg)) =
            (self.tour.take(), self.local.take(), cfg)
        else {
            return unbound("run_tour");
        };
        let docs: Vec<Map<String, Value>> = items
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_object().cloned()).collect())
            .unwrap_or_default();
        let store = StoreWriter::new(&self.dir, &self.sid);
        let ret = crate::tourrun::run_tour(
            ports.as_mut(),
            local.as_mut(),
            &store,
            &cfg,
            &docs,
            &mut |l, n, t| self.send_with(l, n, t),
            now,
        );
        self.tour = Some(ports);
        self.local = Some(local);
        ret
    }
    fn tour_fail_get(&mut self) -> i64 {
        self.w.tour_fail_get().unwrap_or(0)
    }
    fn tour_fail_set(&mut self, n: i64) {
        let _ = self.w.tour_fail_set(n);
    }
    fn brain_restart_for_stuck_input(&mut self) -> Value {
        let Some(mut ports) = self.tour.take() else {
            return unbound("brain_restart");
        };
        let ret = crate::tourrun::brain_restart_for_stuck_input(ports.as_mut(), &mut |s| {
            std::thread::sleep(std::time::Duration::from_secs_f64(s))
        });
        self.tour = Some(ports);
        ret
    }
    fn shutdown_bound(&self) -> bool {
        self.sess.is_some() && self.local.is_some() && self.gate.is_some()
    }
    fn target_denied(&mut self, name: &str, kind: &str) -> Option<Value> {
        match self.gate_call(name, kind, None) {
            Some(d) => d,
            None => Some(unbound("target")),
        }
    }
}
