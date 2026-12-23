//! C6c A3: ajan yaşam döngüsü (`web_agents.parent_closed` / `_stop_children` / `reap` / `_MISSES`; `docs/rs-ep-agents.md` §1.4).
//! Bağ YOK: gerçek iş parçacığı/zamanlayıcı kurulmaz; [`Scheduler::tick`] sahte saatle sınanır.
//!
//! Güvenlik (R2): çocuk HER ZAMAN tam adla ([`AgentOps::stop`] `exact=true` sözleşmesi) ve yalnız defterdeki
//! `children_of(üst)` adları durdurulur; `pkill`/süreç ağacı yok. R8: [`parent_closed`] `ucli_agents` ayarından bağımsızdır
//! ve ASLA fırlatmaz/panik etmez. R5: reaper çift çalışmasın diye [`ReapMode`] (`Off` | `Shadow` | `Active`): `Shadow`
//! yalnız günlüğe yazar, defter/oturum/token'a DOKUNMAZ.
//!
//! TBD#528 (a) (Python da düzeltildi, artık fark yok): `ops.stop` sonucu [`StopErr::Failed`] (istisna ya da `{ok:false}` sözlüğü)
//! ise çocuk işaretlenmez, sonraki reap yeniden dener; `NotRunning` (`error == "not_running"`) işaretlenir. Keşif
//! (`ops.sessions`) `parent_closed` içinde hata verirse HİÇBİR çocuk işaretlenmez ve token geçersiz kılınmaz (eskiden `_running`
//! boş kabul edilir, çocuklar `ops.stop` OLMADAN işaretlenirdi).

use crate::write::{stop_failure, AgentOps};
use crate::{enabled, AgentsEnv};
use cops_providers::pyjson::Py;
use cops_providers::real::agents::AgentRegistry;
use cops_providers::ucli;
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

/// `web_agents._REAP_MISSES`.
pub const REAP_MISSES: u32 = 2;
/// `start_reaper(interval=30.0)`.
pub const REAP_INTERVAL_SECONDS: f64 = 30.0;

/// Dış olgular (Python: `ag.*`, `ops.sessions`, `_cost_usd`, `time.time`, `diag_log`).
pub trait LifecycleEnv {
    fn registry(&self) -> &AgentRegistry;
    /// `ops.sessions()` adları; `Err` = keşif başarısız (reaper HİÇBİR üstü kapatmaz).
    fn sessions(&self) -> Result<HashSet<String>, String>;
    fn now(&self) -> f64;
    /// `_cost_usd(name)` (başarısızlıkta 0.0).
    fn cost_usd(&self, name: &str) -> f64;
    /// `ag.enabled()` (yalnız zamanlayıcı bakar; [`parent_closed`] bakmaz).
    fn enabled(&self) -> bool {
        true
    }
    /// `diag_log(event, **fields)`; alan değerleri metin.
    fn diag(&self, _event: &str, _fields: &[(&str, String)]) {}
}

/// [`AgentsEnv`] üstüne kurulu bağdaştırıcı (`RealAgentsEnv`). `sessions` hata vermez (keşif hatası zaten boş küme).
pub struct OnAgentsEnv<'a>(pub &'a dyn AgentsEnv);

impl LifecycleEnv for OnAgentsEnv<'_> {
    fn registry(&self) -> &AgentRegistry {
        self.0.registry()
    }
    fn sessions(&self) -> Result<HashSet<String>, String> {
        Ok(self.0.running())
    }
    fn now(&self) -> f64 {
        self.0.now()
    }
    fn cost_usd(&self, name: &str) -> f64 {
        crate::cost_usd(self.0, name)
    }
    fn enabled(&self) -> bool {
        enabled(self.0)
    }
}

/// `_MISSES`: üst oturum -> art arda "çalışmıyor" gözlemi (süreç belleği; tek sahip).
#[derive(Debug, Default)]
pub struct Misses(Mutex<HashMap<String, u32>>);

