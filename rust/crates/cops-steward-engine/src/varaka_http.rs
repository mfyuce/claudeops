//! C8d dilim 10: gerçek varaka istemcisi ([`Varaka`]) — SALT OKUMA kısmı. `services()` = `<durum>/steward/services.json` (Python `load_services`),
//! `kinds()` = `GET <url>/api/jobs/kinds` (Bearer token DOSYASINDAN, her istekte; yönlendirme izlenmez, 5 sn, yanıt <= 4 MiB; `http://` ve `https://`:
//! TLS rustls+ring, sertifika zinciri VE ad doğrulaması HER ZAMAN açık, kökler sistem deposu; doğrulanamazsa `unreachable`). `submit()` (dilim 11) `with_submit` ile bağlanır (sahiplik kapısı = proje çözücü, servis kaydı, dosya yolu kapısı çağıranda;
//! yerel tekilleştirme + `jobs.json` kaydı kilit altında; JSON ya da akışlı `multipart/form-data`, 120 sn); bağlı değilse `{ok:false}` döner
//! (hızlı yol `job_auto_failed` yazıp beyne bırakır). Testler SAHTE yerel sunucu kullanır.
use crate::jobport::{JobSubmit, Varaka};
use crate::storewrite::StoreWriter;
use cops_state::Json;
use cops_steward_core::jobs2;
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(5);
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_SPEC_CHARS: usize = 200_000;
const DEFAULT_SERVICE: &str = "varaka";
const MAX_BODY: u64 = 4 * 1024 * 1024;

/// Proje adı -> yerel klasör (`_cwd_resolver`).
pub type CwdFn = Box<dyn Fn(&str) -> Option<String>>;

/// `submit` bağlaması: kimlik, yerel iş kaydı, proje çözücü (`Some(cwd)` = KAYITLI ve çakışmasız proje; `None` = bu
/// değnekçinin projesi değil), saat.
pub struct SubmitCtx {
    pub sid: String,
    pub store: StoreWriter,
    pub project_cwd: CwdFn,
    pub clock: Box<dyn Fn() -> f64>,
    pub host: String,
}

pub struct HttpVaraka {
    services_file: PathBuf,
    submit: Option<SubmitCtx>,
    /// `Some` = bu kökler (test); `None` = sistem kök deposu.
    roots: Option<rustls::RootCertStore>,
    tls: OnceLock<Option<Arc<rustls::ClientConfig>>>,
}

impl HttpVaraka {
    /// `state_dir` = `CLAUDEOPS_DIR` karşılığı.
    pub fn new(state_dir: &Path) -> HttpVaraka {
        HttpVaraka {
            services_file: state_dir.join("steward").join("services.json"),
            submit: None,
            roots: None,
            tls: OnceLock::new(),
        }
    }

    /// `https://` kök sertifikaları (varsayılan: sistem deposu). Doğrulama yine açık; yalnız güven kökü değişir.
    pub fn with_tls_roots(mut self, roots: rustls::RootCertStore) -> HttpVaraka {
        self.roots = Some(roots);
        self
    }

    /// `GET <url><path>` -> (durum, gövde) (py `request_json`): ağ/zaman aşımı/5xx/401/403/3xx `Err((tür, ileti))`; 2xx/4xx gövdesi JSON
    /// (değilse `{}`). Servis kaydı/URL/token yoksa `config`.
    pub fn get_json(
        &self,
        service: &str,
        path: &str,
    ) -> Result<(u16, Value), (&'static str, String)> {
        let rec = self
            .record(service)
            .ok_or(("config", "servis kaydında url yok".to_string()))?;
        let mut t = rec
            .get("url")
            .and_then(Value::as_str)
            .and_then(split_url)
            .ok_or(("config", "servis kaydında url yok".to_string()))?;
        t.cfg = self.tls_config();
        let tok = token(&rec).ok_or(("config", "token dosyası okunamadı".to_string()))?;
        let full = format!("{}{path}", t.prefix);
        request("GET", &t, &full, &tok, None, &[], TIMEOUT)
    }

    fn tls_config(&self) -> Option<Arc<rustls::ClientConfig>> {
        self.tls
            .get_or_init(|| {
                let roots = self.roots.clone().unwrap_or_else(|| {
                    let mut r = rustls::RootCertStore::empty();
                    r.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
                    r
                });
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                let b = rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .ok()?;
                Some(Arc::new(
                    b.with_root_certificates(roots).with_no_client_auth(),
                ))
            })
            .clone()
    }

