//! C8d dilim 40 (G1): tick yan adımları. Python `web_steward.py`: `_passive_scan_inner` (kapalı kimlikte salt işaret kaydı),
//! `_shutdown_tick_inner` + `_shutdown_blockers` (kontrollü kapatmanın tick adımı), Bash aracı kabuğu tespiti (`_shell_command`,
//! `bg_shells`, `bg_shell_running`, `long_bg_shells`) ve `_quota_skip_waiting`. `http_shutdown`un `shutdown_start` kolu burada YOK (G7).
//!
//! TASARIM: karar çekirdekte (`tour::plan_markers`, `closing::plan_shutdown`/`shutdown_note_result`); burası yalnız G/Ç: durum
//! `StoreWriter` üzerinden, eylem uygulaması `ports.apply` kapanışı (gerçekte `apply::apply` + `RealEffects`), süreç ağacı
//! [`ProcTree`] arkasında (gerçek: [`ProcFsTree`] = `cops-procscan::ProcFs`, yalnız bu kullanıcının süreçleri; testte sahte).
//! Bilinçli farklar: kimlik başına bellek kilidi (`ctx.lock`) ve `python_gate` çağıranda; durum yazımı Python'un tek kilit
//! bölgesi yerine `commit_plan` (karşılaştır-ve-yaz) ile yapılır, planlamadan sonra state başkasınca değişirse hiçbir şey yazılmaz
//! ve `{"ok": false}` döner. Döngü bağı `sidebind.rs` (dilim 76; yalnız `--apply`).
use crate::gate::{project_for_session, GateEnv};
use crate::storewrite::StoreWriter;
use crate::tickpost::{remember, transient_of, JOURNAL_KINDS};
use cops_procscan::procfs::{OwnProc, ProcFs};
use cops_state::Json;
use cops_steward_core::identity::LOCAL_HOST_NAME;
use cops_steward_core::pyc;
use cops_steward_core::types::{Action, Config, Project, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

type Doc = Map<String, Value>;

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

// ── Bash aracı kabuğu tespiti ─────────────────────────────────────────────────────────────────────────────────────────

/// py `_SHELL_COMMS`.
pub const SHELL_COMMS: [&str; 4] = ["bash", "sh", "zsh", "dash"];
/// py `BG_SHELL_REPORT_SECONDS`: bu yaştan büyük arka plan kabuğu adıyla bildirilir.
pub const BG_SHELL_REPORT_SECONDS: f64 = 1800.0;

/// py `_shell_command(argv)`: `... && eval '<komut>'` biçiminde `eval` sonrası, yoksa tüm satır; 160 karakter.
pub fn shell_command(argv: &[String]) -> String {
    let line = argv.join(" ");
    let cmd = match line.rfind(" eval ") {
        Some(i) => &line[i + 6..],
        None => line.as_str(),
    };
    let cmd = pyc::strip_chars(pyc::strip(cmd), "'\"");
    pyc::head(cmd, 160).to_string()
}

/// Bir çocuk sürecin psutil görünümü. `None` alan = okunamadı (psutil istisnası): `name`/`argv` okunamayan çocuk atlanır,
/// `create_time` okunamayanın yaşı 0 sayılır.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcChild {
    pub name: Option<String>,
    pub argv: Option<Vec<String>>,
    /// epoch sn
    pub create_time: Option<f64>,
}

/// `psutil.Process(pid).children()` (DOĞRUDAN çocuklar). `Err` = süreç yok/okunamadı (py `psutil.Error`/`OSError`/`ValueError`).
pub trait ProcTree {
    fn children(&mut self, pid: i64) -> Result<Vec<ProcChild>, String>;
}

/// py `bg_shells(pid, now)`: claude sürecinin DOĞRUDAN çocuğu olan, Bash aracının başlattığı kabuklar (`bash -c source
/// .../shell-snapshots/...`): `[(komut, yaş sn)]`. Okunamazsa `[]`.
pub fn bg_shells(tree: &mut dyn ProcTree, pid: i64, now: f64) -> Vec<(String, f64)> {
    let Ok(kids) = tree.children(pid) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for c in kids {
        let (Some(argv), Some(name)) = (&c.argv, &c.name) else {
            continue;
        };
        if !SHELL_COMMS.contains(&name.as_str())
            || !argv.iter().any(|a| a.contains("shell-snapshots"))
        {
            continue;
        }
        let age = match c.create_time {
            Some(t) => (now - t).max(0.0),
            None => 0.0,
        };
        out.push((shell_command(argv), age));
    }
    out
}

