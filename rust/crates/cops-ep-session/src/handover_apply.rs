//! `POST /api/handover` ve `POST /api/compact` UYGULAYICILARI (C5c, kütüphane + parite; rota/anahtar/aktivasyon YOK, bağ copsd'de).
//! Planlayıcılar (`ops.rs`: `plan_handover`, `plan_compact`) hedefi çözer ve kapıları uygular; bu dosya Python'un geri kalanını
//! bire bir taşır:
//! * `py/claudeops/handover.py` `prompt_cache_is_warm`, `default_handover_effort`, `_effort_step`, `_downgrade_steps`,
//!   `apply_handover_downgrades` (TBD#87 önbellek bilinçli düşürme, TBD#399 güvenli geçiş kuralı);
//! * `web.py` `_handover` uygulama kısmı (açık diyalog günlüğü, `downgrade.blocked` -> `dismiss_stray_dialog` + hata,
//!   `tmux_send_keys` + `tmux_submit_pending`, son `dismiss_stray_dialog`);
//! * `web.py` `_compact` uygulama kısmı (`_count_compact_summaries` taban çizgisi, 180 sn bekleme / 2 sn aralık).
//!
//! Karar kuralları Rust'ta zaten olan `cops_providers::Cli` işlevlerinden gelir (`handover_model_downgrade`,
//! `handover_effort_downgrade`, `effort_switch_keeps_cache`, `prompt_cache_ttl_seconds`, `input_settle_delay`, `effort_levels`);
//! burada kopyalanmadı. Dış dünya [`HandoverIo`] portundadır (Host kalıbı, `exec.rs`/`ho_stop.rs`): saat/uyku, tanılama, ayar
//! okuma, `claude_defaults.preserved()` tutamacı, canlı model/effort (transkript), son istek zamanı, canlı geçişler
//! (`apply_live_model_switch`/`apply_live_effort_switch`), `dismiss_stray_dialog`, `tmux_send_keys`, `tmux_submit_pending`,
//! transkript yolu ve `isCompactSummary` sayımı. Gerçek uygulama (cops-providers `Cli::apply_live_*` + `Pane` +
//! `claude_defaults::preserved` + `real_host`) copsd bağında yazılır; burada testte sahte. Her port yöntemi Python'daki tek
//! çağrıya karşılık gelir ve `Result<_, PyExc>` döner (Python istisnası; `_effort_step` yakalar, diğerleri yukarı çıkar).
//!
//! Bilinçli fark: `cops_providers::SwitchOutcome::SendFailed` maske kaynaklı iki ret için `mask_unknown`/`masked` adını taşır
//! (Python bu yolda maske denetlemez, hep `send_failed`); `downgrade.blocked` metni (`model:mask_unknown`) bu yüzden Python'dan
//! ayrışabilir. Parite vektörleri Python'un üretebildiği sonuçlarla sınırlıdır; fark birim testinde sabitlenmiştir.
use crate::ho_stop::R;
use crate::ops::{compact_target, handover_target};
use crate::{err, obj, Ctx, Proc};
use cops_providers::{Cli, DismissOutcome, SwitchOutcome};
use cops_state::Json;
use serde_json::Value;

/// `CACHE_WARM_MARGIN_SECONDS`: `/model` komutu + kuyruk gecikmesi için pay (ömrün son 5 dk'sı soğuk sayılır).
pub const CACHE_WARM_MARGIN_SECONDS: f64 = 300.0;
/// `COMPACT_TIMEOUT_SECONDS`.
pub const COMPACT_TIMEOUT_SECONDS: f64 = 180.0;
/// `COMPACT_POLL_INTERVAL_SECONDS`.
pub const COMPACT_POLL_INTERVAL_SECONDS: f64 = 2.0;
/// `str(e)[:200]` (`handover_cache_state_failed`).
const CACHE_ERR_MAX_CHARS: usize = 200;

/// `claude_defaults.preserved()` tutamacı: düşünce geri koyma çalışır (RAII). Hiçbir yöntemi yok; yalnız yaşam süresi.
pub trait Guard {}
impl<T: ?Sized> Guard for T {}

