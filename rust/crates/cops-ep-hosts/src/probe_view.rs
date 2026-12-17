//! `GET /api/hosts` okuyucuları (B3b-2 sonrası, anahtar `front_hosts_list`, varsayılan KAPALI): Python `web.py` `/api/hosts`
//! satırı = `web_hosts.get_cached` + `get_tier` + `host_probe.public_view`. İlk ikisi `cops-hosts::Federation::public_rows`ta
//! hazırdı; bu modül üçüncüsünü (`host_probe.score_of`/`public_view`, saf) ve ucu ekler. Salt okuma: Rust hiçbir şey yazmaz.
//! `build_diff` Python web sürecinin ÇALIŞAN commit'ine (`build_info.RUNNING`) göredir: kanca onu `local_build`den alır.
//! `None` (alınamadı) = istek Python'a bırakılır; yanlış `false` üretilmez. `Some("")` Python'daki boş `RUNNING` (hep `false`).
use crate::shadow::Shadow;
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::Json;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Python `host_probe.WARMUP` / `FAIL_PENALTY_MS`.
pub const WARMUP: usize = 12;
pub const FAIL_PENALTY_MS: f64 = 6000.0;
pub const PATH: &str = "/api/hosts";
pub const ACTIVATION_FILE: &str = "front_hosts_list";

/// Python `round(x)`: yarıdan çifte.
fn py_round(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 && (r as i64) % 2 != 0 {
        (r - x.signum()) as i64
    } else {
        r as i64
    }
}

/// Python `_pct` (doğrusal aradeğer).
pub fn pct(vals: &[f64], q: f64) -> f64 {
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if v.is_empty() {
        return 0.0;
    }
    let k = (v.len() - 1) as f64 * q;
    let lo = k as usize;
    let hi = (lo + 1).min(v.len() - 1);
    v[lo] + (v[hi] - v[lo]) * (k - lo as f64)
}

