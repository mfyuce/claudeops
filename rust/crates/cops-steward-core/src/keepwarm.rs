//! Önbellek canlı tutma (keep-warm) planlayıcısı, C8a: `py/claudeops/steward_keepwarm.py`nin birebir karşılığı.
//!
//! claude önbelleği 1 saat TTL'lidir. Boşta ama işi süren, büyük bağlamlı yerel claude oturumuna TTL dolmadan hafif bir
//! dürtme gider. Kesinlikle çalışmayan oturuma dürtme YOK; dürtmeye rağmen gerçek etkinlik gelmezse zincir
//! `keepwarm_max_consecutive`te kesilir, iş sahipte bekliyorsa devir + kapatma (`idle_close`) önerilir.
//! SAF: TODO sayısı geri çağrıyla, saat `now` ile gelir; `keepwarm=dry` yalnız eylem listesi üretir (uygulama çağıranda).

use crate::cards::BadValue;
use crate::idle::{IdleInput, IdlePlan};
use crate::idletext::{idle_finish_marker, next_none_stated, next_work_hint, one_line, owner_wait, turn_failed};
use crate::markers::marker_next_work;
use crate::pyc;
use crate::recovery::{dict_of, doc, float_of, int_of, truthy_at};
use crate::tour::OpenWork;
use crate::types::{Action, Config, Project, SessionView};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Ölçülen önbellek ömrü (sn).
///
/// py: steward_keepwarm.TTL_SECONDS
pub const TTL_SECONDS: i64 = 60 * 60;
/// Bundan sonra dürtmek geç (uçurum 60. dk).
///
/// py: steward_keepwarm.DEADLINE_SECONDS
pub const DEADLINE_SECONDS: i64 = 58 * 60;
/// Aynı oturum için iki keepwarm kaydı arası en az (pencere 52-58 dk, tick 2 dk).
///
/// py: steward_keepwarm.RENOTICE_SECONDS
pub const RENOTICE_SECONDS: i64 = 10 * 60;
/// Dürtmenin kendi turu bu kadar içinde biter: sonrası GERÇEK etkinlik sayılır.
///
/// py: steward_keepwarm.REAL_ACTIVITY_SLACK
pub const REAL_ACTIVITY_SLACK: i64 = 300;
/// İşi bilinmeyen (ya da bitmiş) oturuma giden hafif dürtme.
///
/// py: steward_keepwarm.KEEPWARM_TEXT
pub const KEEPWARM_TEXT: &str = "[keepwarm] Yalnızca 'ok' yaz; başka hiçbir şey yapma, araç çağırma.";
/// py: steward_keepwarm.SKIP_PHASES
pub const SKIP_PHASES: [&str; 2] = ["done", "paused"];
/// Zincir kapanışının proje durdurma gerekçesi (`{n}` = dürtme sayısı).
///
/// py: steward_keepwarm.CHAIN_PAUSE_REASON
pub const CHAIN_PAUSE_REASON: &str = "keepwarm zinciri: {n} dürtmede iş yok";

fn chain_pause_reason(n: i64) -> String {
    CHAIN_PAUSE_REASON.replace("{n}", &n.to_string())
}

/// Oturum neden dürtülmez: "" (dürtülebilir) | `not_local_claude` | `busy` | `not_project` | `phase` | `only_task` |
/// `small_context` | `unknown_age` | `not_due` (52-58 dk penceresi dışında).
///
/// py: steward_keepwarm._skip_reason
pub fn skip_reason(v: &SessionView, projects: &IndexMap<String, Project>, cfg: &Config, now: f64) -> &'static str {
    if !v.running || v.cli != "claude" || !v.tmux || !matches!(v.host.as_str(), "local" | "") {
        return "not_local_claude";
    }
    if v.busy != Some(false) || v.subagent_active || v.subagent_unknown {
        return "busy";
    }
    let Some(proj) = projects.get(v.project()) else { return "not_project" };
    if SKIP_PHASES.contains(&proj.phase.as_str()) {
        return "phase";
    }
    if proj.only_task {
        return "only_task"; // yalnız görev: önbellek dürtmesi `devam:` ile TODO işi verirdi (zincir kapatması da yok)
    }
    if v.context_tokens.is_none_or(|tok| tok < cfg.keepwarm_min_tokens) {
        return "small_context";
    }
    if v.last_activity == 0.0 {
        return "unknown_age";
    }
    let age = now - v.last_activity;
    if age < cfg.keepwarm_after_minutes.saturating_mul(60) as f64 || age >= DEADLINE_SECONDS as f64 {
        return "not_due";
    }
    ""
}

