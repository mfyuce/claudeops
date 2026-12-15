//! W92 `POST /api/snapshot/save` (`web._snapshot_save`): çalışan oturumların (ve açık `cops watch` aynalarının) anlık görüntüsünü
//! `snapshots.json` geçmişine "manual" kayıt olarak ekler. Python ile bire bir:
//!
//! 1. `_live_snapshot_entries`: `find_sessions(measure_cpu=False)` her satırı `{name, cwd, model, permission_mode, effort, cli}`;
//!    claude'da `sid` varsa model/effort `<sid>.jsonl` TAM eşleşirse transkriptin CANLI değeri (`last_assistant_model/_effort`,
//!    `since` yok), bulunamazsa argv değeri ([`transcript_model_effort`]).
//! 2. `_live_mirror_entries`: `running_mirrors()` anahtarları `host:ad`; yalnız UZAK host (`local` hariç), `(host, ad)` sıralı.
//! 3. `snapshot.save_snapshot(kind="manual")`: `<durum>/snapshots.json.lock` kilidi, `_backup_if_corrupt` (ham dosya liste değilse
//!    `.corrupt-<sha8>` kopyası), `_load_all` ([`SaveEnv::load_all`]), girdi eklenir, son [`MAX_SNAPSHOTS`] kalır,
//!    `statedocs.write_json("snapshots", ...)` (`files|dual|db` kipleri `StateDocs::write` içinde).
//! 4. Yanıt: `{ok, saved_at, count, mirrors}`.
//!
//! Python'a BIRAKILANLAR ([`Saved::Defer`]; kalıcı yan etkiden ÖNCE ya da yazım düşünce, Python aynı işi yeniden yapar): tarama
//! düştü (`proc_root_error`: Python `find_sessions` istisna atar), taramada YENİ öğrenilen agy eşlemesi var (Python `agy_sids`e
//! yazar; bu işlem Rust'ta yok), kilit alınamadı (Python `LockError` = HTTP 503 gövdesini kendisi üretir), yazım hatası (kalıcı DB
//! hatası dahil: Python dosyaya düşer). Kapsam DIŞI: `_save_closing_snapshot` (SIGTERM işleyicisi, Python süreç yaşam döngüsü; `kind="closing"`
//! karşılaştırması Rust'ta YOK).
use crate::obj;
use cops_procscan::Session;
use cops_providers::Live;
use cops_state::fsutil::{write_corrupt_copy, FileLock};
use cops_state::{pycompat, Json, StateDocs};
use std::path::PathBuf;

/// `snapshot.MAX_SNAPSHOTS`.
pub const MAX_SNAPSHOTS: usize = 50;
/// `snapshot.save_snapshot` belge adı (`statedocs.write_json("snapshots", ...)`).
pub const DOC_NAME: &str = "snapshots";

