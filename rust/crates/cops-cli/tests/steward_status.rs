//! CLI-2 dilim E2b `steward status`: Rust <-> Python PARİTE (stdout, stderr, çıkış kodu). Geçici HOME/CLAUDEOPS_DIR; gerçek
//! `~/.claude`, panel ve ağ kullanılmaz. Rust hiçbir şey yazmaz.
//!
//! Saat: iki taraf da gerçek `time.time()` kullanır (Rust ikilisine saat enjekte edilemez); bu yüzden göreli süreler
//! "kova ortasında" (örn. 150 sn = 2dk, 7500 sn = 2s) seçilir ve iki koşu arası sapma (< 1 sn) sonucu değiştirmez.
//! `time.strftime` için TZ=Europe/Istanbul iki tarafta da sabit.
mod common;
use common::{bin, py_cops, same, Sandbox};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// `date` ile Istanbul yerel saati (günlük `ts` alanı).
fn local(ts: f64) -> String {
    let o = Command::new("date")
        .env("TZ", "Europe/Istanbul")
        .args(["-d", &format!("@{}", ts as i64), "+%Y-%m-%dT%H:%M:%S"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn put(sb: &Sandbox, rel: &str, v: &Value) {
    let p = sb.state().join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, v.to_string()).unwrap();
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

fn run(sb: &Sandbox, prog: &Path, args: &[&str], env: &[(&str, String)], py_off: bool) -> Output {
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

/// Python = oracle; Rust (Python'lu ve Python'suz) aynı çıktıyı vermeli; durum dizini değişmemeli.
fn check_env(sb: &Sandbox, what: &str, env: &[(&str, String)]) -> String {
    let args = ["steward", "status"];
    let py = run(sb, &py_cops(), &args, env, false);
    let before = snapshot(&sb.state());
    let rs = run(sb, &bin(), &args, env, false);
    same(&py, &rs, what);
    let alone = run(sb, &bin(), &args, env, true);
    same(&py, &alone, &format!("{what}: Python'suz"));
    assert_eq!(
        before,
        snapshot(&sb.state()),
        "{what}: Rust durum dizinini değiştirdi"
    );
    assert_eq!(
        py.status.code(),
        Some(0),
        "{what}: {}",
        String::from_utf8_lossy(&py.stderr)
    );
    String::from_utf8_lossy(&py.stdout).into_owned()
}

fn check(sb: &Sandbox, what: &str) -> String {
    check_env(sb, what, &[])
}

fn delegated(sb: &Sandbox, what: &str, args: &[&str], env: &[(&str, String)]) {
    let o = run(sb, &bin(), args, env, true);
    assert_eq!(
        o.status.code(),
        Some(125),
        "{what}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn empty_state() {
    let sb = Sandbox::new();
    let out = check(&sb, "boş");
    assert!(
        out.contains("KAPALI") && out.contains("açmak için"),
        "{out}"
    );
}

#[test]
fn settings_variants() {
    let sb = Sandbox::new();
    put(
        &sb,
        "settings.json",
        &json!({"steward": {"enabled": true, "mode": "act", "tick_seconds": 60, "tour_minutes": 7,
            "max_active": 9, "brain_name": "degnekci", "brain_cli": "codex", "brain_model": "m-1",
            "brain_effort": "low", "card_refresh": false}}),
    );
    let out = check(&sb, "açık");
    assert!(
        out.contains("AÇIK")
            && out.contains("mod=act")
            && out.contains("codex m-1 low")
            && !out.contains("açmak için"),
        "{out}"
    );
    put(
        &sb,
        "settings.json",
        &json!({"steward": {"enabled": false, "mode": "observe", "brain_model": ""}}),
    );
    let out = check(&sb, "kapalı");
    assert!(out.contains("varsayılan"), "{out}");
}

#[test]
fn projects_all_phases() {
    let sb = Sandbox::new();
    put(
        &sb,
        "steward/projects.json",
        &json!({
            "a_idea": {"phase": "idea"}, "b_plan": {"phase": "planning", "only_task": true},
            "c_pl": {"phase": "planned", "only_task": "on"}, "c_pl2": {"phase": "planned", "only_task": "false"},
            "d_pause": {"phase": "paused", "host": "local"}, "e_done": {"phase": "done", "only_task": 1},
            "f_odd": {"phase": "weird"}, "g_nophase": {}, "Bad Name": {"phase": "done"}, "h_notdict": 5,
            "i_host_blank": {"phase": "planned", "host": "  "}
        }),
    );
    let out = check(&sb, "fazlar");
    assert!(out.contains("yalnız görev: b_plan, c_pl, e_done"), "{out}");
    assert!(out.contains("(toplam 9)"), "{out}");
}

#[test]
fn questions_ideas_cards() {
    let sb = Sandbox::new();
    let t = now();
    let qs: Vec<Value> = (1..=7)
        .map(|i| {
            json!({"id": format!("q{i}"), "project": if i == 2 { "" } else { "kitap" },
            "text": format!("soru {i} {}", "ç".repeat(150)), "created_at": t - 100.0, "status": "open"})
        })
        .chain([
            json!({"id": "qa", "project": "x", "text": "cevaplı", "created_at": t, "status": "answered", "answer": "e"}),
            json!({"text": "kimliksiz", "project": "x", "created_at": t}),
        ])
        .collect();
    put(&sb, "steward/questions.json", &json!(qs));
    put(
        &sb,
        "steward/ideas.json",
        &json!([
            {"id": "i1", "text": "a", "created_at": t},
            {"id": "i2", "text": "b", "created_at": t, "status": "new"},
            {"id": "i3", "text": "c", "created_at": t, "status": "dropped"},
        ]),
    );
    put(
        &sb,
        "steward/cards/kitap.json",
        &json!({"summarized": true, "stale": true, "next_step": "x"}),
    );
    put(
        &sb,
        "steward/cards/ham_p.json",
        &json!({"summarized": false}),
    );
    put(
        &sb,
        "steward/cards/serbest.json",
        &json!({"next_step": "y"}),
    );
    put(&sb, "steward/cards/Bad.json", &json!({"summarized": false}));
    put_raw(&sb, "steward/cards/dizi.json", "[1,2]");
    let out = check(&sb, "sorular");
    assert!(out.contains("açık soru: 7   yeni fikir: 2"), "{out}");
    assert!(out.contains("kartlar: 3 (ham 1, bayat 1)"), "{out}");
    assert_eq!(out.matches("  ? [").count(), 5, "{out}");
}

#[test]
fn state_outcomes_loops_api_errors() {
    let sb = Sandbox::new();
    let t = now();
    put(
        &sb,
        "steward/state.json",
        &json!({
            "pending_items": 3, "last_tick": t - 150.0, "last_tour": t - 7500.0,
            "ho_pending": {"alfa": {"at": 1}, "beta": 2},
            "loop_guard": {"nudge|alfa": {"until": t + 7200.0}, "x|y": {"until": t - 5.0}, "bad": 3, "restart|beta": {"until": t + 90000.0}},
            "api_err": {"degnekci": {"since": t - 5000.0, "nudges": 2, "gave_up": true},
                        "alfa": {"since": t - 200000.0, "nudges": 0, "gave_up": false}, "z": 4}
        }),
    );
    let ev = |kind: Option<&str>, result: &str, off: f64, event: &str| {
        let mut m = json!({"ts": local(t - off), "event": event, "result": result});
        if let Some(k) = kind {
            m["kind"] = json!(k);
        }
        m.to_string()
    };
    let log = [
        ev(Some("nudge"), "changed", 600.0, "outcome"),
        ev(Some("nudge"), "unchanged", 700.0, "outcome"),
        ev(Some("restart"), "changed", 800.0, "outcome"),
        ev(None, "x", 900.0, "outcome"),
        ev(Some("nudge"), "changed", 90000.0, "outcome"),
        ev(Some("nudge"), "changed", 100.0, "tick"),
        "bozuk satir".to_string(),
        String::new(),
        "[1,2]".to_string(),
    ]
    .join("\n");
    put_raw(&sb, "steward/log.jsonl", &format!("{log}\n"));
    let out = check(&sb, "durum");
    assert!(
        out.contains("sonuç (24 sa, etkili/etkisiz): None 0/1  nudge 1/1  restart 1/0"),
        "{out}"
    );
    assert!(
        out.contains("BEYİN degnekci") && out.contains("BIRAKILDI"),
        "{out}"
    );
    assert!(
        out.contains("handover bekleyen: alfa, beta")
            && out.contains("döngü durduruldu: nudge -> alfa"),
        "{out}"
    );
}

#[test]
fn ho_pending_list_and_empty() {
    let sb = Sandbox::new();
    put(
        &sb,
        "steward/state.json",
        &json!({"ho_pending": ["a", "b"], "pending_items": null}),
    );
    let out = check(&sb, "liste");
    assert!(
        out.contains("handover bekleyen: a, b") && out.contains("bekleyen madde: None"),
        "{out}"
    );
    put(
        &sb,
        "steward/state.json",
        &json!({"ho_pending": {}, "pending_items": "x", "last_tick": 0}),
    );
    let out = check(&sb, "boş sözlük");
    assert!(
        !out.contains("handover") && out.contains("son tick: -"),
        "{out}"
    );
}

#[test]
fn ownership_conflict() {
    let sb = Sandbox::new();
    put(
        &sb,
        "settings.json",
        &json!({"stewards": {"iso": {"label": "i"}, "rev": {"role": "reviewer"}, "zeta": {}}}),
    );
    put(
        &sb,
        "steward/projects.json",
        &json!({"ortak": {"phase": "planned"}, "tek": {}, "ucluk": {}}),
    );
    put(
        &sb,
        "steward/stewards/iso/projects.json",
        &json!({"ortak": {}, "ucluk": {}}),
    );
    put(
        &sb,
        "steward/stewards/zeta/projects.json",
        &json!({"ucluk": {}, "baska": {}}),
    );
    put(
        &sb,
        "steward/stewards/rev/projects.json",
        &json!({"tek": {}}),
    );
    let out = check(&sb, "çakışma");
    assert!(
        out.contains("'ortak' (default, iso)")
            && out.contains("'ucluk' (default, iso, zeta)")
            && !out.contains("'tek'"),
        "{out}"
    );
}

#[test]
fn jobs_queue() {
    let sb = Sandbox::new();
    put(
        &sb,
        "steward/jobs.json",
        &json!([
            {"id": "1", "service": "varaka", "state": "queued", "created_at": 1},
            {"id": "2", "state": "done"},
            {"id": "3", "state": "done", "delivered": true},
            {"id": "4", "state": "awaiting_approval"},
            {"id": "5", "state": "awaiting_approval", "notified": ["awaiting_approval"]},
            {"id": "6", "state": "failed", "attempts": 5},
            {"id": "7", "state": "weird_new"},
            {"id": "8"},
            "x", 5
        ]),
    );
    let out = check(&sb, "iş kuyruğu");
    assert!(out.contains("iş kuyruğu:"), "{out}");
    put(&sb, "steward/jobs.json", &json!([]));
    let out = check(&sb, "boş kuyruk");
    assert!(!out.contains("iş kuyruğu"), "{out}");
    put(&sb, "steward/jobs.json", &json!({"not": "list"}));
    check(&sb, "kök dizi değil");
}

#[test]
fn freshness_stale_and_fresh() {
    let sb = Sandbox::new();
    let git = |d: &Path, a: &[&str]| {
        let o = Command::new("git")
            .arg("-C")
            .arg(d)
            .args([
                "-c",
                "user.email=a@b",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(a)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{a:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    };
    let mk = |name: &str, n: usize| {
        let d = sb.t.path().join(name);
        fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q"]);
        let mut first = String::new();
        for i in 0..n {
            fs::write(d.join("f"), i.to_string()).unwrap();
            git(&d, &["add", "f"]);
            git(&d, &["commit", "-q", "-m", &format!("c{i}")]);
            if i == 0 {
                first = git(&d, &["rev-parse", "--short", "HEAD"]);
            }
        }
        let head = git(&d, &["rev-parse", "--short", "HEAD"]);
        (d, first, head)
    };
    let (u, u_first, u_head) = mk("usrc", 4);
    let (z, z_first, z_head) = mk("zsrc", 2);
    let bin = sb.t.path().join("fbin");
    fs::create_dir_all(&bin).unwrap();
    let env = |u_built: &str, z_built: &str| {
        fs::write(
            bin.join("ucli.info"),
            format!("x=1\r\nsource_git = {u_built}\n"),
        )
        .unwrap();
        fs::write(bin.join("uzakgoz.info"), format!("source_git={z_built}\n")).unwrap();
        vec![
            ("UCLI_BIN", bin.join("ucli").display().to_string()),
            ("UZAKGOZ_BIN", bin.join("uzakgoz").display().to_string()),
            ("UNIFIED_CLI_DIR", u.display().to_string()),
            ("UZAKGOZ_DIR", z.display().to_string()),
        ]
    };
    let out = check_env(&sb, "iki bayat", &env(&u_first, &z_first));
    assert!(
        out.contains(&format!(
            "bin/ucli 3 commit geride (derlenen {u_first}, HEAD {u_head})"
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "bin/uzakgoz 1 commit geride (derlenen {z_first}, HEAD {z_head})"
        )),
        "{out}"
    );
    let out = check_env(&sb, "taze", &env(&u_head, &z_head));
    assert!(!out.contains("geride"), "{out}");
    let out = check_env(&sb, "kaynak '-' ve bilinmeyen sürüm", &env("-", "deadbee"));
    assert!(!out.contains("geride"), "{out}");
    // kapalı kimlik + bayat: uyarı "açmak için" satırından SONRA
    let out = check_env(&sb, "sıra", &env(&u_first, &z_head));
    assert!(
        out.find("açmak için").unwrap() < out.find("bin/ucli").unwrap(),
        "{out}"
    );
    // kaynak dizini yok: uyarı yok
    let mut e = env(&u_first, &z_first);
    e[2].1 = sb.t.path().join("yok").display().to_string();
    let out = check_env(&sb, "kaynak yok", &e);
    assert!(!out.contains("bin/ucli"), "{out}");
}

#[test]
fn remote_project_without_token_is_native() {
    // F2: uzak proje artık Rust'ta; sandbox'ta web.token YOK: iki taraf da bağlanmadan "bilinmiyor" der (canlı panele gidilmez)
    let sb = Sandbox::new();
    put(
        &sb,
        "steward/projects.json",
        &json!({"yerel": {}, "uzak": {"host": "node_b"}}),
    );
    let out = check(&sb, "uzak, token yok");
    assert!(
        out.contains("uzak host sağlığı: bilinmiyor (panel yanıt vermedi)  node_b"),
        "{out}"
    );
}

#[test]
fn delegated_inputs() {
    let sb = Sandbox::new();
    put(&sb, "steward/projects.json", &json!({"yerel": {}}));
    check(&sb, "sağlam taban");
    delegated(&sb, "-s", &["steward", "-s", "iso", "status"], &[]);
    delegated(&sb, "ek argüman", &["steward", "status", "x"], &[]);
    delegated(
        &sb,
        "COPS_STEWARD",
        &["steward", "status"],
        &[("COPS_STEWARD", "iso".into())],
    );
    delegated(
        &sb,
        "DB_URL",
        &["steward", "status"],
        &[("CLAUDEOPS_DB_URL", "postgres://x".into())],
    );
    for (what, rel, body) in [
        ("settings bozuk", "settings.json", "{bozuk"),
        (
            "settings dize olmayan brain",
            "settings.json",
            r#"{"steward":{"brain_name":5}}"#,
        ),
        ("projects bozuk", "steward/projects.json", "{bozuk"),
        ("questions bozuk", "steward/questions.json", "[bozuk"),
        (
            "questions alan türü",
            "steward/questions.json",
            r#"[{"id":"q","project":"p","text":5,"created_at":1}]"#,
        ),
        ("ideas bozuk", "steward/ideas.json", "[bozuk"),
        ("state bozuk", "steward/state.json", "{bozuk"),
        (
            "state last_tick dize",
            "steward/state.json",
            r#"{"last_tick":"5"}"#,
        ),
        (
            "state ho_pending dize",
            "steward/state.json",
            r#"{"ho_pending":"ab"}"#,
        ),
        (
            "state loop_guard dize",
            "steward/state.json",
            r#"{"loop_guard":"x"}"#,
        ),
        ("jobs bozuk", "steward/jobs.json", "[bozuk"),
        (
            "jobs attempts dize",
            "steward/jobs.json",
            r#"[{"id":"1","state":"done","attempts":"x"}]"#,
        ),
        ("kart bozuk", "steward/cards/kart.json", "{bozuk"),
        ("services bozuk", "steward/services.json", "{bozuk"),
        (
            "log outcome ts int",
            "steward/log.jsonl",
            "{\"event\":\"outcome\",\"ts\":5}\n",
        ),
    ] {
        let sb = Sandbox::new();
        put(&sb, "steward/projects.json", &json!({"yerel": {}}));
        put_raw(&sb, rel, body);
        delegated(&sb, what, &["steward", "status"], &[]);
    }
}

#[test]
fn log_cr_null_ts_and_invalid_utf8_parity() {
    let sb = Sandbox::new();
    put(&sb, "steward/projects.json", &json!({"yerel": {}}));
    let mut raw =
        b"{\"event\":\"outcome\",\"ts\":\"9999\",\"kind\":\"k\",\"result\":\"changed\"}\r\n\
{\"event\":\"outcome\",\"ts\":\"9999\",\"kind\":\"k\",\"result\":\"no\"}\r\
{\"event\":\"outcome\",\"ts\":null,\"kind\":\"z\"}\n"
            .to_vec();
    raw.extend_from_slice(b"\xff\xfeoutcome\n[1]\n\n");
    fs::write(sb.state().join("steward/log.jsonl"), raw).unwrap();
    let out = check(&sb, "CR/null ts/UTF-8 dışı satırlar");
    assert!(
        out.contains("sonuç (24 sa, etkili/etkisiz): k 1/1"),
        "{out}"
    );
}

#[test]
fn log_nan_field_parity_and_unparsable_outcome_is_delegated() {
    let sb = Sandbox::new();
    put(&sb, "steward/projects.json", &json!({"yerel": {}}));
    put_raw(
        &sb,
        "steward/log.jsonl",
        "{\"event\":\"outcome\",\"ts\":\"9999\",\"kind\":\"k\",\"x\":NaN}\n",
    );
    let out = check(&sb, "NaN alanı");
    assert!(
        out.contains("sonuç (24 sa, etkili/etkisiz): k 0/1"),
        "{out}"
    );
    // ayrıştırılamayan ve `outcome` geçen satır: Rust devreder, Python yine aynı çıktıyı verir
    put_raw(
        &sb,
        "steward/log.jsonl",
        "{\"event\":\"outcome\",\"ts\":\"9999\",\"x\":\"\\ud800\"\n",
    );
    delegated(&sb, "ayrıştırılamayan", &["steward", "status"], &[]);
    let py = run(&sb, &py_cops(), &["steward", "status"], &[], false);
    let rs = run(&sb, &bin(), &["steward", "status"], &[], false);
    same(&py, &rs, "ayrıştırılamayan: Python'a devir");
}
