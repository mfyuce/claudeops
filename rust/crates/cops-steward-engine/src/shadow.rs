//! Bir kimlik için GÖLGE tick: `_tick_once_inner`in okuma + planlama yarısı, uygulama YOK.
//!
//! Sıra Python'la aynı: ayar (ACİL DURDURMA -> `observe` + `drain`), projeler, sahiplik indeksi, dünya, görünümler,
//! state/sorular/fikirler/işler, `compose_tick`. Python'un bu arada YAZDIĞI adımlar (`_maintain_owned`,
//! `_maintain_manual_*`, `_sync_tbd_questions`, `_check_outcomes`, `_replay_journal`) gölgede koşmaz; henüz bağlanmamış
//! girdiler [`Gap`] olarak satıra yazılır.
use crate::reader::{Doc, Reader};
use crate::shadowdb::ShadowRow;
use crate::views::{local_views, LocalFacts};
use cops_steward_core::compose::{compose_tick, ComposeCallbacks, ComposeInput};
use cops_steward_core::nowork::NoWorkCtx;
use indexmap::IndexMap;
use serde_json::{json, Value};

/// Okuma kaynakları (G/Ç). Gerçek uygulama dilim 3'te (`/api/status` + `cops-procscan`); testler sahte verir.
pub trait Sources {
    /// `status_payload()["sessions"]`: tüm satırlar (yerel + uzak).
    fn status_rows(&mut self) -> Result<Vec<Doc>, String>;
    /// Çalışan yerel oturumların olguları (ad -> olgu).
    fn local_facts(&mut self, rows: &[Doc]) -> IndexMap<String, LocalFacts>;
    /// `false`: olgular okunmuyor (dosyadan satır kaynağı); satıra [`Gap::LocalFacts`] yazılır.
    fn facts_wired(&self) -> bool {
        true
    }
}

/// Gölgede henüz Python'la aynı beslenmeyen girdi. Karşılaştırma raporu farkı bu adlarla sınıflar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// `_remote_views`, `_remote_snapshot`, `_with_availability` (dünyada uzak host var)
    RemoteViews,
    /// `_open_work_of` ailesi, `_todo_sha_of`, `_claim_check_of`, `_ready_check_of`: hepsi `None`/boş
    TodoCallbacks,
    /// `_fresh_note_project`: `planning` = kayıt kopyası
    FreshNote,
    /// `_lessons(cfg)`, `_advance_candidates(cfg)`: boş
    LessonsAdvance,
    /// `_close_ctx`: hata döner, `iş yok` kapatma planlanmaz
    CloseCtx,
    /// süreç belleği `_DIALOG_STUCK`/`_SEND_FAILS`: boş
    ProcMemory,
    /// kota bekçisi kapsamı/`drain` (`quota_blocking`, `quota_scoped`) uygulanmadı
    Quota,
    /// `_closed_in_models`, `starts_left` turu bütçesi
    WorldExtras,
    /// yerel süreç olguları okunmadı (son cevap, etkinlik, bağlam, diyalog, alt ajan)
    LocalFacts,
}

impl Gap {
    pub fn name(self) -> &'static str {
        match self {
            Gap::RemoteViews => "remote_views",
            Gap::TodoCallbacks => "todo_callbacks",
            Gap::FreshNote => "fresh_note",
            Gap::LessonsAdvance => "lessons_advance",
            Gap::CloseCtx => "close_ctx",
            Gap::ProcMemory => "proc_memory",
            Gap::Quota => "quota",
            Gap::WorldExtras => "world_extras",
            Gap::LocalFacts => "local_facts",
        }
    }
}

fn to_text<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v)
        .unwrap_or_else(|e| json!({"serialize_error": e.to_string()}).to_string())
}

/// Bir gölge tick. Hata (okunamayan belge, zincir hatası) satırın `error` alanına yazılır; panik yok.
pub fn shadow_tick(reader: &Reader, src: &mut dyn Sources, sid: &str, now: f64) -> ShadowRow {
    let mut row = ShadowRow {
        sid: sid.to_string(),
        at: now,
        ..ShadowRow::default()
    };
    let mut gaps: Vec<Gap> = vec![
        Gap::TodoCallbacks,
        Gap::FreshNote,
        Gap::LessonsAdvance,
        Gap::CloseCtx,
        Gap::ProcMemory,
        Gap::Quota,
        Gap::WorldExtras,
    ];
    let res = (|| -> Result<(), String> {
        let settings = reader.settings()?;
        let mut cfg = reader.config(&settings, sid)?;
        if reader.panic_active() && cfg.mode != "observe" {
            cfg.mode = "observe".into();
            cfg.drain = true;
        }
        row.mode = cfg.mode.clone();
        if !cfg.enabled {
            row.skipped = "disabled".into();
            return Ok(());
        }
        let projects = reader.projects(sid)?;
        let index = reader.ownership_index(&settings)?;
        let state = reader.state(sid)?;
        let world = reader.world(sid, &cfg, &index, &state, None);
        if !world.hosts.is_empty() {
            gaps.insert(0, Gap::RemoteViews);
        }
        let rows = src.status_rows()?;
        let facts = src.local_facts(&rows);
        if !src.facts_wired() {
            gaps.push(Gap::LocalFacts);
        }
        let views = local_views(&rows, &facts, &world);
        let questions = reader.questions(sid)?;
        let ideas = reader.ideas(sid)?;
        let jobs = reader.jobs(sid)?;
        let none_i = |_: &str| None;
        let none_s = |_: &str| None;
        let no_claims = |_: &str| Vec::new();
        let no_ready = |_: &cops_steward_core::types::SessionView, _: &[String]| Vec::new();
        let close = || {
            (
                NoWorkCtx::default(),
                vec!["c8b: close_ctx not wired".to_string()],
            )
        };
        let empty = Doc::new();
        let out = compose_tick(ComposeInput {
            views: &views,
            projects: &projects,
            planning: &projects,
            state: &state,
            cfg: &cfg,
            now,
            questions: &questions,
            ideas: &ideas,
            world: Some(&world),
            jobs: &jobs,
            lessons: &[],
            advance: &[],
            close_ctx: &close,
            dialog_stuck: &empty,
            send_fail: &empty,
            calls: ComposeCallbacks {
                open_work: &none_i,
                open_work_real: &none_i,
                open_tbd: &none_i,
                claim_check: &no_claims,
                todo_sha: &none_s,
                ready_check: &no_ready,
                open_work_gated: &none_i,
                owner_todo: &none_i,
                oldest_open: &none_s,
            },
        });
        let logs: Vec<Value> = out.logs.iter().map(|(e, d)| json!([e, d])).collect();
        row.logs = to_text(&logs);
        let c = out.result.map_err(|e| format!("compose: {e:?}"))?;
        row.actions = to_text(&c.actions);
        row.dry = to_text(&c.dry);
        row.idle_why = c.idle_why.as_ref().map(to_text);
        Ok(())
    })();
    if let Err(e) = res {
        row.error = e;
    }
    for t in [&mut row.actions, &mut row.dry, &mut row.logs] {
        if t.is_empty() {
            *t = "[]".into();
        }
    }
    row.gaps = to_text(&gaps.iter().map(|g| g.name()).collect::<Vec<_>>());
    row
}
