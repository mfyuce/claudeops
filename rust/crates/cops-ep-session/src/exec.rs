//! C5b/C5c UYGULAYICI (tasarım: docs/rs-ep-session.md §8). İSKELET: davranış yok, işlevler `unimplemented!`; kırmızı testler
//! `tests/executor.rs` (`#[ignore]`, sahte `Host` + sahte saat, gerçek süreç/tmux/canlı dizin YOK).
//! Planlayıcı (`Plan`) kararı verir, bu katman `Call` günlüğünü Python `_start/_stop`un yan etki sırasıyla çalıştırır.
//! Gerçek `Host` copsd bağında yazılır (cops-providers `real::start::start_locked`, `GuardLock`, `ProcScan`); burada yalnız sözleşme.
use crate::obj;
use crate::{Call, Plan, Proc, Undo};
use cops_state::Json;

const LOCK_SECS: f64 = 60.0;
const EARLY_DEATH_SECS: &str = "10";

/// `kill_session_and_parent` sonucu (`KillResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillResult {
    Clean,
    Forced,
    AlreadyDead,
}

/// `spawn_session` hatası.
#[derive(Debug, Clone, PartialEq)]
pub enum SpawnErr {
    /// `ValueError` (anahtar yok, ucli tavanı): açılış reddedilir, pay geri verilir, yanıt `refusal`.
    Refused(Json),
    /// Beklenmeyen (OSError vb.): genel hata yolu.
    Other(String),
}

/// Beklemenin sonucu (`start.rs` `Outcome` ile aynı anlam; kopya yazılmaz, bağda eşlenir).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    Yes,
    NoProc,
    DiedEarly,
}