/// `Session` alanlarından `plan_*`ın `Proc`unda olmayanlar (Python `procs[0].sid/.model/.effort`; `None` = bilinmiyor).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionFacts {
    pub sid: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Dış dünya. Gerçek uygulama copsd bağında; testte sahte (günlükleyen, sanal saatli).
pub trait HandoverIo {
    /// `time.time()`.
    fn wall(&self) -> f64;
    /// `time.monotonic()`.
    fn monotonic(&self) -> f64;
    /// `time.sleep(secs)`.
    fn sleep(&self, secs: f64);
    /// `diag_log(olay, **alanlar)` (değerler Python'daki JSON türünde: metin, bool, null).
    fn diag(&self, event: &str, fields: Vec<(&'static str, Value)>);
    /// Hedef oturumun `Session.sid/.model/.effort` değerleri (G/Ç yok; tarama satırından).
    fn session_facts(&self, p: &Proc) -> SessionFacts;
    /// `load_settings().get(anahtar)` (yok = `Json::Null`).
    fn setting(&self, key: &str) -> Json;
    /// `claude_defaults.preserved()`: yalnız `cli == "claude"` iken çağrılır; dönen tutamaç düşünce geri yüklenir.
    fn preserve_defaults(&self) -> Box<dyn Guard + '_>;
    /// `live_or_spawn_model(cli, cwd, sid, fallback, pid=)`.
    fn live_model(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<u32>,
    ) -> R<String>;
    /// `live_or_spawn_effort(cli, cwd, sid, fallback, pid=)`.
    fn live_effort(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<u32>,
    ) -> R<String>;
    /// `provider.last_request_epoch(cwd, sid, pid)`.
    fn last_request_epoch(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        pid: Option<u32>,
    ) -> R<Option<f64>>;
    /// `provider.apply_live_model_switch(name, target)` (`Unsupported` = Python `None`).
    fn apply_model_switch(&self, name: &str, target: &str) -> R<SwitchOutcome>;
    /// `provider.apply_live_effort_switch(name, target)`.
    fn apply_effort_switch(&self, name: &str, target: &str) -> R<SwitchOutcome>;
    /// `provider.dismiss_stray_dialog(name)` (sonuç `_handover`da kullanılmaz; her cli için çağrılır, claude dışında no-op).
    fn dismiss_stray_dialog(&self, name: &str) -> R<DismissOutcome>;
    /// `tmux_send_keys(name, text, settle_delay=)`.
    fn send_keys(&self, name: &str, text: &str, settle: f64) -> bool;
    /// `tmux_submit_pending(name, text)` (tries=3, wait=1.0 varsayılanları).
    fn submit_pending(&self, name: &str, text: &str) -> bool;
    /// `jsonl_path_for(cwd, sid)` (sid yoksa en yeni dosya yedeği çağıranda); yol yoksa `None`.
    fn jsonl_path(&self, cwd: &str, sid: Option<&str>) -> Option<String>;
    /// `_count_compact_summaries(Path(yol))`.
    fn count_compact_summaries(&self, path: &str) -> usize;
    /// `send_gate.send_lock(name)`: `None` = başka bir compact/handover yazıyor; tutamaç düşünce kilit bırakılır.
    fn send_lock(&self, name: &str) -> Option<Box<dyn Guard + '_>>;
    /// `send_gate.pane_refusal(name, cli)`: ret anahtarı ya da `""`.
    fn pane_refusal(&self, name: &str, cli: &str) -> &'static str;
}

/// `HandoverDowngrade` (günlük + test için).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HandoverDowngrade {
    /// ho öncesi etkin (canlı) model.
    pub model: String,
    /// `None`: bilinmiyor ya da politika kapalı.
    pub warm: Option<bool>,
    /// Gönderilen `/model` hedefi.
    pub model_to: Option<String>,
    /// Düşürülecekti, önbellek sıcak olduğu için bırakıldı.
    pub model_kept_warm: bool,
    /// Gönderilen `/effort` hedefi.
    pub effort_to: Option<String>,
    /// Düşürülecekti, önbelleği bozacağı için bırakıldı.
    pub effort_kept_cache: bool,
    /// `"model:<sonuç>"` / `"effort:<sonuç>"`: pane'e wrap-up mesajı YAZILMAZ (TBD#399).
    pub blocked: String,
}

impl HandoverDowngrade {
    /// `dataclasses.asdict` (alan sırası Python'daki gibi).
    pub fn to_json(&self) -> Json {
        let opt = |s: &Option<String>| s.clone().map_or(Json::Null, Json::from);
        obj(vec![
            ("model", Json::from(self.model.clone())),
            ("warm", self.warm.map_or(Json::Null, Json::Bool)),
            ("model_to", opt(&self.model_to)),
            ("model_kept_warm", Json::Bool(self.model_kept_warm)),
            ("effort_to", opt(&self.effort_to)),
            ("effort_kept_cache", Json::Bool(self.effort_kept_cache)),
            ("blocked", Json::from(self.blocked.clone())),
        ])
    }
}

fn s(v: &str) -> Value {
    Value::from(v)
}

/// `default_handover_effort(provider)`: Ayarlar'daki `handover_effort` sağlayıcının listesindeyse o; yoksa `high` (listede varsa),
/// değilse en üst seviye.
pub fn default_handover_effort(io: &dyn HandoverIo, cli: Cli) -> String {
    let levels = cli.effort_levels();
    if let Json::Str(o) = io.setting("handover_effort") {
        if levels.contains(&o.as_str()) {
            return o;
        }
    }
    if levels.contains(&"high") {
        "high".into()
    } else {
        levels.last().copied().unwrap_or("").into()
    }
}

/// `prompt_cache_is_warm`: `Some(true)` son gerçek istek önbellek ömründen `CACHE_WARM_MARGIN_SECONDS` daha yakın; `Some(false)`
/// daha eski; `None` bilinmiyor (bu CLI için ömür yok ya da transkript eşleşmedi). Gelecekteki damga sıcak sayılır.
pub fn prompt_cache_is_warm(
    io: &dyn HandoverIo,
    cli_name: &str,
    cwd: &str,
    sid: Option<&str>,
    pid: Option<u32>,
    now: Option<f64>,
) -> R<Option<bool>> {
    let ttl = match Cli::parse(cli_name).prompt_cache_ttl_seconds() {
        Some(t) if t > 0 => t as f64,
        _ => return Ok(None),
    };
    let Some(last) = io.last_request_epoch(cli_name, cwd, sid, pid)? else {
        return Ok(None);
    };
    let age = now.unwrap_or_else(|| io.wall()) - last;
    Ok(Some(age < ttl - CACHE_WARM_MARGIN_SECONDS))
}

/// Python `_Switch` değerinin metni (`safe_to_type` olmayanlar hep `Some`).
fn outcome_text(o: SwitchOutcome) -> &'static str {
    o.as_str().unwrap_or("")
}

