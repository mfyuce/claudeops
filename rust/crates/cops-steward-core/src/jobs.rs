//! Dış iş kuyruğu (varaka) istemcisinin saf kararları, C8a ilk yarı: `py/claudeops/steward_jobs.py`nin kayıt,
//! uzak yanıt, iletim ve yoklama zamanlaması kısmının birebir karşılığı.
//!
//! Bu kimliğin varaka'ya gönderdiği işlerin yerel kaydı (`jobs.json`, sözlük listesi) okunur; bitmiş ya da onay
//! bekleyen işin bildirimi İLGİLİ projenin çalışan, boşta oturumuna `deliver_job` eylemiyle iletilir (oturum
//! AÇILMAZ). SAF: kayıtlar ve uzak yanıt gövdesi parametreyle, saat `now` ile gelir. Dosya/kilit (`load_jobs`,
//! `save_record`, `update_records`, `mark_delivered`, `mark_attempt`), HTTP (`request_json`, `poll_jobs`,
//! `submit_job`) G/Ç'dir, burada yok. İkinci yarı (`parse_auto_request`, `sql_from_file_text`, tür kataloğu,
//! `validate_url`, `make_idempotency_key`) `crate::jobs2`de.

use crate::cards::BadValue;
use crate::prompts::{bad, is_project_session};
use crate::pyc;
use crate::recovery::{doc, float_of, int_of, truthy_at};
use crate::types::{Action, Project, SessionView, World};
use crate::world::plan_deliveries;
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::BTreeSet;

type Doc = Map<String, Value>;

/// Açık (yoklanan) bilinen durumlar.
///
/// py: steward_jobs.OPEN_STATES
pub const OPEN_STATES: [&str; 3] = ["awaiting_approval", "queued", "running"];
/// Aynı istek yeniden gönderilebilir (yerel tekilleştirme bunları eşlemez).
///
/// py: steward_jobs.RETRYABLE_STATES
pub const RETRYABLE_STATES: [&str; 2] = ["failed", "lost"];
/// Bitmiş durumlar (`lost`: varaka işi 404 verdi).
///
/// py: steward_jobs.TERMINAL_STATES
pub const TERMINAL_STATES: [&str; 4] = ["done", "failed", "cancelled", "lost"];
/// Onay bekleyen iş için en sık yoklama (sn).
///
/// py: steward_jobs.JOB_POLL_SECONDS
pub const JOB_POLL_SECONDS: i64 = 45;
/// Kuyrukta/çalışan iş için yoklama aralığı (sn).
///
/// py: steward_jobs.JOB_POLL_FAST_SECONDS
pub const JOB_POLL_FAST_SECONDS: f64 = 5.0;
/// Bir yoklama turunda en çok bu kadar iş (uygulama adımında kullanılır).
///
/// py: steward_jobs.POLL_MAX_PER_RUN
pub const POLL_MAX_PER_RUN: usize = 20;
/// Yoklama zaman aşımı (sn; G/Ç adımında).
///
/// py: steward_jobs.HTTP_TIMEOUT
pub const HTTP_TIMEOUT: f64 = 5.0;
/// Gönderim zaman aşımı (sn; G/Ç adımında).
///
/// py: steward_jobs.SUBMIT_TIMEOUT
pub const SUBMIT_TIMEOUT: f64 = 120.0;
/// `result_summary` üst sınırı (kod noktası; varaka sözleşmesi).
///
/// py: steward_jobs.SUMMARY_CHARS
pub const SUMMARY_CHARS: usize = 2000;
/// `error` üst sınırı (kod noktası).
///
/// py: steward_jobs.ERROR_CHARS
pub const ERROR_CHARS: usize = 400;
/// Bir işte en çok bu kadar dosya (varaka varsayılanı).
///
/// py: steward_jobs.MAX_FILES
pub const MAX_FILES: usize = 50;
/// Servis erişilemezse geri çekilme tabanı (sn): 30, 60, 120 …
///
/// py: steward_jobs.BACKOFF_BASE
pub const BACKOFF_BASE: f64 = 30.0;
/// Geri çekilme üst sınırı (sn).
///
/// py: steward_jobs.BACKOFF_MAX
pub const BACKOFF_MAX: f64 = 600.0;
/// İletim bu kadar başarısız olursa bırakılır (kayıt kalır).
///
/// py: steward_jobs.DELIVER_MAX_ATTEMPTS
pub const DELIVER_MAX_ATTEMPTS: i64 = 5;
/// Varsayılan servis adı.
///
/// py: steward_jobs.DEFAULT_SERVICE
pub const DEFAULT_SERVICE: &str = "varaka";

