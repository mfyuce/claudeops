//! Dilim 78: `POST /api/steward/tour` = py `run_tour(force=True, items=None)`. Maddeler o anki görünümlerden toplanır; madde yoksa da tur
//! gider (kullanıcı bilerek istedi). Tick'in tur aşamasından farkı Python'daki gibi: `skip_seen`, `open_work`, `claim_check` ve
//! blokaj sayaçları yok. Beyin açma + gönderim tick'in kullandığı [`Effects::run_tour`].
//!
//! Çağıran (`cops-stewardd` ana döngüsü) kimliğin tick kilidini tutar ve motorun sahibi olduğunu denetler.
use crate::apply::Effects;
use crate::callers::CwdResolver;
use crate::reader::Reader;
use crate::shadow::{collect_views, Sources};
use crate::storewrite::StoreWriter;
use crate::todofs::TodoFs;
use cops_steward_core::prompts::{cut_tour_items, mark_ask_seen};
use cops_steward_core::pyc;
use cops_steward_core::tour::{review_items, TourInput};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

type Doc = Map<String, Value>;

/// `state[key]` (ad -> zaman).
fn times(state: &Doc, key: &str) -> IndexMap<String, f64> {
    let m = state.get(key).and_then(Value::as_object);
    m.into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_f64()?)))
        .collect()
}

fn items(reader: &Reader, src: &mut dyn Sources, sid: &str, now: f64) -> Result<Vec<Doc>, String> {
    let settings = reader.settings()?;
    let cfg = reader.config(&settings, sid)?;
    let projects = reader.projects(sid)?;
    let state = reader.state(sid)?;
    let index = reader.ownership_index(&settings)?;
    let world = reader.world(sid, &cfg, &index, &state, None);
    let views = collect_views(src, &world, now)?.views;
    let resolver = CwdResolver::snapshot(reader.state_root()).map_err(|e| e.to_string())?;
    let cwd_of = resolver.as_fn();
    let fs = TodoFs::new(&projects, &cwd_of);
    let ready = fs.ready_check();
    let questions = reader.questions(sid)?;
    let engine_view: Vec<_> = cops_steward_core::tbd::engine_view(&questions)
        .into_iter()
        .cloned()
        .collect();
    let pending = state.get("ho_pending").and_then(Value::as_object);
    let skip: BTreeSet<String> = pending
        .into_iter()
        .flatten()
        .map(|(k, _)| k.clone())
        .collect();
    let found = review_items(TourInput {
        views: &views,
        projects: &projects,
        cfg: &cfg,
        now,
        questions: &engine_view,
        ideas: &reader.ideas(sid)?,
        skip: &skip,
        last_directive_at: &times(&state, "last_directive_at"),
        reviewed_at: &times(&state, "reviewed_at"),
        world: Some(&world),
        skip_seen: &Doc::new(),
        sigs_out: None,
        open_work: None,
        claim_check: None,
        state: &state,
        ready_check: Some(&ready),
    })
    .map_err(|e| format!("review_items: {e:?}"))?;
    // py: `off`ta kesilmez (tavanlar yalnız zamanlı turda)
    Ok(match cfg.ask_gate.as_str() {
        "off" => found,
        gate => cut_tour_items(&found, gate),
    })
}

/// Yanıt `run_tour`unki; maddeler toplanamazsa beyin açılmadan `ok: false`.
pub fn manual_tour(
    reader: &Reader,
    src: &mut dyn Sources,
    fx: &mut dyn Effects,
    sid: &str,
    clock: &dyn Fn() -> f64,
) -> Value {
    let now = clock();
    let items = match items(reader, src, sid, now) {
        Ok(i) => i,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    fx.remote_tick_begin(now);
    let res = fx.run_tour(&Value::Array(
        items.iter().cloned().map(Value::Object).collect(),
    ));
    fx.remote_tick_end(clock());
    // zamanlayıcının turu `plan_tick`te sayılır, elle tur burada
    if res.get("ok").is_some_and(pyc::truthy) && items.iter().any(|i| i["kind"] == "ask") {
        let mut bad = None;
        let wrote = StoreWriter::new(reader.state_root(), sid)
            .edit_state(|st| bad = mark_ask_seen(st, &items, clock()).err());
        if bad.is_some() || wrote.is_err() {
            eprintln!("cops-stewardd: {sid}: ask_seen yazılamadı: {bad:?} {wrote:?}");
        }
    }
    res
}
