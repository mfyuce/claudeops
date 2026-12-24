//! `WireTickHost` birim testleri + UÇTAN UCA: gerçek `StewardOwnership` + `StewardQuestions` + `RemoteOps` + gerçek `Runner`
//! (sahte `RemoteReviewIo` ile) üzerinden `TickHost::ask_remote_choice`. Hepsi geçici durum dizininde.
mod common;
use common::*;
use cops_review_run::gitrun::{Exec, ExecOut};
use cops_review_run::tick::TickHost;
use cops_review_wire::{usage_provider, WireTickHost};
use cops_state::json::Json;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const NOW: f64 = 1_800_000_000.0;

fn questions(w: &W) -> Vec<Value> {
    let p = w.state().join("steward/questions.json");
    if !p.exists() {
        return Vec::new();
    }
    read_json(&p).as_array().cloned().unwrap_or_default()
}

#[test]
fn ask_remote_choice_end_to_end() {
    let w = world_with(json!({}), fixture_projects(), |_, _| {});
    // adaylar: `far` (review_where yok). `rem` remote, `cpy` local, `loc` yerel: sorulmaz
    let first = w.host.ask_remote_choice(NOW).unwrap();
    assert_eq!(first.as_deref(), Some("far"));

    // soru questions.json'a yazıldı (kaynak reviewer-where, açık, 3 seçenek, ingilizce metin)
    let qs = questions(&w);
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0]["project"], "far");
    assert_eq!(qs[0]["source"], "reviewer-where");
    assert_eq!(qs[0]["status"], "open");
    assert_eq!(qs[0]["options"], json!(["Yerel kopya", "Uzak", "Vazgeç"]));
    let text = qs[0]["text"]
        .as_str()
        .or(qs[0]["question"].as_str())
        .unwrap_or("");
    assert!(
        text.contains("Project far runs on remote host node_b"),
        "{qs:?}"
    );

    // projects.json'da review_where=ask işaretlendi
    let pj = read_json(&w.state().join("steward/projects.json"));
    assert_eq!(pj["far"]["review_where"], "ask");
    assert_eq!(
        pj["rem"]["review_where"], "remote",
        "diğer projeler bozulmadı"
    );

    // bildirici çağrıldı (kimlik, soru), olay uzak G/Ç'ye yazıldı
    let n = w.notified.lock().unwrap();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].0, "default");
    assert_eq!(n[0].1.project, "far");
    assert_eq!(n[0].1.id, qs[0]["id"].as_str().unwrap());
    drop(n);
    assert_eq!(
        w.io.events.lock().unwrap().as_slice(),
        &[("default".to_string(), "review_where_asked".to_string())]
    );

    // ikinci çağrı: açık soru var -> None, yeni soru yok, yeni bildirim yok
    assert_eq!(w.host.ask_remote_choice(NOW + 60.0).unwrap(), None);
    assert_eq!(questions(&w).len(), 1);
    assert_eq!(w.notified.lock().unwrap().len(), 1);
}

#[test]
fn ask_remote_choice_turkish_for_default_lang_and_nothing_to_ask() {
    // `steward.lang` yok -> tr; aday yoksa (hepsi karar vermiş) None
    let w = world_with(
        json!({"steward": {"enabled": true}}),
        json!({"a": {"phase": "planned", "host": "h", "review_where": "off"}}),
        |_, _| {},
    );
    assert_eq!(w.host.ask_remote_choice(NOW).unwrap(), None);
    assert!(questions(&w).is_empty());
    let w = world_with(
        json!({"steward": {"enabled": true}}),
        json!({"far": {"phase": "planned", "host": "node_b"}}),
        |_, _| {},
    );
    assert_eq!(
        w.host.ask_remote_choice(NOW).unwrap().as_deref(),
        Some("far")
    );
    let q = questions(&w);
    let text = q[0]["text"]
        .as_str()
        .or(q[0]["question"].as_str())
        .unwrap_or("");
    assert!(text.contains("uzak host'unda"), "{q:?}");
}