/// `job_view`un kopyaladığı alanlar (sırasıyla).
const VIEW_KEYS: [&str; 16] = [
    "id",
    "service",
    "project",
    "kind",
    "state",
    "created_at",
    "last_polled",
    "delivered",
    "idempotency_key",
    "result_summary",
    "approval_state",
    "error_code",
    "error",
    "artifacts",
    "position",
    "wait_reason",
];

const APPROVAL_NOTE: &str = "waiting for a HUMAN admin to approve in varaka; do not try to approve it, tell the owner";

/// `x or y or ...`: ilk doğru (truthy) değer.
pub(crate) fn first_truthy<'a>(vals: impl IntoIterator<Item = Option<&'a Value>>) -> Option<&'a Value> {
    vals.into_iter().flatten().find(|v| pyc::truthy(v))
}

/// `str(v or "")`
fn text_or_empty(v: Option<&Value>) -> String {
    first_truthy([v]).map(pyc::str_of).unwrap_or_default()
}

/// `str(v or default)` (f-string içinde de aynı biçim).
pub(crate) fn text_or(v: Option<&Value>, default: &str) -> String {
    first_truthy([v]).map_or_else(|| default.to_string(), pyc::str_of)
}

/// `v in (A, B, ...)` (dizge sabitleri): yalnız eşit dizge doğrudur.
fn str_in(v: Option<&Value>, set: &[&str]) -> bool {
    v.and_then(Value::as_str).is_some_and(|s| set.contains(&s))
}

/// `str(j.get("id")) == str(job_id)` ve (servis verildiyse) aynı servis: ilk eşleşen kayıt.
///
/// py: steward_jobs.find_job
pub fn find_job<'a>(jobs: &'a [Doc], job_id: &Value, service: &str) -> Option<&'a Doc> {
    let want = pyc::str_of(job_id);
    jobs.iter().find(|j| {
        pyc::str_of(j.get("id").unwrap_or(&Value::Null)) == want
            && (service.is_empty() || j.get("service").and_then(Value::as_str) == Some(service))
    })
}

/// Açık = bilinen açık durum YA DA bilinmeyen (boş olmayan dizge) durum; yalnız `TERMINAL_STATES` ve durumsuz kayıt
/// kapalıdır (varaka yeni bir ara durum dönerse iş yoklanmaya devam eder).
///
/// py: steward_jobs.is_open
pub fn is_open(job: &Doc) -> bool {
    match job.get("state") {
        Some(Value::String(s)) => !s.is_empty() && !TERMINAL_STATES.contains(&s.as_str()),
        _ => false,
    }
}

/// py: steward_jobs.is_known_state
pub fn is_known_state(state: &Value) -> bool {
    str_in(Some(state), &OPEN_STATES) || str_in(Some(state), &TERMINAL_STATES)
}

/// Yeni yerel iş kaydı (`now` çağırandan; Python'da `None` = `time.time()`).
///
/// py: steward_jobs.new_record
pub fn new_record(
    service: &str,
    remote_id: &Value,
    project: &str,
    kind: &str,
    state: &str,
    idem_key: &str,
    now: f64,
) -> Doc {
    doc(json!({
        "id": remote_id, "service": service, "project": project, "requester": project, "kind": kind, "state": state,
        "created_at": now, "last_polled": 0.0, "delivered": false, "idempotency_key": idem_key, "result_summary": "",
        "notified": [], "attempts": 0
    }))
}

