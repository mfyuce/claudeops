//! `GET /api/status` alanları (web.py `_status_payload`): dosya/DB dilimi (D2a-1, [`file_slice`]) ve yerel süreç dilimi
//! (D2a-2, [`local_slice`]); sağlayıcı/izleme kök alanları ([`root_slice`]).
//!
//! - Hiçbir şey yazılmaz: durum [`StateDocs::into_read_only`] ile okunur (kip göçü, bozuk dosya yedeği, DB içe aktarma yok).
//! - Python'un istisna verdiği (yani bütün `/api/status` isteğinin düştüğü) bozuk veri [`StatusError`] olur; bağlayan uç
//!   isteği Python'a bırakmalı. Uydurma değer üretilmez.
//! - `settings.byok` değerleri yalnız bool olarak çıkar ([`redacted_settings`]).
//!
//! Eşleme tablosu ve bilinen farklar: `docs/rs-ep-status.md`.
mod cpu;
mod docs;
mod enrich;
mod labels;
mod local;
mod model_usage;
mod periodic;
mod root;
mod serve;
pub mod snaplist;
mod topkeys;
mod usage;
pub mod wsstatus;

pub use docs::{orch_draft, orch_recent, snapshot_entries, snapshot_info};
pub use enrich::context_threshold;
pub use labels::{attach_labels, label_assignments, label_definitions, label_key};
pub use local::{local_slice, LocalSources, LocalState, MISSING_DIAG_KEYS};
pub use model_usage::ModelUsage;
pub use periodic::{disk_summary, orphan_summary, root_disk_usage, DiskUsage};
pub use root::{root_slice, RootSources};
pub use serve::{
    query_is_local, RemoteRows, SliceSource, StatusConfig, StatusHook, ACTIVATION_FILE,
    REFUSAL_TTL, REMOTE_FILE, SLICE_PATH, STATUS_PATH,
};
pub use usage::usage_state;

use cops_state::roster::{ProjectState, Roster, PROVIDERS};
use cops_state::settings::{Settings, SettingsReader};
use cops_state::settings_read::normalize_ucli_services;
use cops_state::statedocs::{read_file, Read};
use cops_state::{pycompat, Json, Map, StateDocs};
use std::path::Path;

const HANDOVER_MSG: &str = include_str!("handover_msg.json");

/// Python'un istisna vereceği durum (alan adı + neden). İleti dosya İÇERİĞİ taşımaz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusError {
    pub field: &'static str,
    pub why: &'static str,
}

impl std::fmt::Display for StatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "status {}: {}", self.field, self.why)
    }
}
impl std::error::Error for StatusError {}

pub(crate) fn err(field: &'static str, why: &'static str) -> StatusError {
    StatusError { field, why }
}

pub(crate) fn object<const N: usize>(pairs: [(&str, Json); N]) -> Json {
    Json::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// `json.load` ile okunan dosya; yok/okunamaz/bozuk = `None`.
pub(crate) fn load_json(path: &Path) -> Option<Json> {
    match read_file(path) {
        Read::Value(v) | Read::Lossy(v) => Some(v),
        Read::Missing | Read::Corrupt => None,
    }
}

/// web.py `_strip_url_userinfo`: `^<şema>://<...>@` önekindeki kullanıcı:parola atılır (yetki bölümü `/?#`e dek).
fn strip_url_userinfo(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let mut chars = scheme.chars();
    let valid_scheme = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !valid_scheme {
        return url.to_string();
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) => format!("{scheme}://{}", &rest[at + 1..]),
        None => url.to_string(),
    }
}

/// web.py `_redact_settings_for_wire`. `byok` yalnız `{cli: {ENV: bool}}` olarak çıkar; beklenmedik her şekil (nesne
/// olmayan `byok` ya da cli bloğu) ATILIR.
pub fn redacted_settings(settings: &Settings) -> Json {
    let mut out = settings.as_map().clone();
    let services = normalize_ucli_services(out.get("ucli_services"))
        .into_iter()
        .map(|mut svc| {
            if let Some(Json::Str(ep)) = svc.as_object_mut().and_then(|m| m.get_mut("endpoint")) {
                *ep = strip_url_userinfo(ep);
            }
            svc
        })
        .collect();
    out.insert("ucli_services".into(), Json::Array(services));
    if let Some(Json::Str(ep)) = out.get_mut("ucli_endpoint") {
        *ep = strip_url_userinfo(ep);
    }
    if let Some(Json::Object(stewards)) = out.get_mut("stewards") {
        for cfg in stewards.values_mut() {
            let Json::Object(cfg) = cfg else { continue };
            if let Some(topic) = cfg.shift_remove("ntfy_topic") {
                cfg.insert("ntfy_topic_set".into(), Json::Bool(topic.truthy()));
            }
        }
    }
    if let Some(byok) = out.get_mut("byok") {
        let mut clean = Map::new();
        for (cli, envs) in byok.as_object().into_iter().flatten() {
            let Some(envs) = envs.as_object() else {
                continue;
            };
            let flags = envs
                .iter()
                .map(|(env, val)| (env.clone(), Json::Bool(val.truthy())))
                .collect();
            clean.insert(cli.clone(), Json::Object(flags));
        }
        *byok = Json::Object(clean);
    }
    Json::Object(out)
}

