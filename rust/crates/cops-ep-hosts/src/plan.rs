//! Uç başına Python davranışı (web.py `do_GET` uzak dalları, `_handle_files_download`): yerel doğrulama, uzağa giden AÇIK
//! sorgu listesi, dedup, sonradan işlem. Tablo: `docs/rs-ep-hosts.md` §3. Saf (G/Ç yok).
use cops_ep_term::err::{self as terr, Key};
use cops_state::pycompat::{parse_int, strip};
use cops_state::{Json, Map};

/// B3a-1 uçları (Python `GET_HOST_ROUTED_PATHS` + `FILE_DOWNLOAD_PATH`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    CliStatus,
    UcliChecksMode,
    UcliChecks,
    UcliMetrics,
    UcliMetricsSessions,
    UcliCompare,
    Instances,
    TermOutput,
    SessionGraphical,
    SessionFacts,
    TermHistory,
    TermChat,
    FilesList,
    FilesRead,
    FilesDownload,
}

/// Sonradan işlem (Python'un uzak yanıta yaptığı).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Post {
    None,
    /// `/api/term/output` `lite=1`: `web_term_lite.to_lite` (eski uzak `lite` bilmez).
    Lite,
    /// `/api/instances`: `instances` dizisindeki her nesneye `host` = istek host'u.
    TagInstances,
}

/// Uzağa gidecek istek.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub query: Vec<(String, String)>,
    pub dedup: bool,
    pub post: Post,
}

