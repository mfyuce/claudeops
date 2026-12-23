//! G7 dilim 45: `GET /api/steward/{projects,cards,list,state}` (web_steward.py `http_projects` / `http_cards` / `http_list` /
//! `http_state`, `summary`, `stewards_summary`, `_project_dict`, `loop_guard_list`; steward.py `load_projects`, `load_cards`,
//! `summarize_projects`, `loop_paused`, `api_error_brief`). Dosya/DB'den okunanlar burada; süreç belleği/canlı tarama/uzak
//! host verisi [`GetPorts`] kapılarından gelir. `cops-steward-core`a BAĞLANMAZ. Her `None` = Python'a.
use crate::getports::{GetPorts, LiveSession};
use crate::lists::{question_views, records, IDEA};
use crate::post::normalize_project;
use crate::resolver::build_ctx;
use crate::store::{self, unsafe_number};
use cops_ep_state::badge::valid_name;
use cops_state::steward_settings::StewardConfig;
use cops_state::{pycompat, Json, Map, StateDocs};
use indexmap::IndexMap;
use std::collections::HashSet;

pub(crate) const PHASES: [&str; 5] = ["idea", "planning", "planned", "paused", "done"];
pub(crate) const ACTIVE_PHASES: [&str; 2] = ["planning", "planned"];
/// `steward.LOOP_MAX`.
const LOOP_MAX: i64 = 8;

// ── Python sayı dönüşümleri (`float(x or 0.0)`, `int(x or 0)`); `None` = Python istisna verir ya da emin olunamaz ──────────

/// `float(v or 0.0)`.
pub(crate) fn or_float(v: Option<&Json>) -> Option<f64> {
    match v {
        None => Some(0.0),
        Some(j) if !j.truthy() => Some(0.0),
        Some(Json::Int(i)) => Some(*i as f64),
        Some(Json::Float(f)) if f.is_finite() => Some(*f),
        Some(Json::Bool(true)) => Some(1.0),
        Some(Json::Str(t)) => pycompat::parse_float(t).filter(|f| f.is_finite()),
        Some(_) => None,
    }
}

/// `int(v or 0)`.
pub(crate) fn or_int(v: Option<&Json>) -> Option<i64> {
    match v {
        None => Some(0),
        Some(j) if !j.truthy() => Some(0),
        Some(Json::Int(i)) => Some(*i),
        Some(Json::Float(f)) if f.is_finite() && f.abs() < 9.0e18 => Some(f.trunc() as i64),
        Some(Json::Bool(true)) => Some(1),
        Some(Json::Str(t)) => pycompat::parse_int(t)?.as_i64(),
        Some(_) => None,
    }
}

/// `list(v or [])`.
fn or_list(v: Option<&Json>) -> Option<Vec<Json>> {
    match v {
        None => Some(vec![]),
        Some(j) if !j.truthy() => Some(vec![]),
        Some(Json::Array(a)) => Some(a.clone()),
        Some(_) => None,
    }
}

fn s(v: &str) -> Json {
    Json::from(v)
}

fn doc(v: Option<Json>) -> Option<Map> {
    match v {
        Some(Json::Object(m)) if !unsafe_number(&Json::Object(m.clone())) => Some(m),
        Some(Json::Object(_)) => None,
        _ => Some(Map::new()),
    }
}

/// `sw.load_state(sid)`: nesne değilse `{}`.
pub(crate) fn load_state(docs: &StateDocs, sid: &str) -> Option<Map> {
    doc(store::load(
        docs,
        &store::root(docs, sid).join("state.json"),
    )?)
}

// ── projeler / kartlar ───────────────────────────────────────────────────────────────────────────────────────────────

/// `sw.load_projects(sid)` + `asdict`: ad -> alan nesnesi (dosya sırası).
pub(crate) fn load_projects(docs: &StateDocs, sid: &str) -> Option<IndexMap<String, Map>> {
    let raw = store::load(docs, &store::root(docs, sid).join("projects.json"))?;
    if raw.as_ref().is_some_and(unsafe_number) {
        return None;
    }
    let mut out = IndexMap::new();
    let Some(Json::Object(m)) = raw else {
        return Some(out);
    };
    for (name, d) in &m {
        let Some(d) = d.as_object() else { continue };
        if !valid_name(name) {
            continue;
        }
        out.insert(name.clone(), normalize_project(name, d)?);
    }
    Some(out)
}

fn cards_dir(docs: &StateDocs) -> std::path::PathBuf {
    docs.dir().join("steward").join("cards")
}

