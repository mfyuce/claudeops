//! Bir kimlik için GÖLGE tick: `_tick_once_inner`in okuma + planlama yarısı, uygulama YOK.
//!
//! Sıra Python'la aynı: ayar (ACİL DURDURMA -> `observe` + `drain`), projeler, sahiplik indeksi, dünya, görünümler,
//! state/sorular/fikirler/işler, `compose_tick`. Python'un bu arada YAZDIĞI adımlar (`_maintain_owned`,
//! `_maintain_manual_*`, `_sync_tbd_questions`, `_check_outcomes`, `_replay_journal`) gölgede koşmaz; henüz bağlanmamış
//! girdiler [`Gap`] olarak satıra yazılır.
use crate::closectx::read_close_ctx;
use crate::reader::{Doc, Reader};
use crate::remote;
use crate::shadowdb::ShadowRow;
use crate::todofs::TodoFs;
use crate::views::{local_views, LocalFacts};
use crate::worldx;
use cops_steward_core::compose::{compose_tick, ComposeCallbacks, ComposeInput};
use cops_steward_core::types::{SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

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
    /// `/api/status` `hosts[]` (uzak host sağlığı). `None` = kaynak vermiyor: uzak satırlar kurulmaz, satıra
    /// [`Gap::RemoteViews`] yazılır.
    fn host_status(&mut self) -> Option<Vec<Doc>> {
        None
    }
    /// py `_remote_views` zenginleştirmeli tam görünüm (`session_facts` + `term/chat`; G/Ç taşıyan kaynak verir). `None` = zenginleştirme
    /// yok: uzak görünümler `remote::remote_views` ile (olgusuz) kurulur.
    fn remote_enriched(
        &mut self,
        _rows: &[Doc],
        _world: &cops_steward_core::types::World,
        _fresh: &std::collections::BTreeSet<String>,
        _now: f64,
    ) -> Option<Vec<cops_steward_core::types::SessionView>> {
        None
    }
    /// `find_sessions(measure_cpu=False)`: çalışan YEREL oturumlar (ad -> pid). `Err` = taranamadı ya da kaynak bağlı değil
    /// ("oturum yok" sayılmaz).
    fn local_pids(&mut self) -> Result<HashMap<String, i64>, String> {
        Err("yerel oturum taraması bağlı değil".into())
    }
    /// Arka plan kabuğu tespiti için süreç ağacı.
    fn proc_tree(&mut self) -> Option<Box<dyn crate::tickside::ProcTree>> {
        None
    }
    /// py `_idle_confirmed_of(now)(name)`: elle açılmış oturumu benimsemeden önceki SIKI boşta doğrulaması. Bilinmeyen = `false`.
    fn idle_confirmed(&self, _name: &str, _now: f64) -> bool {
        false
    }
}

/// Gölgede henüz Python'la aynı beslenmeyen girdi. Karşılaştırma raporu farkı bu adlarla sınıflar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// `_remote_views`, `_remote_snapshot`, `_with_availability`: kaynak `hosts[]` vermedi (dünyada uzak host var)
    RemoteViews,
    /// `_open_work_of` ailesi, `_todo_sha_of`, `_claim_check_of`, `_ready_check_of`: hepsi `None`/boş
    TodoCallbacks,
    /// `_fresh_note_project`: `planning` = kayıt kopyası
    FreshNote,
    /// (artık kapalı; eski satırlar için ad korunur)
    LessonsAdvance,
    /// `_close_ctx`: sorular/işler/bulgular dosyadan okunur (3b); koşan review, ilerletme adayı ve ders satırı boş
    CloseCtx,
    /// süreç belleği `_DIALOG_STUCK`/`_SEND_FAILS`: boş
    ProcMemory,
    /// kota bekçisi kapsamı/`drain` (`quota_blocking`, `quota_scoped`) uygulanmadı
    Quota,
    /// tur başlatma bütçesi (`starts_left`) verilmedi (tek kimlik koşusu)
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
            Gap::CloseCtx => "close_ctx_live",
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