impl Misses {
    pub fn new() -> Misses {
        Misses::default()
    }
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, u32>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn get(&self, parent: &str) -> u32 {
        self.map().get(parent).copied().unwrap_or(0)
    }
    pub fn set(&self, parent: &str, n: u32) {
        self.map().insert(parent.to_string(), n);
    }
    pub fn clear(&self, parent: &str) {
        self.map().remove(parent);
    }
    fn bump(&self, parent: &str) -> u32 {
        let mut m = self.map();
        let n = m.entry(parent.to_string()).or_insert(0);
        *n = n.saturating_add(1);
        *n
    }
    /// Sıralı anlık görüntü (test/gözlem).
    pub fn snapshot(&self) -> Vec<(String, u32)> {
        let mut v: Vec<_> = self.map().iter().map(|(k, n)| (k.clone(), *n)).collect();
        v.sort();
        v
    }
}

fn rec_str<'a>(rec: &'a Py, key: &str) -> Option<&'a str> {
    rec.get(key).and_then(Py::as_str)
}

fn diag_stop_failed(env: &dyn LifecycleEnv, name: &str, why: &str) {
    env.diag(
        "ucli_agent_stop_failed",
        &[
            ("name", name.to_string()),
            ("error", why.chars().take(80).collect()),
        ],
    );
}

/// `_stop_children`: `Err` = Python'da yayılan istisna (defter yazımı), üst çağıran yakalar. `stopped` = işaretlenenler.
fn stop_children(
    env: &dyn LifecycleEnv,
    ops: &dyn AgentOps,
    parent: &str,
    reason: &str,
) -> Result<Vec<String>, String> {
    // TBD#528 (a)(2): keşif hatası = hata (Python gibi istisna yayılır): hiçbir çocuk işaretlenmez, token geçersiz kılınmaz
    let running = env.sessions()?;
    let mut stopped = Vec::new();
    for (name, rec) in env.registry().children_of(parent) {
        if rec_str(&rec, "status") == Some("stopped") {
            continue;
        }
        if running.contains(&name) {
            if let Some(why) = stop_failure(ops.stop(&name), || {
                env.sessions().map(|s| s.contains(&name))
            }) {
                diag_stop_failed(env, &name, &why);
                continue;
            }
        }
        env.registry().mark_stopped(&name, reason)?;
        stopped.push(name);
    }
    Ok(stopped)
}

fn parent_closed_inner(
    env: &dyn LifecycleEnv,
    ops: &dyn AgentOps,
    misses: &Misses,
    name: &str,
) -> Result<Vec<String>, String> {
    if ucli::is_child_name(name) {
        env.registry().mark_stopped(name, "stopped")?;
        return Ok(Vec::new());
    }
    let stopped = stop_children(env, ops, name, "parent_closed")?;
    env.registry().revoke_parent(name)?;
    misses.clear(name);
    if !stopped.is_empty() {
        env.diag(
            "ucli_agents_parent_closed",
            &[
                ("parent", name.to_string()),
                ("children", stopped.join(",")),
            ],
        );
    }
    Ok(stopped)
}

/// `parent_closed(name, ops)`: üst oturum kapatıldı. Çocuk adıysa yalnız işaretler; üstse canlı çocukları tam adla durdurur,
/// her birini `parent_closed` işaretler, token'ı geçersiz kılar, `_MISSES`i temizler. ASLA fırlatmaz/panik etmez.
pub fn parent_closed(
    env: &dyn LifecycleEnv,
    ops: &dyn AgentOps,
    misses: &Misses,
    name: &str,
) -> Vec<String> {
    match catch_unwind(AssertUnwindSafe(|| {
        parent_closed_inner(env, ops, misses, name)
    })) {
        Ok(Ok(v)) => v,
        Ok(Err(class)) => {
            env.diag(
                "ucli_agents_parent_close_failed",
                &[("parent", name.to_string()), ("error", class)],
            );
            Vec::new()
        }
        Err(_) => Vec::new(),
    }
}

/// Reaper kipi (R5: Python reaper ile çift çalışmayı önleyen tek anahtar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReapMode {
    /// Hiçbir şey yapma.
    Off,
    /// Kararları yalnız günlüğe yaz (`shadow_*` olayları); defter/oturum/token'a dokunma.
    Shadow,
    /// Python `reap` ile aynı eylemler.
    Active,
}