/// `sw.load_card(name)`: `Some(None)` = kart yok (ya da nesne değil).
pub(crate) fn load_card(docs: &StateDocs, name: &str) -> Option<Option<Map>> {
    let path = cards_dir(docs).join(format!("{name}.json"));
    match store::load(docs, &path)? {
        Some(c @ Json::Object(_)) => {
            if unsafe_number(&c) {
                return None;
            }
            let Json::Object(m) = c else { unreachable!() };
            Some(Some(m))
        }
        _ => Some(None),
    }
}

/// `sw.load_cards()`: ad sırasıyla, nesne olmayan kart atlanır.
pub(crate) fn load_cards(docs: &StateDocs) -> Option<IndexMap<String, Map>> {
    let mut out = IndexMap::new();
    let Ok(rd) = std::fs::read_dir(cards_dir(docs)) else {
        return Some(out);
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    for fname in names {
        let Some(stem) = fname.strip_suffix(".json") else {
            continue;
        };
        if !valid_name(stem) {
            continue;
        }
        if let Some(c) = load_card(docs, stem)? {
            out.insert(stem.to_string(), c);
        }
    }
    Some(out)
}

/// `_project_dict(p, running, cards)`.
fn project_dict(row: &Map, running: Option<&HashSet<String>>, card: Option<&Map>) -> Option<Json> {
    let name = row.get("name").and_then(Json::as_str).unwrap_or_default();
    let mut d = row.clone();
    if let Some(r) = running {
        d.insert("running".into(), Json::Bool(r.contains(name)));
    }
    let empty = Map::new();
    let card = card.unwrap_or(&empty);
    d.insert(
        "next_step".into(),
        Json::Str(pycompat::str_or_empty(card.get("next_step"))),
    );
    d.insert(
        "card_updated_at".into(),
        Json::Float(or_float(card.get("updated_at"))?),
    );
    Some(Json::Object(d))
}

/// `_project_dict(p)` (kartı tek dosyadan: `sw.load_card(p.name)`), `running` anahtarı YOK.
pub(crate) fn project_dict_single(docs: &StateDocs, row: &Map) -> Option<Json> {
    let name = row.get("name").and_then(Json::as_str).unwrap_or_default();
    let card = load_card(docs, name)?;
    project_dict(row, None, card.as_ref())
}

pub fn projects(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let cards = load_cards(docs)?;
    let rows = load_projects(docs, &sid)?;
    let mut out = Vec::new();
    for (n, row) in &rows {
        out.push(project_dict(row, None, cards.get(n))?);
    }
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("projects", Json::Array(out)),
    ]))
}

pub fn cards(docs: &StateDocs, ports: &dyn GetPorts, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let rows = load_projects(docs, &sid)?;
    let cards = load_cards(docs)?;
    let list: Vec<Json> = cards
        .iter()
        .map(|(n, c)| {
            let mut c = c.clone();
            c.insert("name".into(), s(n));
            Json::Object(c)
        })
        .collect();
    let mut missing: Vec<&String> = rows
        .iter()
        .filter(|(n, p)| {
            let ph = p.get("phase").and_then(Json::as_str).unwrap_or_default();
            ACTIVE_PHASES.contains(&ph) && !cards.contains_key(*n)
        })
        .map(|(n, _)| n)
        .collect();
    missing.sort();
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("cards", Json::Array(list)),
        (
            "missing",
            Json::Array(missing.into_iter().map(|n| s(n)).collect()),
        ),
        ("busy", Json::Bool(ports.cards_busy()?)),
    ]))
}

// ── özet ─────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `sw.loop_paused(st, now)`.
fn loop_paused(st: &Map, now: f64) -> Option<Vec<Json>> {
    let guard = or_object(st.get("loop_guard"))?;
    let mut keys: Vec<&String> = guard.keys().collect();
    keys.sort();
    let mut out = Vec::new();
    for key in keys {
        let Some(r) = guard[key.as_str()].as_object() else {
            continue;
        };
        if or_float(r.get("until"))? > now {
            let (kind, name) = key.split_once('|').unwrap_or((key.as_str(), ""));
            let until = or_float(r.get("until"))?;
            out.push(store::object([
                ("kind", s(kind)),
                ("name", s(name)),
                ("until", Json::Float(until)),
            ]));
        }
    }
    Some(out)
}

/// `dict(v or {})`: sözlük olmayan doğru değer Python'da istisna.
fn or_object(v: Option<&Json>) -> Option<Map> {
    match v {
        None => Some(Map::new()),
        Some(j) if !j.truthy() => Some(Map::new()),
        Some(Json::Object(m)) => Some(m.clone()),
        Some(_) => None,
    }
}

