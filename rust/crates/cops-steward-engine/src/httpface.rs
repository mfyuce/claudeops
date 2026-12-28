//! C8d dilim 10: `cops-stewardd` HTTP yüzü (yalnız loopback, gizli başlıklı). Ön kapı (`copsd`) `front_steward_engine` anahtarı
//! AÇILINCA `engine=rust` kimliğin isteklerini buraya yönlendirir. Bayrak değişimi yalnız `cops steward engine` CLI'si.
//!
//! - `GET /healthz` (gizli istemez): `{"ok":true}`
//! - `GET /api/steward/engine/status[?steward=SID]`: kimlik başına `{sid, engine, last_tick, events, recent}` (son 5 olay; `recent` = bellekteki son 5 eylem kaydı)
//! - `GET /api/steward/shadow[?steward=SID&n=N]`: son N (1..200, varsayılan 20) gölge tick özeti
//! - `cops-ep-steward` GET uçları ([`read_endpoint`]): `Endpoint::ALL` (yalnız dosya/DB) ve `PlusEndpoint::ALL` (canlı kapılar, [`Ctx::plus`])
//! - `POST /api/steward/*` ([`write_endpoint`], [`Ctx::post`]): `cops-ep-steward` D/D+/SET/CTL işleyicileri; bağlı değilse ya da
//!   işleyici yazmadan "bilmiyorum" derse 404 + [`PASS_HEADER`], yazdıktan sonra vazgeçerse 500 (işaretsiz: YİNELENMEZ).
//! - `POST /q/<id>` ([`question_endpoint`]) ve `GET /api/steward/directive/status`: [`crate::realports_ops`]
//! - Yerler doluyken (16 bağlantı) istek işlenmeden 503 + [`PASS_HEADER`]; başlıklar toplam 5 sn'de gelmezse bağlantı kapanır.
//!   Gizli: `x-cops-front-secret` başlığı = `front.secret` içeriği (sabit zamanlı karşılaştırma); boş gizli = TÜM uçlar 401 (healthz hariç).
use crate::engine::flag_of;
use crate::reader::Reader;
use crate::realports_get::PortsFactory;
use crate::realports_ops::Page;
use crate::realports_post::PostFace;
use crate::shadowdb::ShadowDb;
use cops_auth::ct_eq;
use cops_ep_steward::getplus::PlusEndpoint;
use cops_ep_steward::post::EngineOut;
use cops_ep_steward::Endpoint;
use cops_proxy::front::{read_secret_file, SecretFile};
use cops_state::{Json, StateDir, StateDocs};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SECRET_HEADER: &str = "x-cops-front-secret";
/// Bu yanıtı taşıyan isteği copsd vekili Python'a yollar (`copsd::engine_proxy::PASS_HEADER`).
pub const PASS_HEADER: &str = "x-cops-stewardd";
/// Panelin ve beynin BÜTÜN `/api/steward/*` yazımları burada sunuluyor mu. `false` iken `cops steward engine <sid> rust` reddedilir
/// ([`crate::engine::cli`]). Sahibin işletme uçları dilim 77'de geldi ([`crate::realports_ops`]); HÂLÂ yok: uzak host'lu projenin
/// `directive`/`restart`/`stop`/`handover`/`shutdown`u, `cards/refresh`.
pub const SERVES_WRITES: bool = false;
const MAX_HEAD: usize = 16 * 1024;

