//! C6c A0/D0: `/api/ucli/{service-models,approvals,checks,checks-mode,instructions-check}` ve
//! `/api/io/{providers,sessions,history}` OKUMA uçlarının saf planlayıcıları (`py/claudeops/commands/web.py` `do_GET`
//! dalları ve `_io_*`; sözleşme `docs/rs-ep-c6c-rest.md` §A, §D). Yan etkisiz: dosya okur, hiçbir şey yazmaz, süreç
//! başlatmaz. Dış olgular [`UcliEnv`]den gelir (gerçek uygulama [`real_env::RealUcliEnv`]); planlayıcılar yanıtı
//! ([`Reply`]: gövde + durum) Python ile bayt eşit üretir (`cops_ep_state::pyjson::dumps`, anahtar sırası dahil).
//!
//! `metrics`, `metrics/sessions`, `compare`: `ucli/*` yollarının yanında genel `MEASURE_PATHS` (`/api/status/...`, yalnız Rust).
//! Kapsam DIŞI (gizlenmez): (freshness uçları SİLİNDİ, TBD#529) bütün POST uçları, `host=` ile uzak yönlendirme (planlayıcı YEREL; uzak mı yerel mi çağıran karar verir),
//! kimlik/K2 kapısı (çağıran `dispatch_get`ten ÖNCE uygular; `approvals` yalnız [`Viewer`]i alır).
//!
//! Bilinen sınırlar:
//! - Python'da yakalanmayan istisna (ör. oturum kaydında `cli_opts` nesne değil, mod dosyası nesne değil) sunucuda kesilmiş
//!   yanıt/500 verir; burada `Reply{status: 500, {"ok": false, "error": "internal error"}}` ([`Raised`]).
//! - Okuma sınırları Python'da yok (Rust'ta bilinçli): onay defteri 16 MiB, mod dosyası 8 MiB; aşan dosya okunamaz sayılır.
//! - `io/sessions`: dizin adında glob metakarakteri (`*?[`) Python'da desen sayılır (eşleşme olmaz); burada düz ad.
//!   UTF-8 olmayan dosya adı atlanır. `int(str)` yalnız ASCII rakam (Python Unicode rakamı da kabul eder).
//! - `service-models` günlüğü (`models_fetch_failed`) [`UcliEnv::service_models`] uygulamasındadır; planlayıcı yazmaz.
//! - API anahtarı yalnız `service_models` çağrısına argüman olarak geçer; hiçbir yanıta/hataya/Debug'a girmez.

use cops_providers::pyjson::Py;
use cops_providers::real::oneshot::ApiKey;
use cops_providers::settings::Settings;
use cops_providers::ucli::InstructionsCheck;
use cops_providers::ChatTurn;
use cops_state::pycompat::strip;
use cops_state::{Json, Map};
use std::collections::BTreeMap;

pub mod compare;
pub mod metrics;
pub mod post;
pub mod post_checks;
pub mod real_env;
mod scan;

pub use cops_ep_agents::Reply;

/// `web_agents`taki gibi: yakalanmayan Python istisnası (sınıf adı) -> 500.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised(pub String);

/// `/api/ucli/approvals` GET'in görünürlük süzgeci: `seeall = p is None or kind == "legacy" or admin`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    /// `getattr(p, "uid", "")`.
    pub uid: String,
    /// Hepsini görür (admin / legacy / kimliksiz).
    pub all_users: bool,
}

impl Viewer {
    /// Admin ya da legacy token: tüm koşular.
    pub fn all() -> Viewer {
        Viewer {
            uid: String::new(),
            all_users: true,
        }
    }
}