/// Yan etkilerin kapısı. Gerçek uygulama copsd'de, testte sahte.
pub trait SaveEnv {
    fn docs(&self) -> &StateDocs;
    /// `time.time()`.
    fn now(&self) -> f64;
    /// `find_sessions(measure_cpu=False)`. `None` = tarama düştü ya da Python'un yapacağı yan etki (agy öğrenmesi) var: Python'a bırak.
    fn scan(&self) -> Option<Vec<Session>>;
    /// Claude oturumunun canlı (model, effort) değeri: `<sid>.jsonl` TAM eşleşirse transkriptten, yoksa `(None, None)`.
    fn transcript_model_effort(&self, cwd: &str, sid: &str) -> (Option<String>, Option<String>);
    /// `mirrors.running_mirrors()` anahtarları (`host:ad`), sırası önemsiz.
    fn mirrors(&self) -> Vec<String>;
    /// `snapshot._load_all()` (kilit İÇİNDE çağrılır). `None` = okunamadı: Python'a bırak.
    fn load_all(&self, now: f64) -> Option<Vec<Json>>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    /// HTTP 200 gövdesi.
    Reply(Json),
    /// Python'a bırak (neden tanılama içindir).
    Defer(&'static str),
}

/// `_live_snapshot_entries` için canlı model/effort: `jsonl_path_for(cwd, sid)` (sid verildiğinde YALNIZ `<sid>.jsonl`) ve
/// `last_assistant_model/_effort` (`since` yok). Gerçek uygulama (copsd) ve parite testi bunu çağırır.
pub fn transcript_model_effort(
    live: &Live<'_>,
    cwd: &str,
    sid: &str,
) -> (Option<String>, Option<String>) {
    match live.jsonl_path_for(cwd, Some(sid)) {
        Some(path) => (
            live.last_assistant_model(&path, None),
            live.last_assistant_effort(&path, None),
        ),
        None => (None, None),
    }
}

fn opt(v: Option<&String>) -> Json {
    v.map_or(Json::Null, |s| Json::from(s.as_str()))
}

/// `_live_snapshot_entries`.
fn session_entries(env: &dyn SaveEnv, sessions: &[Session]) -> Vec<Json> {
    sessions
        .iter()
        .map(|s| {
            let (mut model, mut effort) = (s.model.clone(), s.effort.clone());
            if s.cli == "claude" {
                if let Some(sid) = s.sid.as_deref().filter(|x| !x.is_empty()) {
                    let (m, e) = env.transcript_model_effort(&s.cwd, sid);
                    // `last_assistant_model(jsonl) or model`
                    if let Some(m) = m.filter(|x| !x.is_empty()) {
                        model = Some(m);
                    }
                    if let Some(e) = e.filter(|x| !x.is_empty()) {
                        effort = Some(e);
                    }
                }
            }
            obj(vec![
                ("name", Json::from(s.name.as_str())),
                ("cwd", Json::from(s.cwd.as_str())),
                ("model", opt(model.as_ref())),
                ("permission_mode", opt(s.permission_mode.as_ref())),
                ("effort", opt(effort.as_ref())),
                ("cli", Json::from(s.cli.as_str())),
            ])
        })
        .collect()
}

/// `_live_mirror_entries`: `(host, ad)` çiftleri, sıralı. `spec.partition(":")`, boş host/ad ve `local` düşer.
fn mirror_pairs(specs: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = specs
        .iter()
        .filter_map(|spec| {
            let (host, name) = spec.split_once(':').unwrap_or((spec.as_str(), ""));
            (!host.is_empty() && !name.is_empty() && host != "local")
                .then(|| (host.to_string(), name.to_string()))
        })
        .collect();
    out.sort();
    out
}

/// `snapshot.normalize_mirrors` (çiftler zaten dolu str): soy, boşları at, tekilleştir, sırala.
fn normalize_mirrors(pairs: &[(String, String)]) -> Vec<Json> {
    let mut found: Vec<(String, String)> = pairs
        .iter()
        .map(|(h, n)| {
            (
                pycompat::strip(h).to_string(),
                pycompat::strip(n).to_string(),
            )
        })
        .filter(|(h, n)| !h.is_empty() && !n.is_empty())
        .collect();
    found.sort();
    found.dedup();
    found
        .into_iter()
        .map(|(h, n)| obj(vec![("host", Json::from(h)), ("name", Json::from(n))]))
        .collect()
}

/// Python `bytes.strip()` boşlukları (`isspace`: VT dahil).
fn py_bytes_blank(raw: &[u8]) -> bool {
    raw.iter()
        .all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
}

/// `snapshot._backup_if_corrupt`: dosya VAR ama UTF-8 JSON listesi değilse ham kopya (`.corrupt-<sha8>`); boş/yok dosya bozuk değil.
/// Hata yutulur.
fn backup_if_corrupt(path: &std::path::Path) {
    let Ok(raw) = std::fs::read(path) else {
        return;
    };
    if py_bytes_blank(&raw) {
        return;
    }
    let is_list = std::str::from_utf8(&raw)
        .ok()
        .and_then(|t| Json::parse_lossy(t).ok())
        .is_some_and(|(v, _)| matches!(v, Json::Array(_)));
    if !is_list {
        let _ = write_corrupt_copy(path, &raw);
    }
}

/// `web._snapshot_save` + `snapshot.save_snapshot(kind="manual")`.
pub fn snapshot_save(env: &dyn SaveEnv) -> Saved {
    let Some(sessions) = env.scan() else {
        return Saved::Defer("scan");
    };
    let entries = session_entries(env, &sessions);
    let specs = env.mirrors();
    let pairs = mirror_pairs(&specs);
    let mirrors = normalize_mirrors(&pairs);

    let docs = env.docs();
    let path: PathBuf = docs.dir().join("snapshots.json");
    let Ok(_lock) = FileLock::acquire(&path) else {
        return Saved::Defer("lock");
    };
    backup_if_corrupt(&path);
    let now = env.now();
    let Some(mut all) = env.load_all(now) else {
        return Saved::Defer("load");
    };
    let count = entries.len();
    all.push(obj(vec![
        ("saved_at", Json::Float(now)),
        ("kind", Json::from("manual")),
        ("sessions", Json::Array(entries)),
        ("mirrors", Json::Array(mirrors)),
    ]));
    if all.len() > MAX_SNAPSHOTS {
        all.drain(..all.len() - MAX_SNAPSHOTS);
    }
    if docs
        .write(DOC_NAME, &path, &Json::Array(all), None)
        .is_err()
    {
        return Saved::Defer("write");
    }
    Saved::Reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("saved_at", Json::Float(now)),
        ("count", Json::Int(i64::try_from(count).unwrap_or(i64::MAX))),
        (
            "mirrors",
            Json::Int(i64::try_from(pairs.len()).unwrap_or(i64::MAX)),
        ),
    ]))
}