/// py `bg_shell_running(pid)`: Bash aracı kabuğu var mı. Okunamazsa `false`.
pub fn bg_shell_running(tree: &mut dyn ProcTree, pid: i64, now: f64) -> bool {
    !bg_shells(tree, pid, now).is_empty()
}

/// py `long_bg_shells(sessions, min_age)`: yerel oturumların `min_age`den eski arka plan kabukları `[(oturum, komut, yaş sn)]`.
/// `sessions` = `(ad, pid)`; `pid <= 0` atlanır.
pub fn long_bg_shells(
    tree: &mut dyn ProcTree,
    sessions: &[(String, i64)],
    min_age: f64,
    now: f64,
) -> Vec<(String, String, f64)> {
    let mut out = Vec::new();
    for (name, pid) in sessions {
        if *pid <= 0 {
            continue;
        }
        out.extend(
            bg_shells(tree, *pid, now)
                .into_iter()
                .filter(|(_, age)| *age >= min_age)
                .map(|(cmd, age)| (name.clone(), cmd, age)),
        );
    }
    out
}

/// Gerçek süreç ağacı: `/proc` (kök enjekte edilebilir), YALNIZ bu kullanıcının süreçleri (`ProcFs` gerçek uid süzer; başka
/// kullanıcının çocuğu görünmez). Sahiplik/`starttime` doğrulaması `cops-procscan` içinde.
pub struct ProcFsTree {
    proc: ProcFs,
    tck: f64,
}

impl ProcFsTree {
    pub fn new(proc_root: &Path, uid: u32, clk_tck: u64) -> Self {
        ProcFsTree {
            proc: ProcFs::new(proc_root, uid),
            tck: clk_tck.max(1) as f64,
        }
    }

    /// Canlı makine yapılandırması (`/proc`, gerçek uid, `sysconf(_SC_CLK_TCK)`).
    pub fn from_procscan(cfg: &cops_procscan::Config) -> Self {
        Self::new(&cfg.proc_root, cfg.uid, cfg.clk_tck)
    }
}

/// psutil `name()`: 15 karaktere kesilmiş `comm`, `cmdline[0]`ın dosya adı onunla başlıyorsa tamamlanır.
fn proc_name(comm: &[u8], argv: Option<&Vec<String>>) -> String {
    let name = String::from_utf8_lossy(comm).into_owned();
    let chars: usize = comm
        .utf8_chunks()
        .map(|c| c.valid().chars().count() + c.invalid().len())
        .sum();
    if chars < 15 {
        return name;
    }
    match argv
        .and_then(|a| a.first())
        .and_then(|a| a.rsplit('/').next())
    {
        Some(f) if f.starts_with(&name) => f.to_owned(),
        _ => name,
    }
}

fn is_child_of(p: &OwnProc, pid: i64) -> Option<(Vec<u8>, u64)> {
    let (comm, st) = p.try_comm_stat().ok().flatten()?;
    (i64::from(st.ppid) == pid).then_some((comm, st.starttime))
}

impl ProcTree for ProcFsTree {
    fn children(&mut self, pid: i64) -> Result<Vec<ProcChild>, String> {
        let (own, _) = self
            .proc
            .own_processes_checked()
            .map_err(|e| e.to_string())?;
        let boot = self.proc.boot_time().map(|b| b as f64);
        let mut out = Vec::new();
        for p in own {
            let Some((comm, start)) = is_child_of(&p, pid) else {
                continue;
            };
            let argv = p.try_cmdline().ok();
            out.push(ProcChild {
                name: argv.as_ref().map(|a| proc_name(&comm, Some(a))),
                argv,
                create_time: boot.map(|b| b + start as f64 / self.tck),
            });
        }
        Ok(out)
    }
}

// ── ortak girdiler ────────────────────────────────────────────────────────────────────────────────────────────────────

