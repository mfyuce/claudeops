//! C8d dilim 42 (G4): soru girişi ve cevap kapısı. Python `web_steward.py`: `http_ask` (soru aç + ntfy), `_known_sids`,
//! `_find_question_any`, `http_question_page` (`/q/<id>` GET/POST: kimlik çözümü, sorunun kendi anahtarıyla sabit zamanlı yetki, HTML),
//! `http_answer` (beyin ve sahip kolları: `brain_may_answer`, `job_request_gate`, RED akışı, `escalate_routine`, `answer_question` +
//! `answer` günlüğü + `persist_if_due`), `_brain_ask_answer` (ASK kapısı: `ask_gate` shadow|on, `answer_gate` eklentisi), `_claim_ask_gate`,
//! `_record_brain_denied`, `_job_red_seen` (süreç içi sözlük), `_job_red_feedback` (direktif).
//!
//! TASARIM: karar çekirdekte (`cops_steward_core::{store, gates, ask, notify, questions}`); burası yalnız G/Ç ve akış. Dış dünya PORTLAR:
//! ntfy `notify(sid, metin)`, `answer_gate` eklentisi (yoksa kapalı düşer), direktif (`DirectiveReq` = `_give_directive`), iş türü kataloğu,
//! `auto_detail`, `review_where` (`apply_review_where_answer`), `after_answer` (`invalidate_summary` + `notify_status_changed`), uzak host + git
//! (`persist`). Beyin tarafı, `python_gate` ve kimlik başına bellek kilidi (`ctx.lock`) ÇAĞIRANDA kalır; `QaCtx::now` tek saat. HTTP bağı
//! `realports_ops.rs` (dilim 77; yalnız `cops-stewardd --apply --wire-sess`).
//!
//! SAHİP KARARI (q20261208_162743_d912, main `4f4d0ca4`): ntfy bildirimine `/q/<id>?k=` bağlantısı ve `Click` başlığı KONMAZ. [`http_ask`]
//! bildirimi `question_notification(q, "", ..)` ile kurar (yalnız soru metni + seçenekler + CLI ipucu); bağlantı yalnız yetkili API yanıtındaki
//! `link` alanında kalır. `/q/<id>` SAYFASI (anahtar yetkisi) main'de DURUR: [`question_page`] taşındı.
//!
//! Bilinçli farklar: Python istisnası (`ValueError` dışı) `Err`; `repr(e)` metinleri portun döndürdüğü metindir; `access_check` bool döner
//! (Python'da fırlarsa False sayılır: çağıran bağ bunu yapar); `review_where` cevabı yalnız port çağrısıdır (Python `apply_review_where_answer`
//! `answer_question` içinde, kilit dışında); okunamayan soru deposu "soru yok" sayılır (Python `load_questions` bozuk dosyada `[]`).
use crate::apply::DirectiveReq;
use crate::persist::{
    http_answer_persist_only, persist_if_due, persisted_json, GitPort, PersistCtx, PersistPorts,
};
use crate::reader::Reader;
use crate::remotesess::RemoteIo;
use crate::storewrite::StoreWriter;
use crate::tododoc::DocEnv;
use cops_auth::ct_eq;
use cops_state::Json;
use cops_steward_core::consts_gen::{
    BRAIN_ASK_PREFIX, JOB_REQUEST_PREFIX, P_QPAGE_TXT, REVIEW_ASK_SOURCE,
};
use cops_steward_core::store::{AddKind, Ask, Reply};
use cops_steward_core::types::{Config, Question};
use cops_steward_core::{ask, gates, identity, jobs, jobs2, notify, pyc, questions};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::Path;

/// py `BRAIN_DENIED_KEEP_SECONDS`.
pub const BRAIN_DENIED_KEEP_SECONDS: f64 = 14.0 * 86400.0;
/// py `JOB_RED_REPEAT_SECONDS`.
pub const JOB_RED_REPEAT_SECONDS: f64 = 24.0 * 3600.0;
/// py `http_answer`: tanınan `by` değerleri (öteki = `owner_panel`).
pub const OWNER_BY: [&str; 4] = ["owner_phone", "owner_panel", "owner_cli", "cops"];

/// py `_JOB_RED_SEEN`: (kimlik, proje, normalize gerekçe) -> son RED zamanı. Süreç içi (yeniden başlatma sıfırlar).
#[derive(Debug, Default)]
pub struct JobRedSeen {
    map: HashMap<(String, String, String), f64>,
}

