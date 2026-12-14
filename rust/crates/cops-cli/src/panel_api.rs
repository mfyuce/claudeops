//! Python `mcp_queue._api` karşılığı (POST/GET, JSON yanıt) + Python'un JSON/`repr` biçimleri. YALNIZ 127.0.0.1 (`cops-loopback`,
//! `upstream_guard` doğrulaması); token YALNIZ `web.token` dosyasından, istek anında okunur ve hiçbir hata/çıktı metnine girmez.
//!
//! [`call`] Python'un `ApiError` metinlerini birebir üretebildiği durumları [`Api::Err`] olarak döner; farklı sonuçlanabilecek her
//! durum (`Err(&str)`) Python'a devredilir. UYARI: istek gittikten SONRA çıkan belirsiz durumlar da devredilir; Python isteği
//! yeniden gönderir (cards/refresh için zararsız; ucli-push için aşağıda ayrıca belirtilir).

use cops_state::json::py_float_repr;
use cops_state::{pycompat, Json, Map};
use std::path::Path;
use std::time::Duration;

/// `_api` sonucu: yanıt gövdesi ya da Python'un `ApiError` metni.
pub enum Api {
    Reply(Json),
    Err(String),
}

/// Python `json.JSONDecodeError("Expecting value", s, pos)` metni; yalnız Python'un KESİN bu mesajı vereceği durumda `Some`
/// (ilk boşluk-dışı karakter bir JSON değeri başlatamıyor ya da bozuk değişmez başlangıcı).
pub fn json_expecting_value(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let idx = chars
        .iter()
        .position(|c| !matches!(c, ' ' | '\t' | '\n' | '\r'))
        .unwrap_or(chars.len());
    let rest: String = chars[idx..].iter().collect();
    let expecting = match chars.get(idx) {
        None => true,
        Some('{' | '[' | '"') => false,
        Some(c) if c.is_ascii_digit() => false,
        Some('-') => {
            !(rest.starts_with("-Infinity")
                || rest.chars().nth(1).is_some_and(|c| c.is_ascii_digit()))
        }
        Some('t') => !rest.starts_with("true"),
        Some('f') => !rest.starts_with("false"),
        Some('n') => !rest.starts_with("null"),
        Some('N') => !rest.starts_with("NaN"),
        Some('I') => !rest.starts_with("Infinity"),
        Some(_) => true,
    };
    if !expecting {
        return None;
    }
    let before = &chars[..idx];
    let line = before.iter().filter(|c| **c == '\n').count() + 1;
    let col = match before.iter().rposition(|c| *c == '\n') {
        Some(nl) => idx - nl,
        None => idx + 1,
    };
    Some(format!(
        "Expecting value: line {line} column {col} (char {idx})"
    ))
}

/// `repr()` için basit alt küme: yalnız yazdırılabilir ASCII dizeler (başka dize = `None`).
pub fn py_repr(j: &Json) -> Option<String> {
    Some(match j {
        Json::Null => "None".into(),
        Json::Bool(true) => "True".into(),
        Json::Bool(false) => "False".into(),
        Json::Int(i) => i.to_string(),
        Json::BigInt(s) => s.clone(),
        Json::Float(f) if f.is_finite() => py_float_repr(*f),
        Json::Str(s) => {
            if !s.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                return None;
            }
            let q = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut o = String::from(q);
            for c in s.chars() {
                if c == '\\' || c == q {
                    o.push('\\');
                }
                o.push(c);
            }
            o.push(q);
            o
        }
        Json::Array(a) => {
            let parts: Option<Vec<String>> = a.iter().map(py_repr).collect();
            format!("[{}]", parts?.join(", "))
        }
        Json::Object(m) => {
            let mut parts = Vec::new();
            for (k, v) in m {
                parts.push(format!(
                    "{}: {}",
                    py_repr(&Json::Str(k.clone()))?,
                    py_repr(v)?
                ));
            }
            format!("{{{}}}", parts.join(", "))
        }
        _ => return None,
    })
}