impl Endpoint {
    pub const ALL: [Endpoint; 15] = [
        Endpoint::CliStatus,
        Endpoint::UcliChecksMode,
        Endpoint::UcliChecks,
        Endpoint::UcliMetrics,
        Endpoint::UcliMetricsSessions,
        Endpoint::UcliCompare,
        Endpoint::Instances,
        Endpoint::TermOutput,
        Endpoint::SessionGraphical,
        Endpoint::SessionFacts,
        Endpoint::TermHistory,
        Endpoint::TermChat,
        Endpoint::FilesList,
        Endpoint::FilesRead,
        Endpoint::FilesDownload,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Endpoint::CliStatus => "/api/cli/status",
            Endpoint::UcliChecksMode => "/api/ucli/checks-mode",
            Endpoint::UcliChecks => "/api/ucli/checks",
            Endpoint::UcliMetrics => "/api/ucli/metrics",
            Endpoint::UcliMetricsSessions => "/api/ucli/metrics/sessions",
            Endpoint::UcliCompare => "/api/ucli/compare",
            Endpoint::Instances => "/api/instances",
            Endpoint::TermOutput => "/api/term/output",
            Endpoint::SessionGraphical => "/api/session/graphical",
            Endpoint::SessionFacts => "/api/session/facts",
            Endpoint::TermHistory => "/api/term/history",
            Endpoint::TermChat => "/api/term/chat",
            Endpoint::FilesList => "/api/files/list",
            Endpoint::FilesRead => "/api/files/read",
            Endpoint::FilesDownload => "/api/files/download",
        }
    }

    /// Ham yanıt (JSON değil) mı.
    pub fn raw(self) -> bool {
        self == Endpoint::FilesDownload
    }

    /// Bu uçta copsd'de YEREL dal da var mı (B1/B2a): o zaman B3a kancası ikinci aday kaydedilir.
    pub fn has_local_hook(self) -> bool {
        matches!(
            self,
            Endpoint::Instances | Endpoint::TermOutput | Endpoint::TermHistory
        )
    }

    /// Sorgudan uzak isteği kurar; `Err` = Python'un yerel doğrulamada verdiği 400 gövdesi.
    pub fn plan(self, raw_query: &str) -> Result<Plan, Json> {
        let q = |k: &str| cops_auth::query_param(raw_query, k);
        let first = |k: &str| q(k).unwrap_or_default();
        let en = first("lang") == "en";
        let lang = || ("lang".to_string(), if en { "en" } else { "tr" }.to_string());
        let name = strip(&first("name")).to_string();
        let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
        let need_name = || {
            if name.is_empty() {
                Err(terr::err(en, Key::NameRequired, "", ""))
            } else {
                Ok(())
            }
        };
        let plan = |query, dedup, post| Ok(Plan { query, dedup, post });
        match self {
            Endpoint::CliStatus => plan(vec![lang()], true, Post::None),
            // `nm` KIRPILMAZ, boş da gider
            Endpoint::UcliChecksMode => plan(vec![kv("name", &first("name"))], false, Post::None),
            Endpoint::UcliChecks | Endpoint::SessionGraphical => plan(vec![], false, Post::None),
            Endpoint::UcliMetrics | Endpoint::UcliMetricsSessions => plan(
                ["name", "since", "limit"]
                    .into_iter()
                    .filter_map(|k| q(k).map(|v| kv(k, &v)))
                    .collect(),
                false,
                Post::None,
            ),
            Endpoint::UcliCompare => plan(
                q("since").map(|v| kv("since", &v)).into_iter().collect(),
                false,
                Post::None,
            ),
            Endpoint::Instances => plan(vec![lang()], true, Post::TagInstances),
            Endpoint::TermOutput => {
                need_name()?;
                let lite = first("lite") == "1";
                let mut query = vec![kv("name", &name), lang()];
                if lite {
                    query.push(kv("lite", "1"));
                }
                if first("viewport") == "1" {
                    query.push(kv("viewport", "1"));
                }
                plan(query, true, if lite { Post::Lite } else { Post::None })
            }
            Endpoint::SessionFacts => {
                let all = first("names");
                let names: Vec<&str> = all
                    .split(',')
                    .map(strip)
                    .filter(|n| !n.is_empty())
                    .collect();
                plan(vec![kv("names", &names.join(","))], false, Post::None)
            }
            Endpoint::TermHistory => {
                need_name()?;
                let (Some(start), Some(end)) =
                    (parse_int(&first("start")), parse_int(&first("end")))
                else {
                    return Err(terr::err(en, Key::InvalidRange, "", ""));
                };
                plan(
                    vec![
                        kv("name", &name),
                        lang(),
                        kv("start", start.as_str()),
                        kv("end", end.as_str()),
                    ],
                    false,
                    Post::None,
                )
            }
            Endpoint::TermChat => {
                // Python: `since` önce (hata = 0), sonra `name` denetimi; ikisi de 400 dışında yan etkisiz.
                let since = parse_int(&q("since").unwrap_or_else(|| "0".into()))
                    .map_or_else(|| "0".to_string(), |n| n.as_str().to_string());
                need_name()?;
                let mode = if first("mode") == "full" {
                    "full"
                } else {
                    "last"
                };
                plan(
                    vec![
                        kv("name", &name),
                        lang(),
                        kv("mode", mode),
                        kv("since", &since),
                    ],
                    false,
                    Post::None,
                )
            }
            Endpoint::FilesList => {
                need_name()?;
                let mut query = vec![kv("name", &name), lang()];
                let path = strip(&first("path")).to_string();
                if !path.is_empty() {
                    query.push(kv("path", &path));
                }
                plan(query, false, Post::None)
            }
            Endpoint::FilesRead | Endpoint::FilesDownload => {
                need_name()?;
                let path = strip(&first("path")).to_string();
                if path.is_empty() {
                    return Err(path_required(en));
                }
                plan(
                    vec![kv("name", &name), lang(), kv("path", &path)],
                    // indirme: `cops-hosts::proxy_get_raw` eşzamanlı aynı indirmeyi kendisi geri çevirir
                    self.raw(),
                    Post::None,
                )
            }
        }
    }
}

/// web.py `_err(lang, "path_required")`.
pub fn path_required(en: bool) -> Json {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::Str(path_required_text(en).into()));
    m.insert("code".into(), Json::Str("path_required".into()));
    Json::Object(m)
}

pub fn path_required_text(en: bool) -> &'static str {
    if en {
        "path is required"
    } else {
        "path gerekli"
    }
}

/// Python `/api/instances` uzak dalı: `for item in result.get("instances") or []: if isinstance(item, dict): item["host"] = host`.
pub fn tag_instances(v: &mut Json, host: &str) {
    let Json::Object(m) = v else {
        return;
    };
    if let Some(Json::Array(items)) = m.get_mut("instances") {
        for it in items {
            if let Json::Object(o) = it {
                o.insert("host".into(), Json::Str(host.into()));
            }
        }
    }
}