/// Beyin/CLI'ya gösterilen kayıt: `VIEW_KEYS`ten `None`/`""`/`[]` olmayanlar + `open`; onay bekliyorsa `note`.
///
/// py: steward_jobs.job_view
pub fn job_view(j: &Doc) -> Doc {
    let empty = |v: &Value| match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    };
    let mut out = Doc::new();
    for k in VIEW_KEYS {
        if let Some(v) = j.get(k).filter(|v| !empty(v)) {
            out.insert(k.to_string(), v.clone());
        }
    }
    out.insert("open".into(), json!(is_open(j)));
    if j.get("state").and_then(Value::as_str) == Some("awaiting_approval") {
        out.insert("note".into(), json!(APPROVAL_NOTE));
    }
    out
}

/// Uzak yanıttaki onay durumu: `approval_state`, yoksa `approval` (sözlükse onun `state`/`approval_state`'i); `str()`.
///
/// py: steward_jobs._approval_state
pub fn approval_state(remote: &Doc) -> String {
    let inner = match remote.get("approval") {
        Some(Value::Object(a)) => first_truthy([a.get("state"), a.get("approval_state")]),
        other => other,
    };
    first_truthy([remote.get("approval_state"), inner]).map(pyc::str_of).unwrap_or_default()
}

/// `GET /api/jobs/{id}` gövdesinden kaydın GÜNCELLENECEK alanları. Bilinmeyen alan yok sayılır; `state` yoksa yalnız
/// `last_polled` ilerler; durum değiştiyse `updated_at` ve `attempts = 0` (yeni iletim aşaması).
///
/// py: steward_jobs.apply_remote
pub fn apply_remote(rec: &Doc, remote: &Doc, now: f64) -> Doc {
    let mut upd = Doc::new();
    upd.insert("last_polled".into(), json!(now));
    let state = text_or_empty(remote.get("state"));
    if !state.is_empty() {
        upd.insert("state".into(), json!(state));
    }
    let summary = match remote.get("result") {
        Some(Value::Object(res)) => match text_or_empty(res.get("summary")) {
            s if s.is_empty() && !res.is_empty() => {
                pyc::head(&pyc::json_dumps(&Value::Object(res.clone())), 500).to_string()
            }
            s => s,
        },
        Some(res) if pyc::truthy(res) => pyc::str_of(res),
        _ => String::new(),
    };
    if !summary.is_empty() {
        upd.insert("result_summary".into(), json!(pyc::head(&summary, SUMMARY_CHARS)));
    }
    for (key, limit) in [("error_code", 48), ("error", ERROR_CHARS)] {
        if let Some(v) = first_truthy([remote.get(key)]) {
            upd.insert(key.into(), json!(pyc::head(&pyc::str_of(v), limit)));
        }
    }
    let ap = approval_state(remote);
    if !ap.is_empty() {
        upd.insert("approval_state".into(), json!(ap));
    }
    if let Some(Value::Array(arts)) = remote.get("artifacts") {
        let names: Vec<String> = arts
            .iter()
            .take(10)
            .map(|a| {
                let name = match a {
                    Value::Object(o) => pyc::str_of(o.get("name").unwrap_or(&Value::Null)),
                    _ => pyc::str_of(a),
                };
                pyc::head(&name, 120).to_string() // NP-9
            })
            .collect();
        if !names.is_empty() {
            upd.insert("artifacts".into(), json!(names));
        }
    }
    if let Some(pos) = remote.get("position").filter(|v| !v.is_null()) {
        upd.insert("position".into(), pos.clone());
    }
    if let Some(v) = first_truthy([remote.get("wait_reason")]) {
        upd.insert("wait_reason".into(), json!(pyc::head(&pyc::str_of(v), 80)));
    }
    if !state.is_empty() && rec.get("state").and_then(Value::as_str) != Some(state.as_str()) {
        upd.insert("updated_at".into(), json!(now));
        upd.insert("attempts".into(), json!(0));
    }
    upd
}

/// Varaka yanıtı farklı (boş olmayan dizge) bir `requester` taşıyorsa iş bu kayda ait SAYILMAZ.
///
/// py: steward_jobs.requester_mismatch
pub fn requester_mismatch(rec: &Doc, remote: &Doc) -> bool {
    match remote.get("requester") {
        Some(Value::String(r)) => !r.is_empty() && rec.get("requester").and_then(Value::as_str) != Some(r.as_str()),
        _ => false,
    }
}