/// Yan adımların dışarıya açtığı kapılar.
pub struct SidePorts<'a> {
    /// `_apply(a, cfg, projects, world)` (gerçekte `apply::apply` + `RealEffects`).
    pub apply: &'a mut dyn FnMut(&Action) -> Value,
    /// `_notify(cfg, text)`.
    pub notify: &'a mut dyn FnMut(&str) -> bool,
    /// `web_ws.notify_status_changed()`.
    pub status_changed: &'a mut dyn FnMut(),
    /// `diag_log(ad, **alanlar)`.
    pub diag: &'a mut dyn FnMut(&str, Value),
}

/// Bir yan adımın girdileri.
pub struct SideCtx<'a> {
    pub store: &'a StoreWriter,
    /// `steward_config(sid)`
    pub cfg: &'a Config,
    /// `time.time()`
    pub now: f64,
}

fn build_world(store: &StoreWriter, cfg: &Config, state: &Doc) -> Result<World, String> {
    let reader = store.reader();
    let settings = reader.settings()?;
    let index = reader.ownership_index(&settings)?;
    // py `_world(sid, cfg, 0, index)`: tur başlatma hakkı 0
    Ok(reader.world(&store.sid_str(), cfg, &index, state, Some(0)))
}

// ── pasif tarama ──────────────────────────────────────────────────────────────────────────────────────────────────────

/// py `_passive_scan_inner(sid, views=...)`: değnekçi KAPALIYKEN proje oturumlarının yanıtlarındaki STEWARD-ASK/-ROUTINE/-BLOCKED/
/// -IDEA satırları soru/fikir olarak KAYDEDİLİR; oturuma hiçbir şey gönderilmez. Dönüş `{"ok", "recorded"}` (hata: `{"ok": false, "error"}`).
pub fn passive_scan(c: &SideCtx<'_>, views: &[SessionView], ports: &mut SidePorts<'_>) -> Value {
    match passive_inner(c, views, ports) {
        Ok(v) => v,
        Err(e) => {
            (ports.diag)(
                "steward_passive_scan_crashed",
                json!({"sid": c.store.sid_str(), "error": e}),
            );
            json!({"ok": false, "error": e})
        }
    }
}

/// py `_replay_journal(kinds=...)`: önceki tick/tarama yarıda kaldıysa ya da kayıt geçici hatayla düştüyse 'bekliyor' girdilerini
/// bir kez uygula. `kinds`: kapalı kimliğin taraması yalnız soru/fikir yazar. Dönen: uygulanan sayısı.
pub fn replay_journal(
    store: &StoreWriter,
    now: f64,
    kinds: &[&str],
    apply: &mut dyn FnMut(&Action) -> Value,
) -> Result<usize, String> {
    let mut n = 0;
    let entries = store
        .reader()
        .state(&store.sid_str())?
        .get("act_journal")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for e in &entries {
        let get = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let kind = get("kind");
        if !kinds.contains(&kind.as_str()) {
            continue;
        }
        let payload = e
            .get("payload")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let a = Action::new(&kind, &get("name"), get("reason"), payload);
        let text: String = a
            .payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .chars()
            .take(2000)
            .collect();
        let dup = kind == "idea"
            && store
                .reader()
                .ideas(&store.sid_str())?
                .iter()
                .any(|i| i.text == text && i.source == a.name);
        let res = if dup {
            json!({"ok": true, "skipped": "duplicate"})
        } else {
            apply(&a)
        };
        store.log(
            "action_replayed",
            vec![
                ("kind", Json::from(kind.as_str())),
                ("name", Json::from(a.name.as_str())),
                ("ok", Json::from(res.get("ok").is_some_and(pyc::truthy))),
            ],
            now,
        );
        let _ = store.journal_settle(&a, &get("id"), transient_of(&res), now);
        n += 1;
    }
    Ok(n)
}