/// py `_collect_views` sonucu ve tick'in aynı okumadan kullandığı ham girdiler.
pub struct ViewSet {
    pub rows: Vec<Doc>,
    pub host_status: Option<Vec<Doc>>,
    pub fresh: BTreeSet<String>,
    pub views: Vec<SessionView>,
}

/// py `_collect_views(cfg)`: yerel satırlar + süreç olguları, sonra uzak projelerin taze host'lardaki satırları.
pub fn collect_views(src: &mut dyn Sources, world: &World, now: f64) -> Result<ViewSet, String> {
    let rows = src.status_rows()?;
    let host_status = src.host_status();
    let facts = src.local_facts(&rows);
    let mut views = local_views(&rows, &facts, world);
    let wanted: BTreeSet<String> = world.hosts.values().cloned().collect();
    let fresh = remote::fresh_hosts(host_status.as_deref().unwrap_or(&[]), &wanted);
    if host_status.is_some() {
        match src.remote_enriched(&rows, world, &fresh, now) {
            Some(v) => views.extend(v),
            None => views.extend(remote::remote_views(&rows, world, &fresh, now)),
        }
    }
    Ok(ViewSet {
        rows,
        host_status,
        fresh,
        views,
    })
}

/// Bir gölge tick. Hata (okunamayan belge, zincir hatası) satırın `error` alanına yazılır; panik yok.
pub fn shadow_tick(reader: &Reader, src: &mut dyn Sources, sid: &str, now: f64) -> ShadowRow {
    shadow_tick_with(reader, src, sid, now, None)
}

/// [`shadow_tick`] + turun kalan makine geneli başlatma hakkı (`starts_left`, `None` = sınırsız/bilinmiyor: elle tick gibi).
pub fn shadow_tick_with(
    reader: &Reader,
    src: &mut dyn Sources,
    sid: &str,
    now: f64,
    starts_left: Option<i64>,
) -> ShadowRow {
    shadow_tick_prep(reader, src, sid, now, starts_left, None)
}

/// [`shadow_tick_with`] artı planlamadan ÖNCE koşan ön-adım kancası (`tickprep`). Kanca `true` dönerse state ve dünya yeniden okunur.
/// Yalnız canlı tick (kilit + `--apply`) kanca verir; gölgede `None`.
pub type Prep<'a> = Option<&'a mut dyn FnMut(&PreCtx) -> bool>;

/// Kancanın gördüğü tick girdileri (Python'un ön adımlarına verdiği `views, projects, world, cfg`).
pub struct PreCtx<'a> {
    pub cfg: &'a cops_steward_core::types::Config,
    pub views: &'a [cops_steward_core::types::SessionView],
    pub projects: &'a IndexMap<String, cops_steward_core::types::Project>,
    pub world: &'a cops_steward_core::types::World,
    pub now: f64,
    pub cwd_of: &'a dyn Fn(&str) -> String,
    /// [`Sources::idle_confirmed`] (`now` bağlı).
    pub idle_confirmed: &'a dyn Fn(&str) -> bool,
}

