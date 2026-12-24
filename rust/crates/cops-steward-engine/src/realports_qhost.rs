//! `realports_quota::QuotaHost` gerçek uygulaması (py `_collect_views`, `find_sessions(...)` sayımı, `_apply(stop)`).
//!
//! - `views`: kimliğin yerel + uzak görünümleri; gölge tick'in görünüm yarısıyla AYNI adımlar (`status_rows` + yerel olgular + uzak host
//!   tazeliği). Okunamayan her şey `None` (py: istisna, kota adayı yok).
//! - `running_sessions`: tarama (`ScanFn`) sayısı, yalnız sayaçlı dört CLI.
//! - `stop_session`: YALNIZ [`SessRunner`] (gerçek: `cops-session-svc::SessionSvc`, `Kind::Stop`, kill kuralı). Burada öldürme kodu YOK;
//!   Rust'ta karşılanmayan durdurma (`None`) açık hata olur, oturum durdurulmaz.
use crate::localsess::LocalSess;
use crate::reader::Reader;
use crate::realports_quota::QuotaHost;
use crate::realports_sess::{ScanFn, SessRunner};
use crate::remote;
use crate::shadow::Sources;
use crate::views::local_views;
use cops_session_svc::Kind;
use cops_state::Json;
use cops_steward_core::types::SessionView;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

/// py `cli in ("claude","ucli","codex","agy")`
const COUNTED_CLIS: [&str; 4] = ["claude", "ucli", "codex", "agy"];

pub struct RealQuotaHost {
    reader: Reader,
    src: Box<dyn Sources>,
    scan: ScanFn,
    svc: Arc<dyn SessRunner>,
    now: Box<dyn Fn() -> f64>,
}

impl RealQuotaHost {
    pub fn new(
        reader: Reader,
        src: Box<dyn Sources>,
        scan: ScanFn,
        svc: Arc<dyn SessRunner>,
        now: Box<dyn Fn() -> f64>,
    ) -> RealQuotaHost {
        RealQuotaHost {
            reader,
            src,
            scan,
            svc,
            now,
        }
    }

    fn collect(&mut self, sid: &str) -> Result<Vec<SessionView>, String> {
        let now = (self.now)();
        let settings = self.reader.settings()?;
        let cfg = self.reader.config(&settings, sid)?;
        let index = self.reader.ownership_index(&settings)?;
        let state = self.reader.state(sid)?;
        let world = self.reader.world(sid, &cfg, &index, &state, None);
        let rows = self.src.status_rows()?;
        let facts = self.src.local_facts(&rows);
        let mut views = local_views(&rows, &facts, &world);
        if let Some(hosts) = self.src.host_status() {
            let wanted: BTreeSet<String> = world.hosts.values().cloned().collect();
            let fresh = remote::fresh_hosts(&hosts, &wanted);
            views.extend(remote::remote_views(&rows, &world, &fresh, now));
        }
        Ok(views)
    }
}

impl QuotaHost for RealQuotaHost {
    fn views(&mut self, sid: &str) -> Option<Vec<SessionView>> {
        self.collect(sid).ok()
    }

    fn running_sessions(&mut self) -> i64 {
        let all: Vec<LocalSess> = (self.scan)();
        all.iter()
            .filter(|s| COUNTED_CLIS.contains(&s.cli.as_str()))
            .count() as i64
    }

    fn stop_session(&mut self, _sid: &str, name: &str) -> Result<(), String> {
        let body = serde_json::json!({"name": name, "lang": "tr", "force": true});
        let j = Json::parse(&body.to_string())
            .map_err(|_| "durdurma gövdesi kurulamadı".to_string())?;
        let Some((_, r)) = self.svc.run(Kind::Stop, &j) else {
            return Err(format!(
                "{name}: bu durdurma Rust'ta karşılanmıyor (ucli alt ajan ilişkisi ya da düz kol); durdurulmadı"
            ));
        };
        let v: Value = serde_json::from_str(&r.to_compact()).unwrap_or(Value::Null);
        if v.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
            Ok(())
        } else {
            Err(v
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("durdurma başarısız")
                .to_string())
        }
    }
}
