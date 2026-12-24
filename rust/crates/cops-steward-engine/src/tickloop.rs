//! C8d dilim 10: asgari GERÇEK tick döngüsü iskeleti. Python `tick_once`in yalnız okuma + planlama + uygulama çekirdeği: gölge tick
//! ([`shadow_tick_with`]) -> devir sonrası ilk tick `observe` ([`take_first_tick_observe`]) -> eylemleri [`apply`] ile uygula.
//! KAPALI: uygulama yalnız çağıran `apply_on` ve bir [`Effects`] verirse, kimlikte bayrak `rust` + kilit tutuluyken yapılır (`observe`da yalnız kayıt eylemleri).
//! Python'un tick ön adımlarından `_maintain_owned`, `_sync_tbd_questions`, `_check_outcomes` dilim 12'de `tickprep`te (`_replay_journal`
//! hemen ardından burada, `tickside::replay_journal`); `_maintain_manual_*` `tickprep.rs`te (dilim 12), iş yoklaması `jobpoll.rs`te; `persist_retry_step` (`persist.rs`, dilim 41, G3) her tick'in başında bir kez. Turun tick dışındaki adımları (`shutdown_tick`, `passive_scan`, turlar arası `jobs_fast_step`) `sidebind.rs`te (dilim 76), sırayı `cops-stewardd` kurar. `card_tick`/`cards_round` (`cardjob.rs`, dilim 43, G2) BİLEREK BAĞLI DEĞİL: Python `cards_round` motor kapısından geçmez, `rust` kimliğin kartlarını da o yeniler (bkz. `sidebind.rs`); tmux/başlatma/uzak yöntemleri `realfx::UNBOUND` olduğundan güvenli tarafa düşer.
use crate::apply::{apply, ApplyCfg, Effects};
use crate::engine::{take_first_tick_observe, tick_gate, Owner};
use crate::reader::Reader;
use crate::shadow::{shadow_tick_prep, shadow_tick_with, PreCtx, Sources};
use crate::shadowdb::{ShadowDb, ShadowRow};
use crate::storewrite::StoreWriter;
use crate::tickpost::{finish, JOURNAL_KINDS};
use crate::tickprep::{rand_hex, run_pre_steps};
use crate::tickside::replay_journal;
use crate::ticktail::{
    maybe_daily_summary, maybe_dry_ask, maybe_pending_digest, orphan_summary, TailCfg,
    LOG_MAX_BYTES,
};
use cops_state::Json;
use cops_steward_core::types::Action;
use serde_json::{json, Value};

/// Bir kimliğin bir turunun sonucu.
#[derive(Debug, Clone, PartialEq)]
pub struct TickReport {
    pub sid: String,
    /// `shadow` (uygulama yok) | `observe` (devir sonrası ilk tick) | `applied` | `precheck:<neden>` | `error` | `removed`
    pub state: String,
    pub forced_observe: bool,
    pub results: Vec<Value>,
    /// Uygulama yarısının hatası (state yazılamadı, plan yok); planlama hatası satırda (`ShadowRow::error`), önkoşul `state`te.
    pub error: String,
    /// `_kick_delivery`: iletilecek iş var, zamanlı tick beklenmeden bir ara tick koşturulmalı (çağıran yapar).
    pub kick: bool,
}

/// Aynı ret bu kadar ART ARDA tick sürerse sahibe bir kez bildirilir (geçici bir okuma hatası telefona gitmez).
const REFUSED_NOTIFY_TICKS: i64 = 3;

/// Sürüp giden bir engelin izi: `steward_engine_mem` anahtarı, günlük olayı ve bildirim başlıkları (TR, EN).
pub(crate) struct Stall {
    pub key: &'static str,
    pub event: &'static str,
    pub tr: &'static str,
    pub en: &'static str,
}

const TICK_REFUSED: Stall = Stall {
    key: "tick_refused",
    event: "engine_tick_refused",
    tr: "Değnekçi motoru hiçbir eylem uygulamıyor",
    en: "The steward engine is not applying any action",
};

fn apply_cfg(reader: &Reader, sid: &str) -> Option<ApplyCfg> {
    let c = reader
        .settings()
        .and_then(|s| reader.config(&s, sid))
        .ok()?;
    Some(ApplyCfg {
        sid: sid.to_string(),
        lang: c.lang.clone(),
        brain_name: c.brain_name.clone(),
    })
}

/// Kilit bizdeyken tick uygulanamadı (`why`; boş = uygulandı): Python da çalışmadığı için kimlikte HİÇBİR eylem yok. Neden değişince
/// `engine_tick_refused` olayı, [`REFUSED_NOTIFY_TICKS`] ardışık tick sürerse bir kez bildirim.
fn note_refusal(
    reader: &Reader,
    db: &ShadowDb,
    sid: &str,
    why: &str,
    now: f64,
    fx: Option<&mut dyn Effects>,
) {
    note_stall(reader, db, sid, &TICK_REFUSED, why, now, fx)
}