/// Yan etkilerin TEK kapısı. Gerçek uygulama copsd'de; testte sahte. Her metot Python'daki tek çağrıya karşılık gelir
/// ve `Host::log` günlüğüne SIRAYLA düşer (Y6).
pub trait Host {
    /// `guard_lock(timeout=60)`: `Err(msg)` = `TimeoutError` metni. `Ok` ise `unlock` ZORUNLU (hata yolunda da).
    fn lock(&self, timeout_secs: f64) -> Result<(), String>;
    fn unlock(&self);
    /// `find_sessions(measure_cpu=False)` taze tarama (kilit İÇİNDE `_recheck_targets` için).
    fn scan(&self) -> Vec<Proc>;
    /// `tmux_host_pane(pid, name)`: süreç başka bir oturumun pane'indeyse o oturumun adı.
    fn host_session(&self, _pid: u32, _name: &str) -> Option<String> {
        None
    }
    /// `spawn_session(**kw)`; `Ok(kind)`.
    fn spawn(&self, args: &[(String, String)]) -> Result<String, SpawnErr>;
    /// Claude'a özgü güven diyaloğu (`trust_dialog.handle`): "none" | "handled" | "unregistered" ...
    fn trust(&self, name: &str, registered: bool) -> String;
    /// `_wait_stable(name, 25)` + (belirdiyse) `_died_within(name, 10 - geçen)`; sahte saatle koşar.
    fn wait_open(&self, name: &str) -> Opened;
    /// `kill_session_and_parent(pid, grace=10, name=)` (SIGTERM, 10 sn, SIGKILL; `pkill`/süreç ağacı YOK).
    fn kill(&self, pid: u32, name: &str) -> KillResult;
    fn parent_closed(&self, name: &str);
    fn send_keys(&self, name: &str, text: &str);
    /// `ucli_cost.release(name)` (ucli dışı = no-op).
    fn release_quota(&self, name: &str);
    /// `inst_mod.mark_started(name, cli, model, permission_mode, effort)`.
    fn mark_started(&self, name: &str, cli: &str, model: &str, mode: &str, effort: &str);
    /// `forget_instance(name)` (new-chat açılış başarısız).
    fn forget_instance(&self, name: &str);
    /// Adopt kaydı: yalnız açılış BAŞARILI olunca (planlayıcı kaydı önden yazıyor; bağda bölünür).
    fn commit_record(&self, name: &str);
    fn log(&self, event: &str);
    /// Alanlı tanılama olayı (Python `diag_log(olay, **alanlar)`: `start_begin/end`, `stop_begin/end`). Varsayılan no-op:
    /// yalnız gerçek uygulayıcı günlüğe yazar (parite sahteleri etkilenmez).
    fn diag(&self, _event: &str, _fields: Vec<(&'static str, serde_json::Value)>) {}
    /// roster.tsv + models.tsv'ye adopt'un eklediği iki satırı geri al (`Undo::Roster`).
    fn forget_roster_rows(&self, name: &str);
    /// `time.sleep` (adopt öldürme sonrası 6 sn); sahte saatte günlüğe düşer.
    fn sleep(&self, secs: f64);
    /// `_wait_stable(name, 25)` (erken ölüm izleme YOK; adopt Python'da yalnız bunu kullanır).
    fn wait_stable(&self, name: &str) -> bool {
        self.wait_open(name) == Opened::Yes
    }
    /// `inst_mod.get_instance(name) is not None` (taban düşüşünden çıkarır).
    fn registered(&self, name: &str) -> bool;
    /// Sonraki `spawn`/`mark_started` için DOĞRULANMIŞ `cli_opts` (Python `str(dict)` metni ayrıştırılamadığı için yapısal taşınır).
    /// `None` = temizle. Varsayılan no-op: `cli_opts` desteği olmayan uygulayıcılarda `None` dışı `Call::Spawn` `cli_opts` reddedilir.
    fn set_cli_opts(&self, _opts: Option<serde_json::Map<String, serde_json::Value>>) {}
    /// `handover._send_first_prompt(name, cli, text, timeout)` (C5): "" = gönderildi, dolu = gitmedi (neden; metin hiçbir
    /// yere yazılmaz). Varsayılan KAPALI yön: gönderemeyen uygulayıcı "gönderildi" diyemez.
    fn send_first_prompt(
        &self,
        _name: &str,
        _cli: &str,
        _text: &str,
        _timeout_secs: f64,
    ) -> String {
        "no_pane".into()
    }
}

/// Uygulayıcı yanıtı: planlayıcının başarı yanıtı + uygulama sonucu.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub reply: Json,
}

fn pair<'a>(a: &'a [(String, String)], k: &str) -> &'a str {
    a.iter()
        .find(|(x, _)| x == k)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

fn fail(msg: &str) -> Json {
    obj(vec![("ok", Json::Bool(false)), ("error", Json::from(msg))])
}

fn spawn_args(plan: &Plan) -> Option<&[(String, String)]> {
    plan.calls.iter().find_map(|c| match c {
        Call::Spawn(a) => Some(a.as_slice()),
        _ => None,
    })
}

