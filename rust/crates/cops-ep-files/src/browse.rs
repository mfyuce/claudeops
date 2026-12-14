//! C6b+ dosya gezgini OKUMA uçları: `GET /api/files/list` (`files.list_dir`) ve `GET /api/files/read` (`files.read_text`).
//! Aynı ilke `hooks.rs` ile: Rust yalnız BAŞARI yolunu cevaplar; her şüphede (`name`/`path` eksik, uzak `host`, imzalı iletim,
//! canlı-tekil olmayan oturum = durmuş roster kaydı ya da belirsiz ad, kök yok, kök dışı, bulunamadı, büyük dosya, UTF-8
//! olmayan dosya adı, okuma hatası) `None` = Python cevaplar (hata kodları/HTTP durumları orada). Yan etki yok.
//!
//! İnce noktalar (Python paritesi): `read` metin kipinde açar, yani `\r\n` ve `\r` -> `\n` (universal newlines) ve geçersiz
//! UTF-8 `errors="replace"` (U+FFFD); `mtime` Python `st_mtime` ile aynı `sec + nsec*1e-9` kayan nokta; sıralama
//! `(not is_dir, name.lower())` kararlı.
use crate::hooks::{signed_forward, FilesCfg};
use crate::resolve::within_roots;
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::{pycompat::strip, Json, Map};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;

pub const LIST_PATH: &str = "/api/files/list";
pub const READ_PATH: &str = "/api/files/read";
/// Durum dizininde bu dosya varsa (açılışta) iki uç Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_files_browse_local";
/// `files.MAX_VIEW_BYTES`.
pub const MAX_VIEW_BYTES: u64 = 5 * 1024 * 1024;

fn is_local(raw_query: &str) -> bool {
    cops_ep_state::local_host(raw_query)
}

fn q(raw: &str, k: &str) -> String {
    strip(&cops_auth::query_param(raw, k).unwrap_or_default()).to_string()
}

fn json_ok(v: Json) -> RouteResponse {
    cops_ep_state::json_response(&v)
}

/// `files_mod.list_dir` başarı yolu; `None` = Python'a bırak.
pub fn list_dir(cfg: &FilesCfg, name: &str, path: Option<&str>) -> Option<Json> {
    let f = cfg.find(name)?;
    let roots = cfg.roots(&f);
    let first = roots.first()?;
    let target = path.unwrap_or(&first.1);
    let real = within_roots(target, &roots)?;
    if !std::fs::metadata(&real).ok()?.is_dir() {
        return None;
    }
    let mut entries: Vec<(bool, String, Json)> = Vec::new();
    for ent in std::fs::read_dir(&real).ok()? {
        let ent = ent.ok()?;
        let nm = ent.file_name().into_string().ok()?;
        // kırık symlink/izin sorunu: Python sessizce atlar
        let Ok(md) = std::fs::metadata(ent.path()) else {
            continue;
        };
        let symlink = ent.file_type().ok()?.is_symlink();
        let mtime = md.mtime() as f64 + (md.mtime_nsec() as f64) * 1e-9;
        let mut m = Map::new();
        m.insert("name".into(), Json::Str(nm.clone()));
        m.insert("is_dir".into(), Json::Bool(md.is_dir()));
        m.insert("symlink".into(), Json::Bool(symlink));
        m.insert("size".into(), Json::Int(md.len() as i64));
        m.insert("mtime".into(), Json::Float(mtime));
        entries.push((md.is_dir(), nm.to_lowercase(), Json::Object(m)));
    }
    entries.sort_by(|a, b| (!a.0, &a.1).cmp(&(!b.0, &b.1)));
    let mut out = Map::new();
    out.insert("ok".into(), Json::Bool(true));
    out.insert(
        "roots".into(),
        Json::Array(
            roots
                .iter()
                .map(|(k, p)| {
                    let mut r = Map::new();
                    r.insert("key".into(), Json::Str(k.clone()));
                    r.insert("path".into(), Json::Str(p.clone()));
                    Json::Object(r)
                })
                .collect(),
        ),
    );
    out.insert("path".into(), Json::Str(real.to_str()?.to_string()));
    out.insert(
        "entries".into(),
        Json::Array(entries.into_iter().map(|e| e.2).collect()),
    );
    Some(Json::Object(out))
}

/// Python metin kipi okuma: UTF-8 `errors="replace"` + universal newlines.
pub fn decode_text(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    if !s.contains('\r') {
        return s.into_owned();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// `files_mod.read_text` başarı yolu; `None` = Python'a bırak.
pub fn read_text(cfg: &FilesCfg, name: &str, path: &str) -> Option<Json> {
    let f = cfg.find(name)?;
    let roots = cfg.roots(&f);
    let real = within_roots(path, &roots)?;
    let md = std::fs::metadata(&real).ok()?;
    if !md.is_file() || md.len() > MAX_VIEW_BYTES {
        return None;
    }
    let text = decode_text(&std::fs::read(&real).ok()?);
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(true));
    m.insert("text".into(), Json::Str(text));
    Some(Json::Object(m))
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    List,
    Read,
}

pub struct BrowseHook {
    cfg: Arc<FilesCfg>,
    which: Which,
}

impl BrowseHook {
    pub fn list(cfg: Arc<FilesCfg>) -> BrowseHook {
        BrowseHook {
            cfg,
            which: Which::List,
        }
    }
    pub fn read(cfg: Arc<FilesCfg>) -> BrowseHook {
        BrowseHook {
            cfg,
            which: Which::Read,
        }
    }

    fn serve(cfg: &FilesCfg, which: Which, view: &RequestView) -> Option<RouteResponse> {
        if signed_forward(view) || !is_local(&view.raw_query) {
            return None;
        }
        let name = q(&view.raw_query, "name");
        let path = q(&view.raw_query, "path");
        if name.is_empty() {
            return None;
        }
        let v = match which {
            Which::List => list_dir(cfg, &name, (!path.is_empty()).then_some(path.as_str()))?,
            Which::Read => {
                if path.is_empty() {
                    return None;
                }
                read_text(cfg, &name, &path)?
            }
        };
        Some(json_ok(v))
    }
}

impl RouteHook for BrowseHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        let want = match self.which {
            Which::List => LIST_PATH,
            Which::Read => READ_PATH,
        };
        (view.method == "GET" && view.path == want).then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass: çağrılmaz
    }
    fn may_pass(&self) -> bool {
        true
    }
    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let cfg = self.cfg.clone();
        let which = self.which;
        Box::pin(async move {
            tokio::task::spawn_blocking(move || BrowseHook::serve(&cfg, which, &view))
                .await
                .ok()
                .flatten()
        })
    }
}