/// `_effort_step`: (uygulanan hedef, önbelleği bozacağı için VAZGEÇİLDİ mi, wrap-up mesajını ENGELLEYEN neden). Asla hata vermez.
#[allow(clippy::too_many_arguments)]
fn effort_step(
    io: &dyn HandoverIo,
    name: &str,
    cli_name: &str,
    cwd: &str,
    sid: Option<&str>,
    spawn_effort: Option<&str>,
    warm: Option<bool>,
    model: &str,
    pid: Option<u32>,
) -> (Option<String>, bool, String) {
    let sending = std::cell::Cell::new(false);
    let run = || -> R<(Option<String>, bool, String)> {
        let cli = Cli::parse(cli_name);
        let effective = io.live_effort(cli_name, cwd, sid, spawn_effort.unwrap_or(""), pid)?;
        let default = default_handover_effort(io, cli);
        let target = cli.handover_effort_downgrade(&effective, &default);
        let Some(target) = target else {
            return Ok((None, false, String::new()));
        };
        if warm == Some(true) && !cli.effort_switch_keeps_cache(Some(model)) {
            io.diag(
                "handover_effort_downgrade_skipped",
                vec![
                    ("name", s(name)),
                    ("reason", s("cache_would_be_rewritten")),
                    ("model", s(model)),
                    ("frm", s(&effective)),
                    ("would_be", s(target)),
                ],
            );
            return Ok((None, true, String::new()));
        }
        sending.set(true);
        let outcome = io.apply_effort_switch(name, target)?;
        if !outcome.safe_to_type() {
            return Ok((None, false, format!("effort:{}", outcome_text(outcome))));
        }
        if outcome == SwitchOutcome::Busy {
            io.diag(
                "handover_effort_downgrade_skipped",
                vec![
                    ("name", s(name)),
                    ("reason", s("busy")),
                    ("would_be", s(target)),
                ],
            );
            return Ok((None, false, String::new()));
        }
        io.diag(
            "handover_effort_downgrade",
            vec![("name", s(name)), ("frm", s(&effective)), ("to", s(target))],
        );
        Ok((Some(target.to_string()), false, String::new()))
    };
    match run() {
        Ok(r) => r,
        Err(e) => {
            io.diag(
                "handover_effort_downgrade_failed",
                vec![("name", s(name)), ("error", s(&e.msg))],
            );
            let blocked = if sending.get() { "effort:error" } else { "" };
            (None, false, blocked.to_string())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn downgrade_steps(
    io: &dyn HandoverIo,
    name: &str,
    cli_name: &str,
    cwd: &str,
    sid: Option<&str>,
    spawn_model: Option<&str>,
    spawn_effort: Option<&str>,
    pid: Option<u32>,
    now: Option<f64>,
) -> R<HandoverDowngrade> {
    let cli = Cli::parse(cli_name);
    let mut res = HandoverDowngrade {
        model: io.live_model(cli_name, cwd, sid, spawn_model.unwrap_or(""), pid)?,
        ..HandoverDowngrade::default()
    };
    if !matches!(io.setting("handover_cache_aware"), Json::Bool(false)) {
        match prompt_cache_is_warm(io, cli_name, cwd, sid, pid, now) {
            Ok(w) => res.warm = w,
            Err(e) => {
                let short: String = e.msg.chars().take(CACHE_ERR_MAX_CHARS).collect();
                io.diag(
                    "handover_cache_state_failed",
                    vec![("name", s(name)), ("error", s(&short))],
                );
            }
        }
    }
    if let Some(target) = cli.handover_model_downgrade(&res.model) {
        if res.warm == Some(true) {
            res.model_kept_warm = true;
            io.diag(
                "handover_model_downgrade_skipped",
                vec![
                    ("name", s(name)),
                    ("reason", s("cache_warm")),
                    ("model", s(&res.model)),
                    ("would_be", s(target)),
                ],
            );
        } else {
            let outcome = io.apply_model_switch(name, target)?;
            if !outcome.safe_to_type() {
                res.blocked = format!("model:{}", outcome_text(outcome));
                io.diag(
                    "handover_switch_blocked",
                    vec![("name", s(name)), ("reason", s(&res.blocked))],
                );
                return Ok(res);
            }
            if outcome == SwitchOutcome::Busy {
                io.diag(
                    "handover_model_downgrade_skipped",
                    vec![
                        ("name", s(name)),
                        ("reason", s("busy")),
                        ("model", s(&res.model)),
                        ("would_be", s(target)),
                    ],
                );
            } else {
                res.model_to = Some(target.to_string());
                let cache = if res.warm == Some(false) {
                    "cold"
                } else {
                    "unknown"
                };
                io.diag(
                    "handover_model_downgrade",
                    vec![
                        ("name", s(name)),
                        ("frm", s(&res.model)),
                        ("to", s(target)),
                        ("cache", s(cache)),
                    ],
                );
            }
        }
    }
    let (to, kept, blocked) = effort_step(
        io,
        name,
        cli_name,
        cwd,
        sid,
        spawn_effort,
        res.warm,
        &res.model,
        pid,
    );
    res.effort_to = to;
    res.effort_kept_cache = kept;
    res.blocked = blocked;
    if !res.blocked.is_empty() {
        io.diag(
            "handover_switch_blocked",
            vec![("name", s(name)), ("reason", s(&res.blocked))],
        );
    }
    Ok(res)
}

/// `apply_handover_downgrades`: `_downgrade_steps`; claude'da canlı geçişin genel varsayılana yazdığı model/effort geri konur
/// (tutamaç işlev bitince, hata yolunda da düşer). Ham `cli_name` ile karşılaştırılır (tanınmayan ad sağlayıcıda claude olsa da
/// sarmalanmaz: Python `cli == "claude"`).
#[allow(clippy::too_many_arguments)]
pub fn apply_handover_downgrades(
    io: &dyn HandoverIo,
    name: &str,
    cli_name: &str,
    cwd: &str,
    sid: Option<&str>,
    spawn_model: Option<&str>,
    spawn_effort: Option<&str>,
    pid: Option<u32>,
    now: Option<f64>,
) -> R<HandoverDowngrade> {
    let _defaults = (cli_name == "claude").then(|| io.preserve_defaults());
    downgrade_steps(
        io,
        name,
        cli_name,
        cwd,
        sid,
        spawn_model,
        spawn_effort,
        pid,
        now,
    )
}

/// Oturum kilidi; alınamazsa `send_refused_busy` günlüğe düşer.
fn lock_session<'a>(io: &'a dyn HandoverIo, name: &str, op: &str) -> Option<Box<dyn Guard + 'a>> {
    let held = io.send_lock(name);
    if held.is_none() {
        io.diag("send_refused_busy", vec![("name", s(name)), ("op", s(op))]);
    }
    held
}

/// Ekran kapısı: ret varsa günlüğe düşer ve hazır yanıt döner.
fn pane_gate(c: &Ctx, io: &dyn HandoverIo, name: &str, cli: &str, op: &str) -> Option<Json> {
    let code = io.pane_refusal(name, cli);
    if code.is_empty() {
        return None;
    }
    io.diag(
        "send_refused_pane",
        vec![("name", s(name)), ("op", s(op)), ("reason", s(code))],
    );
    Some(err(c, code, &[("name", name)]))
}

/// `POST /api/handover` (`_handover`): planlayıcı kapıları + model/effort düşürme + gönderim. Hata yanıtları `Ok` içindeki
/// sözlüktür; `Err` Python istisnasının yukarı çıkmasıdır (`apply_live_model_switch` ya da `live_or_spawn_model` hatası).
pub fn apply_handover(c: &Ctx, io: &dyn HandoverIo, body: &Json, extra: &str) -> R<Json> {
    let mut refused = |name: &str, reason: &str| {
        io.diag(
            "handover_refused_dialog",
            vec![("name", s(name)), ("reason", s(reason))],
        );
    };
    let mut held = None;
    let mut lock = |name: &str| {
        held = lock_session(io, name, "handover");
        held.is_some()
    };
    let (first, message) = match handover_target(c, body, extra, &mut lock, &mut refused) {
        Ok(t) => t,
        Err(plan) => return Ok(plan.reply),
    };
    let name = first.name.clone();
    if let Some(reply) = pane_gate(c, io, &name, &first.cli, "handover") {
        return Ok(reply);
    }
    let facts = io.session_facts(&first);
    io.diag(
        "handover_start",
        vec![
            ("name", s(&name)),
            ("sid", facts.sid.as_deref().map_or(Value::Null, Value::from)),
        ],
    );
    let down = apply_handover_downgrades(
        io,
        &name,
        &first.cli,
        &first.cwd,
        facts.sid.as_deref(),
        facts.model.as_deref(),
        facts.effort.as_deref(),
        Some(first.pid),
        None,
    )?;
    if !down.blocked.is_empty() {
        let _ = io.dismiss_stray_dialog(&name)?;
        return Ok(err(
            c,
            "handover_switch_blocked",
            &[("name", &name), ("reason", &down.blocked)],
        ));
    }
    // geçiş sürerken diyalog açılmış ya da sahip yazmaya başlamış olabilir
    let reason = (c.open_dialog)(&first);
    let late = if reason.is_empty() {
        pane_gate(c, io, &name, &first.cli, "handover")
    } else {
        io.diag(
            "handover_refused_dialog",
            vec![("name", s(&name)), ("reason", s(&reason))],
        );
        Some(err(c, "question_open", &[("name", &name)]))
    };
    if let Some(reply) = late {
        if down.model_to.is_some() || down.effort_to.is_some() {
            let _ = io.dismiss_stray_dialog(&name)?;
        }
        return Ok(reply);
    }
    let payload = (c.prepare_input)(&first.cli, &message);
    let settle = Cli::parse(&first.cli).input_settle_delay();
    let sent = io.send_keys(&name, &payload, settle);
    if !sent || !io.submit_pending(&name, &payload) {
        io.diag(
            "handover_send_failed",
            vec![("name", s(&name)), ("pasted", Value::Bool(sent))],
        );
        return Ok(err(c, "handover_send_failed", &[("name", &name)]));
    }
    let _ = io.dismiss_stray_dialog(&name)?;
    io.diag("handover_done", vec![("name", s(&name))]);
    Ok(crate::ok())
}

/// `POST /api/compact` (`_compact`): planlayıcı kapıları + transkript taban çizgisi + komut gönderimi + tamamlanma bekleme
/// (`isCompactSummary` sayısı artana dek, `COMPACT_TIMEOUT_SECONDS`, `COMPACT_POLL_INTERVAL_SECONDS`).
pub fn apply_compact(c: &Ctx, io: &dyn HandoverIo, body: &Json) -> R<Json> {
    let t = match compact_target(c, body) {
        Ok(t) => t,
        Err(plan) => return Ok(plan.reply),
    };
    let facts = io.session_facts(&t.proc);
    let name = t.name.as_str();
    let Some(_held) = lock_session(io, name, "compact") else {
        return Ok(err(c, "send_busy", &[("name", name)]));
    };
    let Some(path) = io.jsonl_path(&t.cwd, facts.sid.as_deref()) else {
        io.diag("compact_no_jsonl", vec![("name", s(name))]);
        return Ok(err(c, "compact_no_jsonl", &[("name", name)]));
    };
    let baseline = io.count_compact_summaries(&path);
    let reason = (c.open_dialog)(&t.proc);
    if !reason.is_empty() {
        io.diag(
            "compact_refused_dialog",
            vec![("name", s(name)), ("reason", s(&reason))],
        );
        return Ok(err(c, "question_open", &[("name", name)]));
    }
    if let Some(reply) = pane_gate(c, io, name, &t.cli, "compact") {
        return Ok(reply);
    }
    io.diag("compact_start", vec![("name", s(name))]);
    let settle = Cli::parse(&t.cli).input_settle_delay();
    if !io.send_keys(name, &t.command, settle) {
        io.diag("compact_send_failed", vec![("name", s(name))]);
        return Ok(err(c, "compact_send_failed", &[("name", name)]));
    }
    let deadline = io.monotonic() + COMPACT_TIMEOUT_SECONDS;
    while io.monotonic() < deadline {
        io.sleep(COMPACT_POLL_INTERVAL_SECONDS);
        if io.count_compact_summaries(&path) > baseline {
            io.diag("compact_done", vec![("name", s(name))]);
            return Ok(crate::ok());
        }
    }
    io.diag("compact_timeout", vec![("name", s(name))]);
    Ok(err(
        c,
        "compact_timeout",
        &[
            ("name", name),
            ("timeout", &format!("{COMPACT_TIMEOUT_SECONDS}")),
        ],
    ))
}

/// `_count_compact_summaries`: dosyadaki `"isCompactSummary":true` sayısı (örtüşmesiz); okunamayan dosya 0. Python
/// `read_text(errors="ignore")`: geçersiz UTF-8 baytları ATILIR (yerine karakter konmaz). Gerçek
/// `HandoverIo::count_compact_summaries` bunu çağırır.
pub fn count_compact_summaries(path: &std::path::Path) -> usize {
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    let mut text = String::with_capacity(bytes.len());
    let mut rest = bytes.as_slice();
    loop {
        match std::str::from_utf8(rest) {
            Ok(ok) => {
                text.push_str(ok);
                break;
            }
            Err(e) => {
                let (good, bad) = rest.split_at(e.valid_up_to());
                text.push_str(std::str::from_utf8(good).unwrap_or(""));
                match e.error_len() {
                    Some(n) => rest = &bad[n..],
                    None => break,
                }
            }
        }
    }
    text.matches("\"isCompactSummary\":true").count()
}