/// Planlayıcının dış dünyası (Python: modül işlevleri). Her yöntem Python karşılığının "asla fırlatmaz" sarmalını
/// kendisi uygular; fırlatabilen yerler `Result<_, Raised>` döner.
pub trait UcliEnv {
    /// `load_settings()`.
    fn settings(&self) -> Settings;
    /// `time.time()`.
    fn now(&self) -> f64;
    /// `ucli_session_opts.service_models(service, key)` (süreç genelinde TEK önbellek; ağ burada).
    fn service_models(&self, settings: &Settings, service: &str, key: &str) -> Vec<String>;
    /// `ucli_provider.instructions_check(cwd)`.
    fn instructions_check(&self, cwd: &str) -> InstructionsCheck;
    /// `ucli_approval._load_index()` (yok/okunamaz/bozuk = boş).
    fn approval_index(&self) -> Vec<(String, Py)>;
    /// `ucli_approval.pending(run_key, now)`.
    fn approval_pending(&self, run_key: &str, now: f64) -> Vec<Py>;
    /// `ucli_checks.load_registry()` (sahip `owner`): kayıt ya da hata metni.
    fn load_checks(&self) -> Result<Py, String>;
    /// `instances.get_instance(name)`.
    fn instance(&self, name: &str) -> Option<Py>;
    /// `ucli_client.state_dir_for(cwd)`.
    fn state_dir_for(&self, cwd: &str) -> String;
    /// Mod dosyasının baytları (`open(path)`; okunamazsa None).
    fn read_mode_file(&self, path: &str) -> Option<Vec<u8>>;
    /// `os.path.isdir(path)`.
    fn is_dir(&self, path: &str) -> bool;
    /// `UcliIoProvider.list_sessions(cwd)` (en yeni önce; `getmtime` hatası = istisna).
    fn list_chat_sessions(&self, cwd: &str) -> Result<Vec<String>, Raised>;
    /// `UcliIoProvider.history(cwd, session)` (`read_chat_history`; bozuk/okunamaz = None).
    fn chat_history(&self, cwd: &str, session: &str) -> Option<Vec<ChatTurn>>;
    /// `os.environ.get(name)`.
    fn env_var(&self, name: &str) -> Option<String>;
    /// `ucli_metrics.query` satırları (artan `ts`); DB yok/hata = boş.
    fn metrics_samples(&self, name: &str, since: f64, limit: i64) -> Vec<metrics::Row>;
    /// `ucli_metrics.list_sessions`: `(name, last_ts, n)`.
    fn metrics_sessions(&self) -> Vec<(Json, Json, Json)>;
    /// `ucli_compare.compare` girdileri.
    /// `ucli_ask.ROOT`.
    fn ask_root(&self) -> String;
    /// `atomic_write_json(path, obj, mode)` (üst dizin yoksa oluşturulur).
    fn write_json(&self, path: &str, doc: &Json, mode: u32) -> Result<(), Raised>;
    /// `atomic_write_text(path, text, mode=...)`.
    fn write_text(&self, path: &str, text: &str, mode: u32) -> Result<(), Raised>;
    /// `os.makedirs(path, mode=..., exist_ok=True)`.
    fn make_dir(&self, path: &str, mode: u32) -> Result<(), Raised>;
    /// `file_lock(path)`: dönen değer düşünce bırakılır.
    fn lock(&self, path: &str) -> Result<Box<dyn std::any::Any>, Raised>;
    /// `ucli_checks.audit` (JSON satırı + `\n`; `O_APPEND|O_NOFOLLOW` 0600).
    fn audit_append(&self, line: &str) -> Result<(), Raised>;
    /// `time.strftime("%Y-%m-%dT%H:%M:%S%z")` (yerel).
    fn local_stamp(&self) -> String;
    /// `ucli_checks.ROOT` (`<durum dizini>/ucli_checks`).
    fn checks_root(&self) -> String;
    /// `ucli_client.resolve_binary()`; bulunamazsa (Python istisnası yakalanır) boş dize.
    fn ucli_binary(&self) -> String;
    /// Zaman sınırlı alt süreç (`childgroup._run_grouped`: yeni süreç grubu, stdin boş). `capture=false` çıktıyı atar.
    /// `Err` = Python istisna sınıf adı (`FileNotFoundError`, `TimeoutExpired`, ...).
    fn run_ucli(&self, argv: &[String], timeout_secs: f64, capture: bool)
        -> Result<RunOut, String>;
    /// `os.unlink(path)` (hata yutulur).
    fn remove_file(&self, path: &str);
    /// `os.chmod(path, mode)`.
    fn chmod(&self, path: &str, mode: u32) -> Result<(), Raised>;
    /// `ucli_ask`/`ucli_checks.set_mode` dışı: `ucli_metrics`/`compare` günlük taraması.
    fn compare_files(&self, since: f64) -> Result<Vec<compare::FileRow>, Raised>;
    /// `ucli_approval.answer(run_key, id, decision, edited_arguments, note)`: `Ok(Err(metin))` = Python `(False, hata)`.
    /// `OSError` (yazım) `Err(Raised)`.
    fn approval_answer(
        &self,
        run_key: &str,
        approval_id: &str,
        decision: &str,
        edited: Option<&Py>,
        note: &str,
    ) -> Result<Result<(), String>, Raised>;
    /// `threading.Thread(target=ucli_resume_approval, args=(run_key, id), daemon=True).start()`: sürdürmeyi ARKA PLANDA
    /// başlatır, beklemez. Planlayıcı sürdürmeyi kendisi koşmaz.
    fn start_resume(&self, run_key: &str, approval_id: &str);
    /// PROC-07: `any(s.cli == cli and s.name == name for s in find_sessions(measure_cpu=False))` (canlı filo oturumu).
    /// Süreç tablosu okunamazsa `Err` ("canlı oturum yok" SAYILMAZ; Python'da psutil istisnası).
    fn live_session_exists(&self, cli: &str, name: &str) -> Result<bool, Raised>;
    /// `UcliIoProvider.ask` -> `ucli_chat_once(..., timeout=90.0)`: `Ok` = cevap nesnesi, `Err` = `UcliError` metni (anahtar
    /// metinden silinmiş). Yavaş (90 sn'ye dek): çağıran bloke olur.
    fn io_chat_once(&self, req: &IoAsk) -> Result<Py, String>;
}