pub(crate) fn note_stall(
    reader: &Reader,
    db: &ShadowDb,
    sid: &str,
    st: &Stall,
    why: &str,
    now: f64,
    fx: Option<&mut dyn Effects>,
) {
    let prev = db
        .mem_get(sid, st.key)
        .ok()
        .flatten()
        .unwrap_or(Value::Null);
    let prev_why = prev.get("reason").and_then(Value::as_str).unwrap_or("");
    if why.is_empty() {
        if !prev_why.is_empty() {
            let _ = db.mem_put(sid, st.key, &json!({"reason": "", "n": 0}), now);
        }
        return;
    }
    let n = match prev_why == why {
        true => prev.get("n").and_then(Value::as_i64).unwrap_or(0) + 1,
        false => 1,
    };
    let _ = db.mem_put(sid, st.key, &json!({"reason": why, "n": n}), now);
    if n == 1 {
        reader.append_log(sid, st.event, vec![("reason", Json::from(why))], now);
    }
    if n == REFUSED_NOTIFY_TICKS {
        if let Some(fx) = fx {
            let en = apply_cfg(reader, sid).is_some_and(|c| c.lang == "en");
            fx.notify(&format!(
                "[{sid}] {}: {why}",
                if en { st.en } else { st.tr }
            ));
        }
    }
}

/// Bir tur. `fx` ve `apply_on` birlikte verilmedikçe hiçbir eylem uygulanmaz (gölge).
#[allow(clippy::too_many_arguments)]
pub fn live_tick(
    reader: &Reader,
    db: &ShadowDb,
    src: &mut dyn Sources,
    owner: &Owner,
    sid: &str,
    now: f64,
    starts_left: Option<i64>,
    apply_on: bool,
    fx: Option<&mut dyn Effects>,
) -> (ShadowRow, TickReport) {
    match fx {
        // uzak devre kesici tick boyunca sayar (R1-08): başlatılmazsa asılı host her eylemde tam zaman aşımını bekletir
        Some(f) if apply_on && owner.holds(sid) => {
            f.remote_tick_begin(now);
            let inner: &mut dyn Effects = &mut *f;
            let out = tick_inner(
                reader,
                db,
                src,
                owner,
                sid,
                now,
                starts_left,
                apply_on,
                Some(inner),
            );
            f.remote_tick_end(now);
            out
        }
        fx => tick_inner(reader, db, src, owner, sid, now, starts_left, apply_on, fx),
    }
}