/// `settings.fleet_sort == "cwd"`.
fn sort_by_cwd(settings: &Settings) -> bool {
    settings.get("fleet_sort").and_then(Json::as_str) == Some("cwd")
}

/// `closed` ve `retired` satırları (etiketsiz; [`attach_labels`] ayrıca), `fleet_sort` sırasıyla.
/// `docs` salt okuma kipinde olmalı (değilse TSV okuması DB gölgesi yazardı).
pub fn closed_and_retired(
    docs: &StateDocs,
    settings: &Settings,
) -> Result<(Vec<Json>, Vec<Json>), StatusError> {
    let fleet = Roster::new(docs)
        .fleet_status()
        .map_err(|_| err("closed", "roster/models okunamadı"))?;
    let by_cwd = sort_by_cwd(settings);
    let mut rows: Vec<_> = fleet.iter().collect();
    rows.sort_by_cached_key(|(name, p)| {
        let (cwd, nm) = (pycompat::lower(&p.cwd), pycompat::lower(name));
        if by_cwd {
            (cwd, nm)
        } else {
            (nm, cwd)
        }
    });
    let (mut closed, mut retired) = (Vec::new(), Vec::new());
    for (name, p) in rows {
        let target = match p.state {
            ProjectState::Active => continue,
            ProjectState::Closed => &mut closed,
            ProjectState::Retired => &mut retired,
        };
        target.push(object([
            ("name", name.as_str().into()),
            ("cwd", p.cwd.as_str().into()),
            ("model", p.model.as_str().into()),
            ("cli", p.cli.as_str().into()),
            ("host", "local".into()),
        ]));
    }
    Ok((closed, retired))
}

/// `list(PROVIDERS.keys())` (yalnız çekirdek sağlayıcılar).
pub fn cli_list() -> Json {
    Json::Array(PROVIDERS.iter().map(|p| Json::from(*p)).collect())
}

/// `{"tr": HANDOVER_MSG_DEFAULT, "en": HANDOVER_MSG_DEFAULT_EN}` (parite testi Python sabitlerine karşı denetler).
pub fn handover_msg() -> Json {
    Json::parse(HANDOVER_MSG).unwrap_or_else(|_| unreachable!("derleme zamanı sabiti"))
}

/// web.py `_tunnel_info`. UTF-8 olmayan dosya Python'da `UnicodeDecodeError` (yakalanmaz).
pub fn tunnel_info(docs: &StateDocs) -> Result<Json, StatusError> {
    let read = |name: &str| match std::fs::read(docs.dir().join(name)) {
        Err(_) => Ok(Json::Null),
        Ok(raw) => {
            // UTF-8 olmayan dosya Python'da `UnicodeDecodeError` -> None (D2a-1)
            let Ok(text) = String::from_utf8(raw) else {
                return Ok(Json::Null);
            };
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let text = pycompat::strip(&text);
            Ok(if text.is_empty() {
                Json::Null
            } else {
                text.into()
            })
        }
    };
    Ok(object([
        ("url", read("tunnel_url.txt")?),
        ("label", read("tunnel_label.txt")?),
    ]))
}

/// Bu dilimin ürettiği bütün kök alanlar (+ `orch.draft`/`orch.recent`; `orch.active` Python belleğinde).
/// `now` = `time.time()`, `disk` = [`root_disk_usage`].
pub fn file_slice(
    docs: &StateDocs,
    settings: &SettingsReader,
    now: f64,
    disk: Option<DiskUsage>,
) -> Result<Map, StatusError> {
    assert!(
        docs.is_read_only(),
        "cops-ep-status: StateDocs salt okuma kipinde değil"
    );
    let settings = settings.load();
    let (mut closed, mut retired) = closed_and_retired(docs, &settings)?;
    attach_labels(docs, &mut closed);
    attach_labels(docs, &mut retired);
    let fields = [
        ("closed", Json::Array(closed)),
        ("retired", Json::Array(retired)),
        ("label_defs", label_definitions(docs)),
        ("label_assign", label_assignments(docs)),
        ("cli_list", cli_list()),
        ("tunnel", tunnel_info(docs)?),
        ("handover_msg", handover_msg()),
        ("settings", redacted_settings(&settings)),
        ("orphan_watch", orphan_summary(docs)?),
        ("disk_clean", disk_summary(docs, disk)?),
        (
            "orch",
            object([("draft", orch_draft(docs)), ("recent", orch_recent(docs))]),
        ),
        ("usage_state", usage_state(docs, now)),
        ("snapshot", snapshot_info(docs, now)?),
    ];
    Ok(fields
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect())
}
