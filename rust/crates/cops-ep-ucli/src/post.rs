//! C6c küçük yazanlar: `POST /api/ucli/ask` ve `POST /api/ucli/checks-mode` (`web.py` `do_POST` dalları, `ucli_ask`,
//! `ucli_checks.set_mode`). YALNIZ yazılım hazırlığı: anahtar kapalı, copsd bağı yok (TBD#529 cevapsız). `approvals` POST,
//! `ucli-resume` ve `checks` POST (ucli alt süreci) bu dilimde YOK. Kimlik/K2 çağıranda (`session.chat`/`session.control`).

use crate::{io_err, io_prelude, obj, ok_reply, raised, to_json, IoAsk, Raised, Reply, UcliEnv};
use cops_providers::real::oneshot::ApiKey;
use cops_state::pycompat::strip;

/// `do_POST`un yakaladığı `TypeError/ValueError/AttributeError/KeyError` -> 400 "bad request body"; diğer istisna 500.
fn post_raised(r: Raised) -> Reply {
    if matches!(
        r.0.as_str(),
        "TypeError" | "ValueError" | "AttributeError" | "KeyError"
    ) {
        err("bad request body", 400)
    } else {
        raised(r)
    }
}
use cops_ep_state::pyjson::dumps;
use cops_providers::pyjson::Py;
use cops_state::{Json, Map};

/// İsteği yapan: `getattr(p, "uid", "") or "panel"` ve `_client_ip()`.
#[derive(Debug, Clone, Default)]
pub struct Caller {
    pub uid: String,
    pub ip: String,
}

const MAX_ANSWER_BYTES: usize = ucli_proto::ask::MAX_ANSWER_BYTES as usize;

fn status(body: Json, code: u16) -> Reply {
    Reply { body, status: code }
}

fn err(msg: &str, code: u16) -> Reply {
    status(
        obj(vec![("ok", Json::Bool(false)), ("error", Json::from(msg))]),
        code,
    )
}

/// `str(data.get(key, default))`.
fn text_of(body: &Py, key: &str, default: &str) -> String {
    body.get(key)
        .map_or_else(|| default.to_string(), Py::py_str)
}

