//! D8: HTTP yüzeyi (Python `web_steward.py` `http_review_{state,live,runs,chat,run,cancel,verify,pool}` + `web_review.py`
//! `review_state`, `read_live`, `read_chat`, `io_to_messages`, `review_runs`, `_pid_tree`, `manual_run`, `cancel_action`, `pool_action`,
//! `verify_candidates`). SAF planlayıcı: istek -> yanıt (+ yazılan havuz belgesi + günlük); copsd bağı YOK (copsdev bağlar,
//! `cops-ep-steward` `StewardPostHook` kalıbı).
//!
//! Her uç `Option<Json>` döner: `None` = istek Python'a (bozuk/okunamayan depo, kilit zaman aşımı, Rust'ın taklit edemediği durum,
//! D9 uzak kol, oturum kipinde doğrulama). `Some` = Python'un vereceği yanıt (+ yan etkileri yazıldı).
//!
//! Kapsam sınırı: POST `review/pool` yalnız `disable|remove|only` (+ `cancel_all`); `add|enable|focus|unfocus` `cops-ep-steward`ta
//! (`post::handle_plus`) kalır ve burada `None` döner. Yönlendirme sırası (copsdev): `review/pool` önce ep-steward, `None` ise bu
//! modül, `None` ise Python. `review/where|finding|bulk|lesson|exclude|export` ve GET `review/file|io|findings|models|lessons` bu
//! modülün DIŞINDA (ep-steward / C8). Bellek durumu (`Runner`: iş kayıtları, yuvalar, Evren ölçekleyici, self doğrulama) süreç
//! içidir: `/api/steward/review/` önekinin koşucu uçları ve reviewer tick'i AYNI süreçte olmak ZORUNDA (kısmi taşıma, ör. `run`
//! Rust `cancel` Python, iptali kırar; docs/rs-c9.md §6 madde 10).
//!
//! Bilinçli fark (Karar 1): claude yuvası açık `claude=N` (N>0) yoksa 0 sayılır: `review/state` `slots.claude.slots` 0, `review/run`
//! claude hedefi `claude is disabled (0 slots)` ile reddedilir, otomatik hedef seçimi claude'u dışlar (tek iş kipi dahil).
mod act;
mod ioread;
mod view;

pub use ioread::{io_to_messages, read_io, IoRead, ReadOut};
pub use view::{evren_quota_view, pid_tree};

use crate::evren_scale::View;
use crate::runner::{RunCfg, RunOpts, RunResult};
use crate::selfverify::{SelfVerifyCfg, VerifyResult};
use crate::tick::{RunOps, RunnerOps, Tick, TickCfg};
use cops_review_core::py;
use cops_review_core::store::ReviewStore;
use cops_review_core::targets::ReviewTarget;
use cops_state::json::{Json, Map};
use std::sync::Arc;

pub const STATE: &str = "/api/steward/review/state";
pub const LIVE: &str = "/api/steward/review/live";
pub const CHAT: &str = "/api/steward/review/chat";
pub const RUNS: &str = "/api/steward/review/runs";
pub const RUN: &str = "/api/steward/review/run";
pub const CANCEL: &str = "/api/steward/review/cancel";
pub const VERIFY: &str = "/api/steward/review/verify";
pub const POOL: &str = "/api/steward/review/pool";

/// Bu modülün üstlendiği GET yolları.
pub const GET_PATHS: [&str; 4] = [STATE, LIVE, CHAT, RUNS];
/// Bu modülün üstlendiği POST yolları (`review/pool` yalnız `disable|remove|only`).
pub const POST_PATHS: [&str; 4] = [RUN, CANCEL, VERIFY, POOL];

/// Bir reviewer kimliğinin `steward.Config`i: tick/koşucu alanları + panel/doğrulama alanları. Ham (`Json`) alanlar Python'un
/// ham değerini aynen yansıtır (`int` mi `float` mı bilinmeyen ayar).
#[derive(Debug, Clone)]
pub struct HttpCfg {
    pub tick: TickCfg,
    /// `cfg.role` (`reviewer` olmayan kimlik `not a reviewer` alır).
    pub role: String,
    pub auto_verify: bool,
    /// `review_verify_mode` (`self` | `session`).
    pub verify_mode: String,
    /// `cfg.review_timeout_minutes` ham.
    pub timeout_minutes: Json,
    /// `cfg.review_min_gap_minutes` ham.
    pub min_gap_minutes: Json,
}