/// `"awaiting_approval" in (v or [])`: liste öğesi, dizgede alt dize, sözlükte anahtar; dolu sayı/bool `TypeError`.
fn notified_has(v: Option<&Value>, needle: &str) -> Result<bool, BadValue> {
    match first_truthy([v]) {
        None => Ok(false),
        Some(Value::Array(a)) => Ok(a.iter().any(|x| x.as_str() == Some(needle))),
        Some(Value::String(s)) => Ok(s.contains(needle)),
        Some(Value::Object(o)) => Ok(o.contains_key(needle)),
        Some(other) => Err(bad(other)),
    }
}

/// İletilecek aşama: "result" (bitmiş, iletilmemiş), "approval" (onay bekliyor, bildirimi iletilmemiş), yoksa "".
/// İletilmişse ya da deneme sayısı `DELIVER_MAX_ATTEMPTS`e ulaştıysa "". Bozuk `attempts`/`notified` Python'da
/// istisnadır (`BadValue`); yalnız okundukları noktaya gelinirse.
///
/// py: steward_jobs.pending_stage
pub fn pending_stage(job: &Doc) -> Result<&'static str, BadValue> {
    if truthy_at(job, "delivered") || int_of(job.get("attempts"))? >= DELIVER_MAX_ATTEMPTS {
        return Ok("");
    }
    if str_in(job.get("state"), &TERMINAL_STATES) {
        return Ok("result");
    }
    if job.get("state").and_then(Value::as_str) == Some("awaiting_approval")
        && !notified_has(job.get("notified"), "awaiting_approval")?
    {
        return Ok("approval");
    }
    Ok("")
}

/// `sorted(jobs, key=lambda x: float(x.get("created_at") or 0))` (kararlı). Anahtar hatası Python'daki gibi; anahtarı NaN
/// olan iki ya da daha çok kayıtta sonuç timsort'un karşılaştırma sırasına bağlıdır: taklit edilmez, `BadValue`.
fn by_created(jobs: &[Doc]) -> Result<Vec<&Doc>, BadValue> {
    let mut keyed = Vec::with_capacity(jobs.len());
    for j in jobs {
        keyed.push((float_of(j.get("created_at"))?, j));
    }
    if keyed.len() > 1 && keyed.iter().any(|(k, _)| k.is_nan()) {
        return Err(BadValue("created_at NaN: sıralama timsort'a bağlı (taşınmadı)".into()));
    }
    keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(keyed.into_iter().map(|(_, j)| j).collect())
}

#[allow(clippy::too_many_arguments)] // Python imzası birebir
/// Bitmiş/onay bekleyen işlerin bildirimini İLGİLİ PROJENİN çalışan, boşta oturumuna iletecek `deliver_job` eylemleri
/// ve yeni state (yalnız `last_directive_at`; eylem yoksa aynen). `deliver_answer` ile aynı kural: oturum meşgulse,
/// alt ajanlıysa ya da `planned` aynı oturuma dokunmuşsa sonraki tick; çalışmıyorsa bekler. Yalnız bu kimliğin
/// projeleri (`world` varsa sahiplik süzgeci). İşler `created_at` sırasıyla; sıralama ve `pending_stage` Python'daki
/// gibi tembel: `limit <= 0` ise hiç, `limit`e ulaşınca sonraki işler okunmaz (hataları da çıkmaz).
///
/// py: steward_jobs.plan_job_deliveries
pub fn plan_job_deliveries(
    views: &[SessionView],
    projects: &IndexMap<String, Project>,
    jobs: &[Doc],
    planned: &[Action],
    state: &Doc,
    now: f64,
    world: Option<&World>,
    limit: i64,
) -> Result<(Vec<Action>, Doc), BadValue> {
    if jobs.is_empty() {
        return Ok((Vec::new(), state.clone()));
    }
    let own = world.map(|w| w.own_projects(projects));
    let projects = own.as_ref().unwrap_or(projects);
    let mine: Vec<SessionView> = views
        .iter()
        .filter(|v| {
            is_project_session(v, projects)
                && world.is_none_or(|w| w.session_class(&v.name, v.blueprint.as_deref()) == "own")
        })
        .cloned()
        .collect();
    let mut taken: BTreeSet<String> = planned.iter().map(|a| a.name.clone()).collect();
    // Python'da sıralama üretecin ilk adımında olur; teslim döngüsü `limit <= 0`da üreteci hiç çekmez
    let ordered = if limit > 0 { by_created(jobs)? } else { Vec::new() };
    let failed: RefCell<Option<BadValue>> = RefCell::new(None);
    let entries = ordered
        .into_iter()
        .map_while(|j| match pending_stage(j) {
            Ok(stage) => Some((j, stage)),
            Err(e) => {
                *failed.borrow_mut() = Some(e);
                None
            }
        })
        .filter_map(|(j, stage)| {
            let proj = text_or_empty(j.get("project"));
            if stage.is_empty() || !projects.contains_key(&proj) {
                return None;
            }
            let payload = doc(json!({
                "job_id": j.get("id").cloned().unwrap_or(Value::Null),
                "service": j.get("service").cloned().unwrap_or(Value::Null),
                "stage": stage
            }));
            Some((proj, move |v: &SessionView| Action::new("deliver_job", &v.name, "job", payload.clone())))
        });
    let got = plan_deliveries(entries, &mine, &mut taken, state, now, limit);
    if let Some(e) = failed.into_inner() {
        return Err(e);
    }
    got
}

