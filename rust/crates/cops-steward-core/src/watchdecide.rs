//! Bekçi kararları (C8a): `py/claudeops/commands/web_steward.py`nin ucli maliyet bekçisi (`ucli_cost_watch`, `_COST_WATCH`),
//! kota tutma/engelleme (`quota_blocking`, `quota_scoped`, `quota_held_projects`, `quota_blocks_target`), kota yeniden açma
//! (`_quota_reopen_check`, `QUOTA_COLD_REOPEN_SECONDS`) ve direktif TODO kaydının (`_todo_record_directive`,
//! `_directive_is_nudge`, `_todo_directive_state`) SAF karar kısımları.
//!
//! TASARIM: durumlu kararlar (`CostWatch`, `QuotaClosed`) bellek durumunu tutar; `now`/`day` AÇIK parametredir. G/Ç içeren
//! adımlar İKİ AŞAMALIDIR: ilk aşama (`plan`/`begin`) durumu günceller ve çağırana ne yapacağını söyler; çağıran G/Ç'yi yapar
//! (beyin durdurma, `steward_config`/`save_settings`, dosya/uzak yazım), sonucu ikinci aşamaya (`finish_*`/`apply_*`) verir ve
//! sıralı çağrı listesini/metni geri alır.
//!
//! Çağıranda kalan G/Ç: `ucli_cost.state` (maliyet okuması), `time.strftime`/`time.time`, `_ucli_brains`, `brain_stop`,
//! `notify_phone`, `sw.log_event`, `steward_config`, `save_settings`, `diag_log`, `_quota_save`, `_QUOTA_LOCK`, `_project_cli`,
//! `_cwd_resolver`/`_doc_path` (dosya yolu), dosya okuma/ekleme, `_remote_edit_doc`.

use crate::inserts;
use crate::launch::DEFAULT_CLI;
use crate::pyc;
use crate::quota;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// `QUOTA_COLD_REOPEN_SECONDS` (`2 * 3600`): kapanıştan bu süreden önce açılış = soğuk açılış uyarısı.
///
/// py: web_steward.QUOTA_COLD_REOPEN_SECONDS
pub const QUOTA_COLD_REOPEN_SECONDS: f64 = 7200.0;

/// Kota sayacından yer yiyen CLI'lar.
///
/// py: web_steward.QUOTA_METERED_CLIS
pub const QUOTA_METERED_CLIS: [&str; 1] = ["claude"];

/// Direktif TODO kaydında atlanan sistem direktifi nedenleri (`reason.startswith(...)`).
///
/// py: web_steward._TODO_DIRECTIVE_SKIP_REASONS
pub const TODO_DIRECTIVE_SKIP_REASONS: [&str; 2] = ["restart", "review_verify"];

/// Maliyet bildirimlerinin başlığı.
pub const COST_NOTIFY_TITLE: &str = "claudeops ucli tavan";

// ── ucli maliyet bekçisi ─────────────────────────────────────────────────────────────────────────────────────────────

/// `_COST_WATCH`: gün, görülen tavan, uyarı/durdurma/bildirim bayrakları ve uyarı kademesi (0/80/90).
/// Python'da `cap`/`notified`/`warn_stage` anahtarları ilk güncellemeye dek YOKTUR (`.get`); burada `None`/`false`/`0`.
///
/// py: web_steward._COST_WATCH
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CostWatch {
    pub day: String,
    pub cap: Option<f64>,
    pub warned: bool,
    pub stopped: bool,
    pub notified: bool,
    pub warn_stage: i64,
}

/// `plan` sonucu: çağıranın yapacağı iş.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CostPlan {
    /// `cap <= 0`: tavan yok (`{"cap": 0}` döner).
    NoCap,
    /// `usd >= cap` ve henüz durdurulmadı: çağıran `_ucli_brains(base)` beyinlerini `brain_stop` ile durdurur, sonuçları
    /// `finish_stop`a verir. (`stopped` bayrağı ZATEN `true` yapıldı.)
    StopBrains,
    /// Yeni uyarı kademesi (80/90): çağıran `_ucli_brains(base)` boş mu bakar, `warn_text` ile bildirir.
    Warn { stage: i64 },
    /// Yapılacak bir şey yok.
    Quiet,
}

/// `finish_stop` çıktısı: `ucli_cost_cap` olayı (`paths="all"`) ve telefon bildirimi.
#[derive(Debug, Clone, PartialEq)]
pub struct CostCap {
    /// `sw.log_event("ucli_cost_cap", paths="all", usd=round(usd, 2), cap=cap)` alanları.
    pub usd: f64,
    pub cap: f64,
    /// `notify_phone(text, title=COST_NOTIFY_TITLE)`.
    pub text: String,
    pub title: &'static str,
}