/// Koşucu yüzünün HTTP'ye özgü işleri (üretimde [`RunnerOps`]).
pub trait HttpRun: Send + Sync {
    /// `start_job(..., manual=True)` sonucu `{"ok", ...}` (`thread`/`argv` olmadan). `None` = Rust bu koşuyu sürdürmez (uzak kol D9,
    /// belirsiz Unicode): durum belgelerine dokunulmadı, istek Python'a.
    fn start_manual(
        &self,
        cfg: &TickCfg,
        project: &str,
        target: &ReviewTarget,
        cwd: &str,
    ) -> Option<Json>;
    /// `_evren_quota_view(cfg)`.
    fn evren_view(&self, cfg: &RunCfg, now: f64) -> Json;
    /// `self_verify(cfg, project, rows)` sonucu (`cwd` = `review_cwd(project)`).
    fn self_verify(&self, cfg: &SelfVerifyCfg, project: &str, cwd: &str, rows: &[Map]) -> Json;
}

/// Bir reviewer kimliğinin çalışma nesneleri.
pub struct Reviewer {
    pub cfg: HttpCfg,
    pub store: Arc<ReviewStore>,
    pub tick: Arc<Tick>,
    pub run: Arc<dyn RunOps>,
    pub http_run: Arc<dyn HttpRun>,
}

/// Dış dünya (ayar, sahiplik, uzak sürücü, eklenti). Hepsi `Send + Sync`.
pub trait HttpHost: Send + Sync {
    /// `steward_ids()`: ayarda tanımlı kimlikler (`default` dahil).
    fn steward_ids(&self) -> Vec<String>;
    /// `sw.reviewer_ids()` (sıralanır).
    fn reviewer_ids(&self) -> Vec<String>;
    /// `steward_config(sid).role`.
    fn role(&self, sid: &str) -> String;
    /// Kimliğin çalışma nesneleri (yalnız `role == reviewer` kimlikler için sorulur); `None` = kurulamadı (istek Python'a).
    fn reviewer(&self, sid: &str) -> Option<Reviewer>;
    /// `remote_where_rows()`.
    fn remote_where_rows(&self) -> Json;
    /// `extensions.status()` (`_ext_status`): kayıtlı merceklerin/eklentilerin durumu (copsd-ent `LensRegistry`).
    fn ext_status(&self) -> Json;
    /// `rv.lenses()` / `rv.LENSES`.
    fn lenses(&self) -> Vec<String>;
    /// `manual_export_needed(cfg)` (`review_auto_export` açıkken).
    fn manual_export_needed(&self, sid: &str) -> Json;
    /// `remote_block_reason(project)`.
    fn remote_block_reason(&self, project: &str) -> String;
    /// `project in ownership()["owners"]`.
    fn owned(&self, project: &str) -> bool;
    /// `ownership()["hosts"].get(project) or ""` (uzak host; `review_where`dan bağımsız).
    fn project_host(&self, project: &str) -> String;
    /// `_remote_denied(project, "human", "review_verify", owner, rhost, rhost, None)`: `Some` = Python'un red yanıtı.
    fn remote_denied(&self, project: &str, rhost: &str) -> Option<Json>;
    /// `web_review.remote_verify(cfg, project, rhost, rows)` (D9). `None` = Python'a.
    fn remote_verify(
        &self,
        _sid: &str,
        _project: &str,
        _rhost: &str,
        _rows: &[Map],
    ) -> Option<Json> {
        None
    }
}

/// HTTP planlayıcı.
pub struct Http {
    host: Arc<dyn HttpHost>,
}

pub(crate) fn obj(v: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, x) in v {
        m.insert(k.to_string(), x);
    }
    Json::Object(m)
}

pub(crate) fn err(msg: &str) -> Json {
    obj(vec![("ok", Json::Bool(false)), ("error", msg.into())])
}

pub(crate) fn strs(v: &[String]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect())
}

