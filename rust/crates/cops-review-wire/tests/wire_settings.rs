//! `WireSettings` / `WireQuota` / `WireAgyEffort` birim testleri: geçici durum dizini, sahte ikililer, yerel sahte kota sunucusu.
//! Gerçek model çağrısı yok; ağ yalnız 127.0.0.1 (kota).
mod common;
use common::*;
use cops_review_run::env::ReviewSettings;
use cops_review_run::evren_scale::QuotaFetch;
use cops_review_wire::{copilot_reset_at, WireQuota};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn plain() -> W {
    world_with(json!({}), fixture_projects(), |_, _| {})
}

#[test]
fn resolved_binary_override_path_and_bare_name() {
    let w = world_with(json!({}), fixture_projects(), |state, bin| {
        write_exec(&bin.join("agy"), "#!/bin/sh\nexit 0\n");
        let over = bin.join("mine-claude");
        write_exec(&over, "#!/bin/sh\nexit 0\n");
        write_json(
            &state.join("settings.json"),
            &json!({"provider_bin": {"claude": over.to_string_lossy()}}),
        );
    });
    let s = &w.settings;
    assert_eq!(
        s.resolved_binary("claude"),
        w.bin().join("mine-claude").to_string_lossy()
    );
    // PATH'te (bin/) bulunan
    assert_eq!(
        s.resolved_binary("agy"),
        w.bin().join("agy").to_string_lossy()
    );
    // hiçbir yerde yok: çıplak ad (Python ile aynı)
    assert_eq!(s.resolved_binary("codex"), "codex");
}

#[test]
fn ucli_binary_found_on_path_else_bare() {
    let w = world_with(json!({}), fixture_projects(), |_, bin| {
        write_exec(&bin.join("ucli"), "#!/bin/sh\nexit 0\n");
    });
    assert_eq!(
        w.settings.ucli_binary(),
        w.bin().join("ucli").to_string_lossy()
    );
    let w = plain();
    assert_eq!(w.settings.ucli_binary(), "ucli");
}

#[test]
fn supports_flag_matches_whole_flag_in_chat_help() {
    let w = world_with(json!({}), fixture_projects(), |_, bin| {
        write_exec(
            &bin.join("ucli"),
            "#!/bin/sh\nif [ \"$1 $2\" = \"chat --help\" ]; then\n  echo 'Usage: ucli chat [OPTIONS]'\n  echo '      --stream            stream tokens'\n  echo '      --allow-fetch-domain <D>'\nfi\n",
        );
    });
    let bin = w.settings.ucli_binary();
    assert!(w.settings.supports_flag(&bin, "--stream"));
    // `--allow-fetch` yalnız `--allow-fetch-domain` varken 'var' sayılmaz
    assert!(!w.settings.supports_flag(&bin, "--allow-fetch"));
    assert!(!w.settings.supports_flag(&bin, "--show-reasoning"));
    // çalıştırılamayan ikili = bayrak yok
    assert!(!w.settings.supports_flag("/yok/ucli", "--stream"));
}

#[test]
fn endpoint_byok_bwrap_and_reasoning_without_key() {
    let w = plain();
    assert_eq!(
        w.settings.ucli_endpoint(),
        "https://evren-llmapi.ssyz.org.tr/v1"
    );
    assert_eq!(w.settings.byok_ucli("UCLI_API_KEY"), "");
    // anahtarsız kurulum: canlı katalog yok, `--effort` hiç geçmez
    assert_eq!(w.settings.reasoning_effort("glm-5.3", "high"), None);
    assert_eq!(w.settings.bwrap(), None);

    let w = world_with(
        json!({"ucli_endpoint": "http://127.0.0.1:9/v9/", "byok": {"ucli": {"UCLI_API_KEY": "  k-1  "}}}),
        fixture_projects(),
        |_, bin| write_exec(&bin.join("bwrap"), "#!/bin/sh\nexit 0\n"),
    );
    assert_eq!(w.settings.ucli_endpoint(), "http://127.0.0.1:9/v9");
    assert_eq!(w.settings.byok_ucli("UCLI_API_KEY"), "k-1");
    assert_eq!(w.settings.byok_ucli("YOK"), "");
    assert_eq!(
        w.settings.bwrap().as_deref(),
        Some(w.bin().join("bwrap").to_str().unwrap())
    );
}

#[test]
fn build_prompt_known_and_unknown_lens() {
    let w = plain();
    let base = w.settings.build_prompt("proj", "/tmp/p", "en", "").unwrap();
    assert!(!base.is_empty());
    let e = w
        .settings
        .build_prompt("proj", "/tmp/p", "en", "nope")
        .unwrap_err();
    assert_eq!(e, "unknown review lens: nope");
}

