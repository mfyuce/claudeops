//! `GET /api/ucli/compare?since=` (`py/claudeops/ucli_compare.py`): ucli oturumlarının maliyet + kaynak karşılaştırma
//! tablosu. Günlük taraması (dosya + JSON) [`UcliEnv::compare_files`]te; kaynak sütunları `ucli_metrics.db`den
//! ([`UcliEnv::metrics_samples`]/[`UcliEnv::metrics_sessions`]); birleştirme/toplama burada. Salt okur.

use crate::metrics::{summary_of, MAX_LIMIT};
use crate::{obj, ok_reply, q, raised, Ctx, Raised, Reply};
use cops_providers::cost::py_round;
use cops_state::pycompat::parse_float;
use cops_state::Json;

/// `MIN_RATE_SPAN_S`.
const MIN_RATE_SPAN_S: f64 = 60.0;

/// Tek günlük dosyasının taraması (`_scan`) + maliyeti.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRow {
    pub session: String,
    /// `"claude"` ya da `"other"`.
    pub source: &'static str,
    pub model: String,
    pub tasks: i64,
    pub requests: i64,
    pub wait_s: f64,
    pub span_s: f64,
    /// `in, out, cache_read, cache_write`.
    pub tokens: [i128; 4],
    /// Yalnız `claude`: `usage_cost_usd`.
    pub usd: Option<f64>,
}

/// Çözülmüş kaynak özeti (`_res`): `rss_max_kib, cpu_avg, io_r, io_w, n`.
#[derive(Debug, Clone, PartialEq)]
struct Res {
    json: Json,
    rss: i64,
    cpu: f64,
}

fn tok_json(t: &[i128; 4]) -> Json {
    let j = |v: i128| match i64::try_from(v) {
        Ok(i) => Json::Int(i),
        Err(_) => Json::BigInt(v.to_string()),
    };
    obj(vec![
        ("in", j(t[0])),
        ("out", j(t[1])),
        ("cache_read", j(t[2])),
        ("cache_write", j(t[3])),
    ])
}

fn opt_f(v: Option<f64>) -> Json {
    v.map_or(Json::Null, Json::Float)
}

fn res_of(ctx: &Ctx<'_>, name: &str) -> Result<Option<Res>, Raised> {
    let rows = ctx.env.metrics_samples(name, 0.0, MAX_LIMIT);
    let (s, rss, cpu) = summary_of(&rows)?;
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(Res { json: s, rss, cpu }))
}

struct Out {
    session: String,
    source: &'static str,
    model: String,
    tasks: i64,
    requests: i64,
    wait_s: f64,
    span_s: f64,
    tokens: [i128; 4],
    usd: Option<f64>,
    res: Option<Res>,
}

impl Out {
    fn json(&self) -> Json {
        let per_hour = match self.usd {
            Some(u) if self.span_s >= MIN_RATE_SPAN_S => Some(u * 3600.0 / self.span_s),
            _ => None,
        };
        let per_req = match self.usd {
            Some(u) if self.requests != 0 => Some(u / self.requests as f64),
            _ => None,
        };
        obj(vec![
            ("session", Json::from(self.session.clone())),
            ("source", Json::from(self.source)),
            ("model", Json::from(self.model.clone())),
            ("tasks", Json::Int(self.tasks)),
            ("requests", Json::Int(self.requests)),
            ("wait_s", Json::Float(self.wait_s)),
            ("span_s", Json::Float(self.span_s)),
            ("tokens", tok_json(&self.tokens)),
            ("usd", opt_f(self.usd)),
            ("usd_per_hour", opt_f(per_hour)),
            ("usd_per_request", opt_f(per_req)),
            (
                "res",
                self.res.as_ref().map_or(Json::Null, |r| r.json.clone()),
            ),
        ])
    }
}

struct Agg {
    model: String,
    source: &'static str,
    sessions: i64,
    requests: i64,
    usd: Option<f64>,
    tokens: [i128; 4],
    rss: Vec<i64>,
    cpu: Vec<f64>,
}