#[derive(Clone)]
pub struct Ctx {
    pub state_dir: PathBuf,
    pub db_path: PathBuf,
    pub secret: String,
    /// `PlusEndpoint` uçlarının kapıları (istek başına kurulur). `None` = o uçlar Python'a.
    pub plus: Option<PortsFactory>,
    /// POST uçlarının kapısı ([`crate::realports_post::RealPosts`]). `None` (gölge, `--apply` yok) = bütün yazımlar Python'a.
    pub post: Option<Arc<dyn PostFace>>,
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
    if ctx.secret.is_empty()
        || !secret_hdr.is_some_and(|h| ct_eq(h.as_bytes(), ctx.secret.as_bytes()))
    {
        return (401, json!({"ok": false, "error": "unauthorized"}));
    }
    if method != "GET" {
        // Sunmadığımız `/api/steward/*` yazımı 405 değil 404: [`handle`] ona "Python'a" işaretini ekler.
        if path.starts_with(STEWARD_PREFIX) || path.starts_with(QUESTION_PREFIX) {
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
        || !secret_hdr.is_some_and(|h| ct_eq(h.as_bytes(), ctx.secret.as_bytes()))
    {
        return None;
    }
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    if !cops_ep_state::local_host(q) {
        return None; // uzak host'a yönlenen istek (copsd kancaları da üstlenmez)
    }
    let file = Endpoint::ALL.into_iter().find(|e| e.path() == path);
    let plus = PlusEndpoint::ALL.into_iter().find(|e| e.path() == path);
    if file.is_none() && plus.is_none() && path != DIRECTIVE_STATUS {
        return None;
    }
    let answer = || {
        if path == DIRECTIVE_STATUS {
            return ctx.post.as_ref()?.delivery_status(q);
        }
        let docs = StateDocs::new(StateDir::at(&ctx.state_dir)).into_read_only();
        match (file, plus, &ctx.plus) {
            (Some(e), _, _) => e.answer(&docs, q),
            (None, Some(e), Some(make)) => {
                let ports = make();
                e.answer(&docs, ports.as_ref(), q)
            }
            _ => None,
        }
    };
    // copsd `spawn_blocking` düşen görevi Python'a bırakır; burada da bağlantı yeri sızdırılmadan aynı
    let body =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(answer)).unwrap_or_else(|_| {
            eprintln!("cops-stewardd: {path}: okuyucu düştü");
            None
        })?;
    let r = cops_ep_state::json_response(&body);
    Some((r.status, r.headers, r.body))
}

/// `/api/steward/*` POST'u. `None` = bizim değil, yetkisiz ya da hiçbir şey yazılmadan "Python'a" (404 + işaret). Kapı kimliğin
/// motor kilidini ve bayrağını denetler; burada yalnız taşıma: `body` = `None` tam okunamayan gövde (istek İŞLENMEZ).
pub fn write_endpoint(
    ctx: &Ctx,
    method: &str,
    target: &str,
    secret_hdr: Option<&str>,
    body: Option<&[u8]>,
) -> Option<Raw> {
    if method != "POST"
        || ctx.secret.is_empty()
        || !secret_hdr.is_some_and(|h| ct_eq(h.as_bytes(), ctx.secret.as_bytes()))
    {
        return None;
    }
    let face = ctx.post.as_ref()?;
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    if !path.starts_with(STEWARD_PREFIX) || !cops_ep_state::local_host(q) {
        return None;
    }
    // copsd kancalarıyla aynı: boş gövde `{}`, geçersiz JSON / nesne olmayan gövde Python'a
    let body = match body? {
        [] => Json::Object(Default::default()),
        raw => match Json::parse(std::str::from_utf8(raw).ok()?) {
            Ok(v @ Json::Object(_)) => v,
            _ => return None,
        },
    };
    // uzak `host` yazımı Python'un (copsd vekili de göndermez); bu iki uçta `host` projenin makinesidir, yönlendirme değil
    if !PROJECT_HOST_PATHS.contains(&path) {
        match body.get("host").and_then(Json::as_str).map(str::trim) {
            None | Some("" | "local") => {}
            Some(_) => return None,
        }
    }
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| face.post(path, q, &body)))
        .unwrap_or_else(|_| {
            eprintln!("cops-stewardd: POST {path}: işleyici düştü");
            EngineOut::Partial // yazıp yazmadığı bilinmiyor
        });
    match out {
        EngineOut::Pass => None,
        EngineOut::Reply(v) => {
            let r = cops_ep_state::json_response(&v);
            Some((r.status, r.headers, r.body))
        }
        EngineOut::Partial => {
            eprintln!("cops-stewardd: POST {path}: yarıda kaldı, Python'a yinelenmedi");
            let v = json!({"ok": false, "error": "steward engine could not finish the request; it was not retried, check the steward log"});
            Some((
                500,
                vec![
                    ("Content-Type".into(), "application/json".into()),
                    ("Cache-Control".into(), "no-store".into()),
                ],
                v.to_string().into_bytes(),
            ))
        }
    }
}

/// `POST /q/<id>` (`application/x-www-form-urlencoded`): sahibin telefondan cevabı. `None` = 404 + işaret. Panel token'ı buraya
/// gelmez; yetki sorunun `k=` anahtarıdır.
pub fn question_endpoint(
    ctx: &Ctx,
    method: &str,
    target: &str,
    secret_hdr: Option<&str>,
    body: Option<&[u8]>,
) -> Option<Raw> {
    if method != "POST"
        || ctx.secret.is_empty()
        || !secret_hdr.is_some_and(|h| ct_eq(h.as_bytes(), ctx.secret.as_bytes()))
    {
        return None;
    }
    let face = ctx.post.as_ref()?;
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let qid = path.strip_prefix(QUESTION_PREFIX)?.trim_matches('/');
    let form = body.filter(|b| b.len() <= MAX_FORM)?;
    let form = String::from_utf8_lossy(form);
    let get = |raw: &str, k: &str| cops_ep_steward::store::param(raw, k).unwrap_or_default();
    let (key, sid, answer) = (get(q, "k"), get(q, "s"), get(&form, "answer"));
    let page = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        face.question(qid, &key, &sid, &answer)
    }))
    .unwrap_or_else(|_| {
        eprintln!("cops-stewardd: POST /q/: işleyici düştü");
        Page::Partial
    });
    let (code, html) = match page {
        Page::Pass => return None,
        Page::Html(code, html) => (code, html),
        Page::Partial => (
            500,
            "<h1>Cevabın kaydedildiği doğrulanamadı / could not confirm the answer was saved</h1>\
             <p>Panelden bak / check the panel.</p>"
                .to_string(),
        ),
    };
    let headers = vec![
        ("Content-Type".into(), "text/html; charset=utf-8".into()),
        ("Cache-Control".into(), "no-store".into()),
    ];
    Some((code, headers, html.into_bytes()))
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "Error",
    }
}