impl CostWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// `ucli_cost_watch` birinci aşama: gün/tavan değişiminde bayrakları sıfırlar, tavan/uyarı kararını verir.
    /// `day` = `time.strftime("%Y-%m-%d")`, `cap`/`usd` = `float(st["cap_usd"])`/`float(st["today_usd"])`.
    ///
    /// py: web_steward.ucli_cost_watch
    pub fn plan(&mut self, day: &str, cap: f64, usd: f64) -> CostPlan {
        if self.day != day {
            self.reset_flags();
            self.day = day.to_string();
        }
        if self.cap != Some(cap) {
            self.reset_flags();
            self.cap = Some(cap);
        }
        if cap <= 0.0 {
            return CostPlan::NoCap;
        }
        if usd >= cap && !self.stopped {
            self.stopped = true;
            return CostPlan::StopBrains;
        }
        if usd < cap {
            let stage = if usd >= 0.9 * cap {
                90
            } else if usd >= 0.8 * cap {
                80
            } else {
                0
            };
            if stage > self.warn_stage {
                self.warn_stage = stage;
                self.warned = true;
                return CostPlan::Warn { stage };
            }
        }
        CostPlan::Quiet
    }

    fn reset_flags(&mut self) {
        self.warned = false;
        self.stopped = false;
        self.notified = false;
        self.warn_stage = 0;
    }

    /// `StopBrains` ikinci aşama: `stopped_n` durdurulan, `failed` durdurulamayan (istisna da başarısızdır) beyin sayısı.
    /// Durdurulamayan varsa `stopped` geri açılır (sonraki tick yeniden dener, bildirim tekrarlanmaz). İlk seferde olay + bildirim.
    ///
    /// py: web_steward.ucli_cost_watch
    pub fn finish_stop(&mut self, stopped_n: i64, failed: i64, usd: f64, cap: f64) -> Option<CostCap> {
        let brain_note = if stopped_n != 0 || failed != 0 {
            let mut s = format!(" Beyin (ucli) durduruldu ({stopped_n}).");
            if failed != 0 {
                s.push_str(&format!(" {failed} beyin durdurulamadı!"));
            }
            s
        } else {
            String::new()
        };
        if failed != 0 {
            self.stopped = false;
        }
        if self.notified {
            return None;
        }
        self.notified = true;
        let brain_alt = if stopped_n != 0 || failed != 0 {
            " ya da `py/cops steward config brain_cli claude` (kota izin verince)"
        } else {
            ""
        };
        let text = format!(
            "ucli (API) günlük harcama TAVANA ulaştı: {usd:.2}/{cap:.0} USD. Yeni API oturumu açılmaz, açık olanlara dokunulmaz.\
             {brain_note} Devam için: Ayarlar ucli_cost.daily_cap_usd yükselt{brain_alt}."
        );
        Some(CostCap { usd: pyc::round_to(usd, 2), cap, text, title: COST_NOTIFY_TITLE })
    }
}

/// `Warn` kademesinin telefon metni (başlık `COST_NOTIFY_TITLE`). `has_brains` = `bool(_ucli_brains(base))`.
///
/// py: web_steward.ucli_cost_watch
pub fn cost_warn_text(stage: i64, usd: f64, cap: f64, has_brains: bool) -> String {
    let effect = format!(
        "yeni API oturumu açılmaz{}",
        if has_brains { ", ucli ile koşan beyin durur" } else { " (değnekçi beyni etkilenmez)" }
    );
    let tail = if stage == 90 { " (tek uzun tur tavanı aşabilir)" } else { "" };
    format!("ucli (API) günlük harcama %{stage}'i geçti: {usd:.2}/{cap:.0} USD. Tavanda {effect}{tail}.")
}

/// `ucli_cost_watch` dönüş sözlüğü: tavan yoksa `{"cap": 0}`, aksi halde `{"cap", "usd"}`.
///
/// py: web_steward.ucli_cost_watch
pub fn cost_watch_result(plan: &CostPlan, cap: f64, usd: f64) -> Value {
    match plan {
        CostPlan::NoCap => json!({"cap": 0}),
        _ => json!({"cap": cap, "usd": usd}),
    }
}

// ── kota tutma / engelleme ───────────────────────────────────────────────────────────────────────────────────────────