/// `POST /api/io/ask` alt süreç isteği. `Debug` anahtarı basmaz ([`ApiKey`]).
#[derive(Debug, Clone)]
pub struct IoAsk {
    pub cwd: String,
    pub session: Option<String>,
    pub prompt: String,
    pub model: Option<String>,
    pub endpoint: Option<String>,
    pub api_key_env: String,
    pub api_key: Option<ApiKey>,
}

/// Alt süreç sonucu (`returncode` sinyalle bitişte eksi sinyal numarası).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOut {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Planlayıcı bağlamı.
pub struct Ctx<'a> {
    pub env: &'a dyn UcliEnv,
}

pub(crate) fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

pub(crate) fn ok_reply(body: Json) -> Reply {
    Reply { body, status: 200 }
}

pub(crate) fn raised(_r: Raised) -> Reply {
    Reply {
        body: obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("internal error")),
        ]),
        status: 500,
    }
}

/// `cops_providers::real::docs` ile aynı çeviri (Python değeri -> yanıt gövdesi).
pub(crate) fn to_json(v: &Py) -> Json {
    match v {
        Py::Null => Json::Null,
        Py::Bool(b) => Json::Bool(*b),
        Py::Int(i) => Json::Int(*i),
        Py::BigInt(s) => Json::BigInt(s.clone()),
        Py::Float(f) => Json::Float(*f),
        Py::Str(s) => Json::Str(s.clone()),
        Py::Array(a) => Json::Array(a.iter().map(to_json).collect()),
        Py::Object(o) => {
            let mut m = Map::new();
            for (k, v) in o {
                m.insert(k.clone(), to_json(v));
            }
            Json::Object(m)
        }
    }
}