fn name_ok(name: &str, max: usize) -> bool {
    let mut it = name.chars();
    let Some(first) = it.next() else { return false };
    name.chars().count() <= max
        && first.is_ascii_alphanumeric()
        && it.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

// -- /api/ucli/ask ---------------------------------------------------------------------------------------------------

/// `ucli_ask.pending`: `{id, header, question, options}` ya da None.
fn ask_pending(env: &dyn UcliEnv, name: &str) -> Option<(Py, Json)> {
    if !name_ok(name, 100) {
        return None;
    }
    let raw = env.read_mode_file(&format!(
        "{}/{name}/{}",
        env.ask_root(),
        ucli_proto::ask::QUESTION_FILE
    ))?;
    let q = Py::parse(std::str::from_utf8(&raw).ok()?)?;
    let id = q
        .get("id")
        .filter(|v| matches!(v, Py::Int(_) | Py::BigInt(_) | Py::Bool(_)))?;
    if !q.is_object() {
        return None;
    }
    let s = |k: &str| {
        q.get(k)
            .filter(|v| v.truthy())
            .map(Py::py_str)
            .unwrap_or_default()
    };
    let opts = match q.get("options") {
        Some(Py::Array(a)) => a.iter().map(|o| Json::from(o.py_str())).collect(),
        _ => Vec::new(),
    };
    let j = obj(vec![
        ("id", to_json(id)),
        ("header", Json::from(s("header"))),
        ("question", Json::from(s("question"))),
        ("options", Json::Array(opts)),
    ]);
    Some((id.clone(), j))
}

/// `int(v)` sonucu (karşılaştırma için): `Err(true)` = `OverflowError` (yakalanmaz), `Err(false)` = 400.
fn int_value(v: &Py) -> Result<Json, bool> {
    crate::py_int(v)
}

fn id_eq(a: &Py, b: &Json) -> bool {
    let aj = match a {
        Py::Bool(x) => Json::Int(i64::from(*x)),
        other => to_json(other),
    };
    aj == *b
}

/// `POST /api/ucli/ask`: `{name}` -> bekleyen soru; `{name, id, text}` -> cevap.
pub fn plan_ask(env: &dyn UcliEnv, body: &Py) -> Reply {
    ask_inner(env, body).unwrap_or_else(post_raised)
}

fn ask_inner(env: &dyn UcliEnv, body: &Py) -> Result<Reply, Raised> {
    let nm = text_of(body, "name", "");
    if body.get("id").is_none() {
        let q = ask_pending(env, &nm).map_or(Json::Null, |(_, j)| j);
        return Ok(ok_reply(obj(vec![
            ("ok", Json::Bool(true)),
            ("question", q),
        ])));
    }
    let bad = || err("invalid name or id", 400);
    let qid = match int_value(body.get("id").unwrap_or(&Py::Null)) {
        Ok(j) => j,
        Err(true) => return Err(Raised("OverflowError".into())),
        Err(false) => return Ok(bad()),
    };
    let text = text_of(body, "text", "");
    let Some((cur, _)) = ask_pending(env, &nm) else {
        return Ok(err("no pending question", 409));
    };
    if !id_eq(&cur, &qid) {
        return Ok(err("stale question id", 409));
    }
    if text.len() > MAX_ANSWER_BYTES {
        return Ok(err("answer too large", 409));
    }
    let doc = obj(vec![("id", qid), ("text", Json::from(text))]);
    env.write_json(
        &format!("{}/{nm}/{}", env.ask_root(), ucli_proto::ask::ANSWER_FILE),
        &doc,
        0o600,
    )?;
    Ok(ok_reply(obj(vec![("ok", Json::Bool(true))])))
}

/// `<state_dir>/<session>.checks.json` (ucli-proto'nun adlandırması; Python ile aynı dize).
pub(crate) fn mode_file_path(state_dir: &str, session: &str) -> String {
    ucli_proto::checks::mode_file_path(std::path::Path::new(state_dir), session)
        .to_string_lossy()
        .into_owned()
}

// -- /api/ucli/checks-mode -------------------------------------------------------------------------------------------

fn rank(m: &str) -> Option<u8> {
    ucli_proto::checks::Level::from_name(m).map(|l| l as u8)
}

/// `POST /api/ucli/checks-mode`: `{name, mode, confirm?}`.
pub fn plan_checks_mode_set(env: &dyn UcliEnv, body: &Py, who: &Caller) -> Reply {
    set_inner(env, body, who).unwrap_or_else(post_raised)
}

fn set_inner(env: &dyn UcliEnv, body: &Py, who: &Caller) -> Result<Reply, Raised> {
    let name = text_of(body, "name", "");
    let attr = || Raised("AttributeError".into());
    let inst = env.instance(&name).filter(Py::truthy);
    let none = || err("oturum kontrollerle açılmadı (ucli_checks yok)", 409);
    let Some(inst) = inst else { return Ok(none()) };
    if !inst.is_object() {
        return Err(attr());
    }
    let co = match inst.get("cli_opts").filter(|v| v.truthy()) {
        None => None,
        Some(o) if !o.is_object() => return Err(attr()),
        Some(o) => o.get("ucli_checks").filter(|v| v.truthy()),
    };
    let Some(co) = co else { return Ok(none()) };
    if !co.is_object() {
        return Err(attr());
    }
    let cwd = inst
        .get("cwd")
        .filter(|v| v.truthy())
        .map(Py::py_str)
        .unwrap_or_default();
    let cap = ["max", "mode"]
        .iter()
        .find_map(|k| co.get(k).filter(|v| v.truthy()))
        .map_or_else(|| "restricted".to_string(), Py::py_str);
    let mode = body
        .get("mode")
        .filter(|v| v.truthy())
        .map(Py::py_str)
        .unwrap_or_default();
    let confirm = body.get("confirm").is_some_and(Py::truthy);
    let user = if who.uid.is_empty() {
        "panel"
    } else {
        &who.uid
    };
    set_mode(
        env,
        &env.state_dir_for(&cwd),
        &name,
        &mode,
        &cap,
        confirm,
        user,
        &who.ip,
    )
}

#[allow(clippy::too_many_arguments)]
fn set_mode(
    env: &dyn UcliEnv,
    state_dir: &str,
    session: &str,
    mode: &str,
    cap: &str,
    confirm: bool,
    user: &str,
    ip: &str,
) -> Result<Reply, Raised> {
    let (Some(want), Some(cap_rank)) = (rank(mode), rank(cap).filter(|r| *r > 0)) else {
        return Ok(err(
            "mode off|restricted|full, max restricted|full olmalı",
            400,
        ));
    };
    if !name_ok(session, 64) {
        return Ok(err("geçersiz oturum adı", 400));
    }
    let path = mode_file_path(state_dir, session);
    env.make_dir(state_dir, 0o700)?;
    let _guard = env.lock(&path)?;
    let (mut cur, mut seq) = ("off".to_string(), 0i128);
    if let Some(d) = env
        .read_mode_file(&path)
        .and_then(|r| String::from_utf8(r).ok())
        .and_then(|t| Py::parse(&t))
    {
        if !d.is_object() {
            return Err(Raised("AttributeError".into()));
        }
        let m = d
            .get("mode")
            .filter(|v| v.truthy())
            .map_or_else(|| "off".to_string(), Py::py_str);
        let s = match d.get("seq").filter(|v| v.truthy()) {
            None => Some(0i128),
            Some(v) => match int_value(v) {
                Ok(Json::Int(i)) => Some(i128::from(i)),
                Ok(Json::BigInt(t)) => t.parse().ok(),
                Ok(_) => None,
                Err(true) => return Err(Raised("OverflowError".into())),
                Err(false) => None,
            },
        };
        if let Some(s) = s {
            (cur, seq) = (m, s);
        }
    }
    if want > cap_rank {
        let mut m = Map::new();
        m.insert("ok".into(), Json::Bool(false));
        m.insert(
            "error".into(),
            Json::from("tavanı aşıyor: oturumu yeni tavanla yeniden aç"),
        );
        m.insert("max".into(), Json::from(cap));
        return Ok(status(Json::Object(m), 409));
    }
    if want > rank(&cur).unwrap_or(0) && !confirm {
        return Ok(status(
            obj(vec![
                ("ok", Json::Bool(false)),
                ("error", Json::from("genişletme confirm:true ister")),
                ("need_confirm", Json::Bool(true)),
            ]),
            400,
        ));
    }
    let at = env.local_stamp();
    let next = seq + 1;
    let seq_json = || match i64::try_from(next) {
        Ok(i) => Json::Int(i),
        Err(_) => Json::BigInt(next.to_string()),
    };
    let doc = obj(vec![
        ("v", Json::Int(ucli_proto::checks::MODE_FILE_VERSION as i64)),
        ("mode", Json::from(mode)),
        ("seq", seq_json()),
        ("set_by", Json::from(user)),
        ("at", Json::from(at.clone())),
    ]);
    env.write_text(&path, &dumps(&doc), 0o600)?;
    let audit = obj(vec![
        ("at", Json::from(at)),
        ("user", Json::from(user)),
        ("session", Json::from(session)),
        ("from", Json::from(cur)),
        ("to", Json::from(mode)),
        ("max", Json::from(cap)),
        ("ip", Json::from(ip)),
    ]);
    env.audit_append(&audit.to_compact())?;
    Ok(ok_reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("mode", Json::from(mode)),
        ("seq", seq_json()),
    ])))
}