/// Kota kararı yeni iş almayı engelliyor mu (drain/shutdown/stop). `action` = `_QUOTA["decision"].action`, karar yoksa `None`.
///
/// py: web_steward.quota_blocking
pub fn quota_blocking(action: Option<&str>) -> bool {
    matches!(action, Some("drain" | "shutdown" | "stop"))
}

/// Kota kararı bu kimlikte YALNIZ sayaçlı CLI projelerini mi tutar: beyin `ucli` ise.
///
/// py: web_steward.quota_scoped
pub fn quota_scoped(brain_cli: Option<&str>) -> bool {
    brain_cli.unwrap_or("") == "ucli"
}

/// `_project_cli(name)` sonucu: `Ok(Some(cli))`, `Ok(None)` (cli yok), `Err` (istisna).
pub type CliLookup = Result<Option<String>, ()>;

fn metered(cli: &Option<String>) -> bool {
    cli.as_deref().is_some_and(|c| QUOTA_METERED_CLIS.contains(&c))
}

/// Kota tutarken başlatılmayacak projeler (başlatma CLI'ı sayaçlı; istisna = `DEFAULT_CLI` = sayaçlı).
///
/// py: web_steward.quota_held_projects
pub fn quota_held_projects<'a>(
    projects: impl IntoIterator<Item = &'a str>,
    cli_of: &dyn Fn(&str) -> CliLookup,
) -> BTreeSet<String> {
    projects
        .into_iter()
        .filter(|name| match cli_of(name) {
            Ok(cli) => metered(&cli),
            Err(()) => QUOTA_METERED_CLIS.contains(&DEFAULT_CLI),
        })
        .map(str::to_string)
        .collect()
}

/// `quota_blocks_target`in `_project_cli`ye İHTİYACI var mı (Python onu yalnız kota engelliyor VE kapsam dar iken çağırır).
///
/// py: web_steward.quota_blocks_target
pub fn quota_blocks_needs_cli(blocking: bool, scoped: bool) -> bool {
    blocking && scoped
}

/// Kota bu hedefe (direktif/başlatma) yeni iş göndermeyi engelliyor mu. `cli` yalnız `quota_blocks_needs_cli` doğruysa okunur
/// (aksi halde boş verilebilir). Python `except Exception: return True` = `Err`.
///
/// py: web_steward.quota_blocks_target
pub fn quota_blocks_target(blocking: bool, scoped: bool, cli: &CliLookup) -> bool {
    if !blocking {
        return false;
    }
    if !scoped {
        return true;
    }
    match cli {
        Ok(c) => metered(c),
        Err(()) => true,
    }
}

// ── kota yeniden açma ────────────────────────────────────────────────────────────────────────────────────────────────

/// `_QUOTA`nun yeniden açma kararına giren alanları: art arda `ok` yoklama sayısı, kapatılmış kimlikler ve ilk kapanış zamanı.
///
/// py: web_steward._QUOTA
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuotaClosed {
    pub ok_polls: i64,
    pub closed: Vec<String>,
    pub closed_at: f64,
}

/// Birinci aşama sonucu: açılacak kimlikler (kapanış sırasıyla) ve kapanıştan beri geçen saniye.
#[derive(Debug, Clone, PartialEq)]
pub struct ReopenPlan {
    pub closed: Vec<String>,
    pub gap_s: f64,
}

/// Bir kimlik için çağıranın G/Ç sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum SidIo {
    /// `steward_config(sid).enabled` zaten doğru: listeden düşer, ayar/olay yok.
    AlreadyEnabled,
    /// Kota kapattıktan sonra insan da kapattı (`state.human_off`): açılmaz, listeden düşer.
    HumanOff,
    /// `save_settings` yapıldı.
    Enabled,
    /// `steward_config`/`save_settings` istisnası (`repr(e)` metni): `steward_quota_reopen_failed` tanılaması, kimlik listede KALIR.
    Failed(String),
}

/// İkinci aşamada çağıranın SIRAYLA yapacağı çağrılar.
#[derive(Debug, Clone, PartialEq)]
pub enum ReopenCall {
    /// `save_settings(patch)`.
    Save(Value),
    /// `sw.log_event("quota_reopen", paths="default", sid, used, gap_min, cold)`.
    Event { sid: String, used: Value, gap_min: i64, cold: bool },
    /// `sw.log_event("quota_reopen_skipped", paths="default", sid, reason="human_off")`.
    Skipped { sid: String },
    /// `diag_log("steward_quota_reopen_failed", sid=sid, error=...)`.
    Diag { sid: String, error: String },
    /// Soğuk açılış özet bildirimi.
    NotifyCold(String),
    /// `_quota_save()`.
    QuotaSave,
    /// "kullanım düştü" bildirimi.
    NotifyReopened(String),
}