    pub fn with_submit(mut self, ctx: SubmitCtx) -> HttpVaraka {
        self.submit = Some(ctx);
        self
    }

    fn record(&self, svc: &str) -> Option<Value> {
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(&self.services_file).ok()?).ok()?;
        v.get(svc).filter(|r| r.is_object()).cloned()
    }
}

fn token(rec: &Value) -> Option<String> {
    let f = rec
        .get("auth")?
        .get("token_file")?
        .as_str()
        .filter(|s| !s.is_empty())?;
    let f = match f.strip_prefix("~/") {
        Some(rest) => {
            PathBuf::from(cops_state::paths::home_env().filter(|h| !h.is_empty())?).join(rest)
        }
        None => PathBuf::from(f),
    };
    let t = std::fs::read_to_string(f).ok()?.trim().to_string();
    (!t.is_empty() && !t.contains('\n') && !t.contains('\r')).then_some(t)
}

/// Hedef: `host:port` (Host başlığı + bağlantı), TLS için sunucu adı, yol öneki.
struct Target {
    hostport: String,
    host: String,
    prefix: String,
    tls: bool,
    /// TLS yapılandırması (`tls` iken dolu olmalı; yoksa bağlantı kurulmaz).
    cfg: Option<Arc<rustls::ClientConfig>>,
}

/// `http://` (varsayılan 80) ya da `https://` (443). Kullanıcı bilgisi / köşeli (IPv6) ad kabul edilmez.
fn split_url(url: &str) -> Option<Target> {
    let (tls, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (false, url.strip_prefix("http://")?),
    };
    let (hostport, prefix) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, String::new()));
    if hostport.is_empty() || hostport.contains('@') || hostport.contains('[') {
        return None;
    }
    let (host, hp) = match hostport.split_once(':') {
        Some((h, port)) if !h.is_empty() && port.parse::<u16>().is_ok() => {
            (h.to_string(), hostport.to_string())
        }
        Some(_) => return None,
        None => (
            hostport.to_string(),
            format!("{hostport}:{}", if tls { 443 } else { 80 }),
        ),
    };
    Some(Target {
        hostport: hp,
        host,
        prefix: prefix.trim_end_matches('/').to_string(),
        tls,
        cfg: None,
    })
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(
            std::str::from_utf8(&b[..i])
                .unwrap_or("0")
                .split(';')
                .next()
                .unwrap_or("0")
                .trim(),
            16,
        )
        .unwrap_or(0);
        // boyut sunucudan gelir: taşan ya da eldekinden uzun parça son sayılır (panik yok)
        let Some(chunk) = (i + 2).checked_add(n).and_then(|end| b.get(i + 2..end)) else {
            break;
        };
        if n == 0 {
            break;
        }
        out.extend_from_slice(chunk);
        b = b.get(i + 2 + n + 2..).unwrap_or(&[]);
    }
    out
}

/// Parça: bellekte bayt ya da diskten akan dosya.
enum Seg {
    Bytes(Vec<u8>),
    File(PathBuf),
}

