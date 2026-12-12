//! CLI-2 dilim F1: `cops steward -s SID|--steward SID|--steward=SID <salt-okur komut>`: Rust <-> Python PARİTE (stdout,
//! stderr, çıkış kodu). Geçici HOME/CLAUDEOPS_DIR; gerçek `~/.claude`, panel ve ağ kullanılmaz. Rust hiçbir şey yazmaz.
//! Değnekçi `default` ve `iso`/`kim` farklı verilerle doldurulur: kimlik karışırsa çıktı ayrışır.
mod common;
use common::{bin, py_cops, same, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const D: &str = "2026-12-10";

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn put(sb: &Sandbox, rel: &str, v: &Value) {
    put_raw(sb, rel, &v.to_string());
}

fn put_raw(sb: &Sandbox, rel: &str, s: &str) {
    let p = sb.state().join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(b) = fs::read(&p) {
                out.push((p.strip_prefix(root).unwrap().display().to_string(), b));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn local(ts: f64) -> String {
    let o = Command::new("date")
        .env("TZ", "Europe/Istanbul")
        .args(["-d", &format!("@{}", ts as i64), "+%Y-%m-%dT%H:%M:%S"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn run(sb: &Sandbox, prog: &Path, args: &[&str], env: &[(&str, &str)], py_off: bool) -> Output {
    let mut c = sb.cmd(prog);
    c.env("TZ", "Europe/Istanbul")
        .env("UCLI_BIN", sb.t.path().join("nobin/ucli"))
        .env("UZAKGOZ_BIN", sb.t.path().join("nobin/uzakgoz"))
        .env("UNIFIED_CLI_DIR", sb.t.path().join("nosrc/u"))
        .env("UZAKGOZ_DIR", sb.t.path().join("nosrc/z"));
    if py_off {
        c.env("COPS_PY", "/yok/cops");
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c.args(args);
    c.output().unwrap()
}

fn fixture(sb: &Sandbox) {
    let t = now();
    put(
        sb,
        "settings.json",
        &json!({
            "steward_persona_text": "ortak persona",
            "steward": {"enabled": true, "mode": "act", "brain_model": "m-def", "lang": "tr", "card_refresh": false},
            "stewards": {
                "iso": {"label": "İzo Etiketi", "enabled": true, "mode": "act", "brain_cli": "codex",
                        "brain_model": "m-iso", "brain_effort": "low", "persona_text": "  izo kişiliği ", "lang": "en",
                        "tick_seconds": 90, "max_active": 3, "tour_minutes": 11},
                "kim": {"mode": "observe"},
                "rev": {"role": "reviewer", "label": "R"}
            }
        }),
    );
    // default
    put(
        sb,
        "steward/projects.json",
        &json!({
        "dproj": {"phase": "planned", "goal": "default hedef", "priority": 2},
        "ortak": {"phase": "planned"}, "dpause": {"phase": "paused"}}),
    );
    put(
        sb,
        "steward/questions.json",
        &json!([
        {"id": "dq1", "project": "dproj", "text": "default sorusu", "created_at": t - 302_400.0, "status": "open"}]),
    );
    put(
        sb,
        "steward/ideas.json",
        &json!([{"id": "di1", "text": "default fikri", "created_at": t}]),
    );
    put(
        sb,
        "steward/state.json",
        &json!({"pending_items": 7, "last_tick": t - 302_400.0}),
    );
    put(
        sb,
        "steward/jobs.json",
        &json!([{"id": "1", "state": "queued"}]),
    );
    put_raw(
        sb,
        "steward/log.jsonl",
        &format!(
            "{}\n{}\n",
            json!({"ts": format!("{D}T10:00:00"), "event": "tick", "mode": "act", "trigger": "timer"}),
            json!({"ts": local(t - 43_200.0), "event": "outcome", "kind": "nudge", "result": "changed"})
        ),
    );
    // iso
    put(
        sb,
        "steward/stewards/iso/projects.json",
        &json!({
        "iproj": {"phase": "planning", "goal": "izo hedefi", "priority": 1, "only_task": true},
        "ortak": {"phase": "idea"}, "ipl": {"phase": "planned"}}),
    );
    put(
        sb,
        "steward/stewards/iso/questions.json",
        &json!([
        {"id": "iq1", "project": "iproj", "text": "izo sorusu bir", "created_at": t - 302_400.0, "status": "open"},
        {"id": "iq2", "project": "ipl", "text": "izo cevaplı", "created_at": t - 302_400.0, "status": "answered",
         "answer": "tamam", "options": ["a", "b"]}]),
    );
    put(
        sb,
        "steward/stewards/iso/ideas.json",
        &json!([
        {"id": "ii1", "text": "izo fikri", "created_at": t},
        {"id": "ii2", "text": "izo eski", "created_at": t, "status": "dropped", "reason": "gereksiz"}]),
    );
    put(
        sb,
        "steward/stewards/iso/state.json",
        &json!({
        "pending_items": 2, "last_tick": t - 302_400.0, "last_tour": t - 302_400.0, "ho_pending": ["izoproj"]}),
    );
    put(
        sb,
        "steward/stewards/iso/jobs.json",
        &json!([
        {"id": "a", "state": "queued"}, {"id": "b", "state": "done", "delivered": true}]),
    );
    put_raw(
        sb,
        "steward/stewards/iso/log.jsonl",
        &format!(
            "{}\n{}\n{}\n",
            json!({"ts": format!("{D}T11:00:00"), "event": "tick", "mode": "act", "trigger": "timer"}),
            json!({"ts": format!("{D}T11:30:00"), "event": "ask", "id": "iq1", "project": "iproj"}),
            json!({"ts": local(t - 43_200.0), "event": "outcome", "kind": "restart", "result": "unchanged"})
        ),
    );
    // kim: yalnız boş dizin yok, hiç veri yok
    // paylaşılan kartlar
    put(
        sb,
        "steward/cards/dproj.json",
        &json!({"summarized": true, "next_step": "kart adımı", "updated_at": t - 302_400.0}),
    );
    put(
        sb,
        "steward/cards/iproj.json",
        &json!({"summarized": false, "stale": true, "updated_at": t - 302_400.0}),
    );
}

/// Rust (Python'lu ve Python'suz) = Python; Rust'ın durum dizinini DEĞİŞTİRMEDİĞİ de denetlenir. `native`: Rust tek başına
/// (Python yok) yanıt vermeli (devir değil).
fn parity(sb: &Sandbox, args: &[&str], env: &[(&str, &str)], native: bool) -> Output {
    let py = run(sb, &py_cops(), args, env, false);
    let before = snapshot(&sb.state());
    let rs = run(sb, &bin(), args, env, false);
    same(&py, &rs, &format!("{args:?}"));
    let alone = run(sb, &bin(), args, env, true);
    if native {
        same(&py, &alone, &format!("{args:?}: Python'suz"));
    } else {
        assert_eq!(
            alone.status.code(),
            Some(125),
            "{args:?}: devir bekleniyordu"
        );
    }
    assert_eq!(
        before,
        snapshot(&sb.state()),
        "{args:?}: Rust durum dizinini değiştirdi"
    );
    py
}

fn with(prefix: &[&str], cmd: &[&str]) -> Vec<String> {
    prefix.iter().chain(cmd).map(|s| (*s).to_string()).collect()
}

const CMDS: &[&[&str]] = &[
    &["questions"],
    &["questions", "--all"],
    &["ideas"],
    &["ideas", "--all"],
    &["log"],
    &["log", "-n", "2"],
    &["persona"],
    &["dry-report"],
    &["dry-report", "--hours", "5"],
    &["list"],
    &["projects"],
    &["projects", "--phase", "planned"],
    &["projects", "--phase", "idea"],
    &["cards"],
    &["cards", "dproj"],
    &["cards", "yok_kart"],
    &["quota", "status"],
    &["summary", "--date", D],
    &["summary", "--date", D, "--lang", "en"],
    &["exclude-check"],
    &["status"],
];

fn go(sb: &Sandbox, prefix: &[&str], cmd: &[&str], native: bool) -> String {
    let a = with(prefix, cmd);
    let a: Vec<&str> = std::iter::once("steward")
        .chain(a.iter().map(String::as_str))
        .collect();
    let out = parity(sb, &a, &[], native);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn every_command_with_each_option_form() {
    let sb = Sandbox::new();
    fixture(&sb);
    for prefix in [
        &["-s", "iso"][..],
        &["--steward=iso"],
        &["--steward", "kim"],
        &["-s", "default"],
        &["--steward=default"],
        &["-s", "rev"],
    ] {
        for cmd in CMDS {
            // `brain`/`exclude-check` ayrı testte; diğerleri Rust'ta yerel
            go(&sb, prefix, cmd, true);
        }
    }
}

#[test]
fn identities_differ_and_header_line() {
    let sb = Sandbox::new();
    fixture(&sb);
    let iso = go(&sb, &["-s", "iso"], &["questions"], true);
    assert!(
        iso.contains("izo sorusu bir") && !iso.contains("default sorusu"),
        "{iso}"
    );
    let def = go(&sb, &["-s", "default"], &["questions"], true);
    assert!(def.contains("default sorusu"), "{def}");
    let st = go(&sb, &["-s", "iso"], &["status"], true);
    assert!(
        st.starts_with("kimlik: iso (İzo Etiketi)\n") && st.contains("m-iso"),
        "{st}"
    );
    assert!(
        st.contains("steward -s iso jobs") && st.contains("handover bekleyen: izoproj"),
        "{st}"
    );
    // etiketsiz
    let st = go(&sb, &["-s", "kim"], &["status"], true);
    assert!(st.starts_with("kimlik: kim\n"), "{st}");
    assert!(st.contains("steward -s kim on"), "{st}");
    // default: başlık yok
    let st = go(&sb, &["-s", "default"], &["status"], true);
    assert!(st.starts_with("değnekçi:"), "{st}");
    let p = go(&sb, &["--steward=iso"], &["persona"], true);
    assert!(p.starts_with("izo kişiliği"), "{p}");
    let p = go(&sb, &["-s", "kim"], &["persona"], true);
    assert!(p.starts_with("ortak persona"), "{p}");
    let b = go(&sb, &["-s", "iso"], &["projects"], true);
    assert!(b.contains("iproj") && !b.contains("dproj"), "{b}");
    let s = go(&sb, &["-s", "iso"], &["summary", "--date", D], true);
    assert!(!s.contains("default"), "{s}");
}

#[test]
fn brain_and_exclude_check_per_identity() {
    let sb = Sandbox::new();
    fixture(&sb);
    for prefix in [&["-s", "iso"][..], &["--steward=kim"], &["-s", "default"]] {
        for cmd in [&["brain"][..], &["brain", "status"]] {
            let a = with(prefix, cmd);
            let mut v = vec!["steward"];
            v.extend(a.iter().map(String::as_str));
            // gerçek /proc taraması: Rust devredebilir; çıktı yine de Python ile aynı olmalı
            let py = run(&sb, &py_cops(), &v, &[], false);
            let rs = run(&sb, &bin(), &v, &[], false);
            same(&py, &rs, &format!("{v:?}"));
        }
    }
    let out = go(&sb, &["-s", "iso"], &["exclude-check"], true);
    assert!(out.contains("iproj") || out.contains("ipl"), "{out}");
}

#[test]
fn unknown_invalid_reserved_and_odd_forms_go_to_python() {
    let sb = Sandbox::new();
    fixture(&sb);
    for sid in [
        "nope",
        "Bad",
        "x",
        "default2",
        "stewards",
        "all",
        "service",
        "services",
        "steward",
        "degnekci",
        "degnekcix",
        "iso1",
        "İso",
        "a b",
        "abcdefghijklmnopq",
        "",
    ] {
        for cmd in [
            &["questions"][..],
            &["status"],
            &["projects"],
            &["persona"],
            &["log"],
            &["summary", "--date", D],
            &["brain"],
        ] {
            let a = with(&["-s", sid], cmd);
            let mut v = vec!["steward"];
            v.extend(a.iter().map(String::as_str));
            let py = run(&sb, &py_cops(), &v, &[], false);
            let rs = run(&sb, &bin(), &v, &[], false);
            same(&py, &rs, &format!("{v:?}"));
            let alone = run(&sb, &bin(), &v, &[], true);
            assert_eq!(alone.status.code(), Some(125), "{v:?}");
        }
        let v = ["steward", &format!("--steward={sid}"), "questions"];
        same(
            &run(&sb, &py_cops(), &v, &[], false),
            &run(&sb, &bin(), &v, &[], false),
            &format!("{v:?}"),
        );
        assert_eq!(
            run(&sb, &bin(), &v, &[], true).status.code(),
            Some(125),
            "{v:?}"
        );
    }
    // Python'un kimlik doğrulamadığı `list`: bilinmeyen kimlik de çalışır (kimlik kullanılmaz)
    for sid in ["nope", "iso", "Bad"] {
        let v = ["steward", "-s", sid, "list"];
        let py = run(&sb, &py_cops(), &v, &[], false);
        let rs = run(&sb, &bin(), &v, &[], false);
        same(&py, &rs, &format!("{v:?}"));
    }
    // argparse'ın başka biçimleri: hepsi Python'a
    for v in [
        &["steward", "--stew", "iso", "questions"][..],
        &["steward", "--stewar=iso", "questions"],
        &["steward", "-siso", "questions"],
        &["steward", "-s=iso", "questions"],
        &["steward", "questions", "-s", "iso"],
        &["steward", "questions", "--steward=iso"],
        &["steward", "status", "-s", "iso"],
        &["steward", "-s", "iso", "-s", "kim", "questions"],
        &["steward", "-s"],
        &["steward", "--steward"],
        &["steward", "-s", "-h", "questions"],
        &["steward", "-s", "iso", "questions", "--all", "x"],
    ] {
        let py = run(&sb, &py_cops(), v, &[], false);
        let rs = run(&sb, &bin(), v, &[], false);
        same(&py, &rs, &format!("{v:?}"));
        assert_eq!(
            run(&sb, &bin(), v, &[], true).status.code(),
            Some(125),
            "{v:?}"
        );
    }
}

#[test]
fn env_steward_still_delegated_even_with_option() {
    let sb = Sandbox::new();
    fixture(&sb);
    for env in [("COPS_STEWARD", "iso"), ("COPS_STEWARD", "kim")] {
        for a in [
            &["steward", "-s", "iso", "questions"][..],
            &["steward", "questions"],
            &["steward", "-s", "default", "status"],
        ] {
            let py = run(&sb, &py_cops(), a, &[env], false);
            let rs = run(&sb, &bin(), a, &[env], false);
            same(&py, &rs, &format!("{a:?} {env:?}"));
            assert_eq!(
                run(&sb, &bin(), a, &[env], true).status.code(),
                Some(125),
                "{a:?}"
            );
        }
    }
}

#[test]
fn sid_data_variants() {
    let sb = Sandbox::new();
    fixture(&sb);
    // kimliğin dizini/dosyaları yok (kim): boş çıktılar
    for cmd in CMDS {
        go(&sb, &["-s", "kim"], cmd, true);
    }
    // bozuk veriler: devir (Python kararı), ama çıktı yine eşit
    for (rel, body) in [
        ("steward/stewards/iso/questions.json", "[bozuk"),
        ("steward/stewards/iso/projects.json", "{bozuk"),
        ("steward/stewards/iso/state.json", "{bozuk"),
        ("steward/stewards/iso/jobs.json", "[bozuk"),
    ] {
        let orig = fs::read(sb.state().join(rel)).unwrap();
        put_raw(&sb, rel, body);
        for cmd in [
            &["questions"][..],
            &["projects"],
            &["status"],
            &["summary", "--date", D],
        ] {
            let v: Vec<&str> = ["steward", "-s", "iso"]
                .iter()
                .chain(cmd)
                .copied()
                .collect();
            let py = run(&sb, &py_cops(), &v, &[], false);
            let rs = run(&sb, &bin(), &v, &[], false);
            // Python bozuk belgede kanıt yedeği yazabilir: Rust tarafı yalnız aynı çıktıyı vermeli
            same(&py, &rs, &format!("{rel} {v:?}"));
        }
        fs::write(sb.state().join(rel), orig).unwrap();
    }
    // kimlik bloğunda dize olmayan beyin alanı / persona: devir, çıktı eşit
    for stewards in [
        json!({"iso": {"brain_model": 5}}),
        json!({"iso": {"persona_text": 7}}),
        json!({"iso": {"label": ["x"]}}),
        json!({"iso": {"label": "  boşluklu  ", "mode": "weird", "enabled": "evet", "tick_seconds": "20"}}),
    ] {
        put(
            &sb,
            "settings.json",
            &json!({"steward": {"brain_effort": "high"}, "stewards": stewards}),
        );
        for cmd in [
            &["status"][..],
            &["persona"],
            &["brain"],
            &["dry-report"],
            &["summary", "--date", D],
        ] {
            let v: Vec<&str> = ["steward", "-s", "iso"]
                .iter()
                .chain(cmd)
                .copied()
                .collect();
            let py = run(&sb, &py_cops(), &v, &[], false);
            let rs = run(&sb, &bin(), &v, &[], false);
            same(&py, &rs, &format!("{stewards} {v:?}"));
        }
    }
    // kimlik yalnız diskte (ayarda yok): Python "bilinmeyen" der
    put(&sb, "settings.json", &json!({}));
    let v = ["steward", "-s", "iso", "questions"];
    same(
        &run(&sb, &py_cops(), &v, &[], false),
        &run(&sb, &bin(), &v, &[], false),
        "ayarsız iso",
    );
    assert_eq!(run(&sb, &bin(), &v, &[], true).status.code(), Some(125));
}

/// Alt komutsuz `steward -s SID` Python'da `status`a düşer (`run()`): Rust `-s SID` tek başına `status` eşler, çıktı bayt-eşit.
#[test]
fn bare_sid_falls_back_to_status() {
    let sb = Sandbox::new();
    fixture(&sb);
    for sid in ["iso", "kim", "default", "rev"] {
        for form in [
            vec!["-s".to_string(), sid.to_string()],
            vec![format!("--steward={sid}")],
            vec!["--steward".to_string(), sid.to_string()],
        ] {
            let mut a: Vec<&str> = vec!["steward"];
            a.extend(form.iter().map(String::as_str));
            let out = parity(&sb, &a, &[], true);
            let bare = String::from_utf8_lossy(&out.stdout).into_owned();
            // `status` açıkça verilmiş haliyle aynı olmalı
            let mut b = a.clone();
            b.push("status");
            let explicit = parity(&sb, &b, &[], true);
            assert_eq!(bare, String::from_utf8_lossy(&explicit.stdout), "{a:?}");
        }
    }
    // tanımsız/geçersiz kimlik: Python hata metnini kendisi verir (devir)
    for sid in ["nope", "Bad", "x"] {
        let v = ["steward", "-s", sid];
        let py = run(&sb, &py_cops(), &v, &[], false);
        let rs = run(&sb, &bin(), &v, &[], false);
        same(&py, &rs, &format!("{v:?}"));
        assert_eq!(
            run(&sb, &bin(), &v, &[], true).status.code(),
            Some(125),
            "{v:?}"
        );
    }
    // COPS_STEWARD dolu: Python karar verir
    let v = ["steward", "-s", "iso"];
    let env = [("COPS_STEWARD", "kim")];
    same(
        &run(&sb, &py_cops(), &v, &env, false),
        &run(&sb, &bin(), &v, &env, false),
        "env",
    );
    assert_eq!(run(&sb, &bin(), &v, &env, true).status.code(), Some(125));
}