#[allow(clippy::too_many_arguments)]
fn tick_inner(
    reader: &Reader,
    db: &ShadowDb,
    src: &mut dyn Sources,
    owner: &Owner,
    sid: &str,
    now: f64,
    starts_left: Option<i64>,
    apply_on: bool,
    fx: Option<&mut dyn Effects>,
) -> (ShadowRow, TickReport) {
    // kimlik bu turda silindi (`identity/remove`): yazılan her şey taşınan dizini yeniden yaratırdı
    if owner.holds(sid) && !reader.root(sid).is_dir() {
        let row = ShadowRow {
            sid: sid.to_string(),
            at: now,
            skipped: "removed".into(),
            actions: "[]".into(),
            dry: "[]".into(),
            logs: "[]".into(),
            gaps: "[]".into(),
            ..ShadowRow::default()
        };
        let rep = TickReport {
            sid: sid.to_string(),
            state: "removed".into(),
            forced_observe: false,
            results: vec![],
            error: String::new(),
            kick: false,
        };
        return (row, rep);
    }
    // Ön adımlar (state/soru yazar) YALNIZ kilit tutuluyken + önkoşul geçtiyse + uygulayıcı verildiyse (Python sırası: planlamadan önce).
    let mut fx = fx;
    let live = apply_on && owner.holds(sid);
    let mut shutdown_bound = false;
    if live {
        if let Some(f) = fx.as_mut() {
            shutdown_bound = f.shutdown_bound();
            f.persist_retry_step(); // py `jobs_fast_step`: kimlik kapalı ya da tick reddedilmiş olsa da
        }
    }
    let gate = match owner.holds(sid) {
        // olgu kaynağı bağlı değilse görünümler varsayılanda kalır (token yok, alt ajan yok): kör eylem uygulanmaz (R1-06)
        true if live && !src.facts_wired() => {
            Err("yerel oturum olguları okunmuyor (--live-facts)".to_string())
        }
        true => tick_gate(reader, sid, shutdown_bound),
        false => Ok(()),
    };
    let acfg = apply_cfg(reader, sid);
    let prep_ok = live && gate.is_ok() && fx.is_some();
    let mut row = if prep_ok {
        let store = StoreWriter::new(reader.state_root(), sid);
        let fxr = fx.as_mut().expect("prep_ok");
        let mut hex = |k: usize| rand_hex(k);
        let mut cb = |c: &PreCtx| {
            let mut dirty = run_pre_steps(&store, c, &mut |t| fxr.notify(t), &mut hex);
            // önceki tick yarıda kaldı ya da kayıt geçici hatayla düştü: bekleyen kayıt eylemleri
            if let Some(a) = &acfg {
                match replay_journal(&store, now, JOURNAL_KINDS, &mut |x| apply(x, a, &mut **fxr)) {
                    Ok(n) => dirty |= n > 0,
                    Err(e) => store.log(
                        "action_replay_failed",
                        vec![("error", Json::from(e.as_str()))],
                        now,
                    ),
                }
            }
            dirty
        };
        shadow_tick_prep(reader, src, sid, now, starts_left, Some(&mut cb))
    } else {
        shadow_tick_with(reader, src, sid, now, starts_left)
    };
    let mk = |state: &str, forced: bool, results: Vec<Value>| TickReport {
        sid: sid.to_string(),
        state: state.to_string(),
        forced_observe: forced,
        results,
        error: String::new(),
        kick: false,
    };
    if !owner.holds(sid) {
        return (row, mk("shadow", false, vec![]));
    }
    if let Err(e) = gate {
        note_refusal(reader, db, sid, &e, now, fx);
        return (row, mk(&format!("precheck:{e}"), false, vec![]));
    }
    if !row.error.is_empty() {
        note_refusal(reader, db, sid, &row.error, now, fx);
        return (row, mk("error", false, vec![]));
    }
    note_refusal(reader, db, sid, "", now, None);
    if !row.skipped.is_empty() {
        return (row, mk("shadow", false, vec![]));
    }
    if take_first_tick_observe(db, sid, now) {
        reader.append_log(
            sid,
            "engine_first_tick_observe",
            vec![("actions", Json::from(row.actions.len() as i64))],
            now,
        );
        return (row, mk("observe", true, vec![]));
    }
    // `observe`da (ayar ya da PANIC) da koşar: oturuma dokunan türler `observe_filter`da kuruya ayrıldı, kalan yalnız kayıttır
    // (soru/fikir/faz); oturumun son metni değişince kaybolurlardı (R1-05)
    let (true, Some(fx)) = (apply_on, fx) else {
        return (row, mk("shadow", false, vec![]));
    };
    let actions: Vec<Action> = serde_json::from_str(&row.actions).unwrap_or_default();
    let failed = |e: &str| TickReport {
        error: e.to_string(),
        ..mk("error", false, vec![])
    };
    let Some(cfg) = acfg else {
        return (row, failed("steward config unreadable"));
    };
    let Some(plan) = row.post.take() else {
        return (row, failed("tick plan missing"));
    };
    let store = StoreWriter::new(reader.state_root(), sid);
    let fin = finish(
        &store,
        &plan,
        &actions,
        &row.mode,
        "engine",
        now,
        &mut |a| apply(a, &cfg, fx),
    );
    if !fin.error.is_empty() {
        return (row, failed(&fin.error));
    }
    // py `if cfg.enabled:` kuyruğu: günlük özet, bekleyen soru özeti (hata tick'i düşürmez)
    if let Some(tail) = reader
        .settings()
        .and_then(|s| reader.config(&s, sid))
        .ok()
        .filter(|c| c.enabled)
    {
        let tc = TailCfg {
            sid,
            lang: &tail.lang,
            summary_hour: tail.summary_hour,
            wake_gate: &tail.wake_gate,
            keepwarm: &tail.keepwarm,
            log_max_bytes: LOG_MAX_BYTES,
        };
        let orphans = orphan_summary(reader.state_root());
        let mut notify = |t: &str| fx.notify(t);
        crate::audit::audit_fable_rule(&store, crate::audit::usage_summary(now).as_ref(), now);
        maybe_daily_summary(&store, &tc, now, orphans.as_ref(), &mut notify);
        let mut hex = |k: usize| crate::tickprep::rand_hex(k);
        maybe_dry_ask(&store, &tc, now, &mut hex, &mut notify);
        maybe_pending_digest(&store, &tc, now, &mut notify);
    }
    // py `jobs_tick(cfg)`: açık varaka işlerini yokla + onay bildirimi (cfg.enabled'dan bağımsız)
    crate::sidebind::poll_identity_jobs(reader, &store, sid, now, &mut |t| fx.notify(t));
    // py `_kick_delivery` kararı (ara tick'i çağıran koşturur)
    let kick = reader
        .settings()
        .and_then(|s| reader.config(&s, sid))
        .ok()
        .is_some_and(|c| {
            let mut k = crate::jobpoll::process_kicks()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            // tick'in kipi (PANIC = observe), ayardaki değil
            crate::jobpoll::kick_delivery(&store, sid, &row.mode, c.enabled, &mut k, now)
        });
    let results: Vec<Value> = fin
        .applied
        .iter()
        .map(|(a, r)| json!({"kind": a.kind, "name": a.name, "result": r}))
        .collect();
    let mut rep = mk("applied", false, results);
    rep.kick = kick;
    (row, rep)
}