pub(crate) fn to_py(v: &Json) -> Py {
    match v {
        Json::Null => Py::Null,
        Json::Bool(b) => Py::Bool(*b),
        Json::Int(i) => Py::Int(*i),
        Json::BigInt(s) => Py::BigInt(s.clone()),
        Json::Float(f) => Py::Float(*f),
        Json::Str(s) => Py::Str(s.clone()),
        Json::Array(a) => Py::Array(a.iter().map(to_py).collect()),
        Json::Object(m) => Py::Object(m.iter().map(|(k, v)| (k.clone(), to_py(v))).collect()),
    }
}

/// `(parse_qs(sorgu).get(ad) or [""])[0]`.
pub(crate) fn q(raw_query: &str, name: &str) -> String {
    cops_auth::query_param(raw_query, name).unwrap_or_default()
}

// -- /api/ucli/service-models ----------------------------------------------------------------------------------------

/// `GET /api/ucli/service-models?service=`: `{ok, service, models}`. Anahtar `settings.byok.ucli[<hizmet env adı>]`dan
/// (boşluk kırpılır); anahtarsız/bilinmeyen/`evren` hizmet `[]` (istek yok).
pub fn plan_service_models(ctx: &Ctx<'_>, raw_query: &str) -> Reply {
    let env = ctx.env;
    let svc = q(raw_query, "service");
    let settings = env.settings();
    let env_name = settings
        .ucli_services()
        .into_iter()
        .find(|s| s.id == svc)
        .map(|s| s.env)
        .unwrap_or_default();
    let key = if env_name.is_empty() {
        String::new()
    } else {
        settings.byok_value("ucli", &env_name)
    };
    let models = env.service_models(&settings, &svc, &key);
    ok_reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("service", Json::from(svc)),
        (
            "models",
            Json::Array(models.into_iter().map(Json::from).collect()),
        ),
    ]))
}

// -- /api/ucli/approvals ---------------------------------------------------------------------------------------------

/// `GET /api/ucli/approvals`: `{ok, runs}` (`ucli_approval.list_runs`: run_key sırası; `argv_resume` SUNULMAZ;
/// `suspended` satırlara `pending`). Kullanıcı yalnız kendi koşularını görür.
pub fn plan_approvals(ctx: &Ctx<'_>, viewer: &Viewer) -> Reply {
    let env = ctx.env;
    // dict gibi: yinelenen anahtarda son değer; `sorted(items())` = anahtar sırası (kod noktası = UTF-8 bayt sırası)
    let mut sorted: BTreeMap<String, Py> = BTreeMap::new();
    for (k, v) in env.approval_index() {
        sorted.insert(k, v);
    }
    let now = env.now();
    let mut runs = Vec::new();
    for (k, rec) in &sorted {
        if !rec.is_object() {
            continue;
        }
        if !viewer.all_users && rec.get("owner") != Some(&Py::Str(viewer.uid.clone())) {
            continue;
        }
        let field = |name: &str| rec.get(name).map_or(Json::Null, to_json);
        let mut row = vec![
            ("run_key", Json::from(k.clone())),
            ("cwd", field("cwd")),
            ("session", field("session")),
            ("owner", field("owner")),
            ("state", field("state")),
            ("created_at", field("created_at")),
            ("result", field("result")),
        ];
        if rec.get("state") == Some(&Py::Str("suspended".into())) {
            row.push((
                "pending",
                Json::Array(env.approval_pending(k, now).iter().map(to_json).collect()),
            ));
        }
        runs.push(obj(row));
    }
    ok_reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("runs", Json::Array(runs)),
    ]))
}

// -- /api/ucli/checks ------------------------------------------------------------------------------------------------