/// Kilitli açılış (Python `_start` `with guard_lock` bloğu + sonrası). `Ok(kind)` yalnız `Opened::Yes`; `Err` hazır yanıt.
fn run_spawn(h: &dyn Host, lang: &str, a: &[(String, String)]) -> Result<String, Json> {
    let name = pair(a, "name");
    let cli = pair(a, "cli");
    // Python `_start`: kilitten ÖNCE iz bırakır (çökme anında "start_begin var, start_end yok" kanıtı).
    h.diag(
        "start_begin",
        vec![
            ("name", serde_json::Value::from(name)),
            ("fresh", serde_json::Value::Bool(pair(a, "fresh") == "True")),
            ("cli", serde_json::Value::from(cli)),
            ("model", serde_json::Value::from(pair(a, "model"))),
        ],
    );
    if let Err(m) = h.lock(LOCK_SECS) {
        return Err(fail(&m));
    }
    let kind = match h.spawn(a) {
        Ok(k) => k,
        Err(e) => {
            // Python: `with guard_lock` bloğu spawn hatasıyla ÇIKAR (kilit bırakılır), tanılama/kota/yanıt `except`te, kilidin DIŞINDA.
            h.unlock();
            let out = match e {
                SpawnErr::Refused(j) => {
                    h.log("start_refused");
                    h.release_quota(name);
                    j
                }
                SpawnErr::Other(m) => fail(&m),
            };
            return Err(out);
        }
    };
    let trust = if cli == "claude" {
        h.trust(name, !pair(a, "cwd").is_empty())
    } else {
        "none".to_string()
    };
    let opened = h.wait_open(name);
    h.unlock();
    h.diag(
        "start_end",
        vec![
            ("name", serde_json::Value::from(name)),
            ("kind", serde_json::Value::from(kind.as_str())),
            ("opened", serde_json::Value::Bool(opened == Opened::Yes)),
            ("trust", serde_json::Value::from(trust.as_str())),
        ],
    );
    let e = |k: &str, extra: &[(&str, &str)]| {
        let mut args = vec![("name", name), ("kind", kind.as_str())];
        args.extend_from_slice(extra);
        crate::err_in(lang, k, &args)
    };
    if trust == "unregistered" {
        h.release_quota(name); // TBD#490 (sahip): hata yolunda başlatma payı geri verilir (Python düzeltmesi copsdev'de)
        return Err(e("start_trust_unregistered", &[]));
    }
    match opened {
        Opened::DiedEarly => {
            h.release_quota(name);
            Err(e("start_died_early", &[("secs", EARLY_DEATH_SECS)]))
        }
        Opened::NoProc => {
            h.release_quota(name);
            Err(e("start_no_proc", &[]))
        }
        Opened::Yes => Ok(kind.clone()),
    }
}

fn kind_reply(kind: &str) -> Json {
    obj(vec![("ok", Json::Bool(true)), ("kind", Json::from(kind))])
}

/// `Call::Spawn` günlüğünü çalıştırır (`web._start` kilitli çekirdeği). `rec_is_instance`: başarıda `mark_started`.
pub fn apply_start(h: &dyn Host, lang: &str, plan: &Plan, rec_is_instance: bool) -> Applied {
    let Some(a) = spawn_args(plan) else {
        return Applied {
            reply: plan.reply.clone(),
        };
    };
    let reply = match run_spawn(h, lang, a) {
        Ok(kind) => {
            if rec_is_instance {
                h.mark_started(
                    pair(a, "name"),
                    pair(a, "cli"),
                    pair(a, "model"),
                    pair(a, "permission_mode"),
                    pair(a, "effort"),
                );
            }
            kind_reply(&kind)
        }
        Err(j) => j,
    };
    Applied { reply }
}

/// Kilit İÇİ yeniden çözüm (`_recheck_targets`): `None` = belirsiz ya da (`exact` iken) tam ad yok: HİÇBİR şey öldürülmez.
fn recheck(h: &dyn Host, name: &str, exact: bool) -> Option<Vec<Proc>> {
    let now = h.scan();
    let ex: Vec<Proc> = now.iter().filter(|p| p.name == name).cloned().collect();
    if !ex.is_empty() {
        return Some(ex);
    }
    if exact {
        return None;
    }
    let base: Vec<Proc> = now
        .into_iter()
        .filter(|p| p.base == name && !h.registered(&p.name))
        .collect();
    if base.len() > 1 {
        None
    } else {
        Some(base)
    }
}

/// Python `_spare_hosts`: aynı adda hem kabuk hem içinde elle açılmış CLI varsa Durdur YALNIZ içeridekini kapatır.
fn spare_hosts(h: &dyn Host, procs: Vec<Proc>) -> Vec<Proc> {
    if procs.len() < 2 {
        return procs;
    }
    let hosts: Vec<Option<String>> = procs
        .iter()
        .map(|p| h.host_session(p.pid, &p.name))
        .collect();
    procs
        .into_iter()
        .zip(&hosts)
        .filter(|(p, host)| host.is_some() || !hosts.iter().flatten().any(|s| *s == p.name))
        .map(|(p, _)| p)
        .collect()
}