/// Sorgu dizgisinde ilk değer (`(qs.get(k) or [d])[0]`).
pub(crate) fn first<'a>(qs: &'a [(String, String)], k: &str) -> Option<&'a str> {
    qs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

/// `sw.valid_name`: `^[a-z][a-z0-9_]*(?:-[a-z0-9_]+)*$` ve en çok 48 karakter.
pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    if b.is_empty() || b.len() > 48 || !b[0].is_ascii_lowercase() {
        return false;
    }
    let word = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_';
    let mut prev_dash = false;
    for &c in &b[1..] {
        if c == b'-' {
            if prev_dash {
                return false;
            }
            prev_dash = true;
        } else if word(c) {
            prev_dash = false;
        } else {
            return false;
        }
    }
    !prev_dash
}

/// `_human_only`.
pub(crate) fn human_only(data: &Map, what: &str) -> Option<Json> {
    (data.get("actor").and_then(Json::as_str) == Some("brain"))
        .then(|| err(&format!("brain cannot {what}")))
}

/// `str(data.get(k) or "")`.
pub(crate) fn text(data: &Map, k: &str) -> String {
    py::str_or_empty(data.get(k))
}

/// Sayıyı Python'un kota JSON'u gibi yaz: tam sayı değerli kota alanları `int` (API sayaçları tamsayıdır).
pub(crate) fn num(v: Option<f64>) -> Json {
    match v {
        None => Json::Null,
        Some(x) if x.is_finite() && x.fract() == 0.0 && x.abs() < 9.0e15 => Json::Int(x as i64),
        Some(x) => Json::Float(x),
    }
}

pub(crate) fn view_json(v: &View, slots_evren: Json) -> Json {
    let q = v.quota.as_ref();
    obj(vec![
        (
            "daily_remaining_tokens",
            num(q.and_then(|x| x.daily_remaining_tokens)),
        ),
        (
            "daily_limit_tokens",
            num(q.and_then(|x| x.daily_limit_tokens)),
        ),
        (
            "concurrent_requests",
            num(q.and_then(|x| x.concurrent_requests)),
        ),
        (
            "concurrency_limit",
            num(q.and_then(|x| x.concurrency_limit)),
        ),
        ("age_secs", v.age_secs.map_or(Json::Null, Json::Int)),
        ("backoff_level", Json::Int(v.backoff_level)),
        ("capacity_errors", Json::Int(v.capacity_errors as i64)),
        ("slots", slots_evren),
    ])
}

impl Http {
    pub fn new(host: Arc<dyn HttpHost>) -> Http {
        Http { host }
    }

    pub fn handles_get(path: &str) -> bool {
        GET_PATHS.contains(&path)
    }

    pub fn handles_post(path: &str) -> bool {
        POST_PATHS.contains(&path)
    }

    /// `_ctx_for(src)`: `raw` = `src.get("steward")` (sorgudan liste ya da gövdeden ham değer). `Err` = `unknown steward` yanıtı.
    fn ctx_for(&self, raw: Option<&Json>) -> Result<String, Json> {
        let unknown = || err("unknown steward");
        let mut raw = raw;
        if let Some(Json::Array(a)) = raw {
            raw = a.first();
        }
        match raw {
            None | Some(Json::Null) => Ok("default".into()),
            Some(Json::Str(s)) if s.is_empty() => Ok("default".into()),
            Some(Json::Str(s)) => {
                let sid = py::strip(s);
                if sid != "default" && !self.host.steward_ids().iter().any(|i| i == sid) {
                    return Err(unknown());
                }
                Ok(sid.to_string())
            }
            Some(_) => Err(unknown()),
        }
    }

    /// `_reviewer_cfg(sid)` + kimliğin çalışma nesneleri. `Err(Some(yanıt))` = Python'un sabit red yanıtı, `Err(None)` = Python'a.
    fn reviewer(&self, sid: &str) -> Result<Reviewer, Option<Json>> {
        if sid == "default" || self.host.role(sid) != "reviewer" {
            return Err(Some(err(&format!("steward {sid} is not a reviewer"))));
        }
        self.host.reviewer(sid).ok_or(None)
    }