/// `ucli_checks.TEMPLATES` (panel hazır şablonları; sıra ve metin Python ile bayt eşit: parite testi doğrular).
const TEMPLATES_JSON: &str = r#"{
 "claudeops unittest": {"name": "unittest", "description": "py/tests unittest (tümü)", "argv": ["python3", "-m", "unittest", "discover", "-s", "tests"]},
 "claudeops tsc": {"name": "tsc", "description": "webui tsc --noEmit", "argv": ["npx", "tsc", "--noEmit"], "cwd": "py/webui"},
 "git status": {"name": "git-status", "description": "git status (salt okunur)", "argv": ["git", "status", "--short"]},
 "git diff": {"name": "git-diff", "description": "git diff (salt okunur)", "argv": ["git", "diff", "--stat"]},
 "git log": {"name": "git-log", "description": "git log (salt okunur)", "argv": ["git", "log", "--oneline", "-20"]},
 "k8s get (ağ: host)": {"name": "k8s-get", "description": "kubectl get (salt okunur; dar ServiceAccount kubeconfig kullanın)",
   "argv": ["kubectl", "-n", "{ns}", "get", "{kind}", "-o", "wide"], "network": "host",
   "params": {"ns": {"kind": "enum", "values": ["default"]},
              "kind": {"kind": "enum", "values": ["pods", "deployments", "services", "events"]}}}
}"#;

/// `GET /api/ucli/checks`: `{ok, checks, error, templates}`. "kaydı yok" hata sayılmaz.
pub fn plan_checks(ctx: &Ctx<'_>) -> Reply {
    let (data, err) = match ctx.env.load_checks() {
        Ok(d) => (Some(d), String::new()),
        Err(e) => (None, e),
    };
    let missing = err.contains("kaydı yok");
    let checks = data
        .as_ref()
        .and_then(|d| d.get("check"))
        .map_or_else(|| Json::Array(Vec::new()), to_json);
    let templates = Json::parse(TEMPLATES_JSON).unwrap_or(Json::Null);
    ok_reply(obj(vec![
        ("ok", Json::Bool(err.is_empty() || missing)),
        ("checks", checks),
        ("error", Json::from(if missing { "" } else { err.as_str() })),
        ("templates", templates),
    ]))
}

// -- /api/ucli/checks-mode -------------------------------------------------------------------------------------------