/// (hata türü, ileti): Python `ServiceError(kind, msg)`.
type SvcErr = (&'static str, String);

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

/// Tek istek -> (durum, gövde). Ağ/zaman aşımı = `unreachable`, 5xx = `unavailable`, 401/403 = `auth`, 3xx = `bad_response`;
/// 2xx/4xx gövdesi JSON (değilse `{}`).
fn request(
    method: &str,
    target: &Target,
    path: &str,
    token: &str,
    content_type: Option<&str>,
    body: &[Seg],
    timeout: Duration,
) -> Result<(u16, Value), SvcErr> {
    let unreachable = |what: &str| ("unreachable", format!("erişilemiyor ({what})"));
    let hostport = target.hostport.as_str();
    let addr = hostport
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .ok_or_else(|| unreachable("gaierror"))?;
    let tcp = TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|_| unreachable("OSError"))?;
    tcp.set_read_timeout(Some(timeout)).ok();
    tcp.set_write_timeout(Some(timeout)).ok();
    let mut s: Box<dyn ReadWrite> = if target.tls {
        let cfg = target.cfg.as_ref().ok_or_else(|| unreachable("SSLError"))?;
        let name = rustls::pki_types::ServerName::try_from(target.host.clone())
            .map_err(|_| unreachable("SSLError"))?;
        let conn = rustls::ClientConnection::new(cfg.clone(), name)
            .map_err(|_| unreachable("SSLError"))?;
        Box::new(rustls::StreamOwned::new(conn, tcp))
    } else {
        Box::new(tcp)
    };
    // Dosya BİR kez açılır; bildirilen ve gönderilen boy aynı tanıtıcıdan (dosya bu arada büyüse/değişse de sınır kaymaz)
    let mut len = 0u64;
    let mut files = std::collections::VecDeque::new();
    for seg in body {
        len += match seg {
            Seg::Bytes(b) => b.len() as u64,
            Seg::File(p) => {
                let f = std::fs::File::open(p).map_err(|_| unreachable("OSError"))?;
                let n = f.metadata().map_err(|_| unreachable("OSError"))?.len();
                files.push_back((f, n));
                n
            }
        };
    }
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {hostport}\r\nAuthorization: Bearer {token}\r\nAccept: application/json\r\nConnection: close\r\n");
    if let Some(ct) = content_type {
        head.push_str(&format!("Content-Type: {ct}\r\nContent-Length: {len}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())
        .map_err(|_| unreachable("OSError"))?;
    for seg in body {
        match seg {
            Seg::Bytes(b) => s.write_all(b).map_err(|_| unreachable("OSError"))?,
            Seg::File(_) => {
                let (mut f, n) = files.pop_front().ok_or_else(|| unreachable("OSError"))?;
                let sent = std::io::copy(&mut Read::take(&mut f, n), &mut s)
                    .map_err(|_| unreachable("OSError"))?;
                if sent != n {
                    // dosya bu arada kısaldı: eksik gövdeyle zaman aşımını bekleme
                    return Err(unreachable("OSError"));
                }
            }
        }
    }
    let mut raw = vec![];
    if let Err(e) = (&mut s).take(MAX_BODY + 65536).read_to_end(&mut raw) {
        // TLS: `Connection: close` ile kapanışta close_notify gelmeyebilir (UnexpectedEof); alınan veri geçerli sayılır.
        // Sertifika/el sıkışma hataları ilk okumada gelir (veri yok) ve burada `unreachable`a düşer.
        if !(e.kind() == std::io::ErrorKind::UnexpectedEof && !raw.is_empty()) {
            return Err(if target.tls && raw.is_empty() {
                unreachable("SSLError")
            } else {
                unreachable("timeout")
            });
        }
    }
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| unreachable("RemoteDisconnected"))?;
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let code: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| unreachable("BadStatusLine"))?;
    if matches!(code, 401 | 403) {
        return Err(("auth", format!("HTTP {code} (kimlik/yetki)")));
    }
    if code >= 500 {
        return Err(("unavailable", format!("HTTP {code}")));
    }
    if (300..400).contains(&code) {
        return Err((
            "bad_response",
            format!("HTTP {code} yönlendirme (izlenmez)"),
        ));
    }
    let body = &raw[split + 4..];
    let body = if head.contains("transfer-encoding: chunked") {
        dechunk(body)
    } else {
        body.to_vec()
    };
    Ok((code, jobs2::parse_json(&body).unwrap_or_else(|_| json!({}))))
}

/// `GET` -> (durum, gövde); her hata `None`.
fn get(target: &Target, path: &str, token: &str) -> Option<(u16, Value)> {
    request("GET", target, path, token, None, &[], TIMEOUT).ok()
}

fn sha256_file(p: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn guess_type(p: &str) -> &'static str {
    match Path::new(p)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("json") => "application/json",
        Some("txt") | Some("md") | Some("sql") => "text/plain",
        Some("csv") => "text/csv",
        Some("html") => "text/html",
        Some("pdf") => "application/pdf",
        Some("zip") => "application/zip",
        Some("xml") => "application/xml",
        _ => "application/octet-stream",
    }
}

