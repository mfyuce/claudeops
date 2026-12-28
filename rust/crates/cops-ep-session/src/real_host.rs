//! `exec::Host` GERÇEK uygulaması: yan etkilerin tek kapısı, mevcut Rust parçalarına bağlı (kopya yok):
//! kilit = `cops_providers::real::guard::GuardLock` (iç değişkenlik: `Mutex<Option<GuardLock>>`), tarama = `cops_procscan::find_sessions`
//! (`Proc`a çevrilir; `ep-term::SysProbe` ile aynı kaynak), açılış = enjekte [`Spawner`] (gerçek: [`DepsSpawner`] =
//! `cops_providers::spawn_exec::spawn_session`; canlı bağımlılıkları BU modül kurmaz, çağıran verir), bekleme =
//! `real::start::{wait_stable, died_within}` (`SessionScan` + `Clock`), kill = `kill::kill_session_and_parent` + `LibcOs` +
//! [`RealEnv`] (tam ad hedef; `pkill`/süreç ağacı YOK), güven diyaloğu = `trust::handle` + tmux.
//! Durum yazan metotlar `cops_state::instances::Instances` üzerinden; hazır işlevi olmayanlar (kota payı, `parent_closed`,
//! roster satırı geri alma) enjekte kapanışlardır: kurucuda verilmezse işlem YAPILMAZ ve `diag` günlüğüne
//! `real_host_unwired` düşer (sessiz varsayım yok, yeni kalıcı durum biçimi yok).
use crate::exec::{Host, KillResult as HostKill, Opened, SpawnErr};
use crate::kill::{kill_scanned, scanned_time, LibcOs};
use crate::real_env::RealEnv;
use crate::trust::{self, TrustIo};
use crate::Proc;
use cops_procscan::transcript::jsonl_path_for;
use cops_procscan::{find_sessions, owner_dialog, Config, CpuMode};
use cops_providers::real::diaglog::DiagLog;
use cops_providers::real::guard::GuardLock;
use cops_providers::real::start::{
    died_within, wait_stable, EARLY_DEATH_SECONDS, HANDOVER_PROC_WAIT_SECONDS, STABLE_SECONDS,
};
use cops_providers::spawn_exec::{
    spawn_session, Clock, Launcher, SessionScan, SpawnDeps, SpawnFailure, StartRequest, Started,
};
use cops_providers::Cli;
use cops_state::instances::{Instances, Launch};
use cops_state::{Json, StateDocs};
use cops_tmux::{MaskGuard, Tmux};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// `kill_session_and_parent(grace=KILL_GRACE_SECONDS)`.
const KILL_GRACE_SECS: f64 = 10.0;
/// `trust_dialog.handle(wait=20, step=1, calm_polls=3)`.
const TRUST_WAIT: f64 = 20.0;
const TRUST_STEP: f64 = 1.0;
const TRUST_CALM_POLLS: u32 = 3;
/// `handover._FIRST_PROMPT_CALM`: art arda bu kadar hazır ekran görülmeden yazılmaz.
const FIRST_PROMPT_CALM: u32 = 3;

/// `spawn_session` sınırı (testte sahte; gerçek: [`DepsSpawner`]).
pub trait Spawner {
    fn spawn(&self, req: &StartRequest) -> Result<Started, SpawnFailure>;
}

/// Gerçek [`Spawner`]: canlı bağımlılıklar (`SpawnDeps`, `Launcher`) dışarıdan verilir.
pub struct DepsSpawner<'a> {
    pub deps: SpawnDeps<'a>,
    pub launcher: Launcher,
}

impl Spawner for DepsSpawner<'_> {
    fn spawn(&self, req: &StartRequest) -> Result<Started, SpawnFailure> {
        spawn_session(&self.deps, &self.launcher, req)
    }
}

/// `(ad, sid)` taraması: [`SessionScan`] gerçek uygulaması, YAN ETKİSİZ (agy kimliği öğrenmez/yazmaz; bekleme yalnız adlara bakar).
/// Tarama düştüyse (süreç tablosu okunamadı) `None`.
pub struct ProcfsScan(pub Config);

impl SessionScan for ProcfsScan {
    fn live_sessions(&self, _preview: bool) -> Option<Vec<(String, Option<String>)>> {
        let scan = find_sessions(&self.0, CpuMode::Skip);
        if scan.diag.proc_root_error.is_some() {
            return None;
        }
        Some(scan.sessions.into_iter().map(|s| (s.name, s.sid)).collect())
    }
}

/// Ada göre çağrılan enjekte kapanış.
pub type NameHook = Box<dyn Fn(&str) + Send + Sync>;

/// Enjekte kapanışlar (hazır işlevi olmayan yan etkiler).
#[derive(Default)]
pub struct Hooks {
    /// `ucli_cost.release(name)` (ucli dışı = no-op; çağıran gerçek `CostLedger`ı bağlar).
    pub release_quota: Option<NameHook>,
    /// `web_agents.parent_closed(name)`.
    pub parent_closed: Option<NameHook>,
    /// adopt'un eklediği roster.tsv + models.tsv satırlarını geri al (varsayılan: `Roster::remove`).
    pub forget_roster_rows: Option<NameHook>,
}