/// `reap` sonucu: `closed` = gerçekten kapatılanlar (Active), `would_close` = Shadow'da kapatılacak olanlar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReapOutcome {
    pub closed: Vec<String>,
    pub would_close: Vec<String>,
}

fn reap_inner(
    env: &dyn LifecycleEnv,
    ops: &dyn AgentOps,
    misses: &Misses,
    apply: bool,
    out: &mut ReapOutcome,
) -> Result<(), String> {
    let Ok(running) = env.sessions() else {
        return Ok(()); // keşif başarısız: "üst çalışmıyor" sanıp çocukları kapatma
    };
    let all = env.registry().all_children();
    if running.is_empty() && all.is_empty() {
        return Ok(());
    }
    let now = env.now();
    let mut by_parent: Vec<(String, Vec<(String, Py)>)> = Vec::new();
    for (n, r) in all {
        if rec_str(&r, "status") == Some("stopped") {
            continue;
        }
        let parent = r
            .get("parent")
            .map_or_else(|| "None".to_string(), Py::py_str);
        match by_parent.iter_mut().find(|(p, _)| *p == parent) {
            Some((_, kids)) => kids.push((n, r)),
            None => by_parent.push((parent, vec![(n, r)])),
        }
    }
    for (parent, kids) in by_parent {
        if running.contains(&parent) {
            misses.clear(&parent);
        } else if misses.bump(&parent) >= REAP_MISSES {
            if apply {
                out.closed.extend(parent_closed(env, ops, misses, &parent));
            } else {
                env.diag(
                    "ucli_agents_shadow_parent_closed",
                    &[("parent", parent.clone())],
                );
                out.would_close
                    .extend(kids.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>());
            }
            continue;
        }
        for (n, r) in kids {
            if !env.registry().is_live(&r, &running, &n, Some(now))? {
                if apply {
                    env.registry().mark_stopped(&n, "exited")?;
                } else {
                    env.diag("ucli_agents_shadow_exited", &[("name", n.clone())]);
                }
                continue;
            }
            let cap = py_float(r.get("max_cost_usd"))?;
            if cap > 0.0 && env.cost_usd(&n) >= cap {
                if apply {
                    if let Some(why) =
                        stop_failure(ops.stop(&n), || env.sessions().map(|s| s.contains(&n)))
                    {
                        diag_stop_failed(env, &n, &why);
                        continue;
                    }
                    env.registry().mark_stopped(&n, "cost_cap")?;
                    env.diag("ucli_agent_cost_cap", &[("name", n.clone())]);
                    out.closed.push(n);
                } else {
                    env.diag("ucli_agents_shadow_cost_cap", &[("name", n.clone())]);
                    out.would_close.push(n);
                }
            }
        }
    }
    Ok(())
}

/// `float(v or 0)` (hata: Python istisna sınıf adı).
fn py_float(v: Option<&Py>) -> Result<f64, String> {
    let Some(v) = v.filter(|v| v.truthy()) else {
        return Ok(0.0);
    };
    match v {
        Py::Bool(_) => Ok(1.0),
        Py::Int(i) => Ok(*i as f64),
        Py::Float(f) => Ok(*f),
        Py::BigInt(s) => s.parse().map_err(|_| "ValueError".to_string()),
        Py::Str(s) => cops_state::pycompat::strip(s)
            .parse()
            .map_err(|_| "ValueError".to_string()),
        _ => Err("TypeError".into()),
    }
}

/// `reap(ops)`: bir süpürme. Asla fırlatmaz/panik etmez; hata olunca o ana dek biriken `closed` döner (Python gibi).
/// `Off` boş sonuç; `Shadow` kapatma yapmaz ([`ReapOutcome::would_close`] + günlük).
pub fn reap(
    env: &dyn LifecycleEnv,
    ops: &dyn AgentOps,
    misses: &Misses,
    mode: ReapMode,
) -> ReapOutcome {
    let mut out = ReapOutcome::default();
    if mode == ReapMode::Off {
        return out;
    }
    let apply = mode == ReapMode::Active;
    match catch_unwind(AssertUnwindSafe(|| {
        reap_inner(env, ops, misses, apply, &mut out)
    })) {
        Ok(Ok(())) => {}
        Ok(Err(class)) => env.diag("ucli_agents_reap_failed", &[("error", class)]),
        Err(_) => {}
    }
    out
}