/// py `job_view`: beyin/CLI'ya gösterilen kayıt (iç alanlar atlanır).
fn job_view(j: &Map<String, Value>) -> Value {
    const KEYS: [&str; 16] = [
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
    let mut out = Map::new();
    for k in KEYS {
        if let Some(v) = j.get(k) {
            let empty =
                v.is_null() || v.as_str() == Some("") || v.as_array().is_some_and(|a| a.is_empty());
            if !empty {
                out.insert(k.into(), v.clone());
            }
        }
    }
    out.insert(
        "open".into(),
        Value::Bool(cops_steward_core::jobs::is_open(j)),
    );
    if j.get("state").and_then(Value::as_str) == Some("awaiting_approval") {
        out.insert("note".into(), json!("waiting for a HUMAN admin to approve in varaka; do not try to approve it, tell the owner"));
    }
    Value::Object(out)
}

fn jfields(f: Vec<(&str, Value)>) -> Vec<(&str, Json)> {
    f.into_iter()
        .map(|(k, v)| (k, Json::parse(&v.to_string()).unwrap_or(Json::Null)))
        .collect()
}

/// `sj.submit_job` girdisi: çağıran sahiplik/yol kapılarını GEÇMİŞTİR; `files` doğrulanmış mutlak yollar.
pub struct Outgoing<'a> {
    pub sid: &'a str,
    pub project: &'a str,
    pub kind: &'a str,
    pub params: &'a Value,
    pub spec_text: &'a str,
    pub files: &'a [String],
    pub service: &'a str,
    pub priority: Option<i64>,
    pub approval_ref: &'a str,
    pub host: &'a str,
}