/// `_OWNER.fullmatch`: `[A-Za-z0-9][A-Za-z0-9_.-]{0,63}`.
fn valid_session_name(name: &str) -> bool {
    let mut it = name.chars();
    let Some(first) = it.next() else {
        return false;
    };
    name.chars().count() <= 64
        && first.is_ascii_alphanumeric()
        && it.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `int(v)` (`v` doğruysa): Err(true) = `OverflowError` (yakalanmaz), Err(false) = `ValueError`/`TypeError` (yakalanır).
pub(crate) fn py_int(v: &Py) -> Result<Json, bool> {
    match v {
        Py::Bool(b) => Ok(Json::Int(i64::from(*b))),
        Py::Int(i) => Ok(Json::Int(*i)),
        Py::BigInt(s) => Ok(Json::BigInt(s.clone())),
        Py::Float(f) if f.is_nan() => Err(false),
        Py::Float(f) if f.is_infinite() => Err(true),
        Py::Float(f) => {
            let t = f.trunc();
            if t == 0.0 {
                Ok(Json::Int(0))
            } else if t.abs() < 9.0e18 {
                Ok(Json::Int(t as i64))
            } else {
                Ok(Json::BigInt(format!("{t:.0}")))
            }
        }
        Py::Str(s) => parse_int_text(strip(s)).ok_or(false),
        _ => Err(false), // liste/nesne: TypeError
    }
}

/// `int("...")`: işaret + ASCII rakamlar, rakamlar arasında tek `_`.
fn parse_int_text(t: &str) -> Option<Json> {
    let (neg, digits) = match t.as_bytes().first()? {
        b'-' => (true, &t[1..]),
        b'+' => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
    {
        return None;
    }
    let clean: String = digits.chars().filter(|c| *c != '_').collect();
    if !clean.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let trimmed = clean.trim_start_matches('0');
    let norm = if trimmed.is_empty() { "0" } else { trimmed };
    let text = if neg && norm != "0" {
        format!("-{norm}")
    } else {
        norm.to_string()
    };
    Some(match text.parse::<i64>() {
        Ok(i) => Json::Int(i),
        Err(_) => Json::BigInt(text),
    })
}

/// `ucli_checks.get_mode(state_dir, session)`: `(mode, seq)`. Dosya yok/bozuk/geçersiz ad = `("off", 0)`.
fn get_mode(env: &dyn UcliEnv, state_dir: &str, session: &str) -> Result<(String, Json), Raised> {
    let off = || Ok(("off".to_string(), Json::Int(0)));
    if !valid_session_name(session) {
        return off();
    }
    let Some(raw) = env.read_mode_file(&post::mode_file_path(state_dir, session)) else {
        return off();
    };
    let Some(d) = std::str::from_utf8(&raw).ok().and_then(Py::parse) else {
        return off();
    };
    if !d.is_object() {
        return Err(Raised("AttributeError".into())); // `d.get` yakalanmaz
    }
    let truthy = |k: &str| d.get(k).filter(|v| v.truthy());
    let mode = truthy("mode")
        .map(Py::py_str)
        .unwrap_or_else(|| "off".into());
    let mode = if matches!(mode.as_str(), "off" | "restricted" | "full") {
        mode
    } else {
        "off".into()
    };
    let seq = match truthy("seq") {
        None => Json::Int(0),
        Some(v) => match py_int(v) {
            Ok(n) => n,
            Err(true) => return Err(Raised("OverflowError".into())),
            Err(false) => return off(),
        },
    };
    Ok((mode, seq))
}

/// `GET /api/ucli/checks-mode?name=`: `{ok, enabled:false}` ya da `{ok, enabled:true, max, mode, seq}`.
pub fn plan_checks_mode(ctx: &Ctx<'_>, raw_query: &str) -> Reply {
    checks_mode_inner(ctx.env, raw_query).unwrap_or_else(raised)
}

fn checks_mode_inner(env: &dyn UcliEnv, raw_query: &str) -> Result<Reply, Raised> {
    let nm = q(raw_query, "name");
    let inst = env.instance(&nm).filter(Py::truthy);
    let attr = || Raised("AttributeError".into());
    let (co, cwd) = match &inst {
        None => (None, String::new()),
        Some(i) if !i.is_object() => return Err(attr()),
        Some(i) => {
            let opts = i.get("cli_opts").filter(|v| v.truthy());
            let co = match opts {
                None => None,
                Some(o) if !o.is_object() => return Err(attr()),
                Some(o) => o.get("ucli_checks").filter(|v| v.truthy()),
            };
            let cwd = i
                .get("cwd")
                .filter(|v| v.truthy())
                .map(Py::py_str)
                .unwrap_or_default();
            (co, cwd)
        }
    };
    let Some(co) = co else {
        return Ok(ok_reply(obj(vec![
            ("ok", Json::Bool(true)),
            ("enabled", Json::Bool(false)),
        ])));
    };
    if !co.is_object() {
        return Err(attr());
    }
    let max = ["max", "mode"]
        .iter()
        .find_map(|k| co.get(k).filter(|v| v.truthy()))
        .map(Py::py_str)
        .unwrap_or_else(|| "restricted".into());
    let (mode, seq) = get_mode(env, &env.state_dir_for(&cwd), &nm)?;
    Ok(ok_reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("enabled", Json::Bool(true)),
        ("max", Json::from(max)),
        ("mode", Json::from(mode)),
        ("seq", seq),
    ])))
}

// -- /api/ucli/instructions-check ------------------------------------------------------------------------------------

