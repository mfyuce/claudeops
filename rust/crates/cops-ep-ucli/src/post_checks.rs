//! C6c `POST /api/ucli/checks` (`web.py` `do_POST` dalı + `ucli_checks.replace_checks/delete_check/save_registry/
//! ucli_validate/probe_checks`): kontrol kaydını değiştirir/siler; doğrulamanın TEK kaynağı `ucli checks validate`
//! alt süreci ([`UcliEnv::run_ucli`]). YALNIZ yazılım hazırlığı: anahtar kapalı, copsd bağı yok (TBD#529 cevapsız).
//! Kimlik/K2 (`admin.config`) çağıranda.

use crate::post::Caller;
use crate::{obj, ok_reply, raised, to_json, Raised, Reply, UcliEnv};
use cops_ep_state::pyjson::dumps;
use cops_providers::pyjson::Py;
use cops_providers::real::checks::{check_shape, MAX_BYTES};
use cops_state::pycompat::strip;
use cops_state::Json;
use std::sync::atomic::{AtomicU64, Ordering};

const PROBE_TIMEOUT: f64 = 10.0;
const VALIDATE_TIMEOUT: f64 = 20.0;

type Warn<'a> = Option<&'a mut Vec<String>>;

/// `probe_checks`: `(Some(true)` alt komut var, `Some(false)` yok, `None` + neden yoklanamadı).
fn probe_checks(env: &dyn UcliEnv, binary: &str) -> (Option<bool>, String) {
    let argv: Vec<String> = [binary, "checks", "validate", "--help"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    match env.run_ucli(&argv, PROBE_TIMEOUT, false) {
        Err(cls) => (None, cls),
        Ok(r) if r.code == 0 || r.code == 2 => (Some(r.code == 0), String::new()),
        Ok(r) if r.code < 0 => (None, format!("sinyal {}", -r.code)),
        Ok(r) => (None, format!("çıkış kodu {}", r.code)),
    }
}

fn first_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Python `text=True`: evrensel satır sonu (`\r\n`, `\r` -> `\n`).
fn universal_newlines(s: String) -> String {
    if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s
    }
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `ucli_validate`: kaydı geçici 0600 dosyaya yazıp `ucli checks validate --json` çalıştırır: `(ok, hata özeti)`.
fn ucli_validate(env: &dyn UcliEnv, data: &Py, binary: &str) -> Result<(bool, String), Raised> {
    let root = env.checks_root();
    env.make_dir(&root, 0o700)?;
    let tmp = format!(
        "{root}/.validate-{}-{}.json",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let res = validate_with(env, data, binary, &root, &tmp);
    env.remove_file(&tmp);
    Ok(res)
}

fn validate_with(
    env: &dyn UcliEnv,
    data: &Py,
    binary: &str,
    root: &str,
    tmp: &str,
) -> (bool, String) {
    let fail = |cls: &str| (false, format!("ucli çalıştırılamadı: {cls}"));
    if let Err(Raised(cls)) = env.write_text(tmp, &dumps(&to_json(data)), 0o600) {
        return fail(&cls);
    }
    let argv: Vec<String> = [
        binary,
        "checks",
        "validate",
        "--checks-file",
        tmp,
        "--json",
        "--not-under",
        &root.replace("ucli_checks", "__none__"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let r = match env.run_ucli(&argv, VALIDATE_TIMEOUT, true) {
        Ok(r) => r,
        Err(cls) => return fail(&cls),
    };
    let (Ok(out), Ok(err)) = (String::from_utf8(r.stdout), String::from_utf8(r.stderr)) else {
        return fail("UnicodeDecodeError");
    };
    let (out, err) = (universal_newlines(out), universal_newlines(err));
    let text = if out.is_empty() { "{}" } else { out.as_str() };
    let Some(doc) = Py::parse(text) else {
        let pick = [&err, &out]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or("doğrulama çıktısı okunamadı", |s| s.as_str());
        return (false, first_chars(strip(pick), 300));
    };
    if !doc.is_object() {
        return (
            false,
            "doğrulama çıktısı okunamadı (JSON nesnesi değil)".into(),
        );
    }
    if matches!(doc.get("ok"), Some(Py::Bool(true))) && r.code == 0 {
        return (true, String::new());
    }
    let empty = Vec::new();
    let errs = match doc.get("errors") {
        Some(Py::Array(a)) => a,
        _ => &empty,
    };
    let part = |e: &Py| -> String {
        if !e.is_object() {
            return e.py_str();
        }
        let dash = |k: &str| {
            e.get(k)
                .filter(|v| v.truthy())
                .map_or_else(|| "-".to_string(), Py::py_str)
        };
        let msg = e
            .get("message")
            .map_or_else(|| "None".to_string(), Py::py_str);
        format!("{}.{}: {}", dash("check"), dash("field"), msg)
    };
    let joined = errs.iter().map(part).collect::<Vec<_>>().join("; ");
    let short = first_chars(&joined, 500);
    (
        false,
        if short.is_empty() {
            "kayıt geçersiz".into()
        } else {
            short
        },
    )
}

/// `json.dumps(v, ensure_ascii=False, indent=1)`: `dumps_pretty` (indent=2) satır başı girintisinin yarısı.
fn dumps_indent1(v: &Py) -> String {
    v.dumps_pretty()
        .split('\n')
        .map(|l| {
            let n = l.len() - l.trim_start_matches(' ').len();
            format!("{}{}", " ".repeat(n / 2), &l[n..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `{"version": 1, **data}` (anahtar sırası: version ilk, değeri data'nınki varsa o).
fn with_version(data: &Py) -> Py {
    let Py::Object(o) = data else {
        return data.clone();
    };
    let mut out = vec![("version".to_string(), Py::Int(1))];
    for (k, v) in o {
        if k == "version" {
            out[0].1 = v.clone();
        } else {
            out.push((k.clone(), v.clone()));
        }
    }
    Py::Object(out)
}

/// `{**base, "check": value}` (var olan `check` yerinde güncellenir).
fn with_check(base: &Py, value: Py) -> Py {
    let mut o = match base {
        Py::Object(o) => o.clone(),
        _ => Vec::new(),
    };
    match o.iter_mut().find(|(k, _)| k == "check") {
        Some(slot) => slot.1 = value,
        None => o.push(("check".into(), value)),
    }
    Py::Object(o)
}

/// `save_registry(data, "", binary, warn)`.
fn save_registry(
    env: &dyn UcliEnv,
    data: &Py,
    binary: &str,
    warn: Warn<'_>,
) -> Result<(bool, String), Raised> {
    if let Err(why) = check_shape(data) {
        return Ok((false, why));
    }
    let data = with_version(data);
    let mut unverified = "ucli ikilisi bulunamadı".to_string();
    if !binary.is_empty() {
        let (supported, why) = probe_checks(env, binary);
        let Some(supported) = supported else {
            return Ok((
                false,
                format!("ucli yoklanamadı ({why}): kayıt doğrulanamadığı için yazılmadı"),
            ));
        };
        unverified = if supported {
            String::new()
        } else {
            "ucli `checks validate` tanımıyor (eski ikili)".into()
        };
        if supported {
            let (ok, why) = ucli_validate(env, &data, binary)?;
            if !ok {
                return Ok((false, why));
            }
        }
    }
    let raw = dumps_indent1(&data);
    if raw.len() as u64 > MAX_BYTES {
        return Ok((false, "kayıt çok büyük".into()));
    }
    let root = env.checks_root();
    env.make_dir(&root, 0o700)?;
    env.chmod(&root, 0o700)?;
    env.write_text(&format!("{root}/owner.json"), &raw, 0o600)?;
    if !unverified.is_empty() {
        if let Some(w) = warn {
            w.push(format!(
                "kayıt ucli ile doğrulanmadı ({unverified}): yalnız biçim denetiminden geçti"
            ));
        }
    }
    Ok((true, String::new()))
}

fn locked<T>(env: &dyn UcliEnv, f: impl FnOnce() -> Result<T, Raised>) -> Result<T, Raised> {
    let root = env.checks_root();
    env.make_dir(&root, 0o700)?;
    let _guard = env.lock(&format!("{root}/owner.json"))?;
    f()
}

/// `replace_checks(checks, "", binary, warn)`.
fn replace_checks(
    env: &dyn UcliEnv,
    checks: Py,
    binary: &str,
    warn: Warn<'_>,
) -> Result<(bool, String), Raised> {
    locked(env, || {
        let base = env.load_checks().unwrap_or(Py::Object(Vec::new()));
        save_registry(env, &with_check(&base, checks), binary, warn)
    })
}

/// `delete_check(name, "", binary, warn)`.
fn delete_check(
    env: &dyn UcliEnv,
    name: &str,
    binary: &str,
    mut warn: Warn<'_>,
) -> Result<(bool, String), Raised> {
    locked(env, || {
        let data = match env.load_checks() {
            Ok(d) => d,
            Err(e) => return Ok((false, e)),
        };
        let Some(Py::Array(cur)) = data.get("check") else {
            return Err(Raised("KeyError".into()));
        };
        let items: Vec<Py> = cur
            .iter()
            .filter(|c| c.get("name").and_then(Py::as_str) != Some(name))
            .cloned()
            .collect();
        if items.len() == cur.len() {
            return Ok((false, "kontrol bulunamadı".into()));
        }
        let (mut binary, mut broken) = (binary.to_string(), String::new());
        if !binary.is_empty() {
            let (supported, why) = probe_checks(env, &binary);
            if supported.is_none() {
                (binary, broken) = (String::new(), why);
            }
        }
        let next = with_check(&data, Py::Array(items));
        let (ok, err) = if broken.is_empty() {
            save_registry(env, &next, &binary, warn.as_deref_mut())?
        } else {
            save_registry(env, &next, &binary, None)?
        };
        if ok && !broken.is_empty() {
            if let Some(w) = warn {
                w.push(format!(
                    "kayıt ucli ile doğrulanmadı (ucli yoklanamadı: {broken}): yalnız biçim denetiminden geçti"
                ));
            }
        }
        Ok((ok, err))
    })
}

/// `POST /api/ucli/checks`: `{delete: ad}` bir kontrolü siler, aksi `{check: [...]}` kaydı değiştirir.
pub fn plan_checks_post(env: &dyn UcliEnv, body: &Py, _who: &Caller) -> Reply {
    checks_inner(env, body).unwrap_or_else(|r| {
        if matches!(
            r.0.as_str(),
            "TypeError" | "ValueError" | "AttributeError" | "KeyError"
        ) {
            Reply {
                body: obj(vec![
                    ("ok", Json::Bool(false)),
                    ("error", Json::from("bad request body")),
                ]),
                status: 400,
            }
        } else {
            raised(r)
        }
    })
}

fn checks_inner(env: &dyn UcliEnv, body: &Py) -> Result<Reply, Raised> {
    let binary = env.ucli_binary();
    let mut warn: Vec<String> = Vec::new();
    let (ok, err) = match body.get("delete").filter(|v| v.truthy()) {
        Some(name) => delete_check(env, &name.py_str(), &binary, Some(&mut warn))?,
        None => replace_checks(
            env,
            body.get("check").cloned().unwrap_or(Py::Null),
            &binary,
            Some(&mut warn),
        )?,
    };
    let mut pairs = vec![("ok", Json::Bool(ok)), ("error", Json::from(err))];
    if ok {
        pairs.push(("validated", Json::Bool(warn.is_empty())));
        pairs.push(("warning", Json::from(warn.join("; "))));
    }
    let reply = obj(pairs);
    Ok(if ok {
        ok_reply(reply)
    } else {
        Reply {
            body: reply,
            status: 400,
        }
    })
}