/// `job["artifacts"][:10]` ve `", ".join(...)`: liste öğeleri dizge olmalı, dizgede ilk 10 karakter tek tek; sözlük,
/// sayı ya da dizge olmayan öğe Python'da istisna.
fn artifact_names(v: &Value) -> Result<String, BadValue> {
    let mut names = Vec::new();
    match v {
        Value::Array(a) => {
            for x in a.iter().take(10) {
                names.push(x.as_str().ok_or_else(|| bad(x))?.to_string());
            }
        }
        Value::String(s) => names.extend(pyc::head(s, 10).chars().map(String::from)),
        other => return Err(bad(other)),
    }
    Ok(names.join(", "))
}

/// Proje oturumuna gidecek iş bildirimi (kısa; ayrıntı varaka'da). `stage == "approval"` onay bildirimi, başka her değer
/// sonuç. `lang` yalnız `en` ise İngilizce. Sonuçta durum etiketi için hashlenemez durum (liste/sözlük) ve okunamayan
/// `artifacts` Python'da istisnadır (`BadValue`).
///
/// py: steward_jobs.build_job_message
pub fn build_job_message(job: &Doc, stage: &str, lang: &str) -> Result<String, BadValue> {
    let tr = lang != "en";
    let jid = pyc::str_of(job.get("id").unwrap_or(&Value::Null));
    let kind = text_or(job.get("kind"), "?");
    let svc = text_or(job.get("service"), DEFAULT_SERVICE);
    if stage == "approval" {
        let (head, note) = if tr {
            (
                format!("[{svc} iş kuyruğu] İş #{jid} ({kind}) ONAY BEKLİYOR."),
                "Yalnız insan yönetici varaka'da onaylayabilir; sen onaylama/onay çağrısı yapma, \
                 sahibine haber verildi. Onaylanınca iş kendiliğinden başlar; sonucunu ayrıca ileteceğim.",
            )
        } else {
            (
                format!("[{svc} job queue] Job #{jid} ({kind}) is AWAITING APPROVAL."),
                "Only a human admin can approve it in varaka; do not try to approve it, the owner has been told. \
                 It starts on its own once approved; I will report the result separately.",
            )
        };
        return Ok(format!("{head}\n{note}"));
    }
    let label = match first_truthy([job.get("state")]) {
        None => String::new(),
        Some(Value::String(s)) => {
            let known = match s.as_str() {
                "done" => Some(if tr { "BİTTİ" } else { "DONE" }),
                "failed" => Some(if tr { "BAŞARISIZ" } else { "FAILED" }),
                "cancelled" => Some(if tr { "İPTAL EDİLDİ" } else { "CANCELLED" }),
                "lost" => Some(if tr { "KAYIP (varaka 404)" } else { "LOST (varaka 404)" }),
                _ => None,
            };
            known.map_or_else(|| s.clone(), str::to_string)
        }
        Some(v @ (Value::Array(_) | Value::Object(_))) => return Err(bad(v)), // `label.get(...)`: unhashable
        Some(v) => pyc::str_of(v),
    };
    let first = if tr {
        format!("[{svc} iş kuyruğu] İş #{jid} ({kind}): {label}.")
    } else {
        format!("[{svc} job queue] Job #{jid} ({kind}): {label}.")
    };
    let mut lines = vec![first];
    if let Some(v) = first_truthy([job.get("result_summary")]) {
        let head = if tr { "Özet: " } else { "Summary: " };
        lines.push(format!("{head}{}", pyc::head(&pyc::str_of(v), SUMMARY_CHARS)));
    }
    if truthy_at(job, "error_code") || truthy_at(job, "error") {
        let parts = [text_or_empty(job.get("error_code")), text_or_empty(job.get("error"))];
        let joined = parts.iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" ");
        lines.push(format!("{}{joined}", if tr { "Hata: " } else { "Error: " }));
    }
    if let Some(arts) = first_truthy([job.get("artifacts")]) {
        let names = artifact_names(arts)?;
        lines.push(if tr {
            format!("Çıktılar: {names}  (GET /api/jobs/{jid}/artifacts/<ad>)")
        } else {
            format!("Artifacts: {names}  (GET /api/jobs/{jid}/artifacts/<name>)")
        });
    }
    Ok(lines.join("\n"))
}