#[test]
fn agy_models_arrive_in_background_and_feed_effort() {
    let w = world_with(json!({}), fixture_projects(), |_, bin| {
        write_exec(
            &bin.join("agy"),
            "#!/bin/sh\nif [ \"$1\" = models ]; then\n  printf 'gemini-3-pro-high\\tPro High\\ngemini-3-pro-low\\tPro Low\\nclaude-x\\tC\\n'\nfi\n",
        );
    });
    // soğuk: boş döner, çekim arka planda
    let first = w.settings.agy_models();
    assert!(first.is_empty());
    let end = Instant::now() + Duration::from_secs(10);
    let mut got = Vec::new();
    while Instant::now() < end {
        got = w.settings.agy_models();
        if !got.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(got, ["gemini-3-pro-high", "gemini-3-pro-low", "claude-x"]);
    let eff = w.settings.agy_effort();
    // kimlik kademeyle bitiyorsa tek seviye
    assert_eq!(eff.model_effort_levels("gemini-3-pro-high"), ["high"]);
    // kademesiz taban ad: kardeş kimliklerin kademeleri
    assert_eq!(eff.model_effort_levels("gemini-3-pro"), ["low", "high"]);
    // bilgi yok = boş (istenen aynen geçer)
    assert!(eff.model_effort_levels("claude-x").is_empty());
    assert_eq!(eff.resolve_effort("claude-x", "medium"), "medium");
    assert_eq!(eff.resolve_effort("gemini-3-pro-high", "xhigh"), "high");
}

#[test]
fn copilot_reset_reads_usage_state() {
    let now = 1_800_000_000.0;
    let w = world_with(json!({}), fixture_projects(), |state, _| {
        write_json(
            &state.join("usage_state.json"),
            &json!({"at": now - 5.0, "providers": {"copilot": {
                "available": true, "at": now - 100.0, "ok_at": now - 10.0,
                "entries": [{"label": "AI Credits", "percent": "42%", "detail": "Resets in 2h"}]}}}),
        );
    });
    assert_eq!(w.settings.copilot_reset(now), Some(now - 100.0 + 7200.0));
    // bayat kayıt (ok_at > 10 dk önce): engel yok
    assert_eq!(w.settings.copilot_reset(now + 3600.0), None);
    // kayıt yok
    let w = plain();
    assert_eq!(w.settings.copilot_reset(now), None);
    assert_eq!(copilot_reset_at(&w.state(), now), None);
}

#[test]
fn remote_wiring_follows_ops_and_is_off_without_it() {
    let w = plain();
    // `rem` sahibi `remote` seçti: uzak, sürücü var; `far` (ask), `cpy` (local), `loc` (yerel): değil
    assert!(w.settings.is_remote("rem"));
    let d = w.settings.remote_driver("rem").expect("sürücü");
    drop(d);
    for p in ["far", "cpy", "loc", "yok"] {
        assert!(!w.settings.is_remote(p), "{p}");
        assert!(w.settings.remote_driver(p).is_none(), "{p}");
    }
    // bağlanmamış ayar: uzak kol kapalı; ikinci bağlama etkisiz
    let core = w.core.clone();
    let lone = cops_review_wire::WireSettings::new(core);
    assert!(!lone.is_remote("rem"));
    assert!(lone.remote_driver("rem").is_none());
    assert!(!w.settings.bind_remote(&w.ops));
    // `ops` düşünce zayıf bağ kopar (sızıntı yok)
    assert!(lone.bind_remote(&w.ops));
    assert!(lone.is_remote("rem"));
}

#[test]
fn log_event_goes_through_steward_log_writer() {
    let w = plain();
    let root = w.state().join("steward");
    w.settings.log_event(
        root.to_str().unwrap(),
        "wire_test_event",
        vec![("n".into(), cops_state::json::Json::Int(7))],
    );
    let iso = w.state().join("steward/stewards/iso");
    w.settings.log_event(
        iso.to_str().unwrap(),
        "wire_test_iso",
        vec![("project".into(), "x".into())],
    );
    let line = std::fs::read_to_string(root.join("log.jsonl")).unwrap();
    let v: serde_json::Value = serde_json::from_str(line.lines().last().unwrap()).unwrap();
    assert_eq!(
        (v["event"].as_str(), v["n"].as_i64()),
        (Some("wire_test_event"), Some(7))
    );
    assert!(v["ts"].as_str().unwrap().contains('T'));
    let iso_line = std::fs::read_to_string(iso.join("log.jsonl")).unwrap();
    assert!(iso_line.contains("wire_test_iso"));
}

// ── kota ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Tek istekli yerel sunucu: (adres, istek başlığı kanalı).
fn serve_once(body: &'static str) -> (String, mpsc::Receiver<String>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = l.accept() {
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    (format!("http://{addr}/v1"), rx)
}

#[test]
fn quota_no_key_means_no_request() {
    let w = plain();
    assert!(w.settings.quota().fetch().is_none());
}

#[test]
fn quota_fetch_sends_key_header_and_parses_numbers() {
    let w = world_with(
        json!({"byok": {"ucli": {"UCLI_API_KEY": "evren-secret-1"}}}),
        fixture_projects(),
        |_, _| {},
    );
    let (ep, rx) = serve_once(
        r#"{"concurrency_limit": 8, "concurrent_requests": 3, "daily_remaining_tokens": 2500000.5, "daily_limit_tokens": "x"}"#,
    );
    let q = WireQuota::new(w.core.clone()).with_endpoint(&ep);
    let got = q.fetch().expect("kota");
    assert_eq!(got.concurrency_limit, Some(8.0));
    assert_eq!(got.concurrent_requests, Some(3.0));
    assert_eq!(got.daily_remaining_tokens, Some(2_500_000.5));
    assert_eq!(got.daily_limit_tokens, None);
    let req = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(req.starts_with("GET /v1/quota "), "{req}");
    assert!(
        req.to_lowercase().contains("x-api-key: evren-secret-1"),
        "{req}"
    );
}

#[test]
fn quota_non_object_body_and_dead_endpoint_are_none() {
    let w = world_with(
        json!({"byok": {"ucli": {"UCLI_API_KEY": "k"}}}),
        fixture_projects(),
        |_, _| {},
    );
    let (ep, _rx) = serve_once("[1,2]");
    assert!(WireQuota::new(w.core.clone())
        .with_endpoint(&ep)
        .fetch()
        .is_none());
    // dinleyen yok: bağlantı reddi = None (istisna yok)
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let q = WireQuota::new(w.core.clone()).with_endpoint(&format!("http://{dead}/v1"));
    assert!(q.fetch().is_none());
}