fn passive_inner(
    c: &SideCtx<'_>,
    views: &[SessionView],
    ports: &mut SidePorts<'_>,
) -> Result<Value, String> {
    let store = c.store;
    let sid = store.sid_str();
    let reader = store.reader();
    let projects = reader.projects(&sid)?;
    if projects.is_empty() && sid != "default" {
        return Ok(json!({"ok": true, "recorded": 0}));
    }
    let mut state = reader.state(&sid)?;
    let world = build_world(store, c.cfg, &state)?;
    if state.contains_key("act_journal") {
        replay_journal(store, c.now, &["ask_user", "idea"], &mut *ports.apply)?;
        state = reader.state(&sid)?;
    }
    let (actions, mut new_state) =
        cops_steward_core::tour::plan_markers(views, &projects, &state, c.cfg, Some(&world), c.now)
            .map_err(|e| format!("plan_markers: {e:?}"))?;
    // 'bekliyor' girdileri state ile AYNI yazımda: servis arada durursa soru kaybolmaz
    let entries = cops_steward_core::compose::journal_entries(&actions, c.now);
    if !entries.is_empty() {
        let mut all = new_state
            .get("act_journal")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        all.extend(entries);
        new_state.insert("act_journal".into(), Value::Array(all));
    }
    store.commit_plan(&state, &new_state)?;
    let mut recorded = 0i64;
    for a in &actions {
        let res = (ports.apply)(a);
        if JOURNAL_KINDS.contains(&a.kind.as_str()) {
            let jid = cops_steward_core::compose::journal_id(a);
            let _ = store.journal_settle(a, &jid, transient_of(&res), c.now);
        }
        remember(store, a, &res, c.now);
        if res.get("ok").is_some_and(pyc::truthy) {
            recorded += 1;
        }
    }
    if recorded > 0 {
        store.log("passive_scan", vec![("n", Json::from(recorded))], c.now);
        (ports.status_changed)();
    }
    Ok(json!({"ok": true, "recorded": recorded}))
}

// ── kontrollü kapatma ─────────────────────────────────────────────────────────────────────────────────────────────────

/// `_shutdown_blockers` girdileri.
pub struct BlockerIn<'a> {
    pub views: &'a [SessionView],
    pub projects: &'a IndexMap<String, Project>,
    pub world: &'a World,
    pub cfg: &'a Config,
    /// `sj.load_jobs(paths)` (okunamadıysa `Err`: yalnız varaka denetimi düşer, kabuk denetimi sürer)
    pub jobs: Result<Vec<Doc>, String>,
    /// `{s.name: s.pid for s in find_sessions(measure_cpu=False)}` (yerel oturumlar; `Err` = taranamadı -> boş)
    pub pids: Result<HashMap<String, i64>, String>,
    /// `inst_mod.get_instance(name)["blueprint"]`
    pub blueprint_of: &'a dyn Fn(&str) -> Option<String>,
    pub now: f64,
}

/// py `_shutdown_blockers`: kapatmada "iş bitti" sayılmaması gereken oturumlar `{oturum: neden}` (projesinin AÇIK varaka işi ya da
/// yerel claude'un arka plan kabuğu var). Sessizlik tek başına yetmez: oturum işin sonucunu bekliyor olabilir.
pub fn shutdown_blockers(
    b: &BlockerIn<'_>,
    tree: &mut dyn ProcTree,
    diag: &mut dyn FnMut(&str, Value),
) -> IndexMap<String, String> {
    let mut open_by_project: HashMap<String, i64> = HashMap::new();
    match &b.jobs {
        Ok(jobs) => {
            for j in jobs.iter().filter(|j| cops_steward_core::jobs::is_open(j)) {
                let p = j
                    .get("project")
                    .filter(|v| pyc::truthy(v))
                    .map(pyc::str_of)
                    .unwrap_or_default();
                *open_by_project.entry(p).or_insert(0) += 1;
            }
        }
        Err(e) => diag("steward_shutdown_blockers_jobs_failed", json!({"error": e})),
    }
    let empty: HashSet<String> = HashSet::new();
    let env = GateEnv {
        sid: &b.cfg.sid,
        cfg: b.cfg,
        role: "",
        world: b.world,
        projects: b.projects,
        known_hosts: &empty,
        fresh_auto: &empty,
        fresh_human: &empty,
        blueprint_of: b.blueprint_of,
        now: b.now,
    };
    let no_pids = HashMap::new();
    let pids = b.pids.as_ref().unwrap_or(&no_pids);
    let mut out = IndexMap::new();
    for v in b.views {
        if !v.running {
            continue;
        }
        let open = project_for_session(&env, &v.name)
            .and_then(|p| open_by_project.get(&p.name))
            .copied()
            .filter(|n| *n > 0);
        if let Some(n) = open {
            out.insert(v.name.clone(), format!("open varaka job ({n})"));
        } else if v.host == LOCAL_HOST_NAME
            && pids
                .get(&v.name)
                .is_some_and(|pid| bg_shell_running(tree, *pid, b.now))
        {
            out.insert(
                v.name.clone(),
                "background shell command running".to_string(),
            );
        }
    }
    out
}

