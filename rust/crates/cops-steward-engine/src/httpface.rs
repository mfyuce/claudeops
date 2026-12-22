//! C8d dilim 10: `cops-stewardd` HTTP yüzü (salt okuma, yalnız loopback, gizli başlıklı). Ön kapı (`copsd`) `front_steward_engine` anahtarı
//! AÇILINCA bu uçlara yönlendirir; bu dilimde forwarder'a BAĞLANMADI. Yazma ucu YOK (bayrak değişimi `cops steward engine` CLI'si).
//!
//! - `GET /healthz` (gizli istemez): `{"ok":true}`
//! - `GET /api/steward/engine/status[?steward=SID]`: kimlik başına `{sid, engine, last_tick, events, recent}` (son 5 olay; `recent` = bellekteki son 5 eylem kaydı)
//! - `GET /api/steward/shadow[?steward=SID&n=N]`: son N (1..200, varsayılan 20) gölge tick özeti
//!   Gizli: `x-cops-front-secret` başlığı = `front.secret` içeriği (sabit zamanlı karşılaştırma); boş gizli = TÜM uçlar 401 (healthz hariç).
use crate::engine::flag_of;
use crate::reader::Reader;
use crate::shadowdb::ShadowDb;
use cops_ep_steward::Endpoint;
use cops_state::{StateDir, StateDocs};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

pub const SECRET_HEADER: &str = "x-cops-front-secret";
/// Bu yanıtı taşıyan isteği copsd vekili Python'a yollar (`copsd::engine_proxy::PASS_HEADER`).
pub const PASS_HEADER: &str = "x-cops-stewardd";
/// `/api/steward/*` POST'ları burada sunuluyor mu. `false` iken `cops steward engine <sid> rust` reddedilir ([`crate::engine::cli`]).
pub const SERVES_WRITES: bool = false;
const MAX_HEAD: usize = 16 * 1024;

#[derive(Clone)]
pub struct Ctx {
    pub state_dir: PathBuf,
    pub db_path: PathBuf,
    pub secret: String,
}

pub(crate) fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut d = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        d |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    d == 0
}

fn query(q: &str, key: &str) -> Option<String> {
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == key).then(|| v.to_string())
    })
}

/// Saf yönlendirme: (durum kodu, gövde). `secret_hdr` istekteki başlık değeri.
pub fn route(ctx: &Ctx, method: &str, target: &str, secret_hdr: Option<&str>) -> (u16, Value) {
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    if path == "/healthz" {
        return if method == "GET" {
            (200, json!({"ok": true}))
        } else {
            (405, json!({"ok": false, "error": "method not allowed"}))
        };
    }
    if ctx.secret.is_empty() || !secret_hdr.is_some_and(|h| ct_eq(h, &ctx.secret)) {
        return (401, json!({"ok": false, "error": "unauthorized"}));
    }
    if method != "GET" {
        // Sunmadığımız `/api/steward/*` yazımı 405 değil 404: [`handle`] ona "Python'a" işaretini ekler.
        if path.starts_with(STEWARD_PREFIX) {
            return (404, json!({"ok": false, "error": "not found"}));
        }
        return (405, json!({"ok": false, "error": "method not allowed"}));
    }
    let reader = Reader::new(&ctx.state_dir);
    let sids = || -> Result<Vec<String>, String> {
        match query(q, "steward").filter(|s| !s.is_empty()) {
            Some(s) if cops_steward_core::identity::valid_steward_id(&s) || s == "default" => {
                Ok(vec![s])
            }
            Some(_) => Err("unknown steward".into()),
            None => reader.settings().map(|s| reader.sids(&s)),
        }
    };
    let db = || ShadowDb::open(&ctx.db_path);
    match path {
        "/api/steward/engine/status" => {
            let (sids, db) = match (sids(), db()) {
                (Ok(s), Ok(d)) => (s, d),
                (Err(e), _) | (_, Err(e)) => return (400, json!({"ok": false, "error": e})),
            };
            let rows: Vec<Value> = sids
                .iter()
                .map(|sid| {
                    let get = |k: &str| db.mem_get(sid, k).ok().flatten().unwrap_or(Value::Null);
                    let ev = get("events");
                    let tail: Vec<Value> = ev.as_array().map(|a| a.iter().rev().take(5).rev().cloned().collect()).unwrap_or_default();
                    json!({"sid": sid, "engine": flag_of(&ctx.state_dir, sid).name(), "last_tick": get("last_tick"),
                           "first_tick_observe": get("first_tick_observe"), "events": tail,
                           "recent": crate::tickpost::recent_of(&crate::storewrite::StoreWriter::new(&ctx.state_dir, sid)).into_iter().take(5).collect::<Vec<_>>()})
                })
                .collect();
            (200, json!({"ok": true, "stewards": rows}))
        }
        "/api/steward/shadow" => {
            let n = query(q, "n")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(20)
                .clamp(1, 200);
            let (sids, db) = match (sids(), db()) {
                (Ok(s), Ok(d)) => (s, d),
                (Err(e), _) | (_, Err(e)) => return (400, json!({"ok": false, "error": e})),
            };
            let count = |t: &str| {
                serde_json::from_str::<Vec<Value>>(t)
                    .map(|v| v.len())
                    .unwrap_or(0)
            };
            let out: Vec<Value> = sids
                .iter()
                .map(|sid| {
                    let rows: Vec<Value> = db
                        .recent(sid, n)
                        .unwrap_or_default()
                        .iter()
                        .map(|r| json!({"at": r.at, "mode": r.mode, "skipped": r.skipped, "actions": count(&r.actions), "dry": count(&r.dry), "error": r.error}))
                        .collect();
                    json!({"sid": sid, "ticks": rows})
                })
                .collect();
            (200, json!({"ok": true, "stewards": out}))
        }
        _ => (404, json!({"ok": false, "error": "not found"})),
    }
}