/// `re.sub(r"[\d\W_]+", " ", red.lower()).strip()[:80]`
fn job_red_key(red: &str) -> String {
    let mut out = String::new();
    let mut run = false;
    for c in pyc::lower(red).chars() {
        if !pyc::is_alnum(c) || pyc::is_decimal(c) || c == '_' {
            if !run {
                out.push(' ');
                run = true;
            }
        } else {
            out.push(c);
            run = false;
        }
    }
    pyc::head(pyc::strip(&out), 80).to_string()
}

impl JobRedSeen {
    /// py `_job_red_seen`: aynı proje için aynı gerekçeli RED 24 sa içinde daha önce geldi mi. Kaydı da günceller.
    pub fn seen(&mut self, sid: &str, project: &str, red: &str, now: f64) -> bool {
        let key = (sid.to_string(), project.to_string(), job_red_key(red));
        let prev = self.map.get(&key).copied().unwrap_or(0.0);
        self.map.retain(|_, t| now - *t <= JOB_RED_REPEAT_SECONDS);
        self.map.insert(key, now);
        prev != 0.0 && now - prev <= JOB_RED_REPEAT_SECONDS
    }
}

/// `extensions.answer_gate()` kancası (`None` = yok; `Err` metni `f"{type(e).__name__}: {e}"`).
pub type AnswerGate<'a> = Option<&'a mut dyn FnMut(&Value) -> Result<Value, String>>;
/// `access_check(proje, kimlik)` (çok kullanıcı yetkisi; `None` = yok).
pub type AccessCheck<'a> = Option<&'a dyn Fn(&str, &str) -> bool>;

/// İstek bağlamı. `cfg_of`/`env_of` kimlik başına (`/q/` sayfası başka kimliğin sorusunu bulabilir).
pub struct QaCtx<'a> {
    /// `CLAUDEOPS_DIR`
    pub dir: &'a Path,
    /// istek kimliği (`?s=` / `-s`)
    pub sid: &'a str,
    /// `time.time()`
    pub now: f64,
    /// `steward_config(sid)`
    pub cfg_of: &'a dyn Fn(&str) -> Config,
    /// uzak kapı girdileri (kimlik başına dünya)
    pub env_of: &'a dyn Fn(&str) -> DocEnv<'a>,
    /// `_cwd_resolver()`
    pub cwd_of: &'a dyn Fn(&str) -> String,
    /// `_ownership_index()["hosts"].get(proje)`
    pub index_host: &'a dyn Fn(&str) -> String,
    /// `_name_host(proje)` ("" = yerel)
    pub host_of: &'a dyn Fn(&str) -> String,
    /// `public_base()`
    pub public_base: &'a str,
    /// `_known_sids()` (bkz. [`known_sids`])
    pub known_sids: &'a [String],
}

/// Dış kapılar.
pub struct QaPorts<'a> {
    pub io: &'a mut dyn RemoteIo,
    pub git: &'a mut dyn GitPort,
    /// `_notify(steward_config(sid), text)` (`click` HİÇ verilmez)
    pub notify: &'a mut dyn FnMut(&str, &str) -> bool,
    /// `diag_log(ad, **alanlar)`
    pub diag: &'a mut dyn FnMut(&str, Value),
    /// `secrets.token_hex(n)`
    pub hex: &'a mut dyn FnMut(usize) -> String,
    /// `_auto_detail(q, sid)`
    pub auto_detail: &'a mut dyn FnMut(&Question, &str),
    /// `extensions.answer_gate()` (`None` = kanca yok); `Err` metni `f"{type(e).__name__}: {e}"`
    pub answer_gate: AnswerGate<'a>,
    /// `_give_directive(...)` (`Err` = fırlatılan istisnanın `repr`i)
    pub directive: &'a mut dyn FnMut(&DirectiveReq) -> Result<Value, String>,
    /// `_job_kinds_list(sid)`
    pub job_kinds: &'a mut dyn FnMut(&str) -> Vec<String>,
    /// `apply_review_where_answer(q, sid)`
    pub review_where: &'a mut dyn FnMut(&Question, &str),
    /// `invalidate_summary()` + `web_ws.notify_status_changed()`
    pub after_answer: &'a mut dyn FnMut(),
    pub job_red: &'a mut JobRedSeen,
}