impl ReopenCall {
    /// Üretici/test günlüğündeki satır biçimi.
    pub fn row(&self) -> Value {
        match self {
            ReopenCall::Save(p) => json!(["save", p]),
            ReopenCall::Event { sid, used, gap_min, cold } => {
                json!(["event", "quota_reopen", {"sid": sid, "used": used, "gap_min": gap_min, "cold": cold}])
            }
            ReopenCall::Skipped { sid } => {
                json!(["event", "quota_reopen_skipped", {"sid": sid, "reason": "human_off"}])
            }
            ReopenCall::Diag { sid, error } => json!(["diag", "steward_quota_reopen_failed", sid, error]),
            ReopenCall::NotifyCold(t) | ReopenCall::NotifyReopened(t) => json!(["notify", t]),
            ReopenCall::QuotaSave => json!(["quota_save"]),
        }
    }
}

impl QuotaClosed {
    /// `_quota_reopen_check` birinci aşama: `action` = karar eylemi (karar nesnesinde yoksa `""`). `ok` değilse sayaç sıfırlanır;
    /// `ok` ise sayaç artar ve kapı (`reopen_ready`) açıksa açılacak kimlikler döner.
    ///
    /// py: web_steward._quota_reopen_check
    pub fn begin(&mut self, action: &str, now: f64) -> Option<ReopenPlan> {
        if action != "ok" {
            self.ok_polls = 0;
            return None;
        }
        self.ok_polls += 1;
        if self.closed.is_empty() || !quota::reopen_ready(self.closed_at, self.ok_polls, now) {
            return None;
        }
        let gap_s = (now - self.closed_at).max(0.0);
        Some(ReopenPlan { closed: self.closed.clone(), gap_s })
    }

    /// İkinci aşama: `io[i]` = `plan.closed[i]` için G/Ç sonucu. `week_pct` = `getattr(u, "week_pct", ...)` (nesnede yoksa `None`).
    /// Durumu günceller (açılanlar listeden düşer, liste boşalınca `closed_at = 0`) ve çağrı sırasını döner. Dönen ikinci değer
    /// açılan kimlikler (Python dönüş değeri).
    ///
    /// py: web_steward._quota_reopen_check
    pub fn finish(
        &mut self,
        plan: &ReopenPlan,
        io: &[SidIo],
        week_pct: Option<&Value>,
    ) -> (Vec<String>, Vec<ReopenCall>) {
        let used = week_pct.cloned().unwrap_or(Value::Null);
        let cold = plan.gap_s < QUOTA_COLD_REOPEN_SECONDS;
        let gap_min = (pyc::floor_div(plan.gap_s, 60.0)) as i64;
        let mut calls = Vec::new();
        let mut reopened: Vec<String> = Vec::new();
        let mut dropped: Vec<&String> = Vec::new();
        for (sid, r) in plan.closed.iter().zip(io) {
            match r {
                SidIo::AlreadyEnabled => reopened.push(sid.clone()),
                SidIo::HumanOff => {
                    dropped.push(sid);
                    calls.push(ReopenCall::Skipped { sid: sid.clone() });
                }
                SidIo::Enabled => {
                    let patch = if sid == "default" {
                        json!({"steward": {"enabled": "on"}})
                    } else {
                        json!({"stewards": {sid: {"enabled": "on"}}})
                    };
                    calls.push(ReopenCall::Save(patch));
                    reopened.push(sid.clone());
                    calls.push(ReopenCall::Event { sid: sid.clone(), used: used.clone(), gap_min, cold });
                }
                SidIo::Failed(error) => calls.push(ReopenCall::Diag { sid: sid.clone(), error: error.clone() }),
            }
        }
        if !reopened.is_empty() && cold {
            calls.push(ReopenCall::NotifyCold(format!(
                "Kota bekçisi: {} kimlik {} dk sonra yeniden açıldı (soğuk açılış, önbellek yeniden yazılır). \
                 Kapanış/açılış döngüsü olabilir: eşik/budget_pct'e bak.",
                reopened.len(),
                gap_min
            )));
        }
        self.closed.retain(|s| !reopened.contains(s) && !dropped.iter().any(|d| *d == s));
        if self.closed.is_empty() {
            self.closed_at = 0.0;
        }
        calls.push(ReopenCall::QuotaSave);
        if !reopened.is_empty() {
            let shown = week_pct.map_or_else(|| "?".to_string(), pyc::str_of);
            calls.push(ReopenCall::NotifyReopened(format!(
                "Kota bekçisi: kullanım düştü (%{shown}), kapatılan değnekçiler yeniden açıldı: {}",
                reopened.join(", ")
            )));
        }
        (reopened, calls)
    }
}

