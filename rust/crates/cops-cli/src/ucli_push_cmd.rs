//! `cops ucli-push HOST --session S [--dir D] [--filename F] [--binary B] [--port N] [--dry-run]` (Python
//! `commands/ucli_push.py` + `ucli_client.resolve_binary`): yerel `ucli` ikilisini uzak host'a host-yönlendirmeli
//! `POST /api/files/upload` ile SAHNELEME adıyla gönderir, `GET /api/files/download` ile geri indirip sha256 doğrular; sonucu
//! `json.dumps(indent=2, ensure_ascii=False)` basar. Token YALNIZ `web.token` dosyasından (istek anında), hiçbir çıktıya girmez.
//!
//! Python'a devir (`Err`/`None`; argv aynen): `=` biçimli/kısaltılmış/yinelenen/boş değerli ya da `-` ile başlayan değerli seçenek;
//! `UCLI_BIN`/PATH/ayar değerlerinin Python'un çözeceğinden farklı olabileceği durumlar (göreli ya da boş PATH girdisi, `HOME`
//! yok, UTF-8 olmayan ortam/dosya, ayarda `provider_bin` nesne değil); ikili okunamıyor; token dosyası okunamıyor/boş (Python
//! traceback ile düşer: istek GİTMEZ, devir güvenli); yanıt nesne değil/Python'un farklı JSON hatası vereceği gövde/`error`
//! alanı metin değil ve `repr`i Rust'ın üretemeyeceği biçimde. UYARI: istek GİTTİKTEN sonra devredilen belirsiz durumlarda
//! (zaman aşımı, bağlantı kopması, farklı biçimli yanıt) Python yüklemeyi YENİDEN dener ve `overwrite=0` yüzünden farklı sonuç
//! verebilir; bu pencere yalnız panel/yanıt anormalken açılır.

use crate::panel_api::{check_token, json_expecting_value, py_repr};
use cops_ep_steward::store;
use cops_loopback::{urlencode, Client, Error};
use cops_state::{pycompat, Json, Map, StateDir, StateDocs};
use cops_steward_core::pylib::sha256_hex;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 8765;

#[derive(Debug, Clone, PartialEq)]
pub struct PushArgs {
    pub host: String,
    pub session: String,
    pub dir: String,
    pub filename: String,
    pub binary: String,
    pub port: u16,
    pub dry: bool,
}

/// `args`: `ucli-push`tan SONRAKİ argümanlar. `None` = Python'a.
pub fn parse(args: &[String]) -> Option<PushArgs> {
    let (mut host, mut session, mut dir, mut filename, mut binary, mut port) =
        (None, None, None, None, None, None);
    let mut dry = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |slot: &mut Option<String>| -> Option<()> {
            let v = it.next()?;
            if v.is_empty() || v.starts_with('-') || slot.is_some() {
                return None;
            }
            *slot = Some(v.clone());
            Some(())
        };
        match a.as_str() {
            "--session" => val(&mut session)?,
            "--dir" => val(&mut dir)?,
            "--filename" => val(&mut filename)?,
            "--binary" => val(&mut binary)?,
            "--port" => {
                let v = it.next()?;
                if port.is_some()
                    || v.is_empty()
                    || v.len() > 5
                    || !v.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                port = Some(v.parse::<u16>().ok().filter(|p| *p != 0)?);
            }
            "--dry-run" if !dry => dry = true,
            s if !s.starts_with('-') && !s.is_empty() && host.is_none() => {
                host = Some(s.to_string())
            }
            _ => return None,
        }
    }
    Some(PushArgs {
        host: host?,
        session: session?,
        dir: dir.unwrap_or_default(),
        filename: filename.unwrap_or_else(|| "ucli.new".into()),
        binary: binary.unwrap_or_default(),
        port: port.unwrap_or(DEFAULT_PORT),
        dry,
    })
}

const NOT_FOUND: &str = "ucli binary bulunamadı — Ayarlar > model'de provider_bin.ucli'yi ayarla, UCLI_BIN ortam değişkenini ver, PATH'e ekle, ya da claudeops'a teslim et: `scripts/install-ucli.sh release --build` (unified-cli build'ini bin/ucli'ye kopyalar).";