/// py `_known_sids`: `default` + ayardaki + diskte dizini olan kimlikler (sıra korunur, yineleme yok).
pub fn known_sids(reader: &Reader) -> Vec<String> {
    let mut out: Vec<String> = vec!["default".into()];
    let mut add = |v: Vec<String>| {
        for s in v {
            if !out.contains(&s) {
                out.push(s);
            }
        }
    };
    if let Ok(s) = reader.settings() {
        add(s.steward_ids());
    }
    add(cops_ep_steward::post::discover_ids(&reader.root("default")));
    out
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// `str(data.get(key) or default)`
fn s_or(data: &Value, key: &str, default: &str) -> String {
    match data.get(key) {
        Some(v) if pyc::truthy(v) => pyc::str_of(v),
        _ => default.to_string(),
    }
}

/// Python `ValueError`: boş ya da sınırı aşan metin.
fn is_refused(e: &str) -> bool {
    e == "empty answer" || e == "empty question" || e.starts_with("answer too long")
}

/// py `_record_brain_denied`: `state.brain_denied[qid] = now` (14 günden eski kayıtlar düşer).
pub fn record_brain_denied(store: &StoreWriter, qid: &str, now: f64) -> Result<(), String> {
    store.edit_state(|st| {
        let mut denied = Map::new();
        if let Some(Value::Object(m)) = st.get("brain_denied") {
            for (k, v) in m {
                let f = match v {
                    Value::Number(n) => n.as_f64(),
                    Value::Bool(b) => Some(f64::from(u8::from(*b))),
                    _ => None,
                };
                if let Some(f) = f.filter(|f| now - *f < BRAIN_DENIED_KEEP_SECONDS) {
                    denied.insert(k.clone(), Value::from(f));
                }
            }
        }
        denied.insert(qid.to_string(), Value::from(now));
        st.insert("brain_denied".into(), Value::Object(denied));
    })
}

/// py `_claim_ask_gate`: soru başına TEK kapı çağrısı; `state.ask_gated[qid]` çağrıdan ÖNCE işaretlenir. `false` = daha önce alınmış.
pub fn claim_ask_gate(store: &StoreWriter, qid: &str, now: f64) -> Result<bool, String> {
    let mut claimed = false;
    store.edit_state_if(|st| {
        let mut gated = match st.get("ask_gated") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        if gated.contains_key(qid) {
            return false;
        }
        gated.insert(qid.to_string(), Value::from(now));
        st.insert("ask_gated".into(), Value::Object(gated));
        claimed = true;
        true
    })?;
    Ok(claimed)
}

/// py `steward_ask.passes`: kanca "izin" dese de çekirdek üç koşulu yeniden denetler (uyuşma, güven >= eşik, rutin risk).
pub fn passes(reply: &Value, threshold: f64) -> bool {
    let Some(r) = reply.as_object() else {
        return false;
    };
    let Some(conf) = r.get("confidence").and_then(Value::as_f64) else {
        return false; // bool Number değildir: Python'da `isinstance(conf, bool)` da reddedilir
    };
    r.get("allow") == Some(&Value::Bool(true))
        && r.get("agree") == Some(&Value::Bool(true))
        && r.get("risk").and_then(Value::as_str) == Some("routine")
        && conf >= threshold
}

fn persist_for<R>(
    c: &QaCtx<'_>,
    p: &mut QaPorts<'_>,
    sid: &str,
    f: impl FnOnce(&PersistCtx<'_>, &mut PersistPorts<'_>) -> R,
) -> R {
    let store = StoreWriter::new(c.dir, sid);
    let cfg = (c.cfg_of)(sid);
    let env = (c.env_of)(sid);
    let pc = PersistCtx {
        store: &store,
        cfg: &cfg,
        env: &env,
        cwd_of: c.cwd_of,
        index_host: c.index_host,
        now: c.now,
    };
    let mut notify = |t: &str| (p.notify)(sid, t);
    let mut pp = PersistPorts {
        io: &mut *p.io,
        git: &mut *p.git,
        notify: &mut notify,
        diag: &mut *p.diag,
    };
    f(&pc, &mut pp)
}

fn persist_value(c: &QaCtx<'_>, p: &mut QaPorts<'_>, sid: &str, q: &Question) -> Value {
    persist_for(c, p, sid, |pc, pp| {
        persisted_json(&persist_if_due(pc, pp, q))
    })
}

/// `answer_question` + `apply_review_where_answer` (Python bunu `answer_question` içinde, kilit dışında çağırır).
fn answer_q(
    c: &QaCtx<'_>,
    p: &mut QaPorts<'_>,
    store: &StoreWriter,
    sid: &str,
    reply: Reply<'_>,
) -> Result<Option<Question>, String> {
    let res = store.answer_question(reply, c.now, &mut *p.hex)?;
    if let Some(q) = &res {
        if q.status != "open" && q.source == REVIEW_ASK_SOURCE {
            (p.review_where)(q, sid);
        }
    }
    Ok(res)
}

fn with_persisted(mut out: Map<String, Value>, persisted: Value) -> Value {
    if persisted.as_object().is_some_and(|m| !m.is_empty()) {
        out.insert("persisted".into(), persisted);
    }
    Value::Object(out)
}

/// py `_question_public`: soru sözlüğü, `/q/<id>?k=` anahtarı OLMADAN (token'sız sahip-cevabı kapısı).
fn question_public(q: &Question) -> Result<Value, String> {
    let mut v = serde_json::to_value(q).map_err(|e| e.to_string())?;
    if let Some(m) = v.as_object_mut() {
        m.shift_remove("key");
    }
    Ok(v)
}

/// py `_ALREADY_ANSWERED`.
fn already_answered() -> Value {
    json!({"ok": false, "code": "already_answered", "error": "question already answered"})
}

/// py `http_ask`: soru aç (+ `options`), ntfy yalnız soru metni + seçenekler + CLI ipucu (BAĞLANTI/Click YOK, sahip kararı 14 Ara).
pub fn http_ask(c: &QaCtx<'_>, p: &mut QaPorts<'_>, data: &Value) -> Result<Value, String> {
    let sid = c.sid;
    let cfg = (c.cfg_of)(sid);
    let store = StoreWriter::new(c.dir, sid);
    let (project, text) = (s_or(data, "project", ""), s_or(data, "text", ""));
    let (source, detail) = (s_or(data, "source", "api"), s_or(data, "detail", ""));
    let options = data.get("options").cloned().unwrap_or(Value::Null);
    let ask = Ask {
        project: &project,
        text: &text,
        source: &source,
        options: &options,
        routine: false,
        detail: &detail,
    };
    let (q, kind) = match store.add_question_ex(ask, c.now, &mut *p.hex) {
        Ok(r) => r,
        Err(e) if is_refused(&e) => return Ok(json!({"ok": false, "error": e})),
        Err(e) => return Err(e),
    };
    if q.notified_at == 0.0 {
        (p.auto_detail)(&q, sid);
    }
    // bağlantı sahip-cevabı anahtarını taşır (WS-1): beynin yanıtında (`actor: brain`) YOK
    let reply = |notified: bool, dup: bool| {
        let mut out = json!({"ok": true, "id": q.id, "notified": notified});
        if data.get("actor").and_then(Value::as_str) != Some("brain") {
            out["link"] = json!(notify::question_link(&q, c.public_base, &cfg.sid));
        }
        if dup {
            out["dup"] = json!(true);
        }
        out
    };
    // ertelenmiş soruya yeni içerik geldiyse (`Promoted`) yeniden bildirilir
    if q.notified_at != 0.0 && kind != AddKind::Promoted {
        return Ok(reply(false, true));
    }
    let host = if q.project.is_empty() {
        String::new()
    } else {
        (c.host_of)(&q.project)
    };
    // sahip kararı: bildirimde bağlantı YOK (ne gövde ne Click)
    let body = notify::question_notification(&q, "", &cfg.lang, &cfg.sid, &host);
    let notified = (p.notify)(sid, &body);
    if notified {
        store.mark_notified(&q.id, c.now)?;
    }
    store.log(
        "ask",
        vec![
            ("id", Json::from(q.id.as_str())),
            ("project", Json::from(q.project.as_str())),
            ("notified", Json::from(notified)),
            ("options", Json::from(q.options.len() as i64)),
        ],
        c.now,
    );
    Ok(reply(notified, false))
}

fn key_matches(key: &str, q: &Question) -> bool {
    !key.is_empty() && !q.key.is_empty() && ct_eq(key.as_bytes(), q.key.as_bytes())
}

fn find_in(dir: &Path, qid: &str, sid: &str) -> Option<Question> {
    StoreWriter::new(dir, sid)
        .reader()
        .questions(sid)
        .ok()?
        .into_iter()
        .find(|q| q.id == qid)
}

/// py `_find_question_any`: (kimlik, soru). `sid` verildiyse önce YALNIZ o kimliğin deposu; yoksa tüm kimlikler (default önce). Aynı id
/// birden çok depoda ise anahtarı eşleşen kazanır; `sid` deposunda yoksa ve `key` verilmişse tüm depolarda ANAHTAR eşleşmesiyle aranır.
pub fn find_question_any(
    c: &QaCtx<'_>,
    qid: &str,
    key: &str,
    sid: &str,
) -> (String, Option<Question>) {
    find_question_in(c.dir, c.known_sids, qid, key, sid)
}

/// [`find_question_any`], istek bağlamı olmadan.
pub fn find_question_in(
    dir: &Path,
    known: &[String],
    qid: &str,
    key: &str,
    sid: &str,
) -> (String, Option<Question>) {
    let cands: Vec<String> = if sid.is_empty() {
        known.to_vec()
    } else {
        vec![sid.to_string()]
    };
    let hits: Vec<(String, Question)> = cands
        .into_iter()
        .filter_map(|s| find_in(dir, qid, &s).map(|q| (s, q)))
        .collect();
    if let Some((s, q)) = hits.iter().find(|(_, q)| key_matches(key, q)) {
        return (s.clone(), Some(q.clone()));
    }
    if let Some((s, q)) = hits.into_iter().next() {
        return (s, Some(q));
    }
    if !sid.is_empty() && !key.is_empty() {
        for s in known {
            if s == sid {
                continue;
            }
            if let Some(q) = find_in(dir, qid, s).filter(|q| key_matches(key, q)) {
                return (s.clone(), Some(q));
            }
        }
    }
    (String::new(), None)
}

fn qpage_error(lang: &str, key: &str) -> String {
    P_QPAGE_TXT
        .get(if lang == "en" { "en" } else { "tr" })
        .and_then(|m| m.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// py `http_question_page`: `/q/<id>` (GET: sayfa, POST: `form["answer"]`). Yetki: panel token'ı (`token_ok`) YA DA sorunun kendi anahtarı
/// (sabit zamanlı karşılaştırma; anahtarsız eski kayıt yalnız token'la). `sid` (`?s=`): soru o kimliğin deposunda aranır. Dönen: (HTTP durumu, HTML).
#[allow(clippy::too_many_arguments)]
pub fn question_page(
    c: &QaCtx<'_>,
    p: &mut QaPorts<'_>,
    qid: &str,
    key: &str,
    token_ok: bool,
    form: Option<&Value>,
    sid: &str,
    access_check: AccessCheck<'_>,
) -> Result<(u16, String), String> {
    let sid = pyc::strip(sid);
    if !sid.is_empty()
        && (!identity::valid_steward_id(sid) || !c.known_sids.iter().any(|s| s == sid))
    {
        let lang = (c.cfg_of)("default").lang;
        return Ok((
            404,
            notify::question_page_html(None, &lang, "missing", "", ""),
        ));
    }
    let (found_sid, q) = if qid.is_empty() {
        (String::new(), None)
    } else {
        find_question_any(c, qid, key, sid)
    };
    let cfg = (c.cfg_of)(if found_sid.is_empty() {
        "default"
    } else {
        &found_sid
    });
    let lang = cfg.lang.clone();
    let Some(q) = q else {
        return Ok((
            404,
            notify::question_page_html(None, &lang, "missing", "", ""),
        ));
    };
    let key_ok = key_matches(key, &q);
    let mut token_ok = token_ok;
    if let (Some(check), false) = (access_check, token_ok) {
        token_ok = check(&q.project, &found_sid);
    }
    if !token_ok && !key_ok {
        return Ok((
            401,
            notify::question_page_html(None, &lang, "denied", "", ""),
        ));
    }
    let mut action = if q.key.is_empty() {
        format!("/q/{}", q.id)
    } else {
        format!("/q/{}?k={}", q.id, q.key)
    };
    if found_sid != "default" {
        action.push(if action.contains('?') { '&' } else { '?' });
        action.push_str(&format!("s={found_sid}"));
    }
    if q.status != "open" {
        return Ok((
            200,
            notify::question_page_html(Some(&q), &lang, "already", "", &action),
        ));
    }
    let Some(form) = form else {
        return Ok((
            200,
            notify::question_page_html(Some(&q), &lang, "ask", "", &action),
        ));
    };
    let store = StoreWriter::new(c.dir, &found_sid);
    let answer = s_or(form, "answer", "");
    let reply = Reply {
        question_id: &q.id,
        answer: &answer,
        by: "owner_phone",
        only_open: false,
        prefix: "",
    };
    let answered = match answer_q(c, p, &store, &found_sid, reply) {
        Ok(Some(a)) => a,
        Ok(None) => return Err("question vanished".into()),
        Err(e) if is_refused(&e) => {
            let why = if pyc::strip(&answer).is_empty() {
                "empty"
            } else {
                "long"
            };
            let error = qpage_error(&lang, why);
            return Ok((
                400,
                notify::question_page_html(Some(&q), &lang, "ask", &error, &action),
            ));
        }
        Err(e) => return Err(e),
    };
    store.log(
        "answer",
        vec![
            ("id", Json::from(q.id.as_str())),
            ("project", Json::from(q.project.as_str())),
            ("source", Json::from("phone")),
        ],
        c.now,
    );
    let _ = persist_value(c, p, &found_sid, &answered);
    (p.after_answer)();
    Ok((
        200,
        notify::question_page_html(Some(&answered), &lang, "done", "", &action),
    ))
}

/// py `_job_red_feedback`: beyin İŞ İSTEĞİ'ni RED'dedince gerekçeyi (+ geçerli iş türleri) isteği açan proje oturumuna kısa direktif olarak
/// gönderir; çalışan oturum yoksa açmaz. Hata fırlatmaz (`job_red_feedback_failed` tanı kaydı).
fn job_red_feedback(c: &QaCtx<'_>, p: &mut QaPorts<'_>, sid: &str, q0: &Question, red: &str) {
    let res: Result<(), String> = (|| {
        let store = StoreWriter::new(c.dir, sid);
        if !store.reader().projects(sid)?.contains_key(&q0.project) {
            return Ok(());
        }
        let kinds = (p.job_kinds)(sid);
        let text = format!(
            "İş isteğin gönderilmedi: {}.{} {}; {}. İsteği düzeltip yeniden yaz (STEWARD-JOB).",
            pyc::head(red, 300),
            if kinds.is_empty() {
                String::new()
            } else {
                format!(" Geçerli iş türleri: {}.", kinds.join(", "))
            },
            jobs2::KINDS_HINT,
            jobs2::file_rule_text(jobs::MAX_FILES as i64),
        );
        (p.directive)(&DirectiveReq {
            project: q0.project.clone(),
            text,
            answer: None,
            more: vec![],
            start_if_stopped: false,
            reason: "job-red".into(),
            session_name: String::new(),
            host: (c.host_of)(&q0.project),
            actor: "engine".into(),
            verify: false,
        })
        .map(|_| ())
    })();
    if let Err(e) = res {
        (p.diag)(
            "job_red_feedback_failed",
            json!({"sid": sid, "project": q0.project, "error": e}),
        );
    }
}

fn ask_prefix(c: &QaCtx<'_>, project: &str, sid: &str) -> String {
    let host = if project.is_empty() {
        String::new()
    } else {
        (c.host_of)(project)
    };
    notify::ask_prefix(project, sid, &host)
}

fn denied(store: &StoreWriter, q0: &Question, reason: &str, now: f64) {
    store.log(
        "answer_denied",
        vec![
            ("id", Json::from(q0.id.as_str())),
            ("project", Json::from(q0.project.as_str())),
            ("reason", Json::from(reason)),
        ],
        now,
    );
}

/// py `_brain_ask_answer`: beynin SAHİP sorusuna cevabı (`ask_gate` shadow|on). Sahibe ait sınıf kapıya gitmez; kanca yoksa/hata verirse
/// kapalı düşer; `shadow` (ve PANIC) yalnız kayıt; `on` + üç koşul = cevap yalnız soru hâlâ açıksa yazılır.
fn brain_ask_answer(
    c: &QaCtx<'_>,
    p: &mut QaPorts<'_>,
    q0: &Question,
    answer: &str,
    cfg: &Config,
) -> Result<Value, String> {
    let sid = c.sid;
    let store = StoreWriter::new(c.dir, sid);
    let closed = already_answered();
    if q0.status != "open" {
        return Ok(closed);
    }
    let projects = store.reader().projects(sid)?;
    let why = ask::blocked_reason(q0, &projects, cfg, c.now);
    if !why.is_empty() {
        denied(&store, q0, why, c.now);
        record_brain_denied(&store, &q0.id, c.now)?;
        return Ok(
            json!({"ok": false, "code": "owner_only", "error": format!("owner question ({why}): only the owner answers it")}),
        );
    }
    if answer.is_empty() {
        return Ok(json!({"ok": false, "error": "empty answer"}));
    }
    if questions::is_defer_answer(answer) {
        return Ok(
            json!({"ok": false, "code": "defer_not_allowed", "error": "the brain cannot defer an owner question; use steward_skip"}),
        );
    }
    let mode = if cfg.ask_gate != "on" || store.reader().panic_active() {
        "shadow"
    } else {
        "on"
    };
    let refused = json!({"ok": false, "code": "gate_denied", "error": "gate refused; the question stays with the owner, do not retry"});
    if !claim_ask_gate(&store, &q0.id, c.now)? {
        return Ok(if mode == "shadow" {
            json!({"ok": true, "shadow": true})
        } else {
            refused
        });
    }
    let mut reply = Value::Object(Map::new());
    let mut error = String::new();
    match p.answer_gate.as_mut() {
        None => error = "no_gate".into(),
        Some(gate) => {
            let mut question = serde_json::to_value(q0).map_err(|e| e.to_string())?;
            if let Some(m) = question.as_object_mut() {
                m.shift_remove("key"); // soru sayfasının anahtarı eklentiye verilmez
            }
            let payload = json!({"sid": sid, "mode": mode, "threshold": cfg.ask_gate_threshold,
                                 "question": question, "answer": answer});
            match gate(&payload) {
                Ok(res) if res.is_object() => reply = res,
                Ok(_) => {}
                Err(e) => error = pyc::head(&e, 200).to_string(),
            }
        }
    }
    let allow = passes(&reply, cfg.ask_gate_threshold);
    let get = |k: &str| reply.get(k).cloned().unwrap_or(Value::Null);
    let predicted_raw = match reply.get("predicted") {
        Some(v) if pyc::truthy(v) => pyc::str_of(v),
        _ => String::new(),
    };
    let predicted = pyc::head(&predicted_raw, 200).to_string();
    let mut record: Vec<(&str, Json)> = vec![
        ("id", Json::from(q0.id.as_str())),
        ("project", Json::from(q0.project.as_str())),
        ("mode", Json::from(mode)),
        ("allow", Json::from(allow)),
        ("agree", jv(&get("agree"))),
        ("confidence", jv(&get("confidence"))),
        ("risk", jv(&get("risk"))),
        ("predicted", Json::from(predicted.as_str())),
        ("question", Json::from(pyc::head(&q0.text, 200))),
        ("answer", Json::from(pyc::head(answer, 200))),
    ];
    if !error.is_empty() {
        record.push(("error", Json::from(error.as_str())));
    }
    let applied = |v: bool, rec: &[(&'static str, Json)]| {
        let mut f: Vec<(&str, Json)> = vec![("applied", Json::from(v))];
        f.extend(rec.iter().map(|(k, j)| (*k, j.clone())));
        f
    };
    if mode == "shadow" {
        store.log("ask_gate", applied(false, &record), c.now);
        return Ok(json!({"ok": true, "shadow": true}));
    }
    if allow {
        let r = Reply {
            question_id: &q0.id,
            answer,
            by: "brain",
            only_open: true,
            prefix: BRAIN_ASK_PREFIX,
        };
        let Some(q) = answer_q(c, p, &store, sid, r).map_err(|e| e.to_string())? else {
            return Ok(closed);
        };
        store.log("ask_gate", applied(true, &record), c.now);
        store.log(
            "answer",
            vec![
                ("id", Json::from(q.id.as_str())),
                ("project", Json::from(q.project.as_str())),
                ("answered_by", Json::from(q.answered_by.as_str())),
            ],
            c.now,
        );
        let persisted = persist_value(c, p, sid, &q);
        let mut out = Map::new();
        out.insert("ok".into(), Value::Bool(true));
        out.insert("question".into(), question_public(&q)?);
        return Ok(with_persisted(out, persisted));
    }
    let open_now = store
        .reader()
        .questions(sid)?
        .into_iter()
        .find(|x| x.id == q0.id)
        .is_some_and(|x| x.status == "open");
    if !open_now {
        return Ok(closed);
    }
    store.log("ask_gate", applied(false, &record), c.now);
    record_brain_denied(&store, &q0.id, c.now)?;
    let conf = reply
        .get("confidence")
        .map_or_else(|| "-".to_string(), pyc::str_of);
    let line = format!(
        "{} Beyin önerisi: {} | Danış: {} (güven {conf}) | {} → {}",
        ask_prefix(c, &q0.project, sid),
        pyc::head(answer, 200),
        if predicted.is_empty() {
            "-"
        } else {
            &predicted
        },
        pyc::head(&q0.text, 160),
        notify::ask_hint(&q0.id, sid)
    );
    (p.notify)(sid, &pyc::split_ws(&line).collect::<Vec<_>>().join(" "));
    Ok(refused)
}

/// py `http_answer`: beyin ve sahip kolları (`persist_only` kolu `persist::http_answer_persist_only`).
pub fn http_answer(c: &QaCtx<'_>, p: &mut QaPorts<'_>, data: &Value) -> Result<Value, String> {
    let sid = c.sid;
    if let Some(v) = persist_for(c, p, sid, |pc, pp| http_answer_persist_only(pc, pp, data))? {
        return Ok(v);
    }
    let store = StoreWriter::new(c.dir, sid);
    let actor = s_or(data, "actor", "");
    let by_in = s_or(data, "by", "");
    let by = if actor == "brain" {
        "brain"
    } else if OWNER_BY.contains(&by_in.as_str()) {
        by_in.as_str()
    } else {
        "owner_panel"
    };
    let id = s_or(data, "id", "");
    let answer_raw = s_or(data, "answer", "");
    if actor == "brain" {
        let q0 = store
            .reader()
            .questions(sid)?
            .into_iter()
            .find(|q| q.id == id);
        if let Some(q0) = &q0 {
            if !q0.routine {
                let cfg = (c.cfg_of)(sid);
                if cfg.ask_gate != "off" {
                    return brain_ask_answer(c, p, q0, pyc::strip(&answer_raw), &cfg);
                }
            }
            if q0.status != "open" {
                // sahip (ya da motor) beyinden önce cevapladı: ezilmez, RED de yeni soru açmaz
                return Ok(already_answered());
            }
            let (ok, why) = gates::brain_may_answer(q0);
            if !ok {
                denied(&store, q0, why, c.now);
                record_brain_denied(&store, &q0.id, c.now)?;
                if q0.routine {
                    // TBD#140: sahip kararı çıkan rutin/blocked madde beyinde 15 tur dönmez, ANINDA sahibe düşer
                    if let Some(esc) = store.escalate_routine(&q0.id)? {
                        let text = format!(
                            "{} Beyin cevaplayamaz (sahip kararı): {}\n→ {}",
                            ask_prefix(c, &esc.project, sid),
                            esc.text,
                            notify::ask_hint(&esc.id, sid)
                        );
                        (p.notify)(sid, &text);
                        store.log(
                            "escalate_owner_only",
                            vec![
                                ("id", Json::from(esc.id.as_str())),
                                ("project", Json::from(esc.project.as_str())),
                            ],
                            c.now,
                        );
                    }
                }
                return Ok(json!({"ok": false, "error": why, "code": "owner_only"}));
            }
            let jobs_doc = store.reader().jobs(sid)?;
            let (ok, why, red) = gates::job_request_gate(q0, &answer_raw, &jobs_doc)
                .map_err(|e| format!("job_request_gate: {e:?}"))?;
            if !ok {
                denied(&store, q0, "job_request_unsubmitted", c.now);
                return Ok(json!({"ok": false, "error": why, "code": "job_not_submitted"}));
            }
            if !red.is_empty() {
                // iş gönderilmedi (tür yok, dosya belirsiz): istek kaybolmasın, sahibe iletilir
                let repeat = p.job_red.seen(sid, &q0.project, &red, c.now);
                job_red_feedback(c, p, sid, q0, &red); // proje oturumu kendi yanlışını görsün
                if !repeat {
                    // ardışık aynı RED sahibe tekrar sorulmaz (yalnız oturuma gider)
                    let req =
                        pyc::head(pyc::skip(&q0.text, JOB_REQUEST_PREFIX.chars().count()), 400)
                            .to_string();
                    let text = format!(
                        "İş isteği gönderilmedi (beyin RED): {red}\nİstek: {req}\nElle varaka oturumuna iletilsin mi, yoksa istek düzeltilsin mi?"
                    );
                    let (nq, _) = store.add_question_ex(
                        Ask {
                            project: &q0.project,
                            text: &text,
                            source: "job-red",
                            options: &Value::Null,
                            routine: false,
                            detail: "",
                        },
                        c.now,
                        &mut *p.hex,
                    )?;
                    let note = format!(
                        "{} İş isteği gönderilmedi (beyin RED): {}\n→ {}",
                        ask_prefix(c, &q0.project, sid),
                        pyc::head(&red, 200),
                        notify::ask_hint(&nq.id, sid)
                    );
                    (p.notify)(sid, &note); // kaydedilen soru telefona da gitsin
                }
                store.log(
                    "job_request_red",
                    vec![
                        ("id", Json::from(q0.id.as_str())),
                        ("project", Json::from(q0.project.as_str())),
                        ("reason", Json::from(pyc::head(&red, 200))),
                        ("repeat", Json::from(repeat)),
                    ],
                    c.now,
                );
            }
        }
    }
    let reply = Reply {
        question_id: &id,
        answer: &answer_raw,
        by,
        only_open: by == "brain",
        prefix: "",
    };
    let q = match answer_q(c, p, &store, sid, reply) {
        Ok(Some(q)) => q,
        // denetimle yazım arasında cevaplandı
        Ok(None) if by == "brain" && find_in(c.dir, &id, sid).is_some() => {
            return Ok(already_answered())
        }
        Ok(None) => return Ok(json!({"ok": false, "error": "unknown question id"})),
        Err(e) if is_refused(&e) => return Ok(json!({"ok": false, "error": e})),
        Err(e) => return Err(e),
    };
    store.log(
        "answer",
        vec![
            ("id", Json::from(q.id.as_str())),
            ("project", Json::from(q.project.as_str())),
            ("answered_by", Json::from(q.answered_by.as_str())),
        ],
        c.now,
    );
    let persisted = persist_value(c, p, sid, &q); // sahip cevabı HER ZAMAN projenin TBD/TODO dosyasına
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(true));
    out.insert("question".into(), question_public(&q)?);
    Ok(with_persisted(out, persisted))
}