// ── direktif TODO kaydı ──────────────────────────────────────────────────────────────────────────────────────────────

/// `'devam: X'` / `'devam et'` gibi dürtmeler iş taşımaz.
///
/// py: web_steward._directive_is_nudge
pub fn directive_is_nudge(text: &str) -> bool {
    let t = pyc::lower(&pyc::collapse_ws(text));
    t.starts_with("devam") && pyc::len(&t) < 120
}

/// `plan_todo_directive` sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum DirectivePlan {
    /// `skipped:<neden>` (dönen metin).
    Skip(&'static str),
    /// TODO satırı yazılacak: `summary` boşlukları katlanmış tam metin; `host` doluysa uzak yazım.
    Insert { summary: String, host: bool },
}

/// `_todo_record_directive` karar kısmı (yazımdan ÖNCE). `project_known` = `p is not None`, `host` = `bool(p.host)`,
/// `actor`/`reason` = `str(data.get(..) or "")`.
///
/// py: web_steward._todo_record_directive
pub fn plan_todo_directive(project_known: bool, host: bool, text: &str, actor: &str, reason: &str) -> DirectivePlan {
    if TODO_DIRECTIVE_SKIP_REASONS.iter().any(|r| reason.starts_with(r)) {
        return DirectivePlan::Skip("skipped:system");
    }
    if pyc::strip(text).is_empty() || !project_known {
        return DirectivePlan::Skip("skipped:no_local_project");
    }
    if actor == "brain" && (!inserts::answer_has_action(text) || directive_is_nudge(text)) {
        return DirectivePlan::Skip("skipped:nudge");
    }
    DirectivePlan::Insert { summary: pyc::collapse_ws(text), host } // tam metin (kesilmez)
}

/// Uzak yazımın (`_remote_edit_doc`) sonucu -> dönüş metni (`None` = istisna). Python `{"written": "added", "already": "duplicate"}
/// .get(res, "error")`.
///
/// py: web_steward._todo_record_directive
pub fn directive_remote_result(res: Option<&str>) -> &'static str {
    match res {
        Some("written") => "added",
        Some("already") => "duplicate",
        _ => "error",
    }
}

/// Yerel TODO.md durumu.
#[derive(Debug, Clone, PartialEq)]
pub enum TodoFile<'a> {
    /// Klasör çözülemedi ya da `_doc_path` boş döndü.
    Missing,
    /// Dosya açılamadı/okunamadı (`OSError`).
    Unreadable,
    /// Okunan (`utf-8`, `errors="replace"`) HAM metin; satır sonu çevirisi (`\r\n`, `\r` -> `\n`) burada yapılır.
    Text(&'a str),
}

/// Yerel yazımın sonucu: dönüş metni ve dosyaya EKLENECEK son ek (`"added"` dışında boş).
#[derive(Debug, Clone, PartialEq)]
pub struct LocalApply {
    pub result: &'static str,
    pub append: String,
}

/// Yerel TODO.md uygulaması: `todo_insert_directive(body, did, summary, date)`; `None` = `duplicate`, aksi halde `new[len(body):]`
/// dosyaya eklenir (`"a"` kipi; var olan bayta dokunulmaz).
///
/// py: web_steward._todo_record_directive
pub fn directive_apply_local(file: &TodoFile<'_>, did: &str, summary: &str, date: &str) -> LocalApply {
    let skip = |result| LocalApply { result, append: String::new() };
    let raw = match file {
        TodoFile::Missing => return skip("skipped:no_todo"),
        TodoFile::Unreadable => return skip("error"),
        TodoFile::Text(t) => *t,
    };
    let body = pyc::universal_newlines(raw);
    match inserts::todo_insert_directive(&body, did, summary, date) {
        None => skip("duplicate"),
        Some(new) => {
            let append = new.get(body.len()..).unwrap_or("").to_string();
            LocalApply { result: "added", append }
        }
    }
}

/// Panel: direktifin TODO satırı `open` | `closed` | `missing`. `text` = TODO.md metni (`None`/okunamadı = `missing`).
///
/// py: web_steward._todo_directive_state
pub fn todo_directive_state(text: Option<&str>, did: &str) -> &'static str {
    let Some(text) = text else { return "missing" };
    let needle = format!("direktif {did})");
    for ln in pyc::readlines(text) {
        if ln.contains(&needle) {
            return if ln.starts_with("- [ ]") { "open" } else { "closed" };
        }
    }
    "missing"
}