/// Python `kill_session` sonuç sözcüğü (`clean`/`forced`/`already_dead`).
pub fn kill_word(r: KillResult) -> &'static str {
    match r {
        KillResult::Clean => "clean",
        KillResult::Forced => "forced",
        KillResult::AlreadyDead => "already_dead",
    }
}

/// `_stop` kilitli kısmı: kilit içi yeniden çözüm, yalnız yeniden çözülen pid'ler `kill`, kilit sonrası `parent_closed`.
pub fn apply_stop(h: &dyn Host, lang: &str, plan: &Plan, name: &str, exact: bool) -> Applied {
    // Python `_stop`: `stop_begin` kilitten önce, planlanan (kilit öncesi çözülen) pid'lerle.
    let pids: Vec<serde_json::Value> = plan
        .calls
        .iter()
        .filter_map(|c| match c {
            Call::Kill { pid, .. } => Some(serde_json::Value::from(*pid)),
            _ => None,
        })
        .collect();
    h.diag(
        "stop_begin",
        vec![
            ("name", serde_json::Value::from(name)),
            ("pids", serde_json::Value::Array(pids)),
        ],
    );
    if let Err(m) = h.lock(LOCK_SECS) {
        return Applied { reply: fail(&m) };
    }
    let Some(procs) = recheck(h, name, exact) else {
        h.unlock();
        let cands: Vec<String> = plan
            .calls
            .iter()
            .filter_map(|c| {
                if let Call::Kill { name, .. } = c {
                    Some(name.clone())
                } else {
                    None
                }
            })
            .collect();
        return Applied {
            reply: crate::err_in(
                lang,
                "ambiguous_name",
                &[("name", name), ("candidates", &cands.join(", "))],
            ),
        };
    };
    let procs = spare_hosts(h, procs);
    let results: Vec<Json> = procs
        .iter()
        .map(|p| Json::from(kill_word(h.kill(p.pid, &p.name))))
        .collect();
    h.unlock();
    h.diag(
        "stop_end",
        vec![
            ("name", serde_json::Value::from(name)),
            (
                "results",
                serde_json::Value::Array(
                    results
                        .iter()
                        .map(|r| serde_json::Value::from(r.as_str().unwrap_or("")))
                        .collect(),
                ),
            ),
        ],
    );
    for p in &procs {
        h.parent_closed(&p.name);
    }
    Applied {
        reply: obj(vec![
            ("ok", Json::Bool(true)),
            ("result", Json::Array(results)),
        ]),
    }
}

