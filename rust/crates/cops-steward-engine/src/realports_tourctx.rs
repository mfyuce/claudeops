//! Dilim 73: `TourHooks`ın üç motor-durumu kancası: `enrich` (py `_enrich_item`), `attach_backlog` (`_attach_backlog`),
//! `notools_recover` (`_brain_notools_recover`). Durum her çağrıda taze okunur (Python gibi). YEREL kol tam; UZAK projede
//! `last_exchange`/`docs` (`_remote_read_context`) bu dilimde BAĞSIZ: yalnız `host` alanı eklenir, uzak kollar `tododoc::remote_read_context`
//! ile `with_remote` bağı üstünden sonraki dilim. Anahtar KAPALI (çağıran yalnız `--apply --wire-sess`).
use crate::callers::project_cwd_real;
use crate::gate::{locate, project_for_session};
use crate::live::LiveFacts;
use crate::realports_wiredata::RealWireData;
use crate::storewrite::StoreWriter;
use cops_providers::Cli;
use cops_state::{StateDir, StateDocs};
use cops_steward_core::consts_gen::BRAIN_MCP_RESTART_COOLDOWN;
use cops_steward_core::identity::valid_name;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::Arc;

type Doc = Map<String, Value>;
const GENERIC_DOC_CHARS: usize = 6000;

fn wall() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn head_of(cwd: &str, rel: &str, n: usize) -> String {
    let Ok(b) = std::fs::read(cops_steward_core::pyc::path_join(cwd, rel)) else {
        return String::new();
    };
    let t = cops_steward_core::pyc::universal_newlines(&String::from_utf8_lossy(&b));
    cops_steward_core::pyc::strip(&t.chars().take(n).collect::<String>()).to_string()
}

pub struct TourCtx {
    pub data: Arc<RealWireData>,
    pub live: LiveFacts,
    pub dir: PathBuf,
    pub sid: String,
}

impl TourCtx {
    fn docs(&self) -> StateDocs {
        StateDocs::new(StateDir::at(&self.dir))
    }

    /// py `_enrich_item` (yerel kol).
    pub fn enrich(&self, it: &Doc) -> Doc {
        if it.get("kind").and_then(Value::as_str) == Some("idea") {
            return it.clone();
        }
        let name = it
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut out = it.clone();
        let Some((gate, projects)) = self.data.gate_snapshot() else {
            return out;
        };
        let now = wall();
        let remote = if valid_name(&name) {
            locate(&name, &projects, &gate.world)
        } else {
            String::new()
        };
        let sess = (remote.is_empty())
            .then(|| {
                cops_procscan::find_sessions(self.live.scan_config(), cops_procscan::CpuMode::Skip)
                    .sessions
                    .into_iter()
                    .find(|s| s.name == name)
            })
            .flatten();
        let proj = projects.get(&name).cloned().or_else(|| {
            sess.as_ref().and_then(|s| {
                gate.with_env(&projects, now, |env| {
                    project_for_session(env, &s.name).cloned()
                })
            })
        });
        if let Some(p) = &proj {
            out.insert("phase".into(), json!(p.phase));
            out.insert("kindp".into(), json!(p.kind));
            out.insert("goal".into(), json!(p.goal));
            out.insert("last_directive".into(), json!(p.last_directive));
            if p.only_task {
                out.insert("only_task".into(), json!(true));
            }
        }
        if !remote.is_empty() {
            out.insert("host".into(), json!(remote));
        }
        let cwd = if !remote.is_empty() {
            String::new()
        } else {
            sess.as_ref()
                .map(|s| s.cwd.clone())
                .filter(|c| !c.is_empty())
                .or_else(|| project_cwd_real(&self.docs(), &name, self.live.scan_config()))
                .unwrap_or_default()
        };
        let card = proj.as_ref().and_then(|p| {
            crate::reader::Reader::new(&self.dir)
                .card(&p.name)
                .ok()
                .flatten()
        });
        if remote.is_empty() {
            if let Some(s) = &sess {
                let ex = self.live.with_live(now, |l| {
                    l.last_exchange(Cli::parse(&s.cli), &s.cwd, s.sid.as_deref())
                });
                let ex = ex.map(|e| json!({"user": e.user.as_str().unwrap_or(""), "assistant": e.assistant.as_str().unwrap_or("")}));
                out.insert("last_exchange".into(), ex.unwrap_or_else(|| json!({})));
            }
        }
        if let Some(c) = card {
            out.insert("card".into(), Value::Object(c));
            return out;
        }
        if !remote.is_empty() {
            return out;
        }
        let mut docs = Map::new();
        for d in ["TODO.md", "PLAN.md"] {
            let h = if cwd.is_empty() {
                String::new()
            } else {
                head_of(&cwd, d, 600)
            };
            if !h.is_empty() {
                docs.insert(d.into(), json!(h));
            }
        }
        if !docs.is_empty() {
            out.insert("docs".into(), Value::Object(docs));
        }
        out
    }

