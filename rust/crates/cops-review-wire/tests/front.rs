//! `WireHttpHost` + `WireFront` (dilim 3b): gerçek `Http` + kimlik başına kurulan `Reviewer` (Runner/Tick/Side/RemoteOps) geçici
//! durum dizininde, sahte uzak host G/Ç ile. Model/ağ çalışmaz.
mod common;
use common::*;
use cops_review_run::env::RealPaths;
use cops_review_run::front::{ExportOutcome, ReviewFront};
use cops_review_run::http::HttpHost;
use cops_review_wire::{WireFront, WireHttpHost};
use cops_state::json::Json;
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::sync::Arc;

const P: &str = "/api/steward/review/";

fn front() -> (W, Arc<WireHttpHost>, WireFront) {
    let w = world_with(json!({}), fixture_projects(), |_, _| {});
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(w.state()),
        Some(Backend::Files),
        "",
    ));
    let home = w.root().join("home").to_string_lossy().into_owned();
    let host = Arc::new(WireHttpHost::new(
        w.core.clone(),
        docs,
        w.io.clone(),
        RealPaths::under(&home, &format!("{home}/ucli_api_key")),
    ));
    let f = WireFront::new(host.clone());
    (w, host, f)
}

fn qs(sid: &str) -> Vec<(String, String)> {
    vec![("steward".into(), sid.into())]
}

fn jv(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

fn body(v: Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

#[test]
fn ids_roles_and_cached_parts() {
    let (_w, host, _f) = front();
    assert_eq!(host.steward_ids(), vec!["default", "iso", "rev"]);
    assert_eq!(host.reviewer_ids(), vec!["rev"]);
    assert_eq!(host.role("rev"), "reviewer");
    assert_eq!(host.role("iso"), "steward");
    // kimlik başına tek Tick: Runner/yuva durumu çağrılar arasında korunur
    let (a, b) = (host.tick("rev").unwrap(), host.tick("rev").unwrap());
    assert!(Arc::ptr_eq(&a, &b));
    assert!(host.tick("Bad Id").is_none());
}

#[test]
fn state_lists_remote_projects_and_rejects_non_reviewer() {
    let (_w, _host, f) = front();
    let st = jv(&f
        .get(&format!("{P}state"), &qs("rev"))
        .expect("Rust yanıtlamalıydı"));
    assert_eq!(st["role"], "reviewer", "{st}");
    let rows = st["remote_projects"].as_array().unwrap();
    let names: Vec<&str> = rows
        .iter()
        .map(|r| r["project"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["cpy", "far", "rem"], "{st}");
    let far = rows.iter().find(|r| r["project"] == "far").unwrap();
    assert_eq!(far["where"], "ask");
    assert_eq!(far["host"], "node_b");
    let cpy = rows.iter().find(|r| r["project"] == "cpy").unwrap();
    assert_eq!(cpy["where"], "local");
    assert_eq!(cpy["local_path"], "/nonexistent/clone");
    assert_eq!(st["extension"]["status"], "not_loaded");
    assert!(st["lenses"].as_array().unwrap().iter().any(|l| l == "dry"));
    let bad = jv(&f.get(&format!("{P}state"), &qs("iso")).unwrap());
    assert_eq!(bad["ok"], false);
    assert!(bad["error"].as_str().unwrap().contains("not a reviewer"));
}

#[test]
fn runs_empty_and_open_runs_false() {
    let (_w, _host, f) = front();
    let r = jv(&f.get(&format!("{P}runs"), &qs("rev")).unwrap());
    assert_eq!(r["runs"], json!([]), "{r}");
    assert!(!f.open_runs());
}

#[test]
fn export_routes_remote_local_and_python() {
    let (_w, _host, f) = front();
    let q = qs("rev");
    // yerel proje: yerel kol (ep-steward) işler
    assert_eq!(
        f.export(&body(json!({"project": "loc", "steward": "rev"})), &q),
        ExportOutcome::Local
    );
    // geçersiz proje adı: Python'un iletisiyle aynı hata
    let bad = f.export(&body(json!({"project": "Bad Name", "steward": "rev"})), &q);
    assert!(
        matches!(&bad, ExportOutcome::Done(j) if jv(j)["error"] == "invalid project name"),
        "{bad:?}"
    );
    // kimlik yok / reviewer değil / brain / bilinmeyen tür / gövde nesne değil: Python
    for b in [
        json!({"project": "rem"}),
        json!({"project": "rem", "steward": "iso"}),
        json!({"project": "rem", "steward": "rev", "actor": "brain"}),
        json!({"project": "rem", "steward": "rev", "kind": "xyz"}),
    ] {
        assert_eq!(
            f.export(&body(b.clone()), &[]),
            ExportOutcome::Python,
            "{b}"
        );
    }
    assert_eq!(f.export(&body(json!([1])), &q), ExportOutcome::Python);
    // uzak proje: Rust sürer (ya yanıt ya Python, ASLA yerel kol)
    let r = f.export(&body(json!({"project": "rem", "steward": "rev"})), &q);
    assert_ne!(r, ExportOutcome::Local, "{r:?}");
}

#[test]
fn pool_and_owner_delegates() {
    let (_w, host, _f) = front();
    assert!(host.owned("loc"));
    assert!(!host.owned("yok"));
    assert_eq!(host.project_host("rem"), "acme");
    assert_eq!(host.project_host("loc"), "");
}

/// Python `_ACTIVE` süreç geneli: iki reviewer kimliğinin `Runner`ı AYNI yuva tablosunu paylaşır; canlı/yerel durumda tek tablo.
#[test]
fn slot_table_is_shared_across_identities() {
    let (_w, host, _f) = front();
    let (a, b) = (host.runner("rev").unwrap(), host.runner("revb").unwrap());
    assert!(!Arc::ptr_eq(&a, &b));
    assert!(std::ptr::eq(a.slots(), b.slots()));
    // aynı kimlikte önbellekli
    assert!(Arc::ptr_eq(&a, &host.runner("rev").unwrap()));
}

/// `verdict_reader` kapalı yön: sahipsiz proje, uzak proje ve çalışan oturumu olmayan proje `None` (gerçek `/proc` taraması, yalnız okur).
#[test]
fn verdict_reader_defaults_to_none_without_a_unique_local_session() {
    use cops_review_run::side::VerdictReader;
    let (w, _h, _f) = front();
    let r = cops_review_wire::WireVerdictReader::new(w.core.clone());
    assert_eq!(r.read("nobody-owns-this"), None);
    assert_eq!(r.read("rem"), None); // uzak (host acme)
    assert_eq!(r.read("loc"), None); // yerel ama çalışan oturumu yok
}