fn compare_body(ctx: &Ctx<'_>, since: f64) -> Result<Json, Raised> {
    let env = ctx.env;
    let mut outs: Vec<Out> = Vec::new();
    for f in env.compare_files(since)? {
        let res = res_of(ctx, &f.session)?;
        outs.push(Out {
            session: f.session,
            source: f.source,
            model: f.model,
            tasks: f.tasks,
            requests: f.requests,
            wait_s: f.wait_s,
            span_s: f.span_s,
            tokens: f.tokens,
            usd: f.usd,
            res,
        });
    }
    let seen: Vec<String> = outs.iter().map(|o| o.session.clone()).collect();
    for (name, last_ts, _n) in env.metrics_sessions() {
        let Json::Str(name) = name else { continue };
        let last = match last_ts {
            Json::Int(i) => i as f64,
            Json::Float(f) => f,
            _ => return Err(Raised("TypeError".into())),
        };
        if seen.contains(&name) || (since != 0.0 && last < since) {
            continue;
        }
        let Some(res) = res_of(ctx, &name)? else {
            continue;
        };
        outs.push(Out {
            session: name,
            source: "cli",
            model: String::new(),
            tasks: 0,
            requests: 0,
            wait_s: 0.0,
            span_s: 0.0,
            tokens: [0; 4],
            usd: None,
            res: Some(res),
        });
    }
    let mut aggs: Vec<Agg> = Vec::new();
    for r in &outs {
        let key = if r.model.is_empty() { "?" } else { &r.model };
        let i = match aggs
            .iter()
            .position(|a| a.model == key && a.source == r.source)
        {
            Some(i) => i,
            None => {
                aggs.push(Agg {
                    model: key.to_string(),
                    source: r.source,
                    sessions: 0,
                    requests: 0,
                    usd: None,
                    tokens: [0; 4],
                    rss: Vec::new(),
                    cpu: Vec::new(),
                });
                aggs.len() - 1
            }
        };
        let m = &mut aggs[i];
        m.sessions += 1;
        m.requests += r.requests;
        for k in 0..4 {
            m.tokens[k] += r.tokens[k];
        }
        if let Some(u) = r.usd {
            m.usd = Some(m.usd.unwrap_or(0.0) + u);
        }
        if let Some(res) = &r.res {
            m.rss.push(res.rss);
            m.cpu.push(res.cpu);
        }
    }
    aggs.sort_by(|a, b| {
        let ka = (a.usd.is_none(), -a.usd.unwrap_or(0.0));
        let kb = (b.usd.is_none(), -b.usd.unwrap_or(0.0));
        ka.0.cmp(&kb.0)
            .then(ka.1.partial_cmp(&kb.1).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.model.as_bytes().cmp(b.model.as_bytes()))
    });
    let by_model = aggs
        .iter()
        .map(|m| {
            let per_req = match m.usd {
                Some(u) if m.requests != 0 => Some(u / m.requests as f64),
                _ => None,
            };
            let rss = if m.rss.is_empty() {
                Json::Null
            } else {
                Json::Int(m.rss.iter().sum::<i64>() / m.rss.len() as i64)
            };
            let cpu = if m.cpu.is_empty() {
                Json::Null
            } else {
                Json::Float(py_round(m.cpu.iter().sum::<f64>() / m.cpu.len() as f64, 2))
            };
            obj(vec![
                ("model", Json::from(m.model.clone())),
                ("source", Json::from(m.source)),
                ("sessions", Json::Int(m.sessions)),
                ("requests", Json::Int(m.requests)),
                ("usd", opt_f(m.usd)),
                ("tokens", tok_json(&m.tokens)),
                ("usd_per_request", opt_f(per_req)),
                ("rss_max_kib_avg", rss),
                ("cpu_avg", cpu),
            ])
        })
        .collect();
    Ok(obj(vec![
        ("ok", Json::Bool(true)),
        ("rows", Json::Array(outs.iter().map(Out::json).collect())),
        ("by_model", Json::Array(by_model)),
    ]))
}

/// `GET /api/ucli/compare`.
pub fn plan_compare(ctx: &Ctx<'_>, raw_query: &str) -> Reply {
    let s = q(raw_query, "since");
    let since = if s.is_empty() {
        Some(0.0)
    } else {
        parse_float(&s)
    };
    let Some(since) = since else {
        return ok_reply(obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("since sayı olmalı")),
        ]));
    };
    match compare_body(ctx, since) {
        Ok(b) => ok_reply(b),
        Err(r) => raised(r),
    }
}