/// `sw.api_error_brief(st)`.
fn api_error_brief(st: &Map) -> Option<Vec<Json>> {
    let errs = or_object(st.get("api_err"))?;
    let mut keys: Vec<&String> = errs.keys().collect();
    keys.sort();
    let mut out = Vec::new();
    for name in keys {
        let Some(r) = errs[name.as_str()].as_object() else {
            continue;
        };
        out.push(store::object([
            ("name", s(name)),
            ("since", Json::Float(or_float(r.get("since"))?)),
            ("nudges", Json::Int(or_int(r.get("nudges"))?)),
            (
                "gave_up",
                Json::Bool(r.get("gave_up").is_some_and(Json::truthy)),
            ),
        ]));
    }
    Some(out)
}

/// `loop_guard_list(sid)`.
fn loop_guard_list(st: &Map, now: f64) -> Option<Vec<Json>> {
    let guard = or_object(st.get("loop_guard"))?;
    let mut keys: Vec<&String> = guard.keys().collect();
    keys.sort();
    let mut out = Vec::new();
    for key in keys {
        let Some(r) = guard[key.as_str()].as_object() else {
            continue;
        };
        let (kind, name) = key.split_once('|').unwrap_or((key.as_str(), ""));
        let until = or_float(r.get("until"))?;
        let n = or_int(r.get("n"))?;
        if until <= now && n < LOOP_MAX / 2 {
            continue;
        }
        out.push(store::object([
            ("key", s(key)),
            ("kind", s(kind)),
            ("name", s(name)),
            ("n", Json::Int(n)),
            ("max", Json::Int(LOOP_MAX)),
            ("first", Json::Float(or_float(r.get("first"))?)),
            ("until", Json::Float(until)),
            ("paused", Json::Bool(until > now)),
        ]));
    }
    Some(out)
}

fn status_is(row: &Map, want: &str) -> bool {
    row.get("status")
        .is_some_and(|v| v.py_eq(&Json::from(want)))
}

/// `summary(running_names=None, sid)` (5 sn önbelleği yok: her istek taze, Python'un önbelleği en çok 5 sn bayat olabilir).
fn summary(
    docs: &StateDocs,
    ports: &dyn GetPorts,
    sid: &str,
    cfg: &StewardConfig,
    projects: &IndexMap<String, Map>,
) -> Option<Map> {
    let rt = ports.runtime(sid)?;
    let state = load_state(docs, sid)?;
    let root = store::root(docs, sid);
    let questions = question_views(store::load(docs, &root.join("questions.json"))?)?;
    let ideas = records(store::load(docs, &root.join("ideas.json"))?, IDEA)?;
    let brain = cfg.str_of("brain_name").to_string();
    let brain_running = ports.brain_running(&brain)?;
    let mut counts: IndexMap<String, i64> = PHASES.iter().map(|p| (p.to_string(), 0)).collect();
    for p in projects.values() {
        let ph = p.get("phase").and_then(Json::as_str).unwrap_or("planned");
        *counts.entry(ph.to_string()).or_insert(0) += 1;
    }
    let mut v = Map::new();
    v.insert(
        "enabled".into(),
        cfg.get("enabled").cloned().unwrap_or(Json::Null),
    );
    v.insert(
        "mode".into(),
        cfg.get("mode").cloned().unwrap_or(Json::Null),
    );
    v.insert(
        "tick_seconds".into(),
        cfg.get("tick_seconds").cloned().unwrap_or(Json::Null),
    );
    v.insert(
        "projects".into(),
        Json::Object(counts.into_iter().map(|(k, n)| (k, Json::Int(n))).collect()),
    );
    v.insert(
        "open_questions".into(),
        Json::Int(questions.iter().filter(|q| status_is(q, "open")).count() as i64),
    );
    v.insert(
        "ideas_new".into(),
        Json::Int(ideas.iter().filter(|i| status_is(i, "new")).count() as i64),
    );
    v.insert(
        "pending_items".into(),
        Json::Int(or_int(state.get("pending_items"))?),
    );
    v.insert("last_tick".into(), Json::Object(rt.last_tick.clone()));
    let tour = match state.get("last_tour") {
        Some(t) if t.truthy() => t.clone(),
        _ => Json::Float(0.0),
    };
    v.insert("last_tour".into(), tour);
    v.insert(
        "brain".into(),
        store::object([("name", s(&brain)), ("running", Json::Bool(brain_running))]),
    );
    v.insert(
        "recent".into(),
        Json::Array(rt.recent.iter().take(5).cloned().collect()),
    );
    if !rt.conflicts.is_empty() {
        v.insert(
            "ownership_conflicts".into(),
            Json::Array(rt.conflicts.clone()),
        );
    }
    let api = api_error_brief(&state)?;
    if !api.is_empty() {
        v.insert("api_errors".into(), Json::Array(api));
    }
    let paused = loop_paused(&state, ports.now())?;
    if !paused.is_empty() {
        v.insert("loop_paused".into(), Json::Array(paused));
    }
    Some(v)
}