/// `GET /api/ucli/instructions-check?cwd=`: `{limit, files:[{name, bytes, over}]}`.
pub fn plan_instructions_check(ctx: &Ctx<'_>, raw_query: &str) -> Reply {
    let res = ctx.env.instructions_check(&q(raw_query, "cwd"));
    let files = res
        .files
        .iter()
        .map(|f| {
            obj(vec![
                ("name", Json::from(f.name)),
                (
                    "bytes",
                    Json::Int(i64::try_from(f.bytes).unwrap_or(i64::MAX)),
                ),
                ("over", Json::Bool(f.over)),
            ])
        })
        .collect();
    ok_reply(obj(vec![
        (
            "limit",
            Json::Int(i64::try_from(res.limit).unwrap_or(i64::MAX)),
        ),
        ("files", Json::Array(files)),
    ]))
}

// -- /api/io/* -------------------------------------------------------------------------------------------------------

/// `_io_providers_meta()`: `IO_PROVIDERS` (bugün yalnız `ucli`) form alanları. Etiketler BİLEREK İngilizce sabit.
const IO_PROVIDERS_JSON: &str = r#"{"ok": true, "providers": {"ucli": {"fields": [
 {"key": "model", "label": "Model", "type": "text", "placeholder": "deepseek-v4-flash", "required": true},
 {"key": "endpoint", "label": "Endpoint (optional)", "type": "text", "placeholder": "empty = local Ollama", "required": false},
 {"key": "api_key", "label": "API key (optional, never stored)", "type": "password", "placeholder": "", "required": false},
 {"key": "api_key_env", "label": "API key env name (optional)", "type": "text", "placeholder": "UCLI_API_KEY", "required": false}]}}}"#;

/// `GET /api/io/providers`.
pub fn plan_io_providers() -> Reply {
    ok_reply(Json::parse(IO_PROVIDERS_JSON).unwrap_or(Json::Null))
}

fn io_err(msg: String) -> Reply {
    ok_reply(obj(vec![
        ("ok", Json::Bool(false)),
        ("error", Json::from(msg)),
    ]))
}

/// `_io_*` ortak doğrulaması: bilinmeyen sağlayıcı / geçersiz dizin hatası; yoksa kırpılmış `cwd`.
fn io_prelude(env: &dyn UcliEnv, provider: &str, cwd: &str) -> Result<String, Reply> {
    if provider != "ucli" {
        return Err(io_err(format!(
            "bilinmeyen provider: {}",
            Py::Str(provider.into()).py_repr()
        )));
    }
    let cwd = strip(cwd).to_string();
    if cwd.is_empty() || !env.is_dir(&cwd) {
        return Err(io_err(format!(
            "geçersiz dizin: {}",
            Py::Str(cwd).py_repr()
        )));
    }
    Ok(cwd)
}

/// `GET /api/io/sessions?provider=&cwd=`: `{ok, sessions}` (en son kullanılan ilk).
pub fn plan_io_sessions(ctx: &Ctx<'_>, raw_query: &str) -> Reply {
    let env = ctx.env;
    let cwd = match io_prelude(env, &q(raw_query, "provider"), &q(raw_query, "cwd")) {
        Ok(c) => c,
        Err(r) => return r,
    };
    match env.list_chat_sessions(&cwd) {
        Ok(names) => ok_reply(obj(vec![
            ("ok", Json::Bool(true)),
            (
                "sessions",
                Json::Array(names.into_iter().map(Json::from).collect()),
            ),
        ])),
        Err(r) => raised(r),
    }
}

/// `GET /api/io/history?provider=&cwd=&session=`: `{ok, turns}`; okunamayan/bozuk dosya `ok:false`.
pub fn plan_io_history(ctx: &Ctx<'_>, raw_query: &str) -> Reply {
    let env = ctx.env;
    let cwd = match io_prelude(env, &q(raw_query, "provider"), &q(raw_query, "cwd")) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let session = q(raw_query, "session");
    match env.chat_history(&cwd, strip(&session)) {
        None => io_err("geçmiş okunamadı (bozuk dosya)".into()),
        Some(turns) => ok_reply(obj(vec![
            ("ok", Json::Bool(true)),
            (
                "turns",
                Json::Array(
                    turns
                        .iter()
                        .map(|t| obj(vec![("role", to_json(&t.role)), ("text", to_json(&t.text))]))
                        .collect(),
                ),
            ),
        ])),
    }
}