/// py `_quota_skip_waiting(sid, v)`: sert kota kapatması onay/girdi kutusunda bekleyen oturumu atlar: yalnız kayıt.
pub fn quota_skip_waiting(store: &StoreWriter, v: &SessionView, now: f64) {
    let mut f: Vec<(&str, Json)> = vec![
        ("name", Json::from(v.name.as_str())),
        ("reason", Json::from(v.waiting_for.as_str())),
    ];
    if v.host != LOCAL_HOST_NAME {
        f.push(("host", Json::from(v.host.as_str())));
    }
    store.log("quota_stop_skipped_waiting", f, now);
}

/// `state.shutdown` SÜREN bir kapatma ise kaydı (py `sd0 and not sd0.get("done")`). Sözlük olmayan değer burada "yok"tur;
/// [`shutdown_tick`] onu hata sayar.
pub fn running_shutdown(state: &Doc) -> Option<&Doc> {
    state
        .get("shutdown")
        .and_then(Value::as_object)
        .filter(|sd| !sd.is_empty() && !sd.get("done").is_some_and(pyc::truthy))
}

/// Tam kapatma başlayınca döngü kapatılmıştı; kimlik yeniden açıksa (`steward up`) kapatma İPTAL edilir (kısmi kapatmada döngü
/// zaten açık kalır).
pub fn reopened(cfg: &Config, sd: &Doc) -> bool {
    cfg.enabled && !sd.get("only").is_some_and(pyc::truthy)
}

/// İptal yazımı (oturuma dokunmaz).
pub fn cancel_shutdown(c: &SideCtx<'_>, sd: &Doc) -> Result<(), String> {
    let mut cancelled = sd.clone();
    cancelled.insert("done".into(), Value::from(c.now));
    cancelled.insert("cancelled".into(), Value::Bool(true));
    c.store.edit_state(|st| {
        st.insert("shutdown".into(), Value::Object(cancelled));
    })?;
    c.store.log("shutdown_cancelled", vec![], c.now);
    Ok(())
}

/// Kapatmanın kapsamında uzak host'lu proje varsa nedeni: uzak devir/durdurma Rust'ta bağlı değil (`apply`: `unbound: remote
/// session action`), adım üç denemede `ho_failed` olur ve oturum açık kalırdı.
pub fn shutdown_unsupported(sd: &Doc, projects: &IndexMap<String, Project>) -> Option<String> {
    let only: HashSet<String> = sd
        .get("only")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(pyc::str_of)
        .collect();
    projects
        .values()
        .any(|p| !p.host.is_empty() && (only.is_empty() || only.contains(&p.name)))
        .then(|| {
            "süren kapatma (state.shutdown) uzak host'lu proje içeriyor: uzak devir/durdurma Rust'ta bağlı değil"
                .to_string()
        })
}

/// `shutdown_tick` ek girdileri.
pub struct ShutdownIn<'a> {
    pub views: &'a [SessionView],
    pub jobs: Result<Vec<Doc>, String>,
    pub pids: Result<HashMap<String, i64>, String>,
    pub blueprint_of: &'a dyn Fn(&str) -> Option<String>,
}