/// Zincir kapanışı YALNIZ iş sahipte bekliyorsa (TBD#169): projenin açık sahip sorusu var (`owner_projects`) ya da son
/// cevap sahip beklentisini söylüyor. Başka projeyi/dış işi bekleyen oturum kapanmaz.
///
/// py: steward_keepwarm._waits_on_owner
pub fn waits_on_owner(v: &SessionView, owner_projects: &[String]) -> bool {
    owner_projects.iter().any(|p| p == v.project()) || owner_wait(&v.last_assistant)
}

/// Zincir dolsa da durdurulmayan proje (TBD#163 b): `keepwarm_pause_exempt` listesi ya da notta "devam etmeli".
///
/// py: steward_keepwarm.chain_exempt
pub fn chain_exempt(proj: &Project, cfg: &Config) -> bool {
    let listed = cfg.keepwarm_pause_exempt.split(',').map(pyc::strip).any(|x| !x.is_empty() && x == proj.name);
    listed || proj.notes.to_lowercase().contains("devam etmeli")
}

/// Dürtme metni: oturum gerçek STEWARD-NEXT bildirdiyse (başarısız tur değilse) `devam: <o iş>`; yoksa notta gerçek
/// `sıradaki:` işi var VE son cevap "bitti" demiyorsa `devam: <iş>`; yoksa `KEEPWARM_TEXT`. Boş son cevap bitti sayılmaz.
///
/// py: steward_keepwarm.keepwarm_text
pub fn keepwarm_text(proj: Option<&Project>, v: &SessionView, open_work: Option<OpenWork<'_>>) -> String {
    let last = v.last_assistant.as_str();
    let stated = marker_next_work(last);
    if !stated.is_empty() && !turn_failed(last) {
        // oturum kendi sahipsiz işini bildirdi: 'yalnızca ok yaz' o işi durdururdu
        return one_line(&format!("devam: {stated}"), 400);
    }
    let hint = proj.map(|p| next_work_hint(p, open_work, true)).unwrap_or_default();
    if hint.is_empty() || !idle_finish_marker(last).0.is_empty() {
        return KEEPWARM_TEXT.to_string();
    }
    one_line(&format!("devam: {hint}"), 400)
}

/// Keepwarm YALNIZ iş sürecek oturuma: (a) son yanıtta gerçek STEWARD-NEXT, (b) iletilecek cevabı bekleyen proje
/// (`answer_pending`), (c) oturum "yok"/"sahipte" demiyorsa notta `sıradaki: <iş>` ya da sahipsiz açık TODO maddesi.
/// `open_work`in `None` dönüşü (bilinmiyor, Python istisnası dahil) iş yok sayılır.
///
/// py: steward_keepwarm.has_work
pub fn has_work(
    proj: Option<&Project>,
    v: &SessionView,
    open_work: Option<OpenWork<'_>>,
    answer_pending: &[String],
) -> bool {
    let txt = v.last_assistant.as_str();
    if !marker_next_work(txt).is_empty() {
        return true;
    }
    if answer_pending.iter().any(|p| p == v.project()) {
        return true;
    }
    if next_none_stated(txt) || owner_wait(txt) {
        return false;
    }
    if proj.is_some_and(|p| !next_work_hint(p, None, true).is_empty()) {
        return true;
    }
    open_work.and_then(|f| f(v.project())).is_some_and(|n| n > 0)
}