/// `http_list()`: `steward_ids()` için hafif özetler. Bir kimliğin özeti Python'da istisna verirse satır atlanır (+ tanı
/// kaydı); burada o durum Python'a bırakılır.
pub fn list(docs: &StateDocs, ports: &dyn GetPorts) -> Option<Json> {
    let settings = store::settings(docs)?;
    let mut rows = Vec::new();
    for sid in settings.steward_ids() {
        let cfg = settings.steward_config(&sid).ok()?;
        let projects = load_projects(docs, &sid)?;
        let sm = summary(docs, ports, &sid, &cfg, &projects)?;
        let counts = sm["projects"].as_object()?;
        let total: i64 = counts.values().filter_map(Json::as_i64).sum();
        let mut row = Map::new();
        row.insert("id".into(), s(&sid));
        row.insert(
            "label".into(),
            cfg.get("label").cloned().unwrap_or(Json::Null),
        );
        for k in ["enabled", "mode", "projects"] {
            row.insert(k.into(), sm[k].clone());
        }
        row.insert("project_count".into(), Json::Int(total));
        for k in ["open_questions", "ideas_new", "pending_items", "brain"] {
            row.insert(k.into(), sm[k].clone());
        }
        for k in ["ownership_conflicts", "api_errors"] {
            if let Some(v) = sm.get(k).filter(|v| v.truthy()) {
                row.insert(k.into(), v.clone());
            }
        }
        if cfg.str_of("role") != "steward" {
            row.insert("role".into(), s(cfg.str_of("role")));
        }
        rows.push(Json::Object(row));
    }
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("stewards", Json::Array(rows)),
    ]))
}