impl Hooks {
    /// `release_quota` = gerçek `CostLedger::release` (başlatma başarısızsa payı hemen geri verir; payı olmayan ad için no-op).
    /// `parent_closed` bilerek bağlanmaz: `web_agents` (ucli çocuk ajanlar) Rust'a C6c'de taşınınca bağlanır.
    pub fn with_ledger(ledger: std::sync::Arc<cops_providers::real::ledger::CostLedger>) -> Hooks {
        Hooks {
            release_quota: Some(Box::new(move |n| ledger.release(n))),
            ..Hooks::default()
        }
    }
}

/// Günlük kancası: `(olay, alanlar)`.
pub type NoteSink<'a> = dyn Fn(&str, &[(&str, Value)]) + 'a;

/// `tmux_submit_pending(name, text, tries, wait)` TEK kopya (`RealHost::submit_pending` ve steward-engine devir portu): gönderimden sonra metin
/// giriş kutusunda KALDIYSA Enter'ı yeniden bas. Yalnız kutudaki yazılı metin KENDİ metnimizse (ilk satırın ilk 24 karakteri ya da
/// `[Pasted text`) tuş gider; kutu yoksa, okunamazsa ya da başkasının metniyse HİÇBİR ŞEY gönderilmez. `false` = denemelerden sonra
/// hâlâ gönderilmemiş. `sleep`/`note` çağıranın saati ve günlüğü.
pub fn submit_pending_with(
    tmux: &Tmux,
    name: &str,
    text: &str,
    tries: u32,
    wait: f64,
    sleep: &dyn Fn(f64),
    note: &NoteSink<'_>,
) -> bool {
    let head: String = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(24).collect())
        .unwrap_or_default();
    for attempt in 0..=tries {
        sleep(wait);
        let typed = tmux
            .snapshot(name)
            .ok()
            .and_then(|s| cops_tmux::input_box(&s.text))
            .map(|b| b.typed);
        let ours = match &typed {
            Some(t) => t.contains("[Pasted text") || (!head.is_empty() && t.contains(&head)),
            None => false,
        };
        if !ours {
            return true;
        }
        if attempt < tries {
            if let Err(e) = tmux.send_special_key(name, "Enter", MaskGuard::RefuseMasked) {
                note(
                    "submit_pending_failed",
                    &[
                        ("name", Value::from(name)),
                        ("error", Value::from(format!("{e:?}"))),
                    ],
                );
            }
        }
    }
    false
}

pub struct RealHost<'a> {
    guard_path: Option<PathBuf>,
    lock: Mutex<Option<GuardLock>>,
    scan_cfg: Config,
    tmux: Tmux,
    env: RealEnv,
    spawner: Box<dyn Spawner + 'a>,
    wait_scan: Box<dyn SessionScan + 'a>,
    clock: Box<dyn Clock + 'a>,
    docs: &'a StateDocs,
    diag: Option<&'a DiagLog>,
    hooks: Hooks,
    /// `spawn`dan dönen monoton an (erken ölüm penceresi spawn'dan ölçülür).
    t_spawn: Mutex<Option<f64>>,
    /// Bekçi iş parçacıkları (uzun yaşayan süreçte bırakılır; burada tutulur ki bırakma bilinçli olsun).
    watchdogs: Mutex<Vec<cops_providers::spawn_exec::Watchdog>>,
    send_settle: Duration,
    /// `set_cli_opts` ile verilen doğrulanmış `cli_opts` (spawn + mark_started tüketir, `None` ile temizlenir).
    cli_opts: Mutex<Option<serde_json::Map<String, Value>>>,
    /// Son `scan`ın kimlikleri: (pid, ad) -> başlangıç zamanı. `kill` bununla pid yeniden kullanımını yakalar.
    scanned: Mutex<HashMap<(u32, String), f64>>,
}