/// `web_agents._reap_tick` kapısı: ayar açık YA DA durdurulmamış çocuk kaydı var (yoksa USD tavanı ve üst kapanışı
/// ayar kapatılınca uygulanmaz).
pub fn should_reap(env: &dyn LifecycleEnv) -> bool {
    env.enabled()
        || env
            .registry()
            .all_children()
            .iter()
            .any(|(_, r)| rec_str(r, "status") != Some("stopped"))
}

/// 30 sn zamanlayıcı İSKELETİ (iş parçacığı YOK): Python döngüsü önce `sleep(interval)`, sonra `ag.enabled()` ise `reap`.
#[derive(Debug, Clone)]
pub struct Scheduler {
    interval: f64,
    next_due: f64,
}

impl Scheduler {
    /// `start`: başlangıç saati; ilk koşu `start + interval`.
    pub fn new(start: f64, interval: f64) -> Scheduler {
        Scheduler {
            interval,
            next_due: start + interval,
        }
    }
    /// Vakti geldiyse sonraki vakti `now + interval` yapar ve `true` döner (kaçırılan vakitler birikmez).
    pub fn due(&mut self, now: f64) -> bool {
        if now < self.next_due {
            return false;
        }
        self.next_due = now + self.interval;
        true
    }
    /// Sahte saatle sınanabilir adım: vakit gelmediyse ya da ajanlar kapalıysa/kip `Off` ise `None`.
    pub fn tick(
        &mut self,
        now: f64,
        env: &dyn LifecycleEnv,
        ops: &dyn AgentOps,
        misses: &Misses,
        mode: ReapMode,
    ) -> Option<ReapOutcome> {
        if !self.due(now) || !should_reap(env) || mode == ReapMode::Off {
            return None;
        }
        Some(reap(env, ops, misses, mode))
    }
}

/// Tek sahip paketi: `_MISSES` + kip + zamanlayıcı. `Arc` ile paylaşılır.
pub struct Lifecycle {
    pub misses: Misses,
    mode: AtomicU8,
    sched: Mutex<Scheduler>,
}

impl Lifecycle {
    pub fn new(start: f64, mode: ReapMode) -> Lifecycle {
        Lifecycle {
            misses: Misses::new(),
            mode: AtomicU8::new(mode as u8),
            sched: Mutex::new(Scheduler::new(start, REAP_INTERVAL_SECONDS)),
        }
    }
    pub fn mode(&self) -> ReapMode {
        match self.mode.load(Ordering::Relaxed) {
            1 => ReapMode::Shadow,
            2 => ReapMode::Active,
            _ => ReapMode::Off,
        }
    }
    pub fn set_mode(&self, mode: ReapMode) {
        self.mode.store(mode as u8, Ordering::Relaxed);
    }
    pub fn parent_closed(
        &self,
        env: &dyn LifecycleEnv,
        ops: &dyn AgentOps,
        name: &str,
    ) -> Vec<String> {
        parent_closed(env, ops, &self.misses, name)
    }
    pub fn tick(
        &self,
        now: f64,
        env: &dyn LifecycleEnv,
        ops: &dyn AgentOps,
    ) -> Option<ReapOutcome> {
        let mut s = self.sched.lock().unwrap_or_else(|p| p.into_inner());
        s.tick(now, env, ops, &self.misses, self.mode())
    }
}

/// `Hooks::parent_closed` için (`cops_ep_session::real_host::NameHook` ile aynı tür): `RealHost` bağında
/// `Hooks { parent_closed: Some(parent_closed_hook(..)), ..Hooks::with_ledger(l) }`. Asla panik etmez; ayardan bağımsız (R8).
pub fn parent_closed_hook(
    life: Arc<Lifecycle>,
    env: Arc<dyn LifecycleEnv + Send + Sync>,
    ops: Arc<dyn AgentOps + Send + Sync>,
) -> Box<dyn Fn(&str) + Send + Sync> {
    Box::new(move |name| {
        let _ = life.parent_closed(&*env, &*ops, name);
    })
}