// -- yönlendirme -----------------------------------------------------------------------------------------------------

/// Bu crate'in GET yolları (`do_GET` dallarının alt kümesi).
pub const GET_PATHS: [&str; 11] = [
    "/api/ucli/metrics",
    "/api/ucli/metrics/sessions",
    "/api/ucli/compare",
    "/api/ucli/service-models",
    "/api/ucli/approvals",
    "/api/ucli/checks",
    "/api/ucli/checks-mode",
    "/api/ucli/instructions-check",
    "/api/io/providers",
    "/api/io/sessions",
    "/api/io/history",
];

/// Genel ölçüm uçları (TODO "metrics/compare genel uç"): ucli adından bağımsız yol, YALNIZ Rust (Python eşi YOK,
/// parite dışı; `GET_PATHS`e girmez). Yollar `/api/status` authz önekine düşer (`status.read`, salt okuma), tabloya dokunmaz;
/// `/api/metrics/*` copsd'nin kendi metrik deposunundur (çakışmasın diye kullanılmadı). Gövde `ucli/*` karşılıklarıyla aynı.
pub const MEASURE_PATHS: [&str; 3] = [
    "/api/status/metrics",
    "/api/status/metrics/sessions",
    "/api/status/compare",
];

/// `do_GET` dalı: kimlik/K2 çağıranda geçti. Bu crate'in tanımadığı yol `None` (çağıran Python'a düşürür); `host=`
/// yönlendirmesi çağıranın işi (burada hep YEREL).
pub fn dispatch_get(ctx: &Ctx<'_>, path: &str, raw_query: &str, viewer: &Viewer) -> Option<Reply> {
    Some(match path {
        "/api/ucli/service-models" => plan_service_models(ctx, raw_query),
        "/api/ucli/approvals" => plan_approvals(ctx, viewer),
        "/api/ucli/checks" => plan_checks(ctx),
        "/api/ucli/checks-mode" => plan_checks_mode(ctx, raw_query),
        "/api/ucli/instructions-check" => plan_instructions_check(ctx, raw_query),
        "/api/io/providers" => plan_io_providers(),
        "/api/io/sessions" => plan_io_sessions(ctx, raw_query),
        "/api/io/history" => plan_io_history(ctx, raw_query),
        "/api/ucli/metrics" => metrics::plan_metrics(ctx, raw_query),
        "/api/ucli/metrics/sessions" => metrics::plan_metrics_sessions(ctx),
        "/api/ucli/compare" => compare::plan_compare(ctx, raw_query),
        "/api/status/metrics" => metrics::plan_metrics(ctx, raw_query),
        "/api/status/metrics/sessions" => metrics::plan_metrics_sessions(ctx),
        "/api/status/compare" => compare::plan_compare(ctx, raw_query),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int_text() {
        assert_eq!(parse_int_text("5"), Some(Json::Int(5)));
        assert_eq!(parse_int_text("-0"), Some(Json::Int(0)));
        assert_eq!(parse_int_text("1_0"), Some(Json::Int(10)));
        assert_eq!(parse_int_text("1__0"), None);
        assert_eq!(parse_int_text("_1"), None);
        assert_eq!(parse_int_text("x"), None);
        assert_eq!(parse_int_text(""), None);
        assert_eq!(
            parse_int_text("99999999999999999999"),
            Some(Json::BigInt("99999999999999999999".into()))
        );
    }

    #[test]
    fn session_names() {
        assert!(valid_session_name("a"));
        assert!(valid_session_name(&"a".repeat(64)));
        assert!(!valid_session_name(&"a".repeat(65)));
        assert!(!valid_session_name("../x"));
        assert!(!valid_session_name(".a"));
        assert!(!valid_session_name("a b"));
    }
}