    /// py `_attach_backlog` (yerel kol; uzak projede yalnız kart).
    pub fn attach_backlog(&self, it: &mut Doc) {
        let kind = it.get("kind").and_then(Value::as_str).unwrap_or("");
        let name = it
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let Some((gate, projects)) = self.data.gate_snapshot() else {
            return;
        };
        let _ = gate;
        let Some(p) = projects.get(&name) else { return };
        if matches!(kind, "idea" | "routine" | "ask") || p.only_task {
            return;
        }
        let remote = it.get("host").is_some_and(cops_steward_core::pyc::truthy)
            || !locate(&name, &projects, &gate.world).is_empty();
        let (mut todo, mut tbd) = (String::new(), String::new());
        if !remote {
            if let Some(cwd) = project_cwd_real(&self.docs(), &name, self.live.scan_config())
                .filter(|c| !c.is_empty())
            {
                todo = head_of(&cwd, "TODO.md", GENERIC_DOC_CHARS);
                tbd = head_of(&cwd, "TOBEDECIDED.md", GENERIC_DOC_CHARS);
            }
        }
        let card = it.get("card").and_then(Value::as_object);
        if let Ok(bl) = cops_steward_core::generic::generic_backlog(&todo, &tbd, card) {
            if let Ok(v) = serde_json::to_value(&bl) {
                let has = |k: &str| {
                    v.get(k)
                        .and_then(Value::as_array)
                        .is_some_and(|a| !a.is_empty())
                };
                if has("auto") || has("decide") {
                    it.insert("backlog".into(), v);
                }
            }
        }
    }

    /// py `_brain_notools_recover` karar+durum kısmı: `None` = müdahale yok; `Some(gerekçe)` = yeniden açılmalı
    /// (`brain_notools_restart` günlüğü yazıldı, durum güncellendi). Yeniden açmayı çağıran yapar (`stop_brain` + `brain_start`).
    pub fn notools_why(
        &self,
        cfg: &cops_steward_core::types::Config,
        brain_waiting: bool,
        brain_last_text: &str,
        mcp: &indexmap::IndexMap<String, f64>,
    ) -> Option<String> {
        notools_why(
            &self.dir,
            &self.sid,
            cfg,
            brain_waiting,
            brain_last_text,
            mcp,
            wall(),
        )
    }
}

/// py `_brain_notools_recover` karar+durum kısmı (saf giriş: `t` saat). Testlenebilir serbest işlev.
pub fn notools_why(
    dir: &std::path::Path,
    sid: &str,
    cfg: &cops_steward_core::types::Config,
    brain_waiting: bool,
    brain_last_text: &str,
    mcp: &indexmap::IndexMap<String, f64>,
    t: f64,
) -> Option<String> {
    {
        if brain_waiting {
            return None;
        }
        let w = StoreWriter::new(dir, sid);
        let st = crate::reader::Reader::new(dir).state(sid).ok()?;
        // `last_tour` DEĞİL: onu `plan_tick` bu tur gönderilmeden `now` yapar
        let prev = st
            .get("last_tour_sent")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let nocall0 = st.get("tour_nocall").and_then(Value::as_i64).unwrap_or(0);
        let text = if prev != 0.0 { brain_last_text } else { "" };
        let (nocall, mut why) =
            cops_steward_core::gates::brain_notools_verdict(prev, mcp, text, nocall0, cfg, t);
        let last_restart = st
            .get("brain_mcp_restart_at")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let mut nocall = nocall;
        if !why.is_empty() && last_restart != 0.0 && t - last_restart < BRAIN_MCP_RESTART_COOLDOWN {
            w.log(
                "brain_notools_cooldown",
                vec![("why", cops_state::Json::from(why.as_str()))],
                t,
            );
            nocall = 0;
            why.clear();
        }
        let wc = why.clone();
        let _ = w.edit_state(move |s| {
            if nocall != 0 {
                s.insert("tour_nocall".into(), json!(nocall));
            } else {
                s.remove("tour_nocall");
            }
            if !wc.is_empty() {
                s.insert("brain_mcp_restart_at".into(), json!(t));
            }
        });
        if why.is_empty() {
            return None;
        }
        w.log(
            "brain_notools_restart",
            vec![("why", cops_state::Json::from(why.as_str()))],
            t,
        );
        Some(why)
    }
}