/// `_retire`/`_close_project`/`_stop_instance` süreç kolu: kilit, kilit İÇİ yeniden çözüm, `kill`, kilit bırak, (planda `ParentClosed`
/// varsa) `parent_closed`. `Err(yanıt)` = kilit alınamadı ya da belirsiz ad: HİÇBİR şey öldürülmedi, kayıt yazılmaz.
/// `apply_stop`tan farkı: `stop_begin/stop_end` tanı kayıtları YOK (Python bu işlevlerde yazmaz), yanıt gövdesi çağıranın.
pub fn apply_lifecycle_kills(
    h: &dyn Host,
    lang: &str,
    plan: &Plan,
    name: &str,
) -> Result<(), Json> {
    let planned: Vec<&str> = plan
        .calls
        .iter()
        .filter_map(|c| match c {
            Call::Kill { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    if planned.is_empty() {
        return Ok(());
    }
    let notify = plan
        .calls
        .iter()
        .any(|c| matches!(c, Call::ParentClosed(_)));
    if let Err(m) = h.lock(LOCK_SECS) {
        return Err(fail(&m));
    }
    let Some(procs) = recheck(h, name, false) else {
        h.unlock();
        return Err(crate::err_in(
            lang,
            "ambiguous_name",
            &[("name", name), ("candidates", &planned.join(", "))],
        ));
    };
    for p in &procs {
        h.kill(p.pid, &p.name);
    }
    h.unlock();
    if notify {
        for p in &procs {
            h.parent_closed(&p.name);
        }
    }
    Ok(())
}

/// new-chat ile `/api/diag/ask` ortak "kilitli yeniden aç" gövdesinin başarısızlık politikası (Python iki işlevde farklı `except` kolları).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reopen {
    /// `_new_chat`: kilit alınamadı / spawn reddedildi / spawn patladı = instance kaydı geri alınır.
    NewChat,
    /// `_diag_ask`: yalnız spawn reddi (`ValueError`) kaydı geri alır; kilit zaman aşımında kayıt KALIR, yakalanmayan istisna
    /// (`OSError`...) Python'da 500'dür (Rust yanıt gövdesi `ok:false`, kayıt kalır).
    Diag,
}

/// `lock` -> `spawn` -> `wait_stable` (güven diyaloğu, erken ölüm izleme, kota `release` YOK) -> `unlock`; açılmadıysa `newchat_start_failed`
/// ve instance kaydı KALIR (Geçmiş sekmesinden "Devam ettir").
fn reopen(h: &dyn Host, lang: &str, plan: &Plan, policy: Reopen) -> Applied {
    let Some(a) = spawn_args(plan) else {
        return Applied {
            reply: plan.reply.clone(),
        };
    };
    let name = pair(a, "name");
    if let Err(m) = h.lock(LOCK_SECS) {
        if policy == Reopen::NewChat {
            h.forget_instance(name);
        }
        return Applied { reply: fail(&m) };
    }
    let kind = match h.spawn(a) {
        Ok(k) => k,
        Err(e) => {
            h.unlock();
            let reply = match e {
                SpawnErr::Refused(j) => {
                    h.forget_instance(name);
                    j
                }
                SpawnErr::Other(m) => {
                    if policy == Reopen::NewChat {
                        h.forget_instance(name);
                    }
                    fail(&m)
                }
            };
            return Applied { reply };
        }
    };
    let opened = h.wait_stable(name);
    h.unlock();
    if !opened {
        return Applied {
            reply: crate::err_in(
                lang,
                "newchat_start_failed",
                &[("new_name", name), ("kind", &kind)],
            ),
        };
    }
    Applied {
        reply: kind_reply_named(&plan.reply, &kind),
    }
}

/// new-chat (Python `_new_chat`): bkz. [`reopen`]; kilit alınamadı ya da spawn reddedildi/patladı: instance kaydı geri alınır
/// (`forget_instance`).
pub fn apply_reopen(h: &dyn Host, lang: &str, plan: &Plan, _adopt: bool) -> Applied {
    reopen(h, lang, plan, Reopen::NewChat)
}

/// `web._DIAG_PROMPT_READY_SECONDS`.
const DIAG_PROMPT_READY_SECS: f64 = 30.0;

/// `/api/diag/ask` (Python `_diag_ask`): [`reopen`] + başarıda `diag_log("ask", name=, cli=)`. Kilit zaman aşımında kayıt KALIR
/// (Python `except TimeoutError` kaydı silmez); spawn reddinde (`ValueError`) kayıt silinir.
pub fn apply_diag_ask(h: &dyn Host, lang: &str, plan: &Plan) -> Applied {
    let applied = reopen(h, lang, plan, Reopen::Diag);
    if applied.reply.get("ok").is_some_and(Json::truthy) {
        if let Some(a) = spawn_args(plan) {
            // Kilit bırakıldıktan sonra (Python `_diag_ask`); yazılamazsa oturum ve kayıt KALIR.
            let text = pair(a, "first_prompt");
            if !text.is_empty() {
                let name = pair(a, "name");
                let reason =
                    h.send_first_prompt(name, pair(a, "cli"), text, DIAG_PROMPT_READY_SECS);
                if !reason.is_empty() {
                    return Applied {
                        reply: crate::err_in(
                            lang,
                            "diag_question_not_sent",
                            &[("name", name), ("reason", &reason)],
                        ),
                    };
                }
            }
            h.diag(
                "ask",
                vec![
                    ("name", serde_json::Value::from(pair(a, "name"))),
                    ("cli", serde_json::Value::from(pair(a, "cli"))),
                ],
            );
        }
    }
    applied
}

/// `plan.reply` aynen, yalnız `kind` spawn'dan.
fn kind_reply_named(base: &Json, kind: &str) -> Json {
    let mut r = base.clone();
    if let Json::Object(m) = &mut r {
        m.insert("kind".into(), Json::from(kind));
    }
    r
}

/// `_adopt` kilitli kısmı. Sıra: kuru çalıştırma `Spawn` (eski oturum ÖLDÜRÜLMEDEN; payı HER durumda geri ver) -> `lock` ->
/// kilit içi `_recheck_targets(old_name)` (belirsiz = `ambiguous_name`, boş = `not_running`, ikisinde de hiçbir şey ölmez) ->
/// `kill` -> (herhangi biri `already_dead` değilse) 6 sn bekleme -> gerçek `spawn` -> `wait_stable` -> `unlock`.
/// Açılmadıysa `adopt_reopen_failed` ve önden yazılan kayıt geri alınır; açıldıysa `commit_record`.
pub fn apply_adopt(h: &dyn Host, lang: &str, plan: &Plan, old_name: &str) -> Applied {
    let spawns: Vec<&Vec<(String, String)>> = plan
        .calls
        .iter()
        .filter_map(|c| {
            if let Call::Spawn(a) = c {
                Some(a)
            } else {
                None
            }
        })
        .collect();
    let (Some(dry), Some(real)) = (spawns.first(), spawns.last()) else {
        return Applied {
            reply: plan.reply.clone(),
        };
    };
    let new_name = pair(real, "name");
    let undo = |h: &dyn Host| match &plan.undo {
        Some(Undo::Instance(n)) => h.forget_instance(n),
        Some(Undo::Roster(n)) => h.forget_roster_rows(n),
        None => {}
    };
    let dry_res = h.spawn(dry);
    // Python: `except ValueError` tanılaması, ardından `finally` kota geri verme (sıra: log, release)
    if matches!(dry_res, Err(SpawnErr::Refused(_))) {
        h.log("adopt_preflight_refused");
    }
    h.release_quota(new_name);
    if let Err(SpawnErr::Refused(j)) = dry_res {
        undo(h);
        return Applied { reply: j };
    }
    if let Err(m) = h.lock(LOCK_SECS) {
        undo(h);
        return Applied { reply: fail(&m) };
    }
    let procs = match recheck(h, old_name, false) {
        None => {
            h.unlock();
            undo(h);
            let cands: Vec<String> = plan
                .calls
                .iter()
                .filter_map(|c| {
                    if let Call::Kill { name, .. } = c {
                        Some(name.clone())
                    } else {
                        None
                    }
                })
                .collect();
            return Applied {
                reply: crate::err_in(
                    lang,
                    "ambiguous_name",
                    &[("name", old_name), ("candidates", &cands.join(", "))],
                ),
            };
        }
        Some(p) if p.is_empty() => {
            h.unlock();
            undo(h);
            return Applied {
                reply: crate::err_in(lang, "not_running", &[("name", old_name)]),
            };
        }
        Some(p) => p,
    };
    let results: Vec<KillResult> = procs.iter().map(|p| h.kill(p.pid, &p.name)).collect();
    if results.iter().any(|r| *r != KillResult::AlreadyDead) {
        h.sleep(6.0);
    }
    let kind = match h.spawn(real) {
        Ok(k) => k,
        Err(e) => {
            h.unlock();
            undo(h);
            let reply = match e {
                SpawnErr::Refused(j) => {
                    h.log("adopt_refused");
                    j
                }
                SpawnErr::Other(m) => fail(&m),
            };
            return Applied { reply };
        }
    };
    let reopened = h.wait_stable(new_name);
    h.unlock();
    if !reopened {
        undo(h);
        return Applied {
            reply: crate::err_in(
                lang,
                "adopt_reopen_failed",
                &[
                    ("old_name", old_name),
                    ("new_name", new_name),
                    ("kind", &kind),
                ],
            ),
        };
    }
    h.commit_record(new_name);
    Applied {
        reply: kind_reply_named(&plan.reply, &kind),
    }
}