fn is_file(p: &str) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
}

/// `shutil.which("ucli")`: göreli/boş girdi ya da PATH yok = `Err` (Python'a).
fn which_ucli() -> Result<Option<String>, &'static str> {
    let path = std::env::var("PATH").map_err(|_| "PATH yok/UTF-8 değil")?;
    if path.is_empty() {
        return Ok(None);
    }
    let mut seen: Vec<&str> = Vec::new();
    for d in path.split(':') {
        if !d.starts_with('/') {
            return Err("PATH'te göreli/boş girdi");
        }
        if seen.contains(&d) {
            continue;
        }
        seen.push(d);
        let cand = format!("{}/ucli", d.trim_end_matches('/'));
        let cand = if d == "/" { "/ucli".to_string() } else { cand };
        let ok = std::fs::metadata(&cand).is_ok_and(|m| !m.is_dir())
            && std::ffi::CString::new(cand.clone()).is_ok_and(|c| {
                // SAFETY: NUL'suz geçerli C dizgesi; salt okunur erişim sorgusu
                unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
            });
        if ok {
            return Ok(Some(format!("{d}/ucli")));
        }
    }
    Ok(None)
}

/// `ucli_client.resolve_binary()`: `Ok(Ok(yol))`, `Ok(Err(hata metni))` (UcliError), `Err` = Python'a.
fn resolve_binary(
    docs: &StateDocs,
    repo: &dyn Fn() -> Option<PathBuf>,
) -> Result<Result<String, String>, &'static str> {
    let settings = store::settings(docs).ok_or("settings.json okunamadı/bozuk")?;
    match settings.get("provider_bin") {
        None => {}
        Some(Json::Object(m)) => {
            if let Some(Json::Str(s)) = m.get("ucli") {
                let t = pycompat::strip(s);
                if !t.is_empty() {
                    return Ok(Ok(t.to_string()));
                }
            }
        }
        Some(v) if !v.truthy() => {}
        Some(_) => return Err("provider_bin nesne değil"),
    }
    if let Some(v) = std::env::var_os("UCLI_BIN") {
        let v = v.into_string().map_err(|_| "UCLI_BIN UTF-8 değil")?;
        if !v.is_empty() {
            return Ok(Ok(v));
        }
    }
    let own = repo()
        .ok_or("Python kaynağı konumu çözülemedi")?
        .join("bin/ucli");
    let own = own.to_str().ok_or("yol UTF-8 değil")?.to_string();
    if is_file(&own) {
        return Ok(Ok(own));
    }
    if let Some(f) = which_ucli()? {
        return Ok(Ok(f));
    }
    let home = std::env::var("HOME").map_err(|_| "HOME yok/UTF-8 değil")?;
    if home.is_empty() || home.ends_with('/') {
        return Err("HOME Python'un açacağından farklı olabilir");
    }
    for profile in ["release", "debug"] {
        let c = format!("{home}/work/projects/tmp/unified-cli/target/{profile}/ucli");
        if is_file(&c) {
            return Ok(Ok(c));
        }
    }
    Ok(Err(NOT_FOUND.to_string()))
}

fn out_map(pairs: Vec<(&str, Json)>) -> Map {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn finish(m: Map, ok: bool) -> (String, i32) {
    (
        format!("{}\n", Json::Object(m).to_indented()),
        i32::from(!ok),
    )
}

fn cut300(s: &str) -> String {
    s.chars().take(300).collect()
}

/// `dict(out, ok=False, error=err)`.
fn fail(mut out: Map, extra: Vec<(&str, Json)>) -> (String, i32) {
    out.insert("ok".into(), Json::Bool(false));
    for (k, v) in extra {
        out.insert(k.into(), v);
    }
    finish(out, false)
}

/// Yanıt gövdesi (Python: `json.loads(raw.decode("utf-8","replace"))`): `Ok(Ok(nesne))`, `Ok(Err(hata metni))`
/// (`{type}: {e}` biçimi), `Err` = devir.
fn parse_up(body: &[u8]) -> Result<Result<Map, String>, &'static str> {
    let text = String::from_utf8_lossy(body);
    if text.starts_with('\u{feff}') {
        return Err("BOM");
    }
    match Json::parse(&text) {
        Ok(Json::Object(m)) => Ok(Ok(m)),
        Ok(_) => Err("nesne olmayan panel yanıtı"),
        Err(_) => match json_expecting_value(&text) {
            Some(m) => Ok(Err(format!("JSONDecodeError: {m}"))),
            None => {
                Err("Rust'ın reddettiği JSON'u Python kabul edebilir ya da başka hata metni verir")
            }
        },
    }
}