#[test]
fn remote_delegates_follow_ops_and_ownership() {
    let w = world_with(json!({}), fixture_projects(), |_, _| {});
    let h = &w.host;
    assert_eq!(h.remote_host("rem"), "acme");
    assert_eq!(h.remote_host("far"), "");
    assert_eq!(h.remote_host("loc"), "");
    assert_eq!(h.remote_choice("far"), Some(("".into(), "".into())));
    assert_eq!(
        h.remote_choice("cpy"),
        Some(("local".into(), "/nonexistent/clone".into()))
    );
    assert_eq!(h.remote_choice("loc"), None);
    // havuza girebilenler: yerel `loc` + uzak `rem` (remote seçildi); `far` (karar yok) ve `cpy` (klasör git deposu değil) giremez
    assert_eq!(
        h.local_owned_names(),
        vec!["loc".to_string(), "rem".to_string()]
    );
    // sahte host: uzak eylem kapısı kapalı -> hazır değil + neden
    let (ok, why) = h.remote_ready("rem");
    assert!(!ok && !why.is_empty(), "{why}");
    assert_eq!(h.remote_ready("loc"), (true, String::new()));
    // süpürme: sahte host durum önbelleği yok -> kapatılan yok
    assert_eq!(h.sweep_remote(NOW).unwrap(), Vec::<String>::new());
}

#[test]
fn project_cwd_instances_remote_guard_and_live_hook() {
    let w = world_with(json!({}), fixture_projects(), |state, _| {
        write_json(
            &state.join("instances.json"),
            &json!({"version": 1, "instances": {
                "loc": {"cwd": "/work/loc", "cli": "claude"},
                "far": {"cwd": "/work/far", "cli": "claude"},
                "solo": {"cwd": "/work/solo"}}}),
        );
    });
    let h = &w.host;
    assert_eq!(h.project_cwd("loc"), "/work/loc");
    assert_eq!(h.project_cwd("solo"), "/work/solo");
    // uzak host'lu proje: yerel dosya sistemi ASLA (instance kaydı olsa bile)
    assert_eq!(h.project_cwd("far"), "");
    assert_eq!(h.project_cwd("rem"), "");
    assert_eq!(h.project_cwd("yok"), "");

    let w2 = world_with(json!({}), fixture_projects(), |state, _| {
        write_json(
            &state.join("instances.json"),
            &json!({"version": 1, "instances": {"loc": {"cwd": "/work/loc"}}}),
        );
    });
    let live = WireTickHost::new(w2.core.clone(), w2.ops.clone(), "default").with_live_cwd(
        Box::new(|n| {
            if n == "loc" {
                "/live/loc".into()
            } else {
                String::new()
            }
        }),
    );
    assert_eq!(live.project_cwd("loc"), "/live/loc");
    assert_eq!(
        live.project_cwd("far"),
        "",
        "uzak koruma canlı satırdan önce"
    );
}

#[test]
fn claude_catalog_and_available_models() {
    let w = world_with(json!({}), fixture_projects(), |state, _| {
        write_json(
            &state.join("claude_models.json"),
            &json!({"models": {"claude-fable-5": "enabled", "claude-old": "disabled"}}),
        );
    });
    let cat = w.host.claude_catalog();
    assert_eq!(cat.len(), 2);
    assert_eq!(
        cat.get("claude-fable-5").and_then(Json::as_str),
        Some("enabled")
    );
    assert_eq!(
        cat.get("claude-old").and_then(Json::as_str),
        Some("disabled")
    );
    // agy ikilisi yok: boş; Evren anahtarsız: sabit yedek (asla boş değil)
    let (agy, evren) = w.host.available_models();
    assert!(agy.is_empty());
    assert_eq!(
        evren,
        vec![cops_providers::ucli::FALLBACK_MODEL.to_string()]
    );
    // katalog yok/bozuk = boş
    let w = world_with(json!({}), fixture_projects(), |state, _| {
        std::fs::write(state.join("claude_models.json"), "{bozuk").unwrap();
    });
    assert!(w.host.claude_catalog().is_empty());
}

#[test]
fn quota_blocking_needs_mode_and_a_blocking_decision() {
    let blocking = |mode: Value, action: &str| {
        let w = world_with(
            json!({"steward_quota": {"mode": mode}}),
            fixture_projects(),
            |state, _| {
                write_json(
                    &state.join("steward/quota.json"),
                    &json!({"decision": {"action": action}}),
                )
            },
        );
        w.host.quota_blocking()
    };
    assert!(blocking(json!("manual"), "drain"));
    assert!(blocking(json!("auto"), "shutdown"));
    assert!(blocking(json!("auto"), "stop"));
    assert!(!blocking(json!("auto"), "ok"));
    // bekçi kapalı: bayat karar reviewer'ı kilitlemez
    assert!(!blocking(json!("off"), "drain"));
    assert!(!blocking(json!(null), "drain"));
    // karar dosyası yok
    let w = world_with(
        json!({"steward_quota": {"mode": "manual"}}),
        fixture_projects(),
        |_, _| {},
    );
    assert!(!w.host.quota_blocking());
}