impl HttpVaraka {
    /// py `steward_jobs.submit_job`: yerel tekilleştirme, `POST /api/jobs`, `jobs.json` kaydı, günlük.
    pub fn send_job(&self, store: &StoreWriter, now: f64, o: &Outgoing<'_>) -> Value {
        let err = |e: &str| json!({"ok": false, "error": e});
        let (service, files) = (o.service, o.files);
        let Some(rec) = self.record(service) else {
            return err(&format!(
                "service {} is not registered (human: py/cops steward service add)",
                cops_state::pycompat::repr_str(service)
            ));
        };
        let shas: Vec<String> = files.iter().filter_map(|f| sha256_file(f)).collect();
        if shas.len() != files.len() {
            return err("unreadable file");
        }
        let key =
            jobs2::make_idempotency_key(o.sid, o.project, o.kind, o.params, o.spec_text, &shas);
        let (dup, tried) = match store.job_dedup(service, &key) {
            Ok(x) => x,
            Err(e) => return err(&e),
        };
        if let Some(j) = dup {
            // kapanmış ve iletilmiş/iletilemeyen eski kayıt: oturuma yeni sonuç gitmeyecek (P5-01)
            let will_deliver = cops_steward_core::jobs::is_open(&j)
                || cops_steward_core::jobs::pending_stage(&j).is_ok_and(|s| !s.is_empty());
            return json!({"ok": true, "id": j.get("id").cloned().unwrap_or(Value::Null), "state": j.get("state").cloned().unwrap_or(Value::Null), "deduplicated": true, "will_deliver": will_deliver, "job": job_view(&j)});
        }
        let key = if tried > 0 {
            format!("{key}:r{tried}")
        } else {
            key
        };
        let mut meta = Map::new();
        meta.insert("kind".into(), json!(o.kind));
        meta.insert("requester".into(), json!(o.project));
        meta.insert("params".into(), o.params.clone());
        meta.insert("idempotency_key".into(), json!(key));
        meta.insert(
            "meta".into(),
            json!({"steward": o.sid, "host": o.host, "project": o.project}),
        );
        if !o.spec_text.is_empty() {
            meta.insert("spec_text".into(), json!(o.spec_text));
        }
        if let Some(p) = o.priority {
            meta.insert("priority".into(), json!(p));
        }
        if !o.approval_ref.is_empty() {
            let r: String = o.approval_ref.chars().take(400).collect();
            meta.insert("approval_ref".into(), json!(r));
        }
        let meta_bytes = serde_json::to_vec(&Value::Object(meta.clone())).unwrap_or_default();
        let fail = |kind: &str, msg: &str| {
            store.log(
                "job_submit_failed",
                jfields(vec![
                    ("service", json!(service)),
                    ("project", json!(o.project)),
                    ("kind", json!(o.kind)),
                    ("error", json!(kind)),
                ]),
                now,
            );
            json!({"ok": false, "error": format!("{service}: {msg}"), "kind": kind})
        };
        let Some(mut target) = rec.get("url").and_then(Value::as_str).and_then(split_url) else {
            return fail("config", "servis kaydında url yok");
        };
        target.cfg = self.tls_config();
        let Some(tok) = token(&rec) else {
            return fail("config", "token dosyası okunamadı");
        };
        let path = format!("{}/api/jobs", target.prefix);
        let (ctype, body): (String, Vec<Seg>) = if files.is_empty() {
            ("application/json".into(), vec![Seg::Bytes(meta_bytes)])
        } else {
            let boundary = format!("cops{}", key_hex(&key, now));
            let mut segs = vec![Seg::Bytes(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"meta\"\r\nContent-Type: application/json\r\n\r\n").into_bytes(),
            )];
            segs.push(Seg::Bytes(meta_bytes));
            segs.push(Seg::Bytes(b"\r\n".to_vec()));
            for f in files {
                let name = jobs2::safe_filename(f);
                segs.push(Seg::Bytes(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {}\r\n\r\n", guess_type(f)).into_bytes()));
                segs.push(Seg::File(PathBuf::from(f)));
                segs.push(Seg::Bytes(b"\r\n".to_vec()));
            }
            segs.push(Seg::Bytes(format!("--{boundary}--\r\n").into_bytes()));
            (format!("multipart/form-data; boundary={boundary}"), segs)
        };
        let (status, resp) = match request(
            "POST",
            &target,
            &path,
            &tok,
            Some(&ctype),
            &body,
            SUBMIT_TIMEOUT,
        ) {
            Ok(x) => x,
            Err((k, m)) => return fail(k, &m),
        };
        let id = resp
            .get("id")
            .filter(|v| !v.is_null() && v.as_str() != Some(""));
        let Some(id) = (matches!(status, 200 | 201) && resp.is_object())
            .then_some(id)
            .flatten()
        else {
            let code = resp
                .get("error")
                .map(crate::storewrite::py_str)
                .unwrap_or_default();
            let detail = resp
                .get("detail")
                .map(crate::storewrite::py_str)
                .unwrap_or_default();
            store.log(
                "job_submit_rejected",
                jfields(vec![
                    ("service", json!(service)),
                    ("project", json!(o.project)),
                    ("kind", json!(o.kind)),
                    ("status", json!(status)),
                    ("code", json!(code.chars().take(200).collect::<String>())),
                ]),
                now,
            );
            let d: String = detail.chars().take(200).collect();
            return json!({"ok": false, "error": format!("{service}: HTTP {status} {code} {d}").trim().to_string(), "status": status});
        };
        let state = resp
            .get("state")
            .map(crate::storewrite::py_str)
            .filter(|s| !s.is_empty() && s != "None")
            .unwrap_or_else(|| "queued".into());
        let mut r = Map::new();
        r.insert("id".into(), id.clone());
        r.insert("service".into(), json!(service));
        r.insert("project".into(), json!(o.project));
        r.insert("requester".into(), json!(o.project));
        r.insert("kind".into(), json!(o.kind));
        r.insert("state".into(), json!(state));
        r.insert("created_at".into(), json!(now));
        r.insert("last_polled".into(), json!(0.0));
        r.insert("delivered".into(), json!(false));
        r.insert("idempotency_key".into(), json!(key));
        r.insert("result_summary".into(), json!(""));
        r.insert("notified".into(), json!([]));
        r.insert("attempts".into(), json!(0));
        let saved = match store.job_save_record(r) {
            Ok(x) => x,
            // iş varaka'da AÇILDI, yalnız yerel kayıt düştü (Python burada istisna verirdi)
            Err(e) => return err(&e),
        };
        let dedup = resp
            .get("deduplicated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        store.log(
            "job_submit",
            jfields(vec![
                ("service", json!(service)),
                ("id", id.clone()),
                ("project", json!(o.project)),
                ("kind", json!(o.kind)),
                ("state", saved.get("state").cloned().unwrap_or(Value::Null)),
                ("deduplicated", json!(dedup)),
                ("files", json!(files.len())),
            ]),
            now,
        );
        json!({"ok": true, "id": id, "state": saved.get("state").cloned().unwrap_or(Value::Null), "deduplicated": dedup, "job": job_view(&saved)})
    }
}

impl Varaka for HttpVaraka {
    fn services(&mut self) -> Vec<String> {
        let Ok(t) = std::fs::read_to_string(&self.services_file) else {
            return vec![];
        };
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&t) else {
            return vec![];
        };
        m.into_iter()
            .filter(|(n, r)| r.is_object() && !n.is_empty() && n.len() <= 32)
            .map(|(n, _)| n)
            .collect()
    }