/// Ham yanıt: (durum, başlıklar, gövde).
type Raw = (u16, Vec<(String, String)>, Vec<u8>);

/// `cops-ep-steward` salt okuma uçları (copsd'nin Python motorlu kimliklerde kullandığı AYNI işlevler, aynı baytlar).
/// `None` = bu istek onların değil ya da yetkisiz ([`route`] karar verir); okuyucu "Python'a" derse de `None` (404 + işaret).
pub fn read_endpoint(
    ctx: &Ctx,
    method: &str,
    target: &str,
    secret_hdr: Option<&str>,
) -> Option<Raw> {
    if method != "GET"
        || ctx.secret.is_empty()
        || !secret_hdr.is_some_and(|h| ct_eq(h, &ctx.secret))
    {
        return None;
    }
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let endpoint = Endpoint::ALL.into_iter().find(|e| e.path() == path)?;
    let docs = StateDocs::new(StateDir::at(&ctx.state_dir)).into_read_only();
    let r = cops_ep_state::json_response(&endpoint.answer(&docs, q)?);
    Some((r.status, r.headers, r.body))
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    }
}

/// Gövde boşaltma sınırı (copsd vekilinin gönderdiği en büyük POST gövdesi).
const MAX_BODY: u64 = 1 << 20;
const STEWARD_PREFIX: &str = "/api/steward/";

/// Tek bağlantı: istek satırı + başlıklar okunur (16 KiB, 5 sn); gövde işlenmez, yalnız boşaltılır (okunmadan kapatmak
/// istemcide bağlantı sıfırlaması olur). Yanıt `Connection: close`. Sunulmayan `/api/steward/*` 404'ü [`PASS_HEADER`] taşır.
pub fn handle(ctx: &Ctx, mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(clone) = s.try_clone() else { return };
    let mut r = BufReader::new(clone.take(MAX_HEAD as u64));
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
    );
    let mut secret: Option<String> = None;
    let mut length = 0u64;
    loop {
        let mut h = String::new();
        match r.read_line(&mut h) {
            Ok(0) | Err(_) => return,
            Ok(_) if h.trim().is_empty() => break,
            Ok(_) => {
                if let Some((k, v)) = h.split_once(':') {
                    if k.trim().eq_ignore_ascii_case(SECRET_HEADER) {
                        secret = Some(v.trim().to_string());
                    } else if k.trim().eq_ignore_ascii_case("content-length") {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
            }
        }
    }
    if length > 0 {
        r.get_mut().set_limit(length.min(MAX_BODY));
        let _ = std::io::copy(
            &mut r.by_ref().take(length.min(MAX_BODY)),
            &mut std::io::sink(),
        );
    }
    let (code, headers, body) = read_endpoint(ctx, &method, &target, secret.as_deref())
        .unwrap_or_else(|| {
            let (code, v) = if method.is_empty() || target.is_empty() {
                (400, json!({"ok": false, "error": "bad request"}))
            } else {
                route(ctx, &method, &target, secret.as_deref())
            };
            let mut headers = vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("Cache-Control".to_string(), "no-store".to_string()),
            ];
            if code == 404 && target.starts_with(STEWARD_PREFIX) {
                headers.push((PASS_HEADER.to_string(), "pass".to_string()));
            }
            (code, headers, v.to_string().into_bytes())
        });
    let mut head = format!("HTTP/1.1 {code} {}\r\n", reason(code));
    for (k, v) in headers
        .iter()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("content-length"))
    {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    let _ = s
        .write_all(head.as_bytes())
        .and_then(|()| s.write_all(&body));
}

/// `--secret-file` içeriği. Okunamayan ya da boş gizli HATA: boş gizliyle açılan süreç bütün uçlara 401 der ve panel bunu "token yanlış"
/// diye gösterirdi (R1-10).
pub fn read_secret(file: &std::path::Path) -> Result<String, String> {
    let s = std::fs::read_to_string(file)
        .map_err(|e| format!("--secret-file {}: {e}", file.display()))?;
    let s = s.trim().to_string();
    if s.is_empty() {
        return Err(format!("--secret-file {}: boş gizli", file.display()));
    }
    Ok(s)
}

/// Yalnız loopback adresine bağlanır (`0.0.0.0`/harici ARAYÜZ reddedilir).
pub fn bind(addr: &str) -> Result<TcpListener, String> {
    let l = TcpListener::bind(addr).map_err(|e| format!("bind {addr}: {e}"))?;
    let ip: IpAddr = l.local_addr().map_err(|e| e.to_string())?.ip();
    if !ip.is_loopback() {
        return Err(format!("{addr}: yalnız loopback"));
    }
    Ok(l)
}

/// Bağlantı başına iş parçacığı (en çok 16 eşzamanlı; fazlası düşer).
pub fn serve(l: TcpListener, ctx: Ctx) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let live = Arc::new(AtomicUsize::new(0));
    for conn in l.incoming().flatten() {
        if live.fetch_add(1, Ordering::SeqCst) >= 16 {
            live.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (ctx, live) = (ctx.clone(), live.clone());
        std::thread::spawn(move || {
            handle(&ctx, conn);
            live.fetch_sub(1, Ordering::SeqCst);
        });
    }
}
