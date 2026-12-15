//! C8d dilim 12: Python `_tick_once_inner`in ÖN adımlarından, durumu YAZANLAR: `_maintain_owned` (tohumsuz yol), `_sync_tbd_questions`,
//! `_check_outcomes`. Gölge tick'te çalışmaz; yalnız kilidi tutan + `--apply` açık kimlikte [`crate::tickloop::live_tick`] kancası olarak
//! (`shadow::shadow_tick_prep`) görünümler kurulunca, planlamadan ÖNCE koşar (Python sırası). `_replay_journal` YOK: `engine::precheck`
//! açık `act_journal` varken Rust'ın tick almasını zaten reddeder (Python bitirir). `_maintain_manual_hold` ARTIK burada (1b); `_maintain_manual_adopt` (boşta doğrulaması `Sources::idle_confirmed`) ve
//! `owned_seed.request` tohumlaması da burada.
use crate::shadow::PreCtx;
use crate::storewrite::{Hex, StoreWriter};
use crate::todofs::TodoFs;
use cops_state::Json;
use cops_steward_core::store::{AddKind, Ask, Reply};
use serde_json::Value;

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// Dönen: durum dosyaları (state/questions) değişti mi (çağıran dünyayı yeniden okur).
pub fn run_pre_steps(
    store: &StoreWriter,
    ctx: &PreCtx,
    notify: &mut dyn FnMut(&str) -> bool,
    hex: Hex,
) -> bool {
    let mut dirty = false;
    let mut world = ctx.world.clone(); // py: her adım `world.owned`ı güncel kayıtla yeniden kurar
    let refresh = |w: &mut cops_steward_core::types::World| {
        if let Ok(st) = store.reader().state(&ctx.cfg.sid) {
            if let Some(o) = st.get("owned").and_then(Value::as_object) {
                w.owned = o
                    .iter()
                    .map(|(k, v)| (k.clone(), crate::storewrite::py_str(v)))
                    .collect();
            }
        }
    };
    // 1) _maintain_owned
    let seeding = store.seed_pending();
    if let Ok(Some(changes)) = store.owned_step(ctx.views, ctx.world, ctx.projects) {
        dirty |= !changes.is_empty() || seeding;
        if !changes.is_empty() || seeding {
            refresh(&mut world);
        }
        for c in changes {
            store.log(
                "owned",
                vec![
                    ("project", Json::from(c.project.as_str())),
                    ("name", Json::from(c.name.as_str())),
                    ("how", Json::from(c.how.as_str())),
                    (
                        "sessions",
                        Json::Array(c.sessions.iter().map(|s| Json::from(s.as_str())).collect()),
                    ),
                ],
                ctx.now,
            );
        }
    }
    // 1a) _maintain_manual_adopt
    let fs0 = TodoFs::new(ctx.projects, ctx.cwd_of);
    let gated = |p: &str| fs0.open_work_gated(p);
    if let Ok((_, done, dry, reverts)) = store.adopt_step(
        ctx.views,
        &world,
        ctx.projects,
        ctx.now,
        &ctx.cfg.mode,
        ctx.cfg.drain,
        &gated,
        ctx.idle_confirmed,
    ) {
        for r in &reverts {
            store.log(
                "manual_adopt_reverted",
                vec![
                    ("project", Json::from(r.project.as_str())),
                    ("session", Json::from(r.session.as_str())),
                    ("question_id", Json::from(r.question_id.as_str())),
                    ("untracked", Json::from(r.untracked)),
                ],
                ctx.now,
            );
            dirty = true;
        }
        for a in &dry {
            let detail: String = match a.payload.get("text") {
                Some(Value::String(t)) => t.chars().take(200).collect(),
                _ => String::new(),
            };
            let mut f: Vec<(&str, Json)> = vec![
                ("name", Json::from(a.name.as_str())),
                ("reason", Json::from(a.reason.as_str())),
                ("detail", Json::from(detail.as_str())),
            ];
            if let Some(q) = a
                .payload
                .get("question_id")
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            {
                f.push(("question_id", jv(q)));
            }
            store.log(&format!("would:{}", a.kind), f, ctx.now);
        }
        for a in &done {
            let p = &a.payload;
            let get = |k: &str| p.get(k).cloned().unwrap_or(Value::Null);
            let s_of = |k: &str| get(k).as_str().unwrap_or("").to_string();
            let project = s_of("project");
            let prev = s_of("prev");
            store.log(
                "owned",
                vec![
                    ("project", Json::from(project.as_str())),
                    ("name", Json::from(a.name.as_str())),
                    ("how", Json::from("auto_adopt")),
                    ("prev", jv(&get("prev"))),
                ],
                ctx.now,
            );
            let fields: Vec<(&str, Json)> = p.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
            store.log("manual_adopt", fields, ctx.now);
            for qid in p
                .get("question_ids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(qid) = qid.as_str() else { continue };
                let reply = Reply {
                    question_id: qid,
                    answer: cops_steward_core::consts_gen::OWNED_AUTO_ADOPT_ANSWER,
                    by: "motor",
                    only_open: true,
                    prefix: "",
                };
                if let Ok(Some(_)) = store.answer_question(reply, ctx.now, hex) {
                    let _ = store.mark_delivered(qid, ctx.now);
                }
            }
            let host = ctx
                .projects
                .get(&project)
                .map(|p| p.host.as_str())
                .unwrap_or("");
            let text = cops_steward_core::world::manual_adopt_notice(
                &project,
                &prev,
                &a.name,
                get("open_work").as_i64().unwrap_or(0),
                &ctx.cfg.sid,
                &ctx.cfg.lang,
            );
            notify(&format!(
                "{} {}",
                cops_steward_core::notify::ask_prefix(&project, &ctx.cfg.sid, host),
                text
            ));
            dirty = true;
        }
    }
    if dirty {
        refresh(&mut world);
    }
    // 1b) _maintain_manual_hold (adopt Python'da kalır: süreç/transkript boşta doğrulaması ister)
    if let Ok((asks, resolved)) =
        store.hold_step(ctx.views, &world, ctx.projects, ctx.now, &ctx.cfg.lang)
    {
        for r in &resolved {
            if r.adopt {
                if let Ok(Some(prev)) = store.record_owned(&r.project, &r.session) {
                    store.log(
                        "owned",
                        vec![
                            ("project", Json::from(r.project.as_str())),
                            ("name", Json::from(r.session.as_str())),
                            ("how", Json::from("owner_answer")),
                            ("prev", Json::from(prev.as_str())),
                        ],
                        ctx.now,
                    );
                }
            }
            let _ = store.mark_delivered(&r.question_id, ctx.now);
            store.log(
                "manual_hold_answer",
                vec![
                    ("question_id", Json::from(r.question_id.as_str())),
                    ("project", Json::from(r.project.as_str())),
                    ("session", Json::from(r.session.as_str())),
                    ("adopt", Json::from(r.adopt)),
                ],
                ctx.now,
            );
            dirty = true;
        }
        dirty |= !asks.is_empty();
        let opts = serde_json::json!(["evet", "hayır"]);
        for a in &asks {
            let ask = Ask {
                project: &a.project,
                text: &a.text,
                source: cops_steward_core::consts_gen::OWNED_ADOPT_SOURCE,
                options: &opts,
                routine: false,
                detail: "",
            };
            let Ok((q, kind)) = store.add_question_ex(ask, ctx.now, hex) else {
                continue;
            };
            store.log(
                "manual_hold_ask",
                vec![
                    ("project", Json::from(a.project.as_str())),
                    ("session", Json::from(a.session.as_str())),
                    ("id", Json::from(q.id.as_str())),
                    ("outcome", Json::from(kind.as_str())),
                ],
                ctx.now,
            );
            if matches!(kind, AddKind::New | AddKind::Promoted) && q.status == "open" {
                let host = ctx
                    .projects
                    .get(&q.project)
                    .map(|p| p.host.as_str())
                    .unwrap_or("");
                let text = format!(
                    "{} {}\n→ {}",
                    cops_steward_core::notify::ask_prefix(&q.project, &ctx.cfg.sid, host),
                    q.text,
                    cops_steward_core::notify::ask_hint(&q.id, &ctx.cfg.sid)
                );
                notify(&text);
            }
        }
    }
    // 2) _sync_tbd_questions (hata tick'i düşürmez)
    let fs = TodoFs::new(ctx.projects, ctx.cwd_of);
    let first = store.reader().questions(&ctx.cfg.sid).unwrap_or_default();
    let names: Vec<String> = ctx.projects.keys().cloned().collect();
    let docs =
        cops_steward_core::tbd::sync_docs(&names, &|n| fs.doc_text(n, "TOBEDECIDED.md"), &first);
    if let Ok(n) = store.sync_tbd(&docs, ctx.now, hex) {
        if n > 0 {
            dirty = true;
            store.log(
                "tbd_questions_added",
                vec![("count", Json::from(n as i64))],
                ctx.now,
            );
        }
    }
    // 2b) TBD biçim okuyucusu (anahtar `front_tbd_formats`, varsayılan KAPALI; kapalıyken hiçbir şey olmaz)
    if store.tbd_fmt_enabled() {
        if let Ok(n) = store.sync_tbd_fmt(&docs, ctx.now, hex) {
            if n > 0 {
                dirty = true;
                store.log(
                    "tbd_fmt_questions_added",
                    vec![("count", Json::from(n as i64))],
                    ctx.now,
                );
            }
        }
    }
    // 3) _check_outcomes
    if let Ok(done) = store.outcomes_step(ctx.views, ctx.now) {
        dirty |= !done.is_empty();
        for d in &done {
            let fields: Vec<(&str, Json)> = d.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
            store.log("outcome", fields, ctx.now);
            let kind = d.get("kind").and_then(Value::as_str).unwrap_or("");
            if d.get("result").and_then(Value::as_str) == Some("none")
                && matches!(kind, "start" | "respawn")
            {
                let name = d.get("name").and_then(Value::as_str).unwrap_or("");
                let mins = d
                    .get("secs")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .div_euclid(60);
                let sid = &ctx.cfg.sid;
                let text = if ctx.cfg.lang != "en" {
                    format!("[{sid}] {name}: '{kind}' başarılı göründü ama {mins} dk'da oturum açılmadı (güven diyaloğu/çökme olabilir).")
                } else {
                    format!(
                        "[{sid}] {name}: '{kind}' looked ok but no session appeared in {mins} min."
                    )
                };
                notify(&text);
            }
        }
    }
    dirty
}

/// `n` baytlık rastgele hex (`/dev/urandom`; okunamazsa saatten türetilir).
pub fn rand_hex(n: usize) -> String {
    use std::io::Read;
    let mut b = vec![0u8; n];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_err()
    {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            .to_le_bytes();
        for (i, x) in b.iter_mut().enumerate() {
            *x = t[i % 8] ^ (i as u8);
        }
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}