impl<'a> RealHost<'a> {
    /// `guard_path` None = canlı `guard.lock` (`cops_state::paths::guard_lock()`); testler geçici yol verir.
    /// `tmux` = süreçlerin açıldığı soket (canlı: `Tmux::cops()`), `scan_cfg` = tarama yapılandırması.
    pub fn new(
        tmux: Tmux,
        scan_cfg: Config,
        spawner: Box<dyn Spawner + 'a>,
        wait_scan: Box<dyn SessionScan + 'a>,
        clock: Box<dyn Clock + 'a>,
        docs: &'a StateDocs,
    ) -> Self {
        let env = RealEnv::new(tmux.clone(), Some(scan_cfg.clone()));
        RealHost {
            guard_path: None,
            lock: Mutex::new(None),
            scan_cfg,
            tmux,
            env,
            spawner,
            wait_scan,
            clock,
            docs,
            diag: None,
            hooks: Hooks::default(),
            t_spawn: Mutex::new(None),
            watchdogs: Mutex::new(vec![]),
            send_settle: Duration::ZERO,
            cli_opts: Mutex::new(None),
            scanned: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_guard_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.guard_path = Some(path.into());
        self
    }

    pub fn with_diag(mut self, diag: &'a DiagLog) -> Self {
        self.diag = Some(diag);
        self
    }

    pub fn with_hooks(mut self, hooks: Hooks) -> Self {
        self.hooks = hooks;
        self
    }

    /// `send_keys` metinle Enter arasındaki bekleme (codex `input_settle_delay`; `send_text` en az kendi yapıştırma beklemesini uygular).
    /// `tmux_submit_pending(name, text, tries, wait)`: gönderimden sonra metin giriş kutusunda KALDIYSA Enter'ı yeniden bas.
    /// Yalnız kutudaki yazılı metin KENDİ metnimizse (ilk satırın ilk 24 karakteri ya da `[Pasted text`) tuş gider; kutu yoksa,
    /// okunamazsa ya da başkasının metniyse HİÇBİR ŞEY gönderilmez. `false` = denemelerden sonra hâlâ gönderilmemiş.
    pub fn submit_pending(&self, name: &str, text: &str, tries: u32, wait: f64) -> bool {
        submit_pending_with(
            &self.tmux,
            name,
            text,
            tries,
            wait,
            &|secs| self.clock.sleep(secs),
            &|event, fields| self.note(event, fields),
        )
    }

    pub fn with_send_settle(mut self, d: Duration) -> Self {
        self.send_settle = d;
        self
    }

    /// `handover._first_prompt_screen`: "" = tanınan BOŞ giriş kutusu, diyalog ve süren tur yok; dolu = neden.
    fn first_prompt_screen(&self, name: &str, cli: Cli) -> String {
        let Ok(snap) = self.tmux.snapshot(name) else {
            return "no_pane".into();
        };
        let text = cops_tmux::strip_ansi(&snap.text);
        if let Some(kind) = trust::classify_kind(&text) {
            return format!("dialog:{kind}");
        }
        let Some(b) = cops_tmux::input_box(&snap.text) else {
            return "not_ready".into();
        };
        if !b.typed.replace('❯', "").trim().is_empty() {
            return "input_not_empty".into();
        }
        if cli.screen_busy(&text) {
            "busy".into()
        } else {
            String::new()
        }
    }

    /// `handover._first_prompt_blocker`: süreç kaydı/transkript, ardından ekran; denetlenemiyorsa da dolu döner.
    fn first_prompt_blocker(&self, name: &str, cli: &str) -> String {
        let scan = find_sessions(&self.scan_cfg, CpuMode::Skip);
        if scan.diag.proc_root_error.is_some() {
            return "unverified".into();
        }
        let live: Vec<_> = scan.sessions.iter().filter(|s| s.name == name).collect();
        if live.is_empty() {
            return "unverified".into();
        }
        for s in live {
            let why = match s.sid.as_deref().filter(|x| !x.is_empty()) {
                Some(sid) => {
                    let why = owner_dialog::open_dialog_reason(
                        &self.scan_cfg,
                        cli,
                        &s.cwd,
                        Some(sid),
                        s.pid,
                    );
                    // `strict=True`: açılamayan transkript "diyalog yok" sayılmaz.
                    let unreadable = why.is_empty()
                        && jsonl_path_for(&self.scan_cfg, &s.cwd, Some(sid))
                            .is_some_and(|p| p.is_file() && std::fs::File::open(&p).is_err());
                    if unreadable {
                        "unreadable".into()
                    } else {
                        why
                    }
                }
                None => {
                    let waiting = owner_dialog::session_waiting_for(&self.scan_cfg, s.pid);
                    if waiting.is_empty() {
                        String::new()
                    } else {
                        format!("session:{waiting}")
                    }
                }
            };
            if !why.is_empty() {
                return why;
            }
        }
        self.first_prompt_screen(name, Cli::parse(cli))
    }

    fn first_prompt_failed(&self, name: &str, cli: &str, reason: String) -> String {
        self.note(
            "first_prompt_not_sent",
            &[
                ("name", Value::from(name)),
                ("cli", Value::from(cli)),
                ("reason", Value::from(reason.as_str())),
            ],
        );
        reason
    }

    fn note(&self, event: &str, fields: &[(&str, Value)]) {
        if let Some(d) = self.diag {
            d.log(event, fields);
        }
    }

    fn unwired(&self, what: &str, name: &str) {
        self.note(
            "real_host_unwired",
            &[("hook", Value::from(what)), ("name", Value::from(name))],
        );
    }
}

fn pair<'a>(a: &'a [(String, String)], k: &str) -> &'a str {
    a.iter()
        .find(|(x, _)| x == k)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

/// Python `str()` biçiminde gelen değer: `None` ya da boş = yok.
fn opt(a: &[(String, String)], k: &str) -> Option<String> {
    let v = pair(a, k);
    if v.is_empty() || v == "None" {
        None
    } else {
        Some(v.to_string())
    }
}

fn flag(a: &[(String, String)], k: &str) -> bool {
    pair(a, k) == "True"
}