// -- /api/ucli/approvals (POST) --------------------------------------------------------------------------------------

/// `str(data.get(key) or "")`.
fn text_or_empty(body: &Py, key: &str) -> String {
    body.get(key)
        .filter(|v| v.truthy())
        .map(Py::py_str)
        .unwrap_or_default()
}

/// `POST /api/ucli/approvals`: `{run_key, id, decision, edited_arguments?, note?}`. Kayıt yok ya da `suspended` değilse
/// 409; cevap reddedilirse (`pending`/`expired` geçen metin 409, diğeri 400); başarıda cevabı yazar, sürdürmeyi ARKA
/// PLANDA başlatır ([`UcliEnv::start_resume`]) ve `{"ok":true,"state":"resuming"}` döner. Kimlik/K2 çağıranda.
pub fn plan_approvals_post(env: &dyn UcliEnv, body: &Py) -> Reply {
    approvals_inner(env, body).unwrap_or_else(post_raised)
}

fn approvals_inner(env: &dyn UcliEnv, body: &Py) -> Result<Reply, Raised> {
    let run_key = text_or_empty(body, "run_key");
    // `_ua.get`: son yinelenen anahtar kazanır; kayıt nesne değilse None
    let suspended = env
        .approval_index()
        .into_iter()
        .rfind(|(k, _)| *k == run_key)
        .is_some_and(|(_, rec)| {
            rec.is_object() && rec.get("state") == Some(&Py::Str("suspended".into()))
        });
    if !suspended {
        return Ok(err("run is not suspended", 409));
    }
    let id = text_or_empty(body, "id");
    let decision = text_or_empty(body, "decision");
    let note = text_or_empty(body, "note");
    if let Err(msg) = env.approval_answer(
        &run_key,
        &id,
        &decision,
        body.get("edited_arguments"),
        &note,
    )? {
        let code = if msg.contains("pending") || msg.contains("expired") {
            409
        } else {
            400
        };
        return Ok(err(&msg, code));
    }
    env.start_resume(&run_key, &id);
    Ok(ok_reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("state", Json::from("resuming")),
    ])))
}