/// `web.token`ın Python'un okuyacağı hali: `Ok(Ok(()))` kullanılabilir; `Ok(Err(metin))` Python'un `ApiError` metni
/// (`token_display` = Python `TOKEN_FILE` dizgesi); `Err` = Python'a devret (Python'un başka türlü sonuçlanacağı durum).
pub fn check_token(
    token_file: &Path,
    token_display: &str,
) -> Result<Result<(), String>, &'static str> {
    let plain = !token_display.is_empty()
        && token_display
            .bytes()
            .all(|b| (0x20..0x7f).contains(&b) && b != b'\'' && b != b'\\');
    match std::fs::read(token_file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && e.raw_os_error() == Some(2) => {
            if !plain {
                return Err("token yolu Python'un yazacağından farklı biçimlenebilir");
            }
            Ok(Err(format!(
                "cannot read {token_display}: [Errno 2] No such file or directory: '{token_display}' — is `py/cops web` running at least once?"
            )))
        }
        Err(_) => Err("token dosyası okunamadı (g/ç hatası)"),
        Ok(b) => {
            let t = String::from_utf8(b).map_err(|_| "token dosyası UTF-8 değil")?;
            if pycompat::strip(&t).is_empty() {
                if !plain {
                    return Err("token yolu Python'un yazacağından farklı biçimlenebilir");
                }
                return Ok(Err(format!("{token_display} is empty")));
            }
            Ok(Ok(()))
        }
    }
}

/// `mcp_queue._api(port, method, path, body)` (zaman aşımı `timeout`). `body`: hazır JSON metni (Python `json.dumps` biçimi).
/// İstek gittikten sonra belirsiz kalan durumlar `Err` (Python yeniden gönderir): YALNIZ yinelenmesi zararsız uçlar için.
pub fn call(
    port: u16,
    token_file: &Path,
    token_display: &str,
    method: &str,
    path_query: &str,
    body: Option<&str>,
    timeout: Duration,
) -> Result<Api, &'static str> {
    call_inner(
        port,
        token_file,
        token_display,
        method,
        path_query,
        body,
        timeout,
        true,
    )
}