    /// `web_steward.http_get` (yalnız bu modülün 4 yolu). `None` = Python'a.
    pub fn get(&self, path: &str, qs: &[(String, String)]) -> Option<Json> {
        if !Self::handles_get(path) {
            return None;
        }
        if path == RUNS {
            return self.runs();
        }
        let raw = first(qs, "steward").map(Json::from);
        let sid = match self.ctx_for(raw.as_ref()) {
            Ok(s) => s,
            Err(j) => return Some(j),
        };
        let g = |k: &str, d: &str| first(qs, k).unwrap_or(d).to_string();
        match path {
            STATE => self.state(&sid),
            LIVE => self.live(
                py::strip(&g("project", "")),
                py::strip(&g("target", "")),
                &g("offset", "0"),
                &sid,
            ),
            CHAT => self.chat(&g("path", ""), &sid),
            _ => None,
        }
    }

    /// `web_steward.http_post` (yalnız bu modülün 4 yolu). `body` nesne değilse `{}`. `None` = Python'a.
    pub fn post(&self, path: &str, body: &Json, qs: &[(String, String)]) -> Option<Json> {
        if !Self::handles_post(path) {
            return None;
        }
        let empty = Map::new();
        let data = body.as_object().unwrap_or(&empty);
        let src = match data.get("steward") {
            None | Some(Json::Null) => None,
            Some(Json::Str(s)) if s.is_empty() => None,
            Some(v) => Some(v.clone()),
        };
        let raw = match src {
            Some(v) => Some(v),
            None => first(qs, "steward").map(Json::from),
        };
        let sid = match self.ctx_for(raw.as_ref()) {
            Ok(s) => s,
            Err(j) => return Some(j),
        };
        match path {
            RUN => self.run(data, &sid),
            CANCEL => self.cancel(data, &sid),
            VERIFY => self.verify(data, &sid),
            POOL => self.pool(data, &sid),
            _ => None,
        }
    }
}

// ── üretim bağdaştırıcısı ────────────────────────────────────────────────────────────────────

fn run_result_json(r: &RunResult) -> Option<Json> {
    if r.deferred.is_some() {
        return None;
    }
    if r.ok {
        return Some(obj(vec![
            ("ok", Json::Bool(true)),
            ("key", r.key.as_str().into()),
            ("file", r.file.as_str().into()),
        ]));
    }
    if r.busy {
        return Some(obj(vec![
            ("ok", Json::Bool(false)),
            ("busy", Json::Bool(true)),
            ("error", r.error.clone().unwrap_or_default().into()),
        ]));
    }
    Some(err(&r.error.clone().unwrap_or_default()))
}

/// `self_verify` dönüşü -> Python sözlüğü.
pub fn verify_result_json(r: &VerifyResult) -> Json {
    if r.ok {
        return obj(vec![
            ("ok", Json::Bool(true)),
            ("project", r.project.as_str().into()),
            ("session", r.session.as_str().into()),
            ("findings", strs(&r.findings)),
        ]);
    }
    let mut v = vec![("ok", Json::Bool(false))];
    if let Some(c) = &r.code {
        v.push(("code", c.as_str().into()));
    }
    v.push(("error", r.error.clone().unwrap_or_default().into()));
    obj(v)
}

impl HttpRun for RunnerOps {
    fn start_manual(
        &self,
        cfg: &TickCfg,
        project: &str,
        target: &ReviewTarget,
        cwd: &str,
    ) -> Option<Json> {
        let lang = if cfg.lang.is_empty() { "tr" } else { &cfg.lang };
        let mut res = self.runner.run_job(
            &cfg.run,
            &RunOpts {
                project,
                cwd,
                target,
                lang,
                manual: true,
            },
        );
        if let Some(h) = res.handle.take() {
            self.keep(h);
        }
        run_result_json(&res)
    }

    fn evren_view(&self, cfg: &RunCfg, now: f64) -> Json {
        evren_quota_view(
            self.runner.slots(),
            self.runner.scale(),
            cfg,
            now,
            self.runner.env.settings().quota(),
        )
    }

    fn self_verify(&self, cfg: &SelfVerifyCfg, project: &str, cwd: &str, rows: &[Map]) -> Json {
        let mut r = self.runner.self_verify(cfg, project, cwd, rows, true);
        if let Some(h) = r.handle.take() {
            self.keep(h);
        }
        verify_result_json(&r)
    }
}