/// `Call::Spawn` çiftlerinden [`StartRequest`]. Python `str(dict)` olan `cli_opts`/`mcp_server` metni ayrıştırılamaz:
/// `mcp_server` `None` dışı REDDEDİLİR; `cli_opts` `None` dışıysa uygulayıcının `set_cli_opts` ile verdiği yapısal değer
/// ZORUNLUDUR (yoksa red: sessizce atlanmaz).
fn request_of(
    a: &[(String, String)],
    cli_opts: Option<serde_json::Map<String, Value>>,
) -> Result<StartRequest, String> {
    if opt(a, "mcp_server").is_some() {
        return Err("real_host: mcp_server değeri desteklenmiyor (yalnız None)".to_string());
    }
    let opts = if opt(a, "cli_opts").is_some() {
        match cli_opts {
            Some(m) if !m.is_empty() => Some(m),
            _ => {
                return Err(
                    "real_host: cli_opts değeri set_cli_opts olmadan desteklenmiyor".to_string(),
                )
            }
        }
    } else {
        None
    };
    let mut r = StartRequest::new(pair(a, "name"), pair(a, "cwd"), pair(a, "model"));
    r.cli_opts = opts;
    r.display = opt(a, "display");
    if let Some(v) = opt(a, "permission_mode") {
        r.permission_mode = v;
    }
    if let Some(v) = opt(a, "effort") {
        r.effort = v;
    }
    if let Some(v) = opt(a, "cli") {
        r.cli = v;
    }
    r.force_new = flag(a, "force_new");
    r.dry_run = flag(a, "dry_run");
    r.hidden = flag(a, "hidden");
    r.prompt = opt(a, "prompt");
    r.resume_id = opt(a, "resume_id");
    Ok(r)
}

struct TmuxTrust<'t> {
    tmux: &'t Tmux,
    name: &'t str,
    clock: &'t dyn Clock,
    diag: Option<&'t DiagLog>,
}

impl TrustIo for TmuxTrust<'_> {
    fn capture(&self, name: &str) -> Option<String> {
        self.tmux.capture(name, 0).ok()
    }
    fn send_key(&self, name: &str, key: &str) -> bool {
        self.tmux
            .send_special_key(name, key, MaskGuard::RefuseMasked)
            .is_ok()
    }
    fn send_raw(&self, name: &str, text: &str) -> bool {
        self.tmux
            .send_raw(name, text, MaskGuard::RefuseMasked)
            .is_ok()
    }
    fn strip(&self, text: &str) -> String {
        cops_tmux::strip_ansi(text)
    }
    fn log(&self, event: &str, name: &str) {
        if let Some(d) = self.diag {
            d.log(event, &[("name", Value::from(name))]);
        }
    }
    /// Oturum (tam ad) hâlâ var mı.
    fn alive(&self) -> bool {
        self.tmux.has_session(self.name).unwrap_or(false)
    }
    fn sleep(&self, secs: f64) {
        self.clock.sleep(secs);
    }
}