/// Gövde sınırı (copsd vekilinin gönderdiği en büyük POST gövdesi; web.py `MAX_JSON_BODY_BYTES`). Aşan gövde işlenmez, boşaltılır.
const MAX_BODY: u64 = 2 << 20;
const STEWARD_PREFIX: &str = "/api/steward/";
const QUESTION_PREFIX: &str = "/q/";
const DIRECTIVE_STATUS: &str = "/api/steward/directive/status";
/// py `MAX_FORM_BYTES`.
const MAX_FORM: usize = 16 * 1024;
/// Gövdesindeki `host` alanı projenin makinesi olan uçlar (`copsd::engine_proxy` ile aynı liste).
const PROJECT_HOST_PATHS: [&str; 2] = ["/api/steward/project", "/api/steward/register"];

/// İstek başlıkları (ve ayrıca gövde) için TOPLAM süre. Okuma başına sınır yetmezdi: 5 sn'den sık birer bayt yollayan bağlantı
/// saatlerce yer tutardı (R1-12).
const READ_DEADLINE: Duration = Duration::from_secs(5);

/// Toplam süre sınırlı okuyucu.
struct Deadline {
    s: TcpStream,
    until: Instant,
}

impl Deadline {
    fn new(s: TcpStream, total: Duration) -> Deadline {
        Deadline {
            s,
            until: Instant::now() + total,
        }
    }
}

impl Read for Deadline {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.s.set_read_timeout(Some(left))?;
        self.s.read(buf)
    }
}