// ── state ────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `(p.priority, p.name)` sıralama anahtarı; sayı olmayan öncelik Python'da `TypeError` (ya da karma tür) = `None`.
fn priority_key(row: &Map) -> Option<f64> {
    match row.get("priority")? {
        Json::Int(i) if i.abs() < (1 << 53) => Some(*i as f64),
        Json::Float(f) if f.is_finite() => Some(*f),
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

fn str_field(m: &Map, k: &str) -> String {
    pycompat::str_or_empty(m.get(k))
}

pub fn state(docs: &StateDocs, ports: &dyn GetPorts, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let settings = store::settings(docs)?;
    let cfg = settings.steward_config(&sid).ok()?;
    let projects = load_projects(docs, &sid)?;
    let live = ports.live()?;
    let remote = ports.remote_running(&sid)?;
    if live
        .iter()
        .map(|l| l.name.as_str())
        .chain(remote.iter().filter_map(|r| r.get("name")?.as_str()))
        .any(|n| n.contains('\n'))
    {
        return None;
    }
    let cx = build_ctx(docs, &sid)?;
    let phosts: IndexMap<String, String> = projects
        .iter()
        .map(|(n, p)| (n.clone(), str_field(p, "host")))
        .collect();
    let mut remote_names = Vec::new();
    for r in &remote {
        remote_names.push(str_field(r.as_object()?, "name"));
    }
    let live_names: Vec<String> = live.iter().map(|l| l.name.clone()).collect();
    let running = cx.running_names(&live_names, &phosts, &remote_names)?;
    let cards = load_cards(docs)?;
    let root = store::root(docs, &sid);
    let all_q = question_views(store::load(docs, &root.join("questions.json"))?)?;
    let mut questions = Vec::new();
    for mut q in all_q.into_iter().filter(|q| status_is(q, "open")) {
        let host = cx.host_of(&str_field(&q, "project"));
        if !host.is_empty() {
            q.insert("host".into(), s(&host));
        }
        questions.push(Json::Object(q));
    }
    // proje adı -> {name, host}: panelde proje satırından terminali açmak için
    let mut session_of: IndexMap<String, (String, String)> = IndexMap::new();
    for l in &live {
        if let Some(p) = cx.project_for_session(&l.name)? {
            if !session_of.contains_key(&p) && cx.name_host_in(&l.name, &phosts).is_empty() {
                session_of.insert(p, (l.name.clone(), String::new()));
            }
        }
    }
    for r in &remote {
        let r = r.as_object()?;
        let name = str_field(r, "name");
        if let Some(p) = cx.project_for_session(&name)? {
            if !session_of.contains_key(&p) {
                let mut host = str_field(r, "host");
                if host.is_empty() {
                    host = cx.host_of(&p);
                }
                session_of.insert(p, (name, host));
            }
        }
    }
    let rt = ports.runtime(&sid)?;
    let state_doc = load_state(docs, &sid)?;
    let mut order: Vec<(&String, &Map, f64)> = Vec::new();
    for (n, p) in &projects {
        order.push((n, p, priority_key(p)?));
    }
    order.sort_by(|a, b| {
        a.2.partial_cmp(&b.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(b.0))
    });
    let by = match &rt.idle_why {
        Json::Object(m) => or_object(m.get("by"))?,
        _ => Map::new(),
    };
    let at = match &rt.idle_why {
        Json::Object(m) => m.get("at").filter(|v| v.truthy()).cloned(),
        _ => None,
    }
    .unwrap_or(Json::Float(0.0));
    let mut plist = Vec::new();
    for (n, p, _) in order {
        let Json::Object(mut d) = project_dict(p, Some(&running), cards.get(n))? else {
            unreachable!()
        };
        if let Some(t) = ports.open_tbd(&sid, n) {
            d.insert("open_tbd".into(), Json::Int(t));
        }
        if let Some(w) = ports.open_work(&sid, n) {
            d.insert("open_todo".into(), Json::Int(w));
        }
        if let Some((name, host)) = session_of.get(n) {
            d.insert(
                "session".into(),
                store::object([("name", s(name)), ("host", s(host))]),
            );
        }
        if let Some(why) = by.get(n).filter(|v| v.truthy()) {
            let Json::Object(mut w) = why.clone() else {
                return None; // `dict(why_, at=..)` başka türde istisna
            };
            w.insert("at".into(), at.clone());
            d.insert("why".into(), Json::Object(w));
        }
        plist.push(Json::Object(d));
    }
    let summ = summary(docs, ports, &sid, &cfg, &projects)?;
    let mut out = Map::new();
    out.insert("ok".into(), Json::Bool(true));
    out.insert("config".into(), cfg.to_json());
    out.insert("summary".into(), Json::Object(summ));
    out.insert(
        "pending".into(),
        Json::Array(or_list(state_doc.get("pending_list"))?),
    );
    out.insert("projects".into(), Json::Array(plist));
    let mut running_rows: Vec<Json> = live.iter().map(live_row).collect();
    running_rows.extend(remote.iter().cloned());
    out.insert("running".into(), Json::Array(running_rows));
    out.insert("questions".into(), Json::Array(questions));
    let new_ideas: Vec<Json> = records(store::load(docs, &root.join("ideas.json"))?, IDEA)?
        .into_iter()
        .filter(|i| status_is(i, "new"))
        .map(Json::Object)
        .collect();
    out.insert("ideas".into(), Json::Array(new_ideas));
    out.insert("recent".into(), Json::Array(rt.recent.clone()));
    out.insert(
        "loop_guard".into(),
        Json::Array(loop_guard_list(&state_doc, ports.now())?),
    );
    if let Some(Json::Object(sd)) = state_doc.get("shutdown").filter(|v| v.truthy()) {
        let mut items = Map::new();
        for (n, i) in or_object(sd.get("items"))? {
            let Json::Object(i) = i else { continue };
            items.insert(
                n,
                store::object([
                    ("stage", i.get("stage").cloned().unwrap_or(Json::Null)),
                    (
                        "blocked",
                        i.get("blocked").cloned().unwrap_or_else(|| s("")),
                    ),
                ]),
            );
        }
        out.insert(
            "shutdown".into(),
            store::object([
                ("started", sd.get("started").cloned().unwrap_or(Json::Null)),
                ("done", sd.get("done").cloned().unwrap_or(Json::Null)),
                (
                    "cancelled",
                    Json::Bool(sd.get("cancelled").is_some_and(Json::truthy)),
                ),
                ("left_paused", Json::Array(or_list(sd.get("left_paused"))?)),
                ("items", Json::Object(items)),
            ]),
        );
    }
    let mut hosts: Vec<String> = phosts.values().filter(|h| !h.is_empty()).cloned().collect();
    if !hosts.is_empty() {
        hosts.sort();
        hosts.dedup();
        out.insert("remote_hosts".into(), ports.remote_health(&hosts)?);
    }
    Some(Json::Object(out))
}

fn live_row(l: &LiveSession) -> Json {
    store::object([
        ("name", s(&l.name)),
        ("cwd", s(&l.cwd)),
        ("cli", s(&l.cli)),
        ("model", l.model.as_deref().map_or(Json::Null, Json::from)),
    ])
}