    fn kinds(&mut self, svc: &str) -> Option<Vec<String>> {
        let rec = self.record(svc)?;
        let mut t = split_url(rec.get("url")?.as_str()?)?;
        t.cfg = self.tls_config();
        let (code, body) = get(&t, &format!("{}/api/jobs/kinds", t.prefix), &token(&rec)?)?;
        if code != 200 {
            return None;
        }
        let rows = cops_steward_core::jobs2::parse_kinds(&body);
        let mut names: Vec<String> = rows
            .iter()
            .filter_map(|r| r.get("name").and_then(Value::as_str).map(str::to_string))
            .filter(|n| !n.is_empty())
            .collect();
        names.sort();
        names.dedup();
        Some(names)
    }

    fn submit(&mut self, req: &JobSubmit) -> Value {
        let services = self.services();
        let Some(ctx) = self.submit.as_ref() else {
            return json!({"ok": false, "error": "unbound: submit (Rust varaka client)"});
        };
        let err = |e: &str| json!({"ok": false, "error": e});
        let now = (ctx.clock)();
        // py http_job_submit kapıları
        if !cops_steward_core::identity::valid_name(&req.project) {
            return err("invalid project");
        }
        if !valid_kind(&req.kind) {
            return err("invalid kind");
        }
        let Some(cwd) = (ctx.project_cwd)(&req.project) else {
            ctx.store.log(
                "target_denied",
                jfields(vec![
                    ("actor", json!(req.actor)),
                    ("kind", json!("job_submit")),
                    ("name", json!(req.project)),
                ]),
                now,
            );
            return err("not a project of this steward");
        };
        if !req.params.is_object() {
            return err("params must be an object, spec_text a string, files a list");
        }
        if req.spec_text.chars().count() > MAX_SPEC_CHARS {
            return err(&format!("spec_text too long (max {MAX_SPEC_CHARS})"));
        }
        let service = if services.iter().any(|n| n == DEFAULT_SERVICE) {
            DEFAULT_SERVICE.to_string()
        } else if services.len() == 1 {
            services[0].clone()
        } else {
            String::new()
        };
        if service.is_empty() || self.record(&service).is_none() {
            return err(
                "no such registered service (a human registers one: py/cops steward service add)",
            );
        }
        let files = if req.files.is_empty() {
            vec![]
        } else {
            match crate::jobport::resolve_local_files(&cwd, &req.files) {
                Ok(v) => v,
                Err(e) => return err(&e),
            }
        };
        let mut out = self.send_job(
            &ctx.store,
            now,
            &Outgoing {
                sid: &ctx.sid,
                project: &req.project,
                kind: &req.kind,
                params: &req.params,
                spec_text: &req.spec_text,
                files: &files,
                service: &service,
                priority: None,
                approval_ref: "",
                host: &ctx.host,
            },
        );
        if out["state"] == json!("awaiting_approval") {
            out["awaiting_approval"] = json!(true);
            out["message"] = json!("job is awaiting approval by a HUMAN admin in varaka: do not approve/reject it yourself; the owner has been notified and the project session will be told");
        }
        out
    }
}

/// py `_KIND_RE` = `[a-z][a-z0-9_]{0,47}` (tam eşleşme).
fn valid_kind(k: &str) -> bool {
    let b = k.as_bytes();
    (1..=48).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// Çok parçalı sınır soneki: anahtar + saatten 32 hex (Python `secrets.token_hex(16)` yerine; yalnız çakışmasızlık gerekir).
fn key_hex(key: &str, now: f64) -> String {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(format!("{key}{now}").as_bytes());
    d.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod dechunk_tests {
    use super::dechunk;

    #[test]
    fn oversized_chunk_length_does_not_panic() {
        assert_eq!(dechunk(b"3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n"), b"abcde");
        assert_eq!(dechunk(b"3\r\nabc\r\nffffffffffffffff\r\nzz\r\n"), b"abc");
        assert_eq!(dechunk(b"9\r\nabc"), b"");
        assert_eq!(dechunk(b"3\r\nabc"), b"abc");
    }
}