/// Açık işin yoklama aralığı: onay beklerken yavaş (`JOB_POLL_SECONDS`), kuyrukta/çalışırken hızlı.
///
/// py: steward_jobs.job_interval
pub fn job_interval(j: &Doc) -> f64 {
    if j.get("state").and_then(Value::as_str) == Some("awaiting_approval") {
        JOB_POLL_SECONDS as f64
    } else {
        JOB_POLL_FAST_SECONDS
    }
}

/// Yoklama zamanı gelmiş açık işler (sırası korunur). `interval` verilirse tüm işlere o aralık, verilmezse
/// `job_interval`; `force` aralığa bakmaz. Bozuk `last_polled` yalnız aralığa bakılan açık işte `BadValue`.
///
/// py: steward_jobs.due_jobs
pub fn due_jobs(jobs: &[Doc], now: f64, interval: Option<f64>, force: bool) -> Result<Vec<Doc>, BadValue> {
    let mut out = Vec::new();
    for j in jobs.iter().filter(|j| is_open(j)) {
        if force || now - float_of(j.get("last_polled"))? >= interval.unwrap_or_else(|| job_interval(j)) {
            out.push(j.clone());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(v: Value) -> Doc {
        doc(v)
    }

    #[test]
    fn notified_membership_like_python() {
        let job = |n: Value| d(json!({"state": "awaiting_approval", "notified": n}));
        assert_eq!(pending_stage(&job(json!(["awaiting_approval"]))).ok(), Some(""));
        assert_eq!(pending_stage(&job(json!("xawaiting_approvalx"))).ok(), Some("")); // dizgede alt dize
        assert_eq!(pending_stage(&job(json!({"awaiting_approval": 1}))).ok(), Some("")); // sözlükte anahtar
        assert_eq!(pending_stage(&job(json!(0))).ok(), Some("approval"));
        assert!(pending_stage(&job(json!(5))).is_err());
        assert_eq!(pending_stage(&d(json!({"state": "done", "notified": 5}))).ok(), Some("result"));
    }

    #[test]
    fn nan_sort_is_refused_only_when_compared() {
        let one = [d(json!({"created_at": "nan"}))];
        assert!(by_created(&one).is_ok());
        let two = [d(json!({"created_at": "nan"})), d(json!({"created_at": 1}))];
        assert!(by_created(&two).is_err());
        let keys = [d(json!({"id": 1, "created_at": 2})), d(json!({"id": 2, "created_at": -0.0})), d(json!({"id": 3}))];
        let ids: Vec<Value> = by_created(&keys).expect("sıra").iter().map(|j| j["id"].clone()).collect();
        assert_eq!(ids, vec![json!(2), json!(3), json!(1)]); // -0.0 == 0: kararlı
    }
}