/// Tek bağlantı: istek satırı + başlıklar okunur (16 KiB, toplam 5 sn), sonra gövde (ayrı 5 sn; işlenmeyecekse de okunur:
/// okunmadan kapatmak istemcide bağlantı sıfırlaması olur). Uzunluğu belirsiz ya da eksik gelen gövdeli POST işlenmez. Yanıt `Connection: close`. Sunulmayan `/api/steward/*` 404'ü [`PASS_HEADER`] taşır.
pub fn handle(ctx: &Ctx, mut s: TcpStream) {
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(clone) = s.try_clone() else { return };
    let mut r = BufReader::new(Deadline::new(clone, READ_DEADLINE).take(MAX_HEAD as u64));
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
    // `None` = uzunluk bilinmiyor (çözülemeyen `Content-Length`, `Transfer-Encoding`)
    let mut length = Some(0u64);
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
                        length = length.and(v.trim().parse().ok());
                    } else if k.trim().eq_ignore_ascii_case("transfer-encoding") {
                        length = None;
                    }
                }
            }
        }
    }
    let mut raw = Vec::new();
    let mut whole = length == Some(0);
    if !whole {
        // uzunluğu bilinmeyen gövde yalnız kısa süre boşaltılır
        let (want, wait) = match length {
            Some(n) => (n.min(MAX_BODY), READ_DEADLINE),
            None => (MAX_BODY, Duration::from_secs(1)),
        };
        r.get_mut().set_limit(want);
        r.get_mut().get_mut().until = Instant::now() + wait;
        let read = r.by_ref().take(want).read_to_end(&mut raw);
        whole = read.is_ok() && length == Some(raw.len() as u64);
    }
    let (code, headers, body) = read_endpoint(ctx, &method, &target, secret.as_deref())
        .or_else(|| {
            write_endpoint(
                ctx,
                &method,
                &target,
                secret.as_deref(),
                whole.then_some(raw.as_slice()),
            )
        })
        .or_else(|| {
            question_endpoint(
                ctx,
                &method,
                &target,
                secret.as_deref(),
                whole.then_some(raw.as_slice()),
            )
        })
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
            if code == 404
                && (target.starts_with(STEWARD_PREFIX) || target.starts_with(QUESTION_PREFIX))
            {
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
/// diye gösterirdi (R1-10). Dosya kuralı ön kapı gizlisiyle aynı (`read_secret_file`: düzenli dosya, grup/diğer izni yok; S25).
pub fn read_secret(file: &std::path::Path) -> Result<String, String> {
    let why = match read_secret_file(file) {
        SecretFile::Value(s) if !s.is_empty() => return Ok(s),
        SecretFile::Value(_) => "boş gizli".to_string(),
        SecretFile::Missing => "dosya yok".to_string(),
        SecretFile::Unusable(why) => why,
    };
    Err(format!("--secret-file {}: {why}", file.display()))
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

/// Aynı anda işlenen bağlantı sınırı.
const MAX_CONNS: usize = 16;
/// Sınır doluyken aynı anda verilen kısa ret sınırı (fazlası yanıtsız düşer).
const MAX_REJECTS: usize = 16;
/// `accept` hatasından (ör. dosya tanıtıcısı bitti) sonra bekleme: döngü işlemciyi yakmasın (R1-13).
const ACCEPT_RETRY: Duration = Duration::from_millis(200);

/// Sınır dolu: istek İŞLENMEDEN 503 + "Python'a" işareti (yanıtsız düşen POST copsd'de 503 olurdu, R1-12). Gelen istek kısa süre
/// boşaltılır: okunmadan kapatmak yanıtı bağlantı sıfırlamasıyla yutar.
fn reject_busy(mut s: TcpStream) {
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    let body = r#"{"ok":false,"error":"busy"}"#;
    let head = format!(
        "HTTP/1.1 503 Error\r\nContent-Type: application/json\r\n{PASS_HEADER}: pass\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if s.write_all(head.as_bytes())
        .and_then(|()| s.write_all(body.as_bytes()))
        .is_err()
    {
        return;
    }
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut rest = Deadline::new(s, Duration::from_secs(1)).take(MAX_BODY);
    let _ = std::io::copy(&mut rest, &mut std::io::sink());
}

/// Bağlantı başına iş parçacığı (en çok [`MAX_CONNS`] eşzamanlı; fazlası [`reject_busy`]).
pub fn serve(l: TcpListener, ctx: Ctx) {
    serve_from(l.incoming(), ctx, ACCEPT_RETRY);
}

fn serve_from(
    conns: impl Iterator<Item = std::io::Result<TcpStream>>,
    ctx: Ctx,
    accept_retry: Duration,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (live, rejects) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let spawn = |slot: &Arc<AtomicUsize>, work: Box<dyn FnOnce() + Send>| {
        slot.fetch_add(1, Ordering::SeqCst);
        let s2 = slot.clone();
        let run = move || {
            work();
            s2.fetch_sub(1, Ordering::SeqCst);
        };
        if std::thread::Builder::new().spawn(run).is_err() {
            slot.fetch_sub(1, Ordering::SeqCst); // iş parçacığı açılamadı: bağlantı düşer, döngü yaşar
        }
    };
    let mut failing = false;
    for conn in conns {
        let conn = match conn {
            Ok(c) => {
                failing = false;
                c
            }
            Err(e) => {
                if !failing {
                    eprintln!("cops-stewardd: accept: {e}");
                }
                failing = true;
                std::thread::sleep(accept_retry);
                continue;
            }
        };
        // sayaçları yalnız bu döngü artırır: denetim ile artırım arasında yarış yok
        if live.load(Ordering::SeqCst) < MAX_CONNS {
            let ctx = ctx.clone();
            spawn(&live, Box::new(move || handle(&ctx, conn)));
        } else if rejects.load(Ordering::SeqCst) < MAX_REJECTS {
            spawn(&rejects, Box::new(move || reject_busy(conn)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R1-13: `accept` hatası beklemesiz yeniden denenmez.
    #[test]
    fn accept_errors_back_off() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            state_dir: tmp.path().to_path_buf(),
            db_path: tmp.path().join("x.db"),
            secret: "k".into(),
            plus: None,
            post: None,
        };
        let errs = (0..3).map(|_| Err(std::io::Error::from_raw_os_error(libc::EMFILE)));
        let t = std::time::Instant::now();
        serve_from(errs, ctx, Duration::from_millis(30));
        assert!(t.elapsed() >= Duration::from_millis(90));
    }
}

#[cfg(test)]
mod ct_tests {
    use super::*;

    /// D17: uzunluk farkı 256'nın katı olan `gizli + NUL…` gizliye EŞİT sayılmaz (yazan uç 401 der).
    #[test]
    fn length_difference_of_256_is_not_equal() {
        let longer = format!("gizli{}", "\0".repeat(256));
        assert!(!ct_eq(longer.as_bytes(), b"gizli"));
        assert!(!ct_eq(b"gizli", longer.as_bytes()));
        assert!(ct_eq(b"gizli", b"gizli"));
    }
}
