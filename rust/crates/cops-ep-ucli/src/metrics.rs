//! `GET /api/ucli/metrics?name=&since=&limit=` ve `GET /api/ucli/metrics/sessions` (`py/claudeops/ucli_metrics.py`
//! `api_get`/`query`/`_summary`/`list_sessions`). Örnekleyiciyi (yazan iş parçacığı) KAPSAMAZ: yalnız `ucli_metrics.db`
//! okur. DB erişimi [`UcliEnv::metrics_samples`]/[`UcliEnv::metrics_sessions`]ta (salt okunur); özet hesabı burada.

use crate::{obj, ok_reply, q, raised, Ctx, Raised, Reply};
use cops_providers::cost::py_round;
use cops_state::pycompat::{parse_float, parse_int};
use cops_state::Json;

/// `MAX_LIMIT`.
pub const MAX_LIMIT: i64 = 2000;

/// Bir `samples` satırı: `session, ts, rss_kib, cpu_pct, io_r, io_w, procs, disk_b` (SQLite değeri aynen).
pub type Row = [Json; 8];

const KEYS: [&str; 8] = [
    "session", "ts", "rss_kib", "cpu_pct", "io_r", "io_w", "procs", "disk_b",
];

/// `x or 0` (tam sayı kolonu): NULL/0 -> 0; sayı dışı = `TypeError` (kolon türü bozuk).
fn int_or0(v: &Json) -> Result<i64, Raised> {
    match v {
        Json::Null => Ok(0),
        Json::Int(i) => Ok(*i),
        _ => Err(Raised("TypeError".into())),
    }
}

fn float_or0(v: &Json) -> Result<f64, Raised> {
    match v {
        Json::Null => Ok(0.0),
        Json::Int(i) => Ok(*i as f64),
        Json::Float(f) => Ok(*f),
        _ => Err(Raised("TypeError".into())),
    }
}

/// `_summary(samples)`.
fn summary(rows: &[Row]) -> Result<Json, Raised> {
    summary_of(rows).map(|(j, _, _)| j)
}

/// [`summary`] + `(rss_max_kib, cpu_avg)` sayıları.
pub(crate) fn summary_of(rows: &[Row]) -> Result<(Json, i64, f64), Raised> {
    if rows.is_empty() {
        return Ok((
            obj(vec![
                ("rss_max_kib", Json::Int(0)),
                ("cpu_avg", Json::Float(0.0)),
                ("io_r", Json::Int(0)),
                ("io_w", Json::Int(0)),
                ("n", Json::Int(0)),
            ]),
            0,
            0.0,
        ));
    }
    let mut rss = i64::MIN;
    let mut cpu = 0.0f64;
    let (mut r_lo, mut r_hi, mut w_lo, mut w_hi) = (i64::MAX, i64::MIN, i64::MAX, i64::MIN);
    for r in rows {
        rss = rss.max(int_or0(&r[2])?);
        cpu += float_or0(&r[3])?;
        let (ir, iw) = (int_or0(&r[4])?, int_or0(&r[5])?);
        r_lo = r_lo.min(ir);
        r_hi = r_hi.max(ir);
        w_lo = w_lo.min(iw);
        w_hi = w_hi.max(iw);
    }
    let n = rows.len();
    let avg = py_round(cpu / n as f64, 2);
    Ok((
        obj(vec![
            ("rss_max_kib", Json::Int(rss)),
            ("cpu_avg", Json::Float(avg)),
            ("io_r", Json::Int((r_hi - r_lo).max(0))),
            ("io_w", Json::Int((w_hi - w_lo).max(0))),
            ("n", Json::Int(n as i64)),
        ]),
        rss,
        avg,
    ))
}

/// `query(name, since, limit)` gövdesi (`rows` artan `ts` sırasında).
pub fn query_body(rows: &[Row]) -> Result<Json, Raised> {
    let samples = rows
        .iter()
        .map(|r| {
            obj(KEYS
                .iter()
                .zip(r.iter())
                .map(|(k, v)| (*k, v.clone()))
                .collect())
        })
        .collect();
    Ok(obj(vec![
        ("ok", Json::Bool(true)),
        ("samples", Json::Array(samples)),
        ("summary", summary(rows)?),
    ]))
}

fn error(msg: &str) -> Reply {
    ok_reply(obj(vec![
        ("ok", Json::Bool(false)),
        ("error", Json::from(msg)),
    ]))
}

/// `GET /api/ucli/metrics`.
pub fn plan_metrics(ctx: &Ctx<'_>, raw_query: &str) -> Reply {
    let name = q(raw_query, "name");
    if name.is_empty() {
        return error("name gerekli");
    }
    let s = q(raw_query, "since");
    let l = q(raw_query, "limit");
    // `float(one("since") or 0)`, `int(one("limit") or 500)`: ikisi tek `try`
    let since = if s.is_empty() {
        Some(0.0)
    } else {
        parse_float(&s)
    };
    let limit = if l.is_empty() {
        Some(500)
    } else {
        parse_int(&l).map(|p| p.saturating_i64())
    };
    let (Some(since), Some(limit)) = (since, limit) else {
        return error("since/limit sayı olmalı");
    };
    let limit = limit.clamp(1, MAX_LIMIT);
    let rows = ctx.env.metrics_samples(&name, since, limit);
    match query_body(&rows) {
        Ok(b) => ok_reply(b),
        Err(r) => raised(r),
    }
}

/// `GET /api/ucli/metrics/sessions`: `{ok, sessions:[{name,last_ts,n}]}` (son örnek zamanına göre azalan).
pub fn plan_metrics_sessions(ctx: &Ctx<'_>) -> Reply {
    let sessions = ctx
        .env
        .metrics_sessions()
        .into_iter()
        .map(|(name, last, n)| obj(vec![("name", name), ("last_ts", last), ("n", n)]))
        .collect();
    ok_reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("sessions", Json::Array(sessions)),
    ]))
}