/// py `_shutdown_tick_inner(sid, views)`: süren kapatmayı bir adım ilerlet. `Ok(None)` = kapatma yok/bitmiş (ya da yeniden açılış
/// nedeniyle İPTAL edildi). Eylemler `ports.apply` ile (observe kipi ATLANIR: sahip açıkça kapatıyor). Python istisnaları `Err`.
pub fn shutdown_tick(
    c: &SideCtx<'_>,
    inp: ShutdownIn<'_>,
    tree: &mut dyn ProcTree,
    ports: &mut SidePorts<'_>,
) -> Result<Option<Value>, String> {
    let store = c.store;
    let sid = store.sid_str();
    let reader = store.reader();
    let now = c.now;
    let state0 = reader.state(&sid)?;
    let sd0: Doc = match state0.get("shutdown") {
        Some(v) if !pyc::truthy(v) => return Ok(None),
        None => return Ok(None),
        Some(Value::Object(o)) => o.clone(),
        Some(other) => {
            return Err(format!(
                "'{}' object has no attribute 'get'",
                pyc::repr_value(other)
            ))
        }
    };
    if sd0.get("done").is_some_and(pyc::truthy) {
        return Ok(None);
    }
    if reopened(c.cfg, &sd0) {
        cancel_shutdown(c, &sd0)?;
        return Ok(None);
    }
    let projects = reader.projects(&sid)?;
    let world = build_world(store, c.cfg, &state0)?;
    let blockers = shutdown_blockers(
        &BlockerIn {
            views: inp.views,
            projects: &projects,
            world: &world,
            cfg: c.cfg,
            jobs: inp.jobs,
            pids: inp.pids,
            blueprint_of: inp.blueprint_of,
            now,
        },
        tree,
        &mut *ports.diag,
    );
    let (actions, mut sd, mut done) = cops_steward_core::closing::plan_shutdown(
        inp.views,
        &projects,
        &sd0,
        c.cfg,
        now,
        Some(&world),
        &blockers,
    )
    .map_err(|e| format!("plan_shutdown: {e:?}"))?;
    for a in &actions {
        let res = (ports.apply)(a);
        remember(store, a, &res, now);
        let res_map = res.as_object().cloned().unwrap_or_default();
        let it = sd
            .get_mut("items")
            .and_then(Value::as_object_mut)
            .and_then(|items| items.get_mut(&a.name))
            .and_then(Value::as_object_mut);
        if let Some(it) = it {
            let retry =
                cops_steward_core::closing::shutdown_note_result(it, &a.kind, &res_map, now)
                    .map_err(|e| format!("shutdown_note_result: {e:?}"))?;
            if retry {
                done = false; // eylem başarısız: adım bir sonraki tick'te yeniden denenir
            }
        }
    }
    let is_only = sd.get("only").is_some_and(pyc::truthy);
    if done {
        sd.insert("done".into(), Value::from(now));
        if is_only {
            // kısmi kapatma fazı geri YÜKLEMEZ (sahip kararı 2026-10-29): açılmayı unutmasın diye uyar
            let pj = reader.projects(&sid)?;
            let left: Vec<Value> = sd
                .get("only")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|n| {
                    let n = pyc::str_of(n);
                    pj.get(&n).is_some_and(|p| p.phase == "paused")
                })
                .cloned()
                .collect();
            sd.insert("left_paused".into(), Value::Array(left));
        }
    }
    let stages = items_stages(&sd);
    {
        let sd_w = sd.clone();
        store.edit_state(move |st| {
            st.insert("shutdown".into(), Value::Object(sd_w));
        })?;
    }
    if done {
        let mut f: Vec<(&str, Json)> = vec![("items", jv(&Value::Object(stages.clone())))];
        let left_paused = sd.get("left_paused").filter(|v| pyc::truthy(v)).cloned();
        if let Some(lp) = &left_paused {
            f.push(("left_paused", jv(lp)));
            f.push((
                "hint",
                Json::from("paused kaldı; açmak için: py/cops steward set <ad> --phase planned (ya da panel)"),
            ));
        }
        store.log("shutdown_done", f, now);
        let mut left: Vec<(String, String)> = stages
            .iter()
            .map(|(n, s)| (n.clone(), pyc::str_of(s)))
            .filter(|(_, s)| matches!(s.as_str(), "busy_left" | "ho_timeout" | "ho_failed"))
            .collect();
        left.sort();
        if is_only && !left.is_empty() {
            // kısmi kapatmada açık kalanı sahip bilmeli (7 Ara edgeppr)
            let names: Vec<String> = left.iter().map(|(n, s)| format!("{n} ({s})")).collect();
            let head = if c.cfg.lang == "en" {
                format!("[{sid}] shutdown finished, still OPEN: ")
            } else {
                format!("[{sid}] kapatma bitti, AÇIK kalan oturum: ")
            };
            (ports.notify)(&format!("{head}{}", names.join(", ")));
        }
    }
    (ports.status_changed)();
    Ok(Some(
        json!({"ok": true, "done": done, "items": Value::Object(stages)}),
    ))
}

/// `{ad: öğe["stage"]}` (Python `i["stage"]`).
fn items_stages(sd: &Doc) -> Doc {
    sd.get("items")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(n, i)| (n.clone(), i.get("stage").cloned().unwrap_or(Value::Null)))
                .collect()
        })
        .unwrap_or_default()
}
