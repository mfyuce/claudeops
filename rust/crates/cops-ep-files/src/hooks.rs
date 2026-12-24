//! C6b rota kancaları: `POST /api/files/ticket` (panel kimlikli, `may_pass_body`) ve `GET /readfile/*` (bilet kimlikli,
//! `own_auth` + `may_pass`). Yalnız tek kullanıcı kipi. Rust yalnız BAŞARI yolunu cevaplar; geçersiz/süresi dolmuş/sahte bilet,
//! uzak host, belirsiz/çalışmayan oturum, hata kodları, büyük dosya, imzalı iletim = Python'a bırakılır (Python 404/403/409'u
//! üretir; Rust bu yollarda dosya DÖNDÜRMEZ ve hiçbir şey yazmaz).
use crate::headers::ticket_file_headers;
use crate::resolve::{open_resolved, resolve_download};
use crate::ticket::{issue, resolve_url_path, verify, TTL_SECONDS};
use cops_auth::authz::{BoxFut, RequestView};
use cops_auth::Token;
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub const TICKET_PATH: &str = "/api/files/ticket";
pub const READFILE_PREFIX: &str = "/readfile/";
pub const READFILE_PATTERN: &str = "/readfile/*";
/// Python gövde sınırı 8192 (aşan 400); Rust bundan büyüğü Python'a bırakır.
const BODY_PASS_ABOVE: usize = 8192;
const BODY_READ_LIMIT: usize = 64 * 1024;
/// Rust'ın sunacağı en büyük dosya (bilet yolu tamponlar, `download` parça parça akıtır); fazlası Python'a (200 MiB'a dek).
pub const SERVE_MAX: u64 = 16 * 1024 * 1024;

/// Ad -> tam bir canlı oturumun `(cwd, cli)`'si (aynı adlı 2+ ya da hiç yoksa `None` = Python karar verir).
pub type Lookup = Arc<dyn Fn(&str) -> Option<(String, String)> + Send + Sync>;

pub struct FilesCfg {
    pub token: Token,
    /// `~/.claude/projects` (claude oturumlarının ek dosya kökü).
    pub projects_dir: PathBuf,
    /// `CLAUDEOPS_DIR`: altındaki sır dosyaları hiçbir uçtan çözülmez (`resolve::within_roots`).
    pub state_dir: PathBuf,
    pub lookup: Lookup,
}

pub(crate) struct Found {
    pub(crate) cwd: String,
    pub(crate) cli: String,
}

impl FilesCfg {
    /// Üretim: `/proc` taraması (`find_sessions`).
    pub fn system(
        token: Token,
        scan: cops_procscan::Config,
        projects_dir: PathBuf,
        state_dir: PathBuf,
    ) -> FilesCfg {
        let lookup: Lookup = Arc::new(move |name: &str| {
            let scan = cops_procscan::find_sessions(&scan, cops_procscan::CpuMode::Skip);
            if scan.diag.proc_root_error.is_some() {
                return None;
            }
            let mut it = scan.sessions.iter().filter(|s| s.name == name);
            let s = it.next()?;
            if it.next().is_some() {
                return None;
            }
            Some((s.cwd.clone(), s.cli.clone()))
        });
        FilesCfg {
            token,
            projects_dir,
            state_dir,
            lookup,
        }
    }

    pub(crate) fn find(&self, name: &str) -> Option<Found> {
        (self.lookup)(name).map(|(cwd, cli)| Found { cwd, cli })
    }

    /// `files.roots_for_session`.
    pub(crate) fn roots(&self, f: &Found) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let cwd = normpath(&f.cwd);
        if Path::new(&cwd).is_dir() {
            out.push(("project".to_string(), cwd));
        }
        if f.cli == "claude" {
            let d = self
                .projects_dir
                .join(cops_procscan::transcript::encode_cwd(&f.cwd));
            if d.is_dir() {
                out.push((
                    "claude-transcripts".to_string(),
                    d.to_string_lossy().into_owned(),
                ));
            }
        }
        out
    }

    /// Ortak adım: yerel, çalışan, kök içi, ≤ [`SERVE_MAX`] dosya.
    fn locate(&self, name: &str, path: &str) -> Option<PathBuf> {
        let f = self.find(name)?;
        let real = resolve_download(path, &self.roots(&f), &self.state_dir).ok()?;
        (std::fs::metadata(&real).ok()?.len() <= SERVE_MAX).then_some(real)
    }
}