/// Python `score_of`: pencereden {n, ok_n, fail_rate, med, p90, score, warm}.
pub fn score_of(
    rec: Option<&Json>,
) -> (
    usize,
    usize,
    f64,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    bool,
) {
    let win: Vec<&Json> = rec
        .and_then(|r| r.get("window"))
        .and_then(Json::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let n = win.len();
    let oks: Vec<f64> = win
        .iter()
        .filter(|x| !matches!(x, Json::Null))
        .filter_map(|x| x.as_f64())
        .collect();
    let fail_rate = if n > 0 {
        1.0 - oks.len() as f64 / n as f64
    } else {
        1.0
    };
    let (mut med, mut p90, mut score) = (None, None, None);
    if !oks.is_empty() {
        let m = py_round(pct(&oks, 0.5));
        let p = py_round(pct(&oks, 0.9));
        med = Some(m);
        p90 = Some(p);
        score = Some(py_round(
            0.5 * m as f64 + 0.5 * p as f64 + fail_rate * FAIL_PENALTY_MS,
        ));
    }
    (n, oks.len(), fail_rate, med, p90, score, n >= WARMUP)
}

fn opt(v: Option<i64>) -> Value {
    v.map_or(Value::Null, Value::from)
}

/// Python `host_probe.public_view(name)`: `store` = `host_probe.json` (bozuk/eksik = `Null`). Puanlı olan önce.
pub fn public_view(store: &Json, name: &str) -> Value {
    let urls = store
        .get("hosts")
        .and_then(|h| h.get(name))
        .and_then(|e| e.get("urls"))
        .and_then(Json::as_object);
    let mut rows: Vec<(Option<i64>, bool, Value)> = Vec::new();
    for (u, r) in urls.into_iter().flatten() {
        let (n, ok_n, fail_rate, med, p90, score, warm) = score_of(Some(r));
        let field = |k: &str| {
            r.get(k).map_or(Value::Null, |v| {
                serde_json::to_value(v).unwrap_or(Value::Null)
            })
        };
        let ok_true = r.get("ok").is_some_and(Json::truthy);
        rows.push((
            score,
            ok_true,
            json!({
                "url": u, "ok": field("ok"), "ms": field("ms"), "avg_ms": field("avg_ms"), "fails": field("fails"),
                "total": field("total"), "total_fail": field("total_fail"), "err": field("err"), "at": field("at"),
                "n": n, "ok_n": ok_n, "fail_rate": fail_rate, "med": opt(med), "p90": opt(p90), "score": opt(score),
                "warm": warm,
            }),
        ));
    }
    // Python: key=(score is None, score or 0, not ok); sort kararlı.
    rows.sort_by_key(|(s, ok, _)| (s.is_none(), s.unwrap_or(0), !*ok));
    Value::Array(rows.into_iter().map(|(_, _, v)| v).collect())
}

/// `host_probe.json` (Python `load_store`: dict + `hosts` dict değilse boş). Salt okuma.
pub fn load_store(state_dir: &std::path::Path) -> Json {
    let empty = || Json::Object(Default::default());
    let Ok(text) = std::fs::read_to_string(state_dir.join("host_probe.json")) else {
        return empty();
    };
    match Json::parse(&text) {
        Ok(j) if j.get("hosts").and_then(Json::as_object).is_some() => j,
        _ => empty(),
    }
}

/// `GET /api/hosts` (yalnız yol ve yöntem; sorgu yok sayılır, Python `path` ile eşler).
/// Python web sürecinin çalışan commit'i.
pub type LocalBuild = Arc<dyn Fn() -> BoxFut<'static, Option<String>> + Send + Sync>;

pub struct HostsListHook {
    shadow: Arc<Shadow>,
    state_dir: PathBuf,
    local_build: LocalBuild,
}

impl HostsListHook {
    pub fn new(shadow: Arc<Shadow>, state_dir: PathBuf, local_build: LocalBuild) -> HostsListHook {
        HostsListHook {
            shadow,
            state_dir,
            local_build,
        }
    }

    /// Gövde (test için ayrı): Rust `StateDocs` kullanmaz, yalnız `host_probe.json` okur.
    pub fn body(&self, local_build: &str) -> Value {
        let store = load_store(&self.state_dir);
        let rows = self
            .shadow
            .federation()
            .public_rows(Some(local_build), |n| public_view(&store, n));
        json!({"ok": true, "hosts": rows})
    }
}

impl RouteHook for HostsListHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == PATH).then_some(4096)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass: çağrılmaz
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, _view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let lb = (self.local_build)().await?;
            Some(RouteResponse {
                status: 200,
                headers: vec![
                    (
                        "Content-Type".into(),
                        "application/json; charset=utf-8".into(),
                    ),
                    ("Cache-Control".into(), "no-store".into()),
                ],
                body: self.body(&lb).to_string().into_bytes(),
            })
        })
    }

    fn timeout(&self) -> Duration {
        // yerel commit için Python iç dilimi (5 sn sınırı) + pay
        Duration::from_secs(8)
    }
}

/// Etkinleştirme dosyası var mı (açılışta).
pub fn enabled(state_dir: &std::path::Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixedHosts;
    use cops_hosts::status::HostStatus;
    use cops_hosts::HostRecord;

    #[tokio::test]
    async fn body_rows_carry_tier_probe_and_build_diff_without_token() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("host_probe.json"),
            r#"{"hosts":{"h1":{"urls":{"http://127.0.0.1:9":{"ok":true,"window":[10,20]}}}}}"#,
        )
        .unwrap();
        let rec = HostRecord::from_value(&json!({
            "name": "h1", "base_url": "http://127.0.0.1:9", "token": "SEKRET-TOKEN"
        }))
        .unwrap();
        let shadow = Arc::new(Shadow::start(Arc::new(FixedHosts(vec![rec]))));
        let st = HostStatus {
            ok: true,
            build_running: Some("abc123".into()),
            ..HostStatus::default()
        };
        shadow.federation().book.record("h1", st, 100.0);
        let hook = HostsListHook::new(
            shadow,
            dir.path().to_path_buf(),
            Arc::new(|| Box::pin(async { None })),
        );
        // yerel commit alınamadı: Python'a bırakılır
        let view = RequestView {
            method: "GET".into(),
            path: PATH.into(),
            raw_query: String::new(),
            headers: vec![],
            client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
            peer_loopback: true,
        };
        assert!(hook.handle_or_pass(view).await.is_none());
        let b = hook.body("ffff00");
        assert_eq!(b["ok"], true);
        let row = &b["hosts"][0];
        assert_eq!(row["name"], "h1");
        assert_eq!(row["tier"], "rest");
        assert_eq!(row["build_diff"], true);
        assert_eq!(row["has_token"], true);
        assert_eq!(row["probe"][0]["n"], 2);
        assert!(!b.to_string().contains("SEKRET-TOKEN"));
    }
}