pub fn shadow_tick_prep(
    reader: &Reader,
    src: &mut dyn Sources,
    sid: &str,
    now: f64,
    starts_left: Option<i64>,
    prep: Prep<'_>,
) -> ShadowRow {
    let live = prep.is_some();
    let mut row = ShadowRow {
        sid: sid.to_string(),
        at: now,
        ..ShadowRow::default()
    };
    let mut gaps: Vec<Gap> = vec![Gap::CloseCtx, Gap::ProcMemory];
    if starts_left.is_none() {
        gaps.push(Gap::WorldExtras);
    };
    let res = (|| -> Result<(), String> {
        let settings = reader.settings()?;
        let mut cfg = reader.config(&settings, sid)?;
        let quota_file = reader.state_root().join("steward").join("quota.json");
        let quota_blocking = worldx::quota_blocking(&quota_file);
        let quota_scope = quota_blocking && !cfg.drain && worldx::quota_scoped(&cfg);
        if quota_blocking && !cfg.drain && !quota_scope {
            cfg.drain = true; // py: kota bekçisi, yeni iş alınmaz (yalnız bu tick)
        }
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
        let mut state = reader.state(sid)?;
        let mut base_world = reader.world(sid, &cfg, &index, &state, starts_left);
        let world = &base_world;
        let ViewSet {
            rows,
            host_status,
            fresh,
            views,
        } = collect_views(src, world, now)?;
        if !world.hosts.is_empty() && host_status.is_none() {
            gaps.insert(0, Gap::RemoteViews);
        }
        if !src.facts_wired() {
            gaps.push(Gap::LocalFacts);
        }
        // py: `_cwd_resolver()`: uzak proje yerel klasör YOK; sonra filo (`roster.tsv`+`models.tsv`), sonra instance kaydı.
        // Filo anlık görüntüsü tick başına BİR kez (`callers::CwdResolver`, Python gerçek işleviyle parite). `/api/status`
        // satırındaki `cwd` ARTIK kullanılmaz: Python çözücüsü onu da bilmez.
        let inst_idx = reader.instance_index();
        let resolver = crate::callers::CwdResolver::snapshot(reader.state_root())
            .map_err(|e| format!("cwd_resolver: {e}"))?;
        let cwd_of = resolver.as_fn();
        if let Some(prep) = prep {
            let src_ref: &dyn Sources = &*src;
            let idle = |n: &str| src_ref.idle_confirmed(n, now);
            let dirty = prep(&PreCtx {
                cfg: &cfg,
                views: &views,
                projects: &projects,
                world,
                now,
                cwd_of: &cwd_of,
                idle_confirmed: &idle,
            });
            if dirty {
                state = reader.state(sid)?;
                base_world = reader.world(sid, &cfg, &index, &state, starts_left);
            }
        }
        let questions = reader.questions(sid)?;
        let ideas = reader.ideas(sid)?;
        let jobs = reader.jobs(sid)?;
        let mut compose_world = if host_status.is_some() {
            remote::with_availability(base_world.clone(), &cfg, &fresh)
        } else {
            base_world.clone()
        };
        if quota_scope {
            let cli_of = |n: &str| {
                rows.iter()
                    .find(|r| r.get("name").and_then(|v| v.as_str()) == Some(n))
                    .and_then(|r| r.get("cli").and_then(|v| v.as_str()).map(str::to_string))
                    .unwrap_or_else(|| {
                        inst_idx
                            .get(n)
                            .map(|x| x.1.clone())
                            .unwrap_or_else(|| "claude".into())
                    })
            };
            compose_world.quota_held =
                worldx::quota_held(projects.keys().map(String::as_str), &cli_of);
        }
        compose_world.closed = worldx::closed_set(
            &reader.state_root().join("models.tsv"),
            projects
                .iter()
                .filter(|(_, p)| p.host.is_empty())
                .map(|(n, _)| n.as_str()),
        );
        let world = &compose_world;
        let fs = TodoFs::new(&projects, &cwd_of);
        let planning: IndexMap<String, _> = projects
            .iter()
            .map(|(n, p)| (n.clone(), fs.fresh_note(p, &cfg.lang)))
            .collect();
        let open_work = |p: &str| fs.open_work(p, false);
        let open_work_real = |p: &str| fs.open_work(p, true);
        let open_tbd = |p: &str| fs.open_tbd(p);
        let claims = |p: &str| fs.claim_check(p);
        let todo_sha = |p: &str| Some(fs.todo_sha(p));
        let ready = fs.ready_check();
        let gated = |p: &str| fs.open_work_gated(p);
        let open_close = |p: &str| fs.open_work_close(p);
        let owner_todo = |p: &str| fs.owner_todo(p);
        let oldest = |p: &str| Some(fs.oldest_open(p));
        let reviewers: Vec<String> = cops_ep_steward::post::reviewer_ids(&settings)
            .into_iter()
            .collect();
        let lessons = crate::extras::lessons(reader, &cfg, &reviewers);
        let advance_read =
            crate::extras::advance_candidates(reader, &cfg, &reviewers, world, &cwd_of, None);
        if let Err(e) = &advance_read {
            eprintln!("cops-stewardd: steward_advance_candidates_failed: {sid}: {e}");
        }
        let advance = advance_read.clone().unwrap_or_default();
        let states = reader.all_states(&settings);
        let close = || {
            read_close_ctx(
                reader,
                sid,
                &cfg,
                &settings,
                now,
                (&lessons, &states, &advance_read),
            )
        };
        let empty = Doc::new();
        let out = compose_tick(ComposeInput {
            views: &views,
            projects: &projects,
            planning: &planning,
            state: &state,
            cfg: &cfg,
            now,
            questions: &questions,
            ideas: &ideas,
            world: Some(world),
            jobs: &jobs,
            lessons: &lessons,
            advance: &advance,
            close_ctx: &close,
            dialog_stuck: &empty,
            send_fail: &empty,
            calls: ComposeCallbacks {
                open_work: &open_work,
                open_work_real: &open_work_real,
                open_tbd: &open_tbd,
                claim_check: &claims,
                todo_sha: &todo_sha,
                ready_check: &ready,
                open_work_gated: &gated,
                open_work_close: &open_close,
                owner_todo: &owner_todo,
                oldest_open: &oldest,
            },
        });
        let logs: Vec<Value> = out.logs.iter().map(|(e, d)| json!([e, d])).collect();
        row.logs = to_text(&logs);
        let c = out.result.map_err(|e| format!("compose: {e:?}"))?;
        row.actions = to_text(&c.actions);
        row.dry = to_text(&c.dry);
        if live {
            row.post = Some(Box::new(crate::tickpost::PostPlan {
                state_before: state.clone(),
                state_after: c.state.clone(),
                logs: out.logs.clone(),
                dry: c.dry.clone(),
                views: views.clone(),
                world: Some(world.clone()),
                projects: projects.clone(),
                cfg: Some(cfg.clone()),
                main_default: settings
                    .get("default_model")
                    .and_then(|m| m.get("claude"))
                    .and_then(|v| v.as_str())
                    .filter(|m| !m.is_empty())
                    .unwrap_or(cops_steward_core::consts_gen::GENERIC_MODEL)
                    .to_string(),
            }));
        }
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

/// Bir [`Sources`] kaynağına uzak zenginleştirme ekler (`session_facts` + `term/chat`, üst sınırlı paralel okuma); diğer yöntemler olduğu gibi.
pub struct WithEnricher<S: Sources> {
    pub inner: S,
    pub enricher: crate::remote_facts::RemoteEnricher,
}

impl<S: Sources> Sources for WithEnricher<S> {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        self.inner.status_rows()
    }
    fn local_facts(&mut self, rows: &[Doc]) -> IndexMap<String, LocalFacts> {
        self.inner.local_facts(rows)
    }
    fn facts_wired(&self) -> bool {
        self.inner.facts_wired()
    }
    fn host_status(&mut self) -> Option<Vec<Doc>> {
        self.inner.host_status()
    }
    fn remote_enriched(
        &mut self,
        rows: &[Doc],
        world: &cops_steward_core::types::World,
        fresh: &std::collections::BTreeSet<String>,
        now: f64,
    ) -> Option<Vec<cops_steward_core::types::SessionView>> {
        Some(self.enricher.views(rows, world, fresh, now))
    }
    fn local_pids(&mut self) -> Result<HashMap<String, i64>, String> {
        self.inner.local_pids()
    }
    fn proc_tree(&mut self) -> Option<Box<dyn crate::tickside::ProcTree>> {
        self.inner.proc_tree()
    }
    fn idle_confirmed(&self, name: &str, now: f64) -> bool {
        self.inner.idle_confirmed(name, now)
    }
}