/// `os.path.normpath(os.path.abspath(p))` (sözcüksel).
pub(crate) fn normpath(p: &str) -> String {
    let mut out = PathBuf::from("/");
    for c in Path::new(p).components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out.to_string_lossy().into_owned()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn signed_forward(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

fn is_local(host: &str) -> bool {
    let h = host.trim();
    h.is_empty() || h == "local"
}

/// Python `urllib.parse.quote(s, safe="")`.
pub fn quote(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn base(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn not_found() -> RouteResponse {
    let mut m = cops_state::Map::new();
    m.insert(
        "error".to_string(),
        cops_state::Json::Str("not found".into()),
    );
    let mut r = cops_ep_state::json_response(&cops_state::Json::Object(m));
    r.status = 404;
    r
}

/// `GET /readfile/<bilet>[/<ad>]`.
pub struct ReadfileHook(pub Arc<FilesCfg>);

impl ReadfileHook {
    fn serve(cfg: &FilesCfg, view: &RequestView) -> Option<RouteResponse> {
        if signed_forward(view) {
            return None;
        }
        let rest = view.path.strip_prefix(READFILE_PREFIX)?;
        let (tk_s, url_rest) = match rest.split_once('/') {
            Some((a, b)) => (a, Some(b)),
            None => (rest, None),
        };
        let Some(tk) = verify(&cfg.token, tk_s, now()) else {
            // Python: `_json({"error": "not found"}, 404)` (geçersiz/süresi dolmuş/sahte: ayrıntı verilmez); aynı yanıt Rust'ta.
            return Some(not_found());
        };
        if !is_local(&tk.host) {
            return None;
        }
        let target = resolve_url_path(
            &tk.path,
            &url_rest
                .map(str::to_string)
                .unwrap_or_else(|| base(&tk.path)),
        )?;
        let real = cfg.locate(tk.name.trim(), target.trim())?;
        let mut body = Vec::new();
        open_resolved(&real)
            .ok()?
            .take(SERVE_MAX + 1)
            .read_to_end(&mut body)
            .ok()?;
        if body.len() as u64 > SERVE_MAX {
            return None;
        }
        let headers = ticket_file_headers(&base(&real.to_string_lossy()), target != tk.path)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        Some(RouteResponse {
            status: 200,
            headers,
            body,
        })
    }
}

impl RouteHook for ReadfileHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path.starts_with(READFILE_PREFIX)).then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass: çağrılmaz
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let cfg = self.0.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || ReadfileHook::serve(&cfg, &view))
                .await
                .ok()
                .flatten()
        })
    }
}

/// `POST /api/files/ticket`.
pub struct TicketHook(pub Arc<FilesCfg>);

impl TicketHook {
    fn serve(
        cfg: &FilesCfg,
        view: &RequestView,
        body: &[u8],
        https: bool,
    ) -> Option<RouteResponse> {
        if signed_forward(view) || body.len() > BODY_PASS_ABOVE {
            return None;
        }
        let text = std::str::from_utf8(body).ok()?;
        // Python: bozuk JSON / nesne olmayan gövde `{}` sayılır (-> `name_required`).
        let empty = serde_json::Map::new();
        let parsed: Option<serde_json::Value> =
            serde_json::from_str(if text.is_empty() { "{}" } else { text }).ok();
        let m = parsed
            .as_ref()
            .and_then(|v| v.as_object())
            .unwrap_or(&empty);
        let get = |k: &str| match m.get(k) {
            None | Some(serde_json::Value::Null) => Some(String::new()),
            Some(serde_json::Value::String(s)) => Some(s.trim().to_string()),
            _ => None, // Python `str()` yorumu: Python'a
        };
        let en = m.get("lang").and_then(|v| v.as_str()) == Some("en");
        let name = get("name")?;
        if name.is_empty() {
            let e = cops_ep_term::err::err(en, cops_ep_term::err::Key::NameRequired, "", "");
            let mut r = cops_ep_state::json_response(&e);
            r.status = 400;
            return Some(r);
        }
        let (path, host) = (get("path")?, get("host")?);
        if path.is_empty() || !is_local(&host) {
            return None;
        }
        let real = cfg.locate(&name, &path)?;
        let tk = issue(&cfg.token, &name, &path, "local", now())?;
        let cookie = cfg.token.cookie_value()?;
        let out = format!(
            "{{\"ok\": true, \"url\": \"{READFILE_PREFIX}{tk}/{}\", \"ttl\": {TTL_SECONDS}}}",
            quote(&base(&path))
        );
        let _ = real;
        Some(RouteResponse {
            status: 200,
            headers: vec![
                (
                    "Content-Type".into(),
                    "application/json; charset=utf-8".into(),
                ),
                ("Cache-Control".into(), "no-store".into()),
                (
                    "Set-Cookie".into(),
                    format!(
                        "{}={cookie}; Path=/; HttpOnly; SameSite=Strict{}",
                        cops_auth::COOKIE_NAME,
                        if https { "; Secure" } else { "" }
                    ),
                ),
            ],
            body: out.into_bytes(),
        })
    }
}

impl RouteHook for TicketHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == TICKET_PATH).then_some(BODY_READ_LIMIT)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass_body: çağrılmaz
    }
    fn may_pass_body(&self) -> bool {
        true
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let cfg = self.0.clone();
        Box::pin(async move {
            let b = req.body.ok()?;
            tokio::task::spawn_blocking(move || TicketHook::serve(&cfg, &req.view, &b, req.https))
                .await
                .ok()
                .flatten()
        })
    }
}