const REFUSED: &str = "ConnectionRefusedError: [Errno 111] Connection refused";

/// `claudeops_dir`: `web.token` için. `repo`: Python deposu kökü (`OWN_UCLI` = `<repo>/bin/ucli`).
pub fn run(
    a: &PushArgs,
    claudeops_dir: &str,
    repo: &dyn Fn() -> Option<PathBuf>,
) -> Result<(String, i32), &'static str> {
    if std::env::var_os("CLAUDEOPS_DB_URL").is_some_and(|v| !v.is_empty()) {
        return Err("CLAUDEOPS_DB_URL dolu");
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    let binary = if a.binary.is_empty() {
        match resolve_binary(&docs, repo)? {
            Ok(b) => b,
            Err(msg) => {
                return Ok(finish(
                    out_map(vec![
                        ("ok", Json::Bool(false)),
                        ("error", Json::Str(cut300(&msg))),
                    ]),
                    false,
                ))
            }
        }
    } else {
        a.binary.clone()
    };
    let err_only = |msg: String| {
        finish(
            out_map(vec![("ok", Json::Bool(false)), ("error", Json::Str(msg))]),
            false,
        )
    };
    if binary.contains('\0') {
        return Err("NUL içeren yol");
    }
    if !is_file(&binary) {
        return Ok(err_only(format!("ucli ikilisi bulunamadı: {binary}")));
    }
    let f = &a.filename;
    if f.contains('/') || f.is_empty() || f == "." || f == ".." || f == "ucli" {
        return Ok(err_only(
            "filename sahneleme adı olmalı (yol yok, çalışan 'ucli' adı yasak)".into(),
        ));
    }
    let bytes = std::fs::read(&binary).map_err(|_| "ikili okunamadı")?;
    let digest = sha256_hex(&bytes);
    let short = &digest[..12];
    let size = i64::try_from(bytes.len()).map_err(|_| "boyut")?;
    let out = out_map(vec![
        ("ok", Json::Bool(true)),
        ("host", Json::Str(a.host.clone())),
        ("session", Json::Str(a.session.clone())),
        ("binary", Json::Str(binary.clone())),
        ("sha256", Json::Str(short.to_string())),
        ("size", Json::Int(size)),
        (
            "dir",
            Json::Str(if a.dir.is_empty() {
                "(oturumun ilk kökü)".into()
            } else {
                a.dir.clone()
            }),
        ),
        ("filename", Json::Str(a.filename.clone())),
        ("dry", Json::Bool(a.dry)),
    ]);
    if a.dry {
        return Ok(finish(out, true));
    }
    // Python `mcp_queue._read_token()` ApiError'ı yakalanmaz (traceback): istek gitmeden devret
    let token_file = PathBuf::from(crate::pyenv::join(claudeops_dir, "web.token"));
    if check_token(&token_file, &token_file.to_string_lossy())?.is_err() {
        return Err("token okunamıyor/boş: Python traceback verir");
    }
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], a.port));
    let mut client = Client::new(addr, &token_file);
    client.timeout = Duration::from_secs(600);

    let mut pairs: Vec<(&str, &str)> = vec![
        ("name", &a.session),
        ("host", &a.host),
        ("filename", &a.filename),
        ("overwrite", "0"),
    ];
    if !a.dir.is_empty() {
        pairs.push(("path", &a.dir));
    }
    let up = match client.request_with(
        "POST",
        &format!("/api/files/upload?{}", urlencode(&pairs)),
        Some("application/octet-stream"),
        Some(&bytes),
    ) {
        Ok(r) => parse_up(&r.body)?,
        Err(Error::Io(m)) if m == "bağlanılamadı: connection refused" => {
            Err(REFUSED.to_string())
        }
        Err(_) => return Err("panel bağlantısı/yanıtı Python'dan farklı sonuçlanabilir"),
    };
    drop(bytes);
    let up = match up {
        Ok(m) => m,
        Err(e) => return Ok(fail(out, vec![("error", Json::Str(cut300(&e)))])),
    };
    if !up.get("ok").is_some_and(Json::truthy) {
        let err = match up.get("error") {
            Some(Json::Str(s)) if !s.is_empty() => cut300(s),
            Some(v) if v.truthy() => return Err("metin olmayan error alanı"),
            _ => cut300(
                &py_repr(&Json::Object(up.clone())).ok_or("yanıtın repr'i Rust'ta üretilemiyor")?,
            ),
        };
        return Ok(fail(out, vec![("error", Json::Str(err))]));
    }
    let rpath = match up.get("path") {
        Some(Json::Str(s)) => s.clone(),
        None => String::new(),
        Some(v) if !v.truthy() => String::new(),
        Some(_) => return Err("metin olmayan path alanı"),
    };
    // geri indirip doğrula
    let q = urlencode(&[("name", &a.session), ("host", &a.host), ("path", &rpath)]);
    let (got, n, err) = match client.request("GET", &format!("/api/files/download?{q}"), None) {
        Ok(r) if r.status == 200 => (sha256_hex(&r.body), r.body.len(), String::new()),
        Ok(r) => {
            let head: Vec<u8> = r.body.iter().take(300).copied().collect();
            (
                String::new(),
                0,
                format!("HTTP {}: {}", r.status, String::from_utf8_lossy(&head)),
            )
        }
        Err(Error::Io(m)) if m == "bağlanılamadı: connection refused" => {
            (String::new(), 0, REFUSED.to_string())
        }
        Err(_) => return Err("indirme yanıtı Python'dan farklı sonuçlanabilir"),
    };
    if !err.is_empty() || got != digest {
        let msg = if err.is_empty() {
            format!(
                "sha256 uyuşmadı: yerel {short} uzak {} ({n} bayt)",
                &got[..12.min(got.len())]
            )
        } else {
            err
        };
        return Ok(fail(
            out,
            vec![("remote_path", Json::Str(rpath)), ("error", Json::Str(msg))],
        ));
    }
    let mut out = out;
    out.insert("remote_path".into(), Json::Str(rpath.clone()));
    out.insert("verified".into(), Json::Bool(true));
    out.insert(
        "next_steps".into(),
        Json::Array(vec![
            Json::Str(format!("chmod +x {rpath}")),
            Json::Str(format!("{rpath} --version  # sha256 {short} ile eşleşmeli")),
            Json::Str(format!("mv ~/.local/bin/ucli ~/.local/bin/ucli.old && mv {rpath} ~/.local/bin/ucli  # yol makineye göre; sahibin işi")),
        ]),
    );
    Ok(finish(out, true))
}

/// Yalnız test/araç için: Python deposu kökü (`py_dir`in üstü).
pub fn repo_of_py_dir(py_dir: &Path) -> Option<PathBuf> {
    Some(std::fs::canonicalize(py_dir).ok()?.parent()?.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Option<PushArgs> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn parse_forms() {
        let a = p(&["ulak_31", "--session", "s1", "--dry-run", "--port", "0080"]).unwrap();
        assert_eq!(
            (
                a.host.as_str(),
                a.session.as_str(),
                a.port,
                a.dry,
                a.filename.as_str()
            ),
            ("ulak_31", "s1", 80, true, "ucli.new")
        );
        assert!(p(&["--session", "s1", "h"]).is_some());
        for bad in [
            &["h"][..],
            &["--session", "s"],
            &["h", "--session", "-s"],
            &["h", "--session", "s", "--session", "t"],
            &["h", "--session=s"],
            &["h", "i", "--session", "s"],
            &["h", "--session", "s", "--port", "0"],
            &["h", "--session", "s", "--dir", ""],
            &["h", "--session", "s", "--dry"],
            &["h", "--session", "s", "-x"],
        ] {
            assert_eq!(p(bad), None, "{bad:?}");
        }
    }
}