impl Host for RealHost<'_> {
    fn lock(&self, timeout_secs: f64) -> Result<(), String> {
        let mut slot = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            // Aynı süreçte ikinci flock kendi kendini zaman aşımına kadar bekletirdi.
            return Err("guard.lock bu uygulayıcıda zaten tutuluyor".into());
        }
        let t = Duration::from_secs_f64(timeout_secs.max(0.0));
        let got = match &self.guard_path {
            Some(p) => GuardLock::acquire_at(p, t),
            None => GuardLock::acquire(t),
        };
        match got {
            Ok(l) => {
                *slot = Some(l);
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    }

    fn unlock(&self) {
        // Düşen `GuardLock` tanıtıcıyı kapatır = kilit bırakılır.
        drop(self.lock.lock().unwrap_or_else(|e| e.into_inner()).take());
    }

    fn host_session(&self, pid: u32, name: &str) -> Option<String> {
        self.tmux.host_pane(pid, name).map(|h| h.session)
    }

    fn scan(&self) -> Vec<Proc> {
        let sessions = find_sessions(&self.scan_cfg, CpuMode::Skip).sessions;
        *self.scanned.lock().unwrap_or_else(|e| e.into_inner()) = sessions
            .iter()
            .filter_map(|s| {
                let at = scanned_time(s.proc_id?.start_time)?;
                Some(((s.pid, s.name.clone()), at))
            })
            .collect();
        sessions
            .into_iter()
            .map(|s| Proc {
                base: cops_procscan::session::base_name(&s.name).to_string(),
                name: s.name,
                pid: s.pid,
                cwd: s.cwd,
                cli: s.cli,
                sid: s.sid.unwrap_or_default(),
                model: s.model.unwrap_or_default(),
            })
            .collect()
    }

    fn spawn(&self, args: &[(String, String)]) -> Result<String, SpawnErr> {
        let pending = self
            .cli_opts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let req = request_of(args, pending).map_err(SpawnErr::Other)?;
        match self.spawner.spawn(&req) {
            Ok(started) => {
                *self.t_spawn.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(self.clock.monotonic());
                if let Some(w) = started.watchdog {
                    self.watchdogs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(w);
                }
                Ok(started.kind)
            }
            Err(f) => Err(match f.web_refusal() {
                Some(v) => SpawnErr::Refused(json_of(&v)),
                // Python genel hata yolu: `"<sınıf>: <metin>"` (`SpawnFailure::web_refusal` belgesi).
                None => SpawnErr::Other(match &f {
                    SpawnFailure::Error { class, message } => format!("{class}: {message}"),
                    other => other.to_string(),
                }),
            }),
        }
    }

    fn trust(&self, name: &str, registered: bool) -> String {
        let io = TmuxTrust {
            tmux: &self.tmux,
            name,
            clock: &*self.clock,
            diag: self.diag,
        };
        trust::handle(
            &io,
            name,
            registered,
            TRUST_WAIT,
            TRUST_STEP,
            TRUST_CALM_POLLS,
        )
        .as_str()
        .to_string()
    }

    fn wait_open(&self, name: &str) -> Opened {
        if !wait_stable(
            &*self.wait_scan,
            &*self.clock,
            name,
            HANDOVER_PROC_WAIT_SECONDS,
            STABLE_SECONDS,
        ) {
            return Opened::NoProc;
        }
        let t0 = self
            .t_spawn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or_else(|| self.clock.monotonic());
        let left = EARLY_DEATH_SECONDS - (self.clock.monotonic() - t0);
        if died_within(&*self.wait_scan, &*self.clock, name, left) {
            Opened::DiedEarly
        } else {
            Opened::Yes
        }
    }

    fn wait_stable(&self, name: &str) -> bool {
        wait_stable(
            &*self.wait_scan,
            &*self.clock,
            name,
            HANDOVER_PROC_WAIT_SECONDS,
            STABLE_SECONDS,
        )
    }

    fn kill(&self, pid: u32, name: &str) -> HostKill {
        let scanned = self
            .scanned
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(pid, name.to_string()))
            .copied();
        kill_scanned(&LibcOs, &self.env, pid, KILL_GRACE_SECS, name, scanned)
    }

    fn parent_closed(&self, name: &str) {
        match &self.hooks.parent_closed {
            Some(f) => f(name),
            None => self.unwired("parent_closed", name),
        }
    }

    fn send_keys(&self, name: &str, text: &str) {
        // Otomatik enjeksiyon: parola istemi ya da bilinmeyen durumda GÖNDERME (kapalı yön). Hata `diag`a düşer.
        if let Err(e) = self
            .tmux
            .send_text(name, text, self.send_settle, MaskGuard::RefuseMasked)
        {
            self.note(
                "send_keys_failed",
                &[
                    ("name", Value::from(name)),
                    ("error", Value::from(format!("{e:?}"))),
                ],
            );
        }
    }

    fn release_quota(&self, name: &str) {
        match &self.hooks.release_quota {
            Some(f) => f(name),
            None => self.unwired("release_quota", name),
        }
    }

    fn mark_started(&self, name: &str, cli: &str, model: &str, mode: &str, effort: &str) {
        let l = Launch {
            cli: cli.into(),
            model: model.into(),
            permission_mode: mode.into(),
            effort: effort.into(),
            cli_opts: self
                .cli_opts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|m| m.iter().map(|(k, v)| (k.clone(), json_of(v))).collect())
                .unwrap_or_default(),
        };
        if let Err(e) = Instances::new(self.docs).mark_started(name, &l) {
            self.note(
                "mark_started_failed",
                &[
                    ("name", Value::from(name)),
                    ("error", Value::from(e.to_string())),
                ],
            );
        }
    }

    fn forget_instance(&self, name: &str) {
        if let Err(e) = Instances::new(self.docs).forget(name) {
            self.note(
                "forget_instance_failed",
                &[
                    ("name", Value::from(name)),
                    ("error", Value::from(e.to_string())),
                ],
            );
        }
    }

    /// Planlayıcı adopt kaydını açılıştan ÖNCE yazar (`Plan.undo` ile geri alınabilir); başarıda yazılacak ek bir şey yok.
    fn commit_record(&self, _name: &str) {}

    fn log(&self, event: &str) {
        self.note(event, &[]);
    }

    fn diag(&self, event: &str, fields: Vec<(&'static str, Value)>) {
        self.note(event, &fields);
    }

    fn forget_roster_rows(&self, name: &str) {
        match &self.hooks.forget_roster_rows {
            Some(f) => f(name),
            None => {
                use cops_state::roster::{Roster, Tsv};
                let res = Roster::new(self.docs).lock().and_then(|g| {
                    g.remove(Tsv::Roster, name)?;
                    g.remove(Tsv::Models, name)
                });
                if let Err(e) = res {
                    self.note(
                        "forget_roster_rows_failed",
                        &[("error", serde_json::json!(e.to_string()))],
                    );
                }
            }
        }
    }

    fn sleep(&self, secs: f64) {
        self.clock.sleep(secs);
    }

    fn registered(&self, name: &str) -> bool {
        // Python `get_instance(name) is not None`: değeri `null` olan kayıt da "yok".
        !matches!(Instances::new(self.docs).get(name), None | Some(Json::Null))
    }

    /// `handover._send_first_prompt`: hazır ekran en çok `timeout_secs` beklenir; diyalog, parola istemi, taslak ya da
    /// tanınmayan ekrana tuş basılmaz.
    fn send_first_prompt(&self, name: &str, cli: &str, text: &str, timeout_secs: f64) -> String {
        let provider = Cli::parse(cli);
        let end = self.clock.monotonic() + timeout_secs;
        let (mut calm, mut why) = (0u32, "not_ready".to_string());
        loop {
            let mut seen = self.first_prompt_screen(name, provider);
            calm = if seen.is_empty() { calm + 1 } else { 0 };
            if seen.is_empty() && calm >= FIRST_PROMPT_CALM {
                seen = self.first_prompt_blocker(name, cli);
                if seen.is_empty() {
                    break;
                }
                calm = 0;
            }
            if !seen.is_empty() {
                why = seen;
            }
            if self.clock.monotonic() >= end {
                return self.first_prompt_failed(name, cli, why);
            }
            self.clock.sleep(1.0);
        }
        let payload = provider.prepare_input(text);
        let settle = self
            .send_settle
            .max(Duration::from_secs_f64(provider.input_settle_delay()));
        if self
            .tmux
            .send_text(name, &payload, settle, MaskGuard::RefuseMasked)
            .is_err()
        {
            return self.first_prompt_failed(name, cli, "send_failed".into());
        }
        if !self.submit_pending(name, &payload, 3, 1.0) {
            return self.first_prompt_failed(name, cli, "left_in_input_box".into());
        }
        String::new()
    }

    fn set_cli_opts(&self, opts: Option<serde_json::Map<String, Value>>) {
        *self.cli_opts.lock().unwrap_or_else(|e| e.into_inner()) = opts;
    }
}