// -- /api/io/ask ------------------------------------------------------------------------------------------------------

/// `str(v)` alanları: `fields.get(k) or None` (boş dize = yok).
fn field(fields: &[(String, Py)], key: &str) -> Option<String> {
    fields
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.py_str())
        .filter(|s| !s.is_empty())
}

/// `POST /api/io/ask`: `{provider, cwd, session, prompt, fields{model,endpoint,api_key,api_key_env}}` (`_io_ask`).
/// Hata = `{"ok":false,"error":...}` 200; başarı `{"ok":true, **cevap}`. `api_key` hemen [`ApiKey`]e sarılır; hiçbir
/// yanıtta/günlükte yer almaz. Alt süreç 90 sn'ye dek bloke eder (çağıran iş parçacığı ayırmalı).
pub fn plan_io_ask(env: &dyn UcliEnv, body: &Py) -> Reply {
    let provider = text_of(body, "provider", "");
    let cwd = match io_prelude(env, &provider, &text_of(body, "cwd", "")) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let prompt = strip(&text_of(body, "prompt", "")).to_string();
    if prompt.is_empty() {
        return io_err("prompt boş olamaz".into());
    }
    let session = strip(&text_of(body, "session", "")).to_string();
    if !session.is_empty() {
        match env.live_session_exists(&provider, &session) {
            Ok(false) => {}
            Ok(true) => {
                return io_err(format!(
                    "{} adlı canlı {provider} oturumu çalışıyor; başka bir ad seçin",
                    Py::Str(session).py_repr()
                ))
            }
            Err(r) => return raised(r),
        }
    }
    // `data.get("fields") or {}`; sözlük değilse boş
    let empty = Vec::new();
    let fields: &Vec<(String, Py)> = match body.get("fields") {
        Some(Py::Object(o)) => o,
        _ => &empty,
    };
    let req = IoAsk {
        cwd,
        session: Some(session).filter(|s| !s.is_empty()),
        prompt,
        model: field(fields, "model"),
        endpoint: field(fields, "endpoint"),
        api_key_env: field(fields, "api_key_env").unwrap_or_else(|| "UCLI_API_KEY".into()),
        api_key: field(fields, "api_key").map(ApiKey::new),
    };
    match env.io_chat_once(&req) {
        Err(msg) => io_err(msg),
        Ok(answer) => {
            let mut pairs: Vec<(String, Json)> = vec![("ok".into(), Json::Bool(true))];
            if let Py::Object(o) = &answer {
                for (k, v) in o {
                    match pairs.iter_mut().find(|(pk, _)| pk == k) {
                        Some(slot) => slot.1 = to_json(v),
                        None => pairs.push((k.clone(), to_json(v))),
                    }
                }
            }
            let mut m = Map::new();
            for (k, v) in pairs {
                m.insert(k, v);
            }
            ok_reply(Json::Object(m))
        }
    }
}

/// Bu crate'in POST yolları.
pub const POST_PATHS: [&str; 5] = [
    "/api/ucli/ask",
    "/api/ucli/checks-mode",
    "/api/ucli/checks",
    "/api/ucli/approvals",
    "/api/io/ask",
];

/// `do_POST` dalı: gövde JSON nesnesi, kimlik/K2 geçti. Tanımadığı yol `None`.
pub fn dispatch_post(env: &dyn UcliEnv, path: &str, body: &Py, who: &Caller) -> Option<Reply> {
    Some(match path {
        "/api/ucli/ask" => plan_ask(env, body),
        "/api/ucli/checks-mode" => plan_checks_mode_set(env, body, who),
        "/api/ucli/checks" => crate::post_checks::plan_checks_post(env, body, who),
        "/api/ucli/approvals" => plan_approvals_post(env, body),
        "/api/io/ask" => plan_io_ask(env, body),
        _ => return None,
    })
}