/// [`call`]ın YAZAN (yinelenmesi zararlı) uçlar için hali: istek GİTTİKTEN sonra belirsiz kalan durum `Err` (devir =
/// yinelenen istek) OLMAZ, `Api::Err` metniyle bildirilir. `Err` yalnız istek hiç gitmemişse döner.
#[allow(clippy::too_many_arguments)]
pub fn call_once(
    port: u16,
    token_file: &Path,
    token_display: &str,
    method: &str,
    path_query: &str,
    body: Option<&str>,
    timeout: Duration,
) -> Result<Api, &'static str> {
    call_inner(
        port,
        token_file,
        token_display,
        method,
        path_query,
        body,
        timeout,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn call_inner(
    port: u16,
    token_file: &Path,
    token_display: &str,
    method: &str,
    path_query: &str,
    body: Option<&str>,
    timeout: Duration,
    resend_safe: bool,
) -> Result<Api, &'static str> {
    // urllib `http_proxy` ortamını izler; Rust izlemez
    if ["http_proxy", "HTTP_PROXY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
    {
        return Err("http_proxy ortamı");
    }
    match check_token(token_file, token_display)? {
        Ok(()) => {}
        Err(msg) => return Ok(Api::Err(msg)),
    }
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut client = cops_loopback::Client::new(addr, token_file);
    client.timeout = timeout;
    let r = match client.request(method, path_query, body.map(str::as_bytes)) {
        Ok(r) => r,
        Err(cops_loopback::Error::Io(m)) if m == "bağlanılamadı: connection refused" => {
            return Ok(Api::Err(format!(
                "cannot reach claudeops panel on 127.0.0.1:{port} ([Errno 111] Connection refused) — is `py/cops web` running?"
            )))
        }
        Err(e) => {
            // istek HİÇ gitmedi: bağlantı kurulamadı, token/adres/yol/dinleyici doğrulaması
            let pre_send = match &e {
                cops_loopback::Error::NotLoopback
                | cops_loopback::Error::Token
                | cops_loopback::Error::Refused(_) => true,
                cops_loopback::Error::Io(m) => m.starts_with("bağlanılamadı"),
                cops_loopback::Error::Protocol(m) => m.starts_with("geçersiz"),
                cops_loopback::Error::TooBig => false,
            };
            if resend_safe || pre_send {
                return Err("panel bağlantısı/yanıtı Python'dan farklı sonuçlanabilir");
            }
            // gönderildi, yanıt belirsiz: Python okuma zaman aşımını "bad response ... timed out" bildirir
            return Ok(Api::Err(match &e {
                cops_loopback::Error::Io(m) if m == "zaman aşımı" => {
                    "bad response from claudeops panel: timed out".to_string()
                }
                other => format!(
                    "bad response from claudeops panel: {other} (istek gönderildi, sonuç belirsiz; yeniden göndermeden önce panele bakın)"
                ),
            }));
        }
    };
    match r.status {
        200..=299 => {
            let Ok(text) = std::str::from_utf8(&r.body) else {
                if resend_safe {
                    return Err("yanıt UTF-8 değil");
                }
                return Ok(Api::Err(
                    "bad response from claudeops panel: yanıt UTF-8 değil".into(),
                ));
            };
            if text.starts_with('\u{feff}') {
                if resend_safe {
                    return Err("BOM");
                }
                return Ok(Api::Err("bad response from claudeops panel: BOM".into()));
            }
            match Json::parse(text) {
                Ok(j) => Ok(Api::Reply(j)),
                Err(_) => match json_expecting_value(text) {
                    Some(m) => Ok(Api::Err(format!("bad response from claudeops panel: {m}"))),
                    None if resend_safe => Err("Rust'ın reddettiği JSON'u Python kabul edebilir ya da başka hata metni verir"),
                    None => Ok(Api::Err("bad response from claudeops panel: yanıt JSON değil".into())),
                },
            }
        }
        400..=599 => {
            let text: std::borrow::Cow<str> = match std::str::from_utf8(&r.body) {
                Ok(t) => t.into(),
                // Python `decode('utf-8', 'replace')`; yinelenmesi zararsız çağrıda yine de devret
                Err(_) if resend_safe => return Err("hata gövdesi UTF-8 değil"),
                Err(_) => String::from_utf8_lossy(&r.body),
            };
            let cut: String = text.chars().take(300).collect();
            Ok(Api::Err(format!(
                "HTTP {} from claudeops panel: {cut}",
                r.status
            )))
        }
        _ if resend_safe => Err("yönlendirme/beklenmeyen HTTP durumu"),
        _ => Ok(Api::Err(format!(
            "HTTP {} from claudeops panel: beklenmeyen durum",
            r.status
        ))),
    }
}

/// `{"ok": false, "error": msg}`.
pub fn err_doc(msg: String) -> Json {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str(msg));
    Json::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expecting_value_positions() {
        let e = |s: &str| json_expecting_value(s);
        assert_eq!(
            e("").as_deref(),
            Some("Expecting value: line 1 column 1 (char 0)")
        );
        assert_eq!(
            e("<html>").as_deref(),
            Some("Expecting value: line 1 column 1 (char 0)")
        );
        assert_eq!(
            e("\n  x").as_deref(),
            Some("Expecting value: line 2 column 3 (char 3)")
        );
        assert_eq!(
            e("nope").as_deref(),
            Some("Expecting value: line 1 column 1 (char 0)")
        );
        assert_eq!(
            e("Not Found").as_deref(),
            Some("Expecting value: line 1 column 1 (char 0)")
        );
        assert_eq!(e("null x"), None);
        assert_eq!(e("{bad"), None);
        assert_eq!(e("12ab"), None);
        assert_eq!(
            e("-"),
            Some("Expecting value: line 1 column 1 (char 0)".into())
        );
        assert_eq!(e("NaN"), None);
    }

    #[test]
    fn repr_subset() {
        let j = Json::parse(r#"{"a": [1, true, null, "it's"], "b": "x\\y", "c": 1.5}"#).unwrap();
        assert_eq!(
            py_repr(&j).as_deref(),
            Some(r#"{'a': [1, True, None, "it's"], 'b': 'x\\y', 'c': 1.5}"#)
        );
        assert_eq!(py_repr(&Json::Str("ş".into())), None);
    }
}