/// `serde_json::Value` -> `cops_state::Json` (sıra `Value`nun elindeki sıradır).
fn json_of(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => Json::Int(i),
            (None, _) if n.is_u64() => Json::BigInt(n.to_string()),
            (None, f) => Json::Float(f.unwrap_or(f64::NAN)),
        },
        Value::String(s) => Json::Str(s.clone()),
        Value::Array(a) => Json::Array(a.iter().map(json_of).collect()),
        Value::Object(o) => Json::Object(o.iter().map(|(k, v)| (k.clone(), json_of(v))).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cops_state::{Backend, StateDir, TestEnv};
    use std::cell::RefCell;
    use std::process::Command;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex as StdMutex};

    /// Sahte saat: `sleep` monoton ilerletir, gerçek bekleme yok.
    struct FakeClock(StdMutex<f64>);
    impl Clock for FakeClock {
        fn monotonic(&self) -> f64 {
            *self.0.lock().unwrap()
        }
        fn sleep(&self, secs: f64) {
            *self.0.lock().unwrap() += secs;
        }
    }

    /// Sahne: `present(t)` saat `t`de oturum var mı.
    struct FakeScan {
        clock: Arc<FakeClock>,
        present: Box<dyn Fn(f64) -> bool>,
    }
    impl SessionScan for FakeScan {
        fn live_sessions(&self, _p: bool) -> Option<Vec<(String, Option<String>)>> {
            let t = *self.clock.0.lock().unwrap();
            if (self.present)(t) {
                Some(vec![("sess".into(), None)])
            } else {
                Some(vec![])
            }
        }
    }
    struct ArcClock(Arc<FakeClock>);
    impl Clock for ArcClock {
        fn monotonic(&self) -> f64 {
            self.0.monotonic()
        }
        fn sleep(&self, s: f64) {
            self.0.sleep(s)
        }
    }

    struct FakeSpawner {
        seen: RefCell<Vec<StartRequest>>,
        out: RefCell<Option<Result<Started, SpawnFailure>>>,
    }
    impl Spawner for FakeSpawner {
        fn spawn(&self, req: &StartRequest) -> Result<Started, SpawnFailure> {
            self.seen.borrow_mut().push(req.clone());
            self.out.borrow_mut().take().unwrap()
        }
    }

    struct Rig {
        env: TestEnv,
        socket: String,
        tmpdir: tempfile::TempDir,
    }
    impl Rig {
        fn new(tag: &str) -> Rig {
            Rig {
                env: TestEnv::new().unwrap(),
                socket: format!("cops-test-rh-{tag}-{}", std::process::id()),
                tmpdir: tempfile::tempdir().unwrap(),
            }
        }
        fn docs(&self) -> StateDocs {
            StateDocs::isolated(
                StateDir::at(self.env.dir().root()),
                Some(Backend::Files),
                "",
            )
            .with_logger(|_| {})
        }
        fn tmux(&self) -> Tmux {
            Tmux::with_socket(self.socket.clone()).tmpdir(self.tmpdir.path())
        }
        fn cfg(&self) -> Config {
            // Boş sahte /proc: gerçek süreçler görünmez.
            let root = self.env.root().join("fakeproc");
            std::fs::create_dir_all(&root).unwrap();
            let mut c = Config::for_dirs(self.env.root(), self.env.dir().root());
            c.proc_root = root;
            c
        }
        fn tm(&self, args: &[&str]) {
            let _ = Command::new("tmux")
                .arg("-L")
                .arg(&self.socket)
                .args(args)
                .env("TMUX_TMPDIR", self.tmpdir.path())
                .output();
        }
        fn host<'a>(
            &self,
            docs: &'a StateDocs,
            spawner: FakeSpawner,
            clock: Arc<FakeClock>,
            present: Box<dyn Fn(f64) -> bool>,
        ) -> RealHost<'a> {
            RealHost::new(
                self.tmux(),
                self.cfg(),
                Box::new(spawner),
                Box::new(FakeScan {
                    clock: clock.clone(),
                    present,
                }),
                Box::new(ArcClock(clock)),
                docs,
            )
            .with_guard_path(self.env.root().join("guard.lock"))
        }
    }
    impl Drop for Rig {
        fn drop(&mut self) {
            // Yalnız KENDİ özel soketimizin sunucusu.
            self.tm(&["kill-server"]);
        }
    }

    fn spawner_ok(kind: &str) -> FakeSpawner {
        FakeSpawner {
            seen: RefCell::new(vec![]),
            out: RefCell::new(Some(Ok(Started {
                kind: kind.into(),
                watchdog: None,
            }))),
        }
    }
    fn clock() -> Arc<FakeClock> {
        Arc::new(FakeClock(StdMutex::new(100.0)))
    }

    #[test]
    fn lock_is_exclusive_and_released() {
        let rig = Rig::new("lock");
        let docs = rig.docs();
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        h.lock(1.0).unwrap();
        assert!(h.lock(1.0).is_err()); // aynı uygulayıcıda ikinci alma
                                       // başka tutucu (ayrı tanıtıcı) varken zaman aşımı hata metni
        h.unlock();
        let other =
            GuardLock::acquire_at(&rig.env.root().join("guard.lock"), Duration::from_secs(1))
                .unwrap();
        let e = h.lock(0.0).unwrap_err();
        assert!(e.contains("guard.lock"), "{e}");
        drop(other);
        h.lock(1.0).unwrap();
        h.unlock();
        h.lock(1.0).unwrap(); // bırakılmış
        h.unlock();
    }

    #[test]
    fn spawn_maps_args_and_records_time() {
        let rig = Rig::new("spawn");
        let docs = rig.docs();
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        let a: Vec<(String, String)> = [
            ("name", "sess"),
            ("cwd", "/tmp/x"),
            ("model", "m"),
            ("display", ":0"),
            ("permission_mode", "auto"),
            ("effort", "medium"),
            ("force_new", "True"),
            ("cli", "claude"),
            ("hidden", "False"),
            ("cli_opts", "None"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(h.spawn(&a).unwrap(), "new");
        assert!(h.t_spawn.lock().unwrap().is_some());
        // cli_opts dolu ama set_cli_opts yok: reddedilir, spawn çağrılmaz
        let mut b = a.clone();
        b.iter_mut().find(|(k, _)| k == "cli_opts").unwrap().1 = "{'a': 1}".into();
        assert!(matches!(h.spawn(&b), Err(SpawnErr::Other(_))));
        // yapısal cli_opts verilince StartRequest'e taşınır; boş/yok = red
        let mut m = serde_json::Map::new();
        m.insert("service".into(), Value::from("evren"));
        let r = request_of(&b, Some(m.clone())).unwrap();
        assert_eq!(r.cli_opts, Some(m));
        assert!(request_of(&b, Some(serde_json::Map::new())).is_err());
        assert!(request_of(&b, None).is_err());
        assert_eq!(request_of(&a, None).unwrap().cli_opts, None);
        // set_cli_opts + mark_started: kayda yazılır (Launch.cli_opts)
        let mut m2 = serde_json::Map::new();
        m2.insert("service".into(), Value::from("evren"));
        h.set_cli_opts(Some(m2));
        assert!(h.cli_opts.lock().unwrap().is_some());
        h.set_cli_opts(None);
        assert!(h.cli_opts.lock().unwrap().is_none());
    }

    #[test]
    fn mark_started_writes_cli_opts_from_set_cli_opts() {
        let rig = Rig::new("optsrec");
        let docs = rig.docs();
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        let mut m = serde_json::Map::new();
        m.insert("service".into(), Value::from("evren"));
        for n in ["p_aj1", "p_aj2"] {
            Instances::new(&docs)
                .record(
                    n,
                    &cops_state::instances::NewInstance {
                        cwd: "/tmp".into(),
                        origin: "agent".into(),
                        launch: Launch {
                            cli: "ucli".into(),
                            ..Launch::default()
                        },
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        h.set_cli_opts(Some(m));
        h.mark_started("p_aj1", "ucli", "m", "auto", "medium");
        let rec = Instances::new(&docs).get("p_aj1").expect("kayıt yazılmalı");
        let text = format!("{rec:?}");
        assert!(
            text.contains("service") && text.contains("evren"),
            "cli_opts kayda yazılmalı: {text}"
        );
        // temizlenince sonraki kayıt boş cli_opts yazar
        h.set_cli_opts(None);
        h.mark_started("p_aj2", "ucli", "m", "auto", "medium");
        let rec2 = format!("{:?}", Instances::new(&docs).get("p_aj2").unwrap());
        assert!(!rec2.contains("evren"));
    }

    #[test]
    fn spawn_failure_maps_to_other() {
        let rig = Rig::new("spawnerr");
        let docs = rig.docs();
        let sp = FakeSpawner {
            seen: RefCell::new(vec![]),
            out: RefCell::new(Some(Err(SpawnFailure::Error {
                class: "OSError".into(),
                message: "x".into(),
            }))),
        };
        let h = rig.host(&docs, sp, clock(), Box::new(|_| true));
        let a = vec![("name".to_string(), "sess".to_string())];
        assert_eq!(h.spawn(&a), Err(SpawnErr::Other("OSError: x".into())));
    }

    #[test]
    fn wait_open_yes_noproc_diedearly_with_fake_clock() {
        let rig = Rig::new("wait");
        let docs = rig.docs();
        // hep var: 5 sn kesintisiz sonra, erken ölüm penceresi (10 - geçen) boyunca da var => Yes
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        *h.t_spawn.lock().unwrap() = Some(100.0);
        assert_eq!(h.wait_open("sess"), Opened::Yes);
        // hiç belirmez => NoProc (25 sn dolunca)
        let c = clock();
        let h = rig.host(&docs, spawner_ok("new"), c.clone(), Box::new(|_| false));
        assert_eq!(h.wait_open("sess"), Opened::NoProc);
        assert!(*c.0.lock().unwrap() >= 125.0);
        // 100..=106 var, sonra ölür: sabitlendi (5 sn) ama 10 sn içinde kayboldu => DiedEarly
        let c = clock();
        let h = rig.host(&docs, spawner_ok("new"), c.clone(), Box::new(|t| t < 107.0));
        *h.t_spawn.lock().unwrap() = Some(100.0);
        assert_eq!(h.wait_open("sess"), Opened::DiedEarly);
        // adopt yolu: erken ölüm izlemesi YOK
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|t| t < 107.0));
        assert!(h.wait_stable("sess"));
    }

    #[test]
    fn scan_converts_procscan_sessions_empty_proc() {
        let rig = Rig::new("scan");
        let docs = rig.docs();
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        assert!(h.scan().is_empty()); // sahte boş /proc
    }

    #[test]
    fn instance_state_methods_use_cops_state() {
        let rig = Rig::new("inst");
        let docs = rig.docs();
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        assert!(!h.registered("sess"));
        // kayıt yokken mark_started/forget hata vermez, kayıt oluşturmaz
        h.mark_started("sess", "claude", "m", "auto", "medium");
        h.forget_instance("sess");
        assert!(!h.registered("sess"));
        Instances::new(&docs)
            .record(
                "sess",
                &cops_state::instances::NewInstance {
                    cwd: "/tmp".into(),
                    origin: "test".into(),
                    launch: Launch {
                        cli: "claude".into(),
                        ..Launch::default()
                    },
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(h.registered("sess"));
        h.mark_started("sess", "claude", "opus", "auto", "high");
        let rec = Instances::new(&docs).get("sess").unwrap();
        assert_eq!(
            rec.as_object().unwrap().get("model"),
            Some(&Json::Str("opus".into()))
        );
        h.forget_instance("sess");
        let rec = Instances::new(&docs).get("sess").unwrap();
        assert_eq!(
            rec.as_object().unwrap().get("forgotten"),
            Some(&Json::Bool(true))
        );
    }

    #[test]
    fn hooks_unwired_do_nothing_and_wired_are_called() {
        let rig = Rig::new("hooks");
        let docs = rig.docs();
        let n = Arc::new(AtomicU32::new(0));
        let (a, b, c) = (n.clone(), n.clone(), n.clone());
        let h = rig
            .host(&docs, spawner_ok("new"), clock(), Box::new(|_| true))
            .with_hooks(Hooks {
                release_quota: Some(Box::new(move |_| {
                    a.fetch_add(1, Ordering::SeqCst);
                })),
                parent_closed: Some(Box::new(move |_| {
                    b.fetch_add(10, Ordering::SeqCst);
                })),
                forget_roster_rows: Some(Box::new(move |_| {
                    c.fetch_add(100, Ordering::SeqCst);
                })),
            });
        h.release_quota("x");
        h.parent_closed("x");
        h.forget_roster_rows("x");
        assert_eq!(n.load(Ordering::SeqCst), 111);
        let h2 = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        h2.release_quota("x"); // bağsız: panik yok
        h2.commit_record("x");
    }

    #[test]
    fn send_keys_and_kill_use_private_socket_exact_name() {
        let rig = Rig::new("kill");
        let docs = rig.docs();
        rig.tm(&["new-session", "-d", "-s", "foo", "sleep 300"]);
        rig.tm(&["new-session", "-d", "-s", "foobar", "sleep 300"]);
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        // olmayan pid: kill sinyal göndermez, already_dead
        assert_eq!(h.kill(0x7fff_fff0, "foo"), HostKill::AlreadyDead);
        // pane maskesi bilinmeyen/yok oturuma gönderim reddedilir, panik yok
        h.send_keys("nosuch", "hello");
        h.send_keys("foo", "hello");
    }

    #[test]
    fn submit_pending_true_without_input_box_and_never_presses_enter() {
        let rig = Rig::new("subp");
        let docs = rig.docs();
        rig.tm(&["new-session", "-d", "-s", "foo", "sleep 300"]);
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        // giriş kutusu yok (sleep paneli) ve olmayan oturum: kutu bulunamaz => tuş yok, true
        assert!(h.submit_pending("foo", "merhaba dünya", 3, 1.0));
        assert!(h.submit_pending("nosuch", "merhaba", 3, 1.0));
    }

    #[test]
    fn trust_none_when_session_absent() {
        let rig = Rig::new("trust");
        let docs = rig.docs();
        let h = rig.host(&docs, spawner_ok("new"), clock(), Box::new(|_| true));
        // tmux sunucusu yok: alive=false => "none", gerçek bekleme yok (sahte saat)
        assert_eq!(h.trust("nosuch", true), "none");
    }

    #[test]
    fn json_of_converts_types() {
        let v: Value = serde_json::from_str(r#"{"z":1,"a":[true,null,"s",1.5]}"#).unwrap();
        let j = json_of(&v);
        let o = j.as_object().unwrap();
        // Anahtar sırası `serde_json` özelliğine bağlı (`preserve_order` yalnız çalışma alanı birleşiminde); yalnız küme.
        let mut k: Vec<_> = o.keys().cloned().collect();
        k.sort();
        assert_eq!(k, ["a", "z"]);
    }
}