#[test]
fn usage_provider_semantics_match_python() {
    let w = world_with(json!({}), fixture_projects(), |state, _| {
        write_json(
            &state.join("usage_state.json"),
            &json!({"at": NOW - 5.0, "source": "periodic", "providers": {
                "claude": {"available": true, "ok_at": NOW - 30.0, "entries": []},
                "copilot": {"available": true, "ok_at": NOW - 1000.0},
                "never": {"available": false},
                "junk": 5}}),
        );
    });
    let h = &w.host;
    let c = h.usage_provider("claude", NOW).unwrap().unwrap();
    assert_eq!(c.get("age_secs"), Some(&Json::Int(30)));
    assert_eq!(c.get("stale"), Some(&Json::Bool(false)));
    assert_eq!(c.get("available"), Some(&Json::Bool(true)));
    let p = h.usage_provider("copilot", NOW).unwrap().unwrap();
    assert_eq!(p.get("age_secs"), Some(&Json::Int(1000)));
    assert_eq!(p.get("stale"), Some(&Json::Bool(true)));
    // ok_at yok: bayat, yaş yok
    let n = h.usage_provider("never", NOW).unwrap().unwrap();
    assert_eq!(
        (n.get("age_secs"), n.get("stale")),
        (Some(&Json::Null), Some(&Json::Bool(true)))
    );
    // nesne olmayan kayıt atlanır; olmayan ad = None
    assert_eq!(h.usage_provider("junk", NOW).unwrap(), None);
    assert_eq!(h.usage_provider("yok", NOW).unwrap(), None);

    // dosya yok / bozuk = kayıt yok (Python `{}`)
    let d = tempfile::tempdir().unwrap();
    assert_eq!(usage_provider(d.path(), "claude", NOW).unwrap(), None);
    std::fs::write(d.path().join("usage_state.json"), "{bozuk").unwrap();
    assert_eq!(usage_provider(d.path(), "claude", NOW).unwrap(), None);
    // `float()` istisnası: Err
    write_json(
        &d.path().join("usage_state.json"),
        &json!({"providers": {"x": {"ok_at": "abc"}}}),
    );
    assert!(usage_provider(d.path(), "claude", NOW).is_err());
    write_json(
        &d.path().join("usage_state.json"),
        &json!({"providers": [1]}),
    );
    assert!(usage_provider(d.path(), "claude", NOW).is_err());
}

#[test]
fn log_event_and_now_and_exec() {
    let w = world_with(json!({}), fixture_projects(), |_, _| {});
    let root = w.state().join("steward");
    w.host.log_event(
        root.to_str().unwrap(),
        "tick_test_event",
        vec![("project".into(), "far".into())],
    );
    let line = std::fs::read_to_string(root.join("log.jsonl")).unwrap();
    assert!(
        line.contains("\"tick_test_event\"") && line.contains("\"far\""),
        "{line}"
    );
    // tanınmayan kök: yalın ekleme
    let odd = w.root().join("baska");
    w.host.log_event(odd.to_str().unwrap(), "odd_event", vec![]);
    assert!(std::fs::read_to_string(odd.join("log.jsonl"))
        .unwrap()
        .contains("odd_event"));
    assert!(
        (w.host.now()
            - std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs_f64())
        .abs()
            < 5.0
    );

    struct Fake;
    impl Exec for Fake {
        fn exec(&self, argv: &[String], _t: Duration) -> ExecOut {
            ExecOut::Done {
                code: 0,
                stdout: argv.join(" "),
                stderr: String::new(),
            }
        }
    }
    let h = WireTickHost::new(w.core.clone(), w.ops.clone(), "default").with_exec(Box::new(Fake));
    match h
        .exec()
        .exec(&["git".into(), "status".into()], Duration::from_secs(1))
    {
        ExecOut::Done { stdout, .. } => assert_eq!(stdout, "git status"),
        other => panic!("{other:?}"),
    }
    let _ = Arc::strong_count(&w.ops);
}