/// Dürtülecek oturumlar için `keepwarm` eylemleri (ve zincir dolunca `idle_close`) + güncellenmiş state
/// (`state["keepwarm"][ad] = {at, n}`; kapanışta `closed_at`, `mode`; act'te `ho_pending`/`ho_close`/`ho_pause`).
/// `keepwarm` dry/act değilse ya da drain'de hiçbir şey. Aynı boşta dönemi için bir kez; `planned`ın dokunduğu oturum
/// atlanır. Bozuk tipli state alanında `BadValue` (Python istisnası).
///
/// py: steward_keepwarm.plan_keepwarm
pub fn plan_keepwarm(
    input: IdleInput<'_>,
    open_work: Option<OpenWork<'_>>,
    owner_projects: &[String],
    answer_pending: &[String],
) -> Result<IdlePlan, BadValue> {
    let IdleInput { views, state, cfg, now, planned, world, .. } = input;
    if !matches!(cfg.keepwarm.as_str(), "dry" | "act") || cfg.drain {
        return Ok((Vec::new(), state.clone()));
    }
    let own = world.map(|w| w.own_projects(input.projects));
    let projects = own.as_ref().unwrap_or(input.projects);
    let mut rec_all = dict_of(state.get("keepwarm"))?;
    let touched: BTreeSet<&str> = planned.iter().map(|a| a.name.as_str()).collect();
    let mut ho_pending = dict_of(state.get("ho_pending"))?;
    let mut ho_close = dict_of(state.get("ho_close"))?;
    let mut ho_pause = dict_of(state.get("ho_pause"))?;
    let ho_pending_before = ho_pending.clone(); // kapanış koşulu döngü öncesi kaydı ayrıca sorar
    let max = cfg.keepwarm_max_consecutive;
    let slack = REAL_ACTIVITY_SLACK as f64;
    let mut out: Vec<Action> = Vec::new();
    for v in views {
        // diyalogdaki/onay kutusundaki oturuma tuş basılmaz; devir/kapanış sürecindeki oturuma dürtme YOK
        if touched.contains(v.name.as_str())
            || ho_pending.contains_key(&v.name)
            || v.question_open
            || !v.waiting_for.is_empty()
        {
            continue;
        }
        let rec = dict_of(rec_all.get(&v.name))?;
        let (at, n) = (float_of(rec.get("at"))?, int_of(rec.get("n"))?);
        let skip = skip_reason(v, projects, cfg, now);
        let real = v.last_activity > at + slack;
        // zincir dolduysa kapanış `not_due` penceresini BEKLEMEZ: önbellek SICAKKEN devir ucuz
        let chain_full = skip == "not_due" && v.last_activity != 0.0 && n >= max && !real;
        if !skip.is_empty() && !chain_full {
            continue;
        }
        if world.is_some_and(|w| w.session_class(&v.name, v.blueprint.as_deref()) != "own") {
            continue;
        }
        if at != 0.0 && now - at < RENOTICE_SECONDS as f64 {
            continue; // bu boşta dönem için zaten dürtüldü/kaydedildi
        }
        let chain = if real { 0 } else { n };
        let proj = projects.get(v.project());
        if chain >= max {
            let close = cfg.keepwarm_chain_close.as_str();
            let closed = truthy_at(&rec, "closed_at") && rec.get("mode").and_then(Value::as_str) == Some(close);
            if matches!(close, "dry" | "act")
                && !closed
                && proj.is_some_and(|p| !chain_exempt(p, cfg))
                && waits_on_owner(v, owner_projects)
                && v.tmux
                && !ho_pending_before.contains_key(&v.name)
            {
                let reason = chain_pause_reason(chain);
                let payload = doc(json!({
                    "project": v.project(), "idle_secs": (now - v.last_activity) as i64,
                    "threshold": cfg.keepwarm_after_minutes.saturating_mul(60), "n": chain, "mode": "handover",
                    "pause": false, "marker": "keepwarm_chain", "next": "", "pause_reason": reason
                }));
                let why = format!("keepwarm zinciri doldu ({chain} dürtme, gerçek etkinlik yok)");
                out.push(Action::new("idle_close", &v.name, why, payload));
                let mut marked = rec.clone();
                marked.insert("closed_at".into(), json!(now));
                marked.insert("mode".into(), json!(close));
                rec_all.insert(v.name.clone(), Value::Object(marked));
                if close == "act" && cfg.mode != "observe" {
                    ho_pending.insert(v.name.clone(), json!(now));
                    ho_close.insert(v.name.clone(), json!(v.project()));
                    ho_pause.insert(v.name.clone(), json!(reason));
                }
            }
            continue;
        }
        if !has_work(proj, v, open_work, answer_pending) {
            continue; // işi olmayan oturumun önbelleği SOĞUSUN (cevap gelince tek soğuk uyanış daha ucuz)
        }
        let step = chain.saturating_add(1);
        rec_all.insert(v.name.clone(), json!({"at": now, "n": step}));
        let payload = doc(json!({
            "project": v.project(), "age_min": pyc::round_to((now - v.last_activity) / 60.0, 1),
            "tokens": v.context_tokens, "n": step, "text": keepwarm_text(proj, v, open_work)
        }));
        out.push(Action::new("keepwarm", &v.name, "keepwarm", payload));
    }
    if out.is_empty() {
        return Ok((Vec::new(), state.clone()));
    }
    let mut st = state.clone();
    st.insert("keepwarm".into(), Value::Object(rec_all));
    if !ho_pause.is_empty() {
        // Python: önceki state'te bekleyen `ho_pause` varsa da üçü birlikte yazılır
        st.insert("ho_pending".into(), Value::Object(ho_pending));
        st.insert("ho_close".into(), Value::Object(ho_close));
        st.insert("ho_pause".into(), Value::Object(ho_pause));
    }
    Ok((out, st))
}
