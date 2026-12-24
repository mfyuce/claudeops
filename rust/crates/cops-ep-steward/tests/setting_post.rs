//! G7 dilim 46: AYAR/KAYIT POST uçlarının (`config`, `quota`, `enable`, `brain`, `identity/create|remove`, `project`, `register`)
//! gerçek `web_steward.http_post` ile BAYT BAYT paritesi (yanıt + yazılan belgeler/ayar/günlük + dual/db satırları + dış dünya
//! çağrı günlüğü). Python ve Rust AYNI başlangıç dünyasıyla iki ayrı yalıtılmış dizinde koşar (`@ROOT@` her tarafta kendi kökü
//! olur); saat/kimlik sabit; dış dünya ([`SetPorts`]) senaryo belgesiyle iki tarafa AYNI verilir. Kehanet: `ORACLE_PY` ya da
//! bu ağaçın `py/`si (main'in `py/`si ile de geçer).
mod common;
use common::set::{norm_json, python_set, rust_set, shared_home, state_of};
use common::*;
use cops_state::{Backend, Json};
use std::sync::atomic::{AtomicUsize, Ordering};

const SETTINGS: &str = r#"{"stewards": {"iso": {"label": "Isolasyon", "enabled": "on", "mode": "act"}, "rev": {"role": "reviewer"}, "gen": {"role": "generic"}, "eng": {"engine": "rust"}}, "steward": {"enabled": "on", "tick_seconds": "60"}}"#;
/// `SETTINGS` + `mode: act` (beynin kayıt çağrısı observe'da kurudur, Python'a bırakılır).
const ACT: &str = r#"{"stewards": {"iso": {"label": "Isolasyon", "enabled": "on", "mode": "act"}, "rev": {"role": "reviewer"}}, "steward": {"enabled": "on", "mode": "act"}}"#;
const PROJECTS: &str = r#"{
 "alpha": {"phase": "planned", "priority": 2, "goal": "bir", "notes": "n", "visits": 3, "zzz": 1},
 "beta": {"phase": "paused", "priority": 4},
 "done1": {"phase": "done"},
 "ucuz": {"phase": "planned", "host": "node_b"},
 "bad name!": {"phase": "planned"},
 "bozuk": 5
}"#;
const ISO_PROJECTS: &str = r#"{"isop": {"phase": "planned"}, "ncs2": {"phase": "planned"}}"#;
const ROSTER: &str = "name\tcwd\tmodel\tcli\nalpha\t@ROOT@/proj/alpha\tm\tclaude\nbeta\t@ROOT@/proj/beta\tm\tclaude\nnewp\t@ROOT@/proj/newp\tm\tclaude\ngamma\t@ROOT@/proj/gamma\tm\tclaude\n";
const SERVICES: &str = r#"{"varaka": {"url": "http://127.0.0.1:1/x", "match": "prefix"}, "exa": {"url": "http://127.0.0.1:1/y", "match": "exact"}}"#;

struct Sc {
    name: String,
    path: &'static str,
    query: &'static str,
    body: String,
    files: Vec<(String, String)>,
    /// İçeriği `@LINK@<hedef>` olan girdi sembolik bağ kurulur.
    root_files: Vec<(String, String)>,
    ports: String,
    defer: bool,
}

fn sc(name: &str, path: &'static str, query: &'static str, body: &str) -> Sc {
    Sc {
        name: name.into(),
        path,
        query,
        body: body.into(),
        files: vec![],
        root_files: vec![],
        ports: "{}".into(),
        defer: false,
    }
}

impl Sc {
    fn files(mut self, f: &[(&str, &str)]) -> Sc {
        self.files
            .extend(f.iter().map(|(a, b)| (a.to_string(), b.to_string())));
        self
    }
    fn root(mut self, f: &[(&str, &str)]) -> Sc {
        self.root_files
            .extend(f.iter().map(|(a, b)| (a.to_string(), b.to_string())));
        self
    }
    fn ports(mut self, p: &str) -> Sc {
        self.ports = p.into();
        self
    }
    fn defer(mut self) -> Sc {
        self.defer = true;
        self
    }
}

fn fresh(b: Backend, sc: &Sc) -> Env {
    let e = env(b);
    let root = e.root.to_string_lossy().to_string();
    let sub = |s: &str| s.replace("@ROOT@", &root);
    e.write("settings.json", SETTINGS);
    e.write("steward/projects.json", sub(PROJECTS));
    e.write("steward/stewards/iso/projects.json", ISO_PROJECTS);
    e.write("steward/services.json", SERVICES);
    e.write("roster.tsv", sub(ROSTER));
    e.write(
        "models.tsv",
        "name\tmodel\nalpha\tm\nbeta\tm\nnewp\tm\ngamma\tm\n",
    );
    for (rel, data) in &sc.files {
        e.write(rel, sub(data));
    }
    for (rel, data) in &sc.root_files {
        let p = e.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        match sub(data).strip_prefix("@LINK@") {
            Some(target) => std::os::unix::fs::symlink(target, p).unwrap(),
            None => std::fs::write(p, sub(data)).unwrap(),
        }
    }
    e
}

fn cut(s: &str) -> String {
    let t: String = s.chars().take(700).collect();
    t
}

/// Durum karşılaştırması: yalnız FARKLI anahtarlar (kısaltılmış).
fn diff_state(a: &[(String, String)], b: &[(String, String)]) -> String {
    let mut out = String::new();
    let keys: std::collections::BTreeSet<&String> = a
        .iter()
        .map(|x| &x.0)
        .chain(b.iter().map(|x| &x.0))
        .collect();
    for k in keys {
        let x = a.iter().find(|y| &y.0 == k).map(|y| y.1.as_str());
        let y = b.iter().find(|z| &z.0 == k).map(|z| z.1.as_str());
        if x != y {
            out.push_str(&format!(
                "\n   belge `{k}`:\n     rust  : {}\n     python: {}",
                cut(&format!("{x:?}")),
                cut(&format!("{y:?}"))
            ));
        }
    }
    out
}

fn calm(mut v: Vec<(String, String)>) -> Vec<(String, String)> {
    v.retain(|(k, _)| !k.ends_with(".lock") && !k.ends_with("diag.log"));
    v
}

fn run_one(b: Backend, sc: &Sc) -> Result<(), String> {
    let (pe, re) = (fresh(b, sc), fresh(b, sc));
    let body_of =
        |e: &Env| Json::parse(&sc.body.replace("@ROOT@", &e.root.to_string_lossy())).unwrap();
    let scn_of =
        |e: &Env| Json::parse(&sc.ports.replace("@ROOT@", &e.root.to_string_lossy())).unwrap();
    let tag = format!("{b:?} {}", sc.name);
    if sc.defer {
        // dual/db aynası OKUMADA da dolar (Python da öyle): belge satırları (`db:`) karşılaştırılmaz, dosyalar karşılaştırılır
        let files = |v: Vec<(String, String)>| -> Vec<(String, String)> {
            calm(v)
                .into_iter()
                .filter(|(k, _)| !k.starts_with("db:"))
                .collect()
        };
        let before = files(state_of(&re, b));
        let (r, _calls) = rust_set(&re, b, sc.path, sc.query, &body_of(&re), &scn_of(&re));
        if let Some(r) = r {
            return Err(format!(
                "{tag}: Python'a bırakılmalıydı, Rust cevapladı: {}",
                cut(&r.to_compact())
            ));
        }
        let after = files(state_of(&re, b));
        if after != before {
            return Err(format!(
                "{tag}: yazmamalıydı{}",
                diff_state(&after, &before)
            ));
        }
        return Ok(());
    }
    let py = python_set(&pe, b, sc.path, sc.query, &body_of(&pe), &scn_of(&pe));
    if py.get("r").and_then(|r| r.get("__exc__")).is_some() {
        return Err(format!(
            "{tag}: Python istisna verdi: {}",
            cut(&py.to_compact())
        ));
    }
    let (r, calls) = rust_set(&re, b, sc.path, sc.query, &body_of(&re), &scn_of(&re));
    let Some(r) = r else {
        return Err(format!(
            "{tag}: Rust Python'a bıraktı; Python: {}",
            cut(&py.to_compact())
        ));
    };
    let mut errs = String::new();
    let (rr, pr) = (norm_json(&re, &r), norm_json(&pe, py.get("r").unwrap()));
    if rr != pr {
        errs.push_str(&format!(
            "\n   yanıt:\n     rust  : {}\n     python: {}",
            cut(&rr),
            cut(&pr)
        ));
    }
    // yan etkili çağrılar SIRAYLA; salt okuma kapıları (`fleet_status` vb.) Rust'ta yan etkiden önce sorulabilir: sıralı küme
    let split = |e: &Env, calls: &Json| -> (String, Vec<String>) {
        let (mut eff, mut ro) = (Vec::new(), Vec::new());
        for c in calls.as_array().unwrap() {
            let name = c
                .as_array()
                .and_then(|a| a.first())
                .and_then(Json::as_str)
                .unwrap_or("");
            let line = norm_json(e, c);
            if [
                "git_init",
                "register_project",
                "brain_control",
                "reopen_models",
                "remove_labels",
            ]
            .contains(&name)
            {
                eff.push(line);
            } else {
                ro.push(line);
            }
        }
        ro.sort();
        (eff.join("\n"), ro)
    };
    let (rc, pc) = (split(&re, &calls), split(&pe, py.get("calls").unwrap()));
    if rc != pc {
        errs.push_str(&format!(
            "\n   çağrılar:\n     rust  : {}\n     python: {}",
            cut(&format!("{rc:?}")),
            cut(&format!("{pc:?}"))
        ));
    }
    let (ps, rs) = (calm(state_of(&pe, b)), calm(state_of(&re, b)));
    if ps != rs {
        errs.push_str(&diff_state(&rs, &ps));
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(format!("{tag}:{errs}"))
    }
}

fn run_all(scs: Vec<Sc>) {
    shared_home();
    assert!(!scs.is_empty());
    let next = AtomicUsize::new(0);
    println!("SAYAC senaryo={}", scs.len());
    let fails = std::sync::Mutex::new(Vec::<String>::new());
    // hızlı yineleme: `COPS_SET_ONLY=<ad parçası>` (virgülle çoklu), `COPS_SET_BACKEND=files|dual|db`
    let only = std::env::var("COPS_SET_ONLY").ok();
    let backend = std::env::var("COPS_SET_BACKEND").ok();
    let jobs: Vec<(Backend, &Sc)> = BACKENDS
        .iter()
        .filter(|b| backend.as_deref().is_none_or(|w| w == mode(**b)))
        .flat_map(|b| scs.iter().map(move |s| (*b, s)))
        .filter(|(_, s)| {
            only.as_deref()
                .is_none_or(|o| o.split(',').any(|p| s.name.contains(p)))
        })
        .collect();
    println!("SAYAC kosu={}", jobs.len());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some((b, s)) = jobs.get(i) else { break };
                let one = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_one(*b, s)));
                match one {
                    Ok(Ok(())) => {}
                    Ok(Err(m)) => fails.lock().unwrap().push(m),
                    Err(_) => fails
                        .lock()
                        .unwrap()
                        .push(format!("{b:?} {}: PANİK", s.name)),
                }
            });
        }
    });
    let mut f = fails.into_inner().unwrap();
    f.sort();
    assert!(
        f.is_empty(),
        "{} senaryo başarısız:\n{}",
        f.len(),
        f.join("\n")
    );
}

fn cfg(name: &str, query: &'static str, body: &str) -> Sc {
    sc(name, "/api/steward/config", query, body)
}

#[test]
fn config_parity() {
    let mut v = vec![
        cfg("mode act", "", r#"{"key": "mode", "value": "act"}"#),
        cfg("mode observe iso", "steward=iso", r#"{"key": "mode", "value": "observe"}"#),
        cfg("mode geçersiz", "", r#"{"key": "mode", "value": "yok"}"#),
        cfg("mode sayı", "", r#"{"key": "mode", "value": 5}"#),
        cfg("mode yok", "", r#"{"key": "mode"}"#),
        cfg("brain_model ok", "", r#"{"key": "brain_model", "value": " claude-opus-5-5[1m] "}"#),
        cfg("brain_model boş siler", "", r#"{"key": "brain_model", "value": ""}"#)
            .files(&[("settings.json", r#"{"steward": {"brain_model": "x"}}"#)]),
        cfg("brain_model geçersiz", "", r#"{"key": "brain_model", "value": "a b"}"#),
        cfg("brain_model sayı", "", r#"{"key": "brain_model", "value": 7}"#),
        cfg("brain_model liste", "", r#"{"key": "brain_model", "value": [1]}"#),
        cfg("brain_model uzun", "", &format!(r#"{{"key": "brain_model", "value": "{}"}}"#, "a".repeat(81))),
        cfg("brain_service ok", "", r#"{"key": "brain_service", "value": " Anthropic "}"#),
        cfg("brain_service geçersiz", "", r#"{"key": "brain_service", "value": "a b"}"#),
        cfg("brain_max_cost 0.5", "", r#"{"key": "brain_max_cost_usd", "value": 0.5}"#),
        cfg("brain_max_cost virgül", "", r#"{"key": "brain_max_cost_usd", "value": "1,5"}"#),
        cfg("brain_max_cost yuvarla", "", r#"{"key": "brain_max_cost_usd", "value": "2.346"}"#),
        cfg("brain_max_cost yuvarla2", "", r#"{"key": "brain_max_cost_usd", "value": 0.1}"#),
        cfg("brain_max_cost sıfır", "", r#"{"key": "brain_max_cost_usd", "value": 0}"#),
        cfg("brain_max_cost 50", "", r#"{"key": "brain_max_cost_usd", "value": 50}"#),
        cfg("brain_max_cost 51", "", r#"{"key": "brain_max_cost_usd", "value": 51}"#),
        cfg("brain_max_cost eksi", "", r#"{"key": "brain_max_cost_usd", "value": -1}"#),
        cfg("brain_max_cost yazı", "", r#"{"key": "brain_max_cost_usd", "value": "abc"}"#),
        cfg("brain_max_cost nan", "", r#"{"key": "brain_max_cost_usd", "value": "nan"}"#),
        cfg("brain_max_cost null", "", r#"{"key": "brain_max_cost_usd"}"#),
        cfg("brain_max_cost yarım nokta", "", r#"{"key": "brain_max_cost_usd", "value": 0.125}"#).defer(),
        cfg("brain_effort ok", "", r#"{"key": "brain_effort", "value": " HIGH "}"#),
        cfg("brain_effort boş", "", r#"{"key": "brain_effort", "value": null}"#),
        cfg("brain_effort geçersiz", "", r#"{"key": "brain_effort", "value": "ultra"}"#),
        cfg("drain on", "", r#"{"key": "drain", "value": "on"}"#),
        cfg("drain true", "", r#"{"key": "drain", "value": true}"#),
        cfg("drain 0", "", r#"{"key": "drain", "value": 0}"#),
        cfg("drain yok", "", r#"{"key": "drain"}"#),
        cfg("auto_start yes", "steward=iso", r#"{"key": "auto_start", "value": "YES"}"#),
        cfg("ask_gate shadow", "", r#"{"key": "ask_gate", "value": " Shadow "}"#),
        cfg("ask_gate geçersiz", "", r#"{"key": "ask_gate", "value": "x"}"#),
        cfg("keepwarm act", "steward=iso", r#"{"key": "keepwarm", "value": "act"}"#),
        cfg("verify_provider boş", "", r#"{"key": "review_verify_provider", "value": ""}"#),
        cfg("verify_provider codex", "", r#"{"key": "review_verify_provider", "value": "codex"}"#),
        cfg("verify_mode self", "", r#"{"key": "review_verify_mode", "value": "self"}"#),
        cfg("claude_auth api", "", r#"{"key": "review_claude_auth", "value": "api"}"#),
        cfg("brain_cli ucli", "", r#"{"key": "brain_cli", "value": "ucli"}"#),
        cfg("evren_script off", "", r#"{"key": "review_evren_script", "value": "off"}"#),
        cfg("slots tipik", "", r#"{"key": "review_slots", "value": "agy=2, evren=1,codex=0"}"#),
        cfg("slots büyük harf", "", r#"{"key": "review_slots", "value": "AGY=03"}"#),
        cfg("slots off", "", r#"{"key": "review_slots", "value": " OFF "}"#),
        cfg("slots boş", "", r#"{"key": "review_slots", "value": ""}"#),
        cfg("slots bilinmeyen mod", "", r#"{"key": "review_slots", "value": "foo=2"}"#),
        cfg("slots 11", "", r#"{"key": "review_slots", "value": "agy=11"}"#),
        cfg("slots eksik eşit", "", r#"{"key": "review_slots", "value": "agy"}"#),
        cfg("slots sondaki virgül", "", r#"{"key": "review_slots", "value": "agy=2,"}"#),
        cfg("slots ascii dışı", "", r#"{"key": "review_slots", "value": "agy=²"}"#).defer(),
        cfg("slots anthropic", "", r#"{"key": "review_slots", "value": "anthropic=10"}"#),
        cfg("models tipik", "", r#"{"key": "review_agy_models", "value": " a-1, b.2 ,a-1,c:3/x@y[z] "}"#),
        cfg("models boş", "", r#"{"key": "review_evren_models", "value": ""}"#),
        cfg("models geçersiz", "", r#"{"key": "review_agy_models", "value": "a b"}"#),
        cfg("models çok", "", &format!(r#"{{"key": "review_claude_models", "value": "{}"}}"#, (0..41).map(|i| format!("m{i}")).collect::<Vec<_>>().join(","))),
        cfg("models uzun öğe", "", &format!(r#"{{"key": "review_claude_models", "value": "{}"}}"#, "a".repeat(121))),
        cfg("verify_model tek", "", r#"{"key": "review_verify_model", "value": "claude-sonnet-5-5"}"#),
        cfg("verify_model virgül", "", r#"{"key": "review_verify_model", "value": "a,b"}"#),
        cfg("verify_model tekrarlı", "", r#"{"key": "review_verify_model", "value": "a,a"}"#),
        cfg("int tick", "", r#"{"key": "tick_seconds", "value": 90}"#),
        cfg("int tick altı", "", r#"{"key": "tick_seconds", "value": 14}"#),
        cfg("int tick üstü", "", r#"{"key": "tick_seconds", "value": 3601}"#),
        cfg("int tick iso makine", "steward=iso", r#"{"key": "tick_seconds", "value": 90}"#),
        cfg("int max_starts_total iso", "steward=iso", r#"{"key": "max_starts_total", "value": 3}"#),
        cfg("int yazı sayı", "", r#"{"key": "max_active", "value": " 7 "}"#),
        cfg("int ondalık yazı", "", r#"{"key": "max_active", "value": "7.5"}"#),
        cfg("int ondalık", "", r#"{"key": "max_active", "value": 7.9}"#),
        cfg("int bool", "", r#"{"key": "review_max_tool_calls", "value": true}"#),
        cfg("int sıfır", "", r#"{"key": "review_max_tool_calls", "value": 0}"#),
        cfg("int null", "", r#"{"key": "max_active"}"#),
        cfg("int liste", "", r#"{"key": "max_active", "value": [1]}"#),
        cfg("int nan", "", r#"{"key": "max_active", "value": 1e999}"#).defer(),
        cfg("int dev", "", r#"{"key": "max_active", "value": 99999999999999999999999}"#),
        cfg("int iso idle", "steward=iso", r#"{"key": "idle_minutes", "value": 45}"#),
        cfg("int ctx kib", "", r#"{"key": "review_max_context_kib", "value": 1536}"#),
        cfg("bilinmeyen alan", "", r#"{"key": "yok", "value": 1}"#),
        cfg("anahtar boş", "", r#"{"value": 1}"#),
        cfg("beyin", "", r#"{"key": "mode", "value": "act", "actor": "brain"}"#),
        cfg("gövde kimlik", "", r#"{"key": "mode", "value": "act", "steward": "iso"}"#),
        cfg("reviewer kimliği", "steward=rev", r#"{"key": "idle_minutes", "value": 30}"#),
        cfg("bilinmeyen kimlik", "steward=yok", r#"{"key": "mode", "value": "act"}"#).defer(),
        cfg("rust motoru", "steward=eng", r#"{"key": "mode", "value": "act"}"#).defer(),
        cfg("ayar bozuk", "", r#"{"key": "mode", "value": "act"}"#)
            .files(&[("settings.json", "{bozuk")])
            .defer(),
        cfg("ayar dosyası yok", "", r#"{"key": "mode", "value": "act"}"#),
        cfg("blok değer yok", "", r#"{"key": "idle_minutes", "value": 12}"#)
            .files(&[("settings.json", r#"{"steward": {"mode": "act", "enabled": "on"}, "default_model": {"claude": "m"}}"#)]),
        cfg("kimlik bloğu bozuk", "steward=iso", r#"{"key": "mode", "value": "act"}"#)
            .files(&[("settings.json", r#"{"stewards": {"iso": {"x": 1, "label": ""}, "kotu": 5, "rev": {"role": "reviewer"}}}"#)]),
    ];
    v.push(cfg("anahtar sayı", "", r#"{"key": 5, "value": 1}"#));
    run_all(v);
}

fn q(name: &str, body: &str) -> Sc {
    sc(name, "/api/steward/quota", "", body)
}

#[test]
fn quota_enable_brain_parity() {
    let v = vec![
        q("mode manual", r#"{"key": "mode", "value": "manual"}"#),
        q("mode auto", r#"{"key": "mode", "value": "auto"}"#),
        q("mode off", r#"{"key": "mode", "value": "off"}"#),
        q("mode geçersiz", r#"{"key": "mode", "value": "yok"}"#),
        q("mode sayı", r#"{"key": "mode", "value": 1}"#),
        q("mode onay gerekir", r#"{"key": "mode", "value": "manual"}"#).files(&[(
            "settings.json",
            r#"{"steward_quota": {"final_limit": "99"}}"#,
        )]),
        q(
            "mode onay gerekir budget",
            r#"{"key": "mode", "value": "auto"}"#,
        )
        .files(&[(
            "settings.json",
            r#"{"steward_quota": {"budget_pct": "99.5", "mode": "off"}}"#,
        )]),
        q(
            "mode onaylı",
            r#"{"key": "mode", "value": "manual", "confirm": true}"#,
        )
        .files(&[(
            "settings.json",
            r#"{"steward_quota": {"final_limit": "99"}}"#,
        )]),
        q("mode zaten açık", r#"{"key": "mode", "value": "auto"}"#).files(&[(
            "settings.json",
            r#"{"steward_quota": {"final_limit": "99", "mode": "manual"}}"#,
        )]),
        q("mode kapatma", r#"{"key": "mode", "value": "off"}"#).files(&[(
            "settings.json",
            r#"{"steward_quota": {"final_limit": "99"}}"#,
        )]),
        q("mode bozuk limit", r#"{"key": "mode", "value": "manual"}"#).files(&[(
            "settings.json",
            r#"{"steward_quota": {"final_limit": "yok", "shutdown_limit": 5, "mode": 7}}"#,
        )]),
        q("mode nan limit", r#"{"key": "mode", "value": "manual"}"#).files(&[(
            "settings.json",
            r#"{"steward_quota": {"final_limit": "nan"}}"#,
        )]),
        q("manual_limit", r#"{"key": "manual_limit", "value": 90}"#),
        q(
            "manual_limit ondalık",
            r#"{"key": "manual_limit", "value": "90.50"}"#,
        ),
        q(
            "shutdown yazı",
            r#"{"key": "shutdown_limit", "value": " 97 "}"#,
        ),
        q("final yüz", r#"{"key": "final_limit", "value": 100}"#),
        q("final yüz bir", r#"{"key": "final_limit", "value": 101}"#),
        q("final eksi", r#"{"key": "final_limit", "value": -1}"#),
        q("final yazı", r#"{"key": "final_limit", "value": "x"}"#),
        q("final bool", r#"{"key": "final_limit", "value": true}"#),
        q("final null", r#"{"key": "final_limit"}"#),
        q("final nan", r#"{"key": "final_limit", "value": "nan"}"#),
        q("final liste", r#"{"key": "final_limit", "value": [95]}"#),
        q("budget", r#"{"key": "budget_pct", "value": 80}"#),
        q("budget sıfır", r#"{"key": "budget_pct", "value": 0}"#),
        q("poll alt", r#"{"key": "poll_minutes", "value": 0}"#),
        q("poll", r#"{"key": "poll_minutes", "value": 15}"#),
        q("poll üst", r#"{"key": "poll_minutes", "value": 1440}"#),
        q("gün mon", r#"{"key": "day_mon", "value": 20}"#),
        q("gün sil", r#"{"key": "day_tue", "value": ""}"#)
            .files(&[("settings.json", r#"{"steward_quota": {"day_tue": "30"}}"#)]),
        q("gün null", r#"{"key": "day_wed", "value": null}"#),
        q("gün boşluk", r#"{"key": "day_wed", "value": "  "}"#),
        q("gün geçersiz", r#"{"key": "day_xyz", "value": 1}"#),
        q("gün aralık", r#"{"key": "day_sun", "value": 101}"#),
        q("gün yazı", r#"{"key": "day_sun", "value": "a"}"#),
        q("bilinmeyen", r#"{"key": "yok", "value": 1}"#),
        q("anahtar yok", r#"{"value": 1}"#),
        q(
            "beyin",
            r#"{"key": "mode", "value": "manual", "actor": "brain"}"#,
        ),
        q(
            "iso gövde",
            r#"{"key": "poll_minutes", "value": 20, "steward": "iso"}"#,
        ),
        q("bozuk ayar", r#"{"key": "poll_minutes", "value": 20}"#)
            .files(&[("settings.json", "[1]")])
            .defer(),
        sc(
            "enable on",
            "/api/steward/enable",
            "",
            r#"{"enabled": true}"#,
        ),
        sc(
            "enable off",
            "/api/steward/enable",
            "",
            r#"{"enabled": false}"#,
        ),
        sc("enable yok", "/api/steward/enable", "", "{}"),
        sc(
            "enable sayı",
            "/api/steward/enable",
            "",
            r#"{"enabled": 1}"#,
        ),
        sc(
            "enable yazı",
            "/api/steward/enable",
            "",
            r#"{"enabled": "false"}"#,
        ),
        sc(
            "enable iso",
            "/api/steward/enable",
            "steward=iso",
            r#"{"enabled": true}"#,
        ),
        sc(
            "enable iso gövde",
            "/api/steward/enable",
            "",
            r#"{"enabled": false, "steward": "iso"}"#,
        ),
        sc(
            "enable beyin",
            "/api/steward/enable",
            "",
            r#"{"enabled": true, "actor": "brain"}"#,
        ),
        sc(
            "enable reviewer",
            "/api/steward/enable",
            "steward=rev",
            r#"{"enabled": true}"#,
        ),
        sc(
            "enable bilinmeyen",
            "/api/steward/enable",
            "steward=yok",
            r#"{"enabled": true}"#,
        )
        .defer(),
        sc(
            "enable ayar boş dosya",
            "/api/steward/enable",
            "",
            r#"{"enabled": true}"#,
        )
        .files(&[("settings.json", "")])
        .defer(),
        sc("brain start", "/api/steward/brain", "", "{}"),
        sc(
            "brain start açık",
            "/api/steward/brain",
            "",
            r#"{"action": "start"}"#,
        ),
        sc(
            "brain stop",
            "/api/steward/brain",
            "",
            r#"{"action": "stop"}"#,
        ),
        sc(
            "brain diğer",
            "/api/steward/brain",
            "",
            r#"{"action": "yok"}"#,
        ),
        sc("brain boş", "/api/steward/brain", "", r#"{"action": ""}"#),
        sc(
            "brain iso",
            "/api/steward/brain",
            "steward=iso",
            r#"{"action": "stop"}"#,
        )
        .ports(r#"{"brain_resp": {"ok": false, "error": "x", "n": 3}}"#),
        sc(
            "brain bilinmeyen kimlik",
            "/api/steward/brain",
            "steward=yok",
            "{}",
        )
        .defer(),
    ];
    run_all(v);
}

/// R2-09: `human_off` yazılamazsa yanıt yine `ok`, ama `diag.log`da iz kalır (kota bekçisi kimliği geri açarsa neden görülsün).
#[test]
fn failed_human_off_mark_leaves_a_trace() {
    shared_home();
    let off = |state: &str| {
        let sc = sc(
            "iz",
            "/api/steward/enable",
            "",
            r#"{"enabled": false, "steward": "iso"}"#,
        )
        .files(&[("steward/stewards/iso/state.json", state)]);
        let e = fresh(Backend::Files, &sc);
        let (r, _) = rust_set(
            &e,
            Backend::Files,
            sc.path,
            sc.query,
            &Json::parse(&sc.body).unwrap(),
            &Json::parse("{}").unwrap(),
        );
        assert_eq!(r.unwrap().get("ok"), Some(&Json::Bool(true)));
        let read = |rel: &str| std::fs::read_to_string(e.state.join(rel)).unwrap_or_default();
        (read("steward/stewards/iso/state.json"), read("diag.log"))
    };
    let (state, diag) = off("{bozuk");
    assert_eq!(state, "{bozuk", "bozuk durum ezilmez");
    let line = diag
        .lines()
        .find(|l| l.contains("steward_human_off_failed"))
        .unwrap_or_else(|| panic!("iz yok: {diag}"));
    assert!(
        line.contains(r#""sid": "iso""#) && line.contains("state.json"),
        "{line}"
    );
    let (state, diag) = off("{}");
    assert!(state.contains("human_off"), "{state}");
    assert!(!diag.contains("steward_human_off_failed"), "{diag}");
}

fn create(name: &str, query: &'static str, body: &str) -> Sc {
    sc(name, "/api/steward/identity/create", query, body)
}
fn remove(name: &str, body: &str) -> Sc {
    sc(name, "/api/steward/identity/remove", "", body)
}

#[test]
fn identity_parity() {
    let iso_files: &[(&str, &str)] = &[
        ("steward/stewards/iso/state.json", r#"{"a": 1}"#),
        ("steward/stewards/iso/log.jsonl", "{\"x\": 1}\n"),
        ("steward/stewards/iso/notes/n.txt", "not"),
    ];
    let v = vec![
        create("create tipik", "", r#"{"target": "yeni", "label": "Yeni Kimlik"}"#),
        create("create etiketsiz", "", r#"{"target": "yeni"}"#),
        create("create reviewer", "", r#"{"target": "yeni", "role": "reviewer", "label": "ç😀"}"#),
        create("create generic", "", r#"{"target": " yeni ", "role": " generic "}"#),
        create("create steward rolü", "", r#"{"target": "yeni", "role": "steward"}"#),
        create("create boş rol", "", r#"{"target": "yeni", "role": ""}"#),
        create("create geçersiz rol", "", r#"{"target": "yeni", "role": "admin"}"#),
        create("create var", "", r#"{"target": "iso"}"#),
        create("create default", "", r#"{"target": "default"}"#),
        create("create rezerve", "", r#"{"target": "services"}"#),
        create("create degnekci", "", r#"{"target": "degnekcix"}"#),
        create("create büyük", "", r#"{"target": "Yeni"}"#),
        create("create kısa", "", r#"{"target": "a"}"#),
        create("create uzun", "", r#"{"target": "abcdefghijklmnopq"}"#),
        create("create rakam", "", r#"{"target": "ab1"}"#),
        create("create hedef yok", "", "{}"),
        create("create hedef sayı", "", r#"{"target": 5}"#),
        create("create etiket sayı", "", r#"{"target": "yeni", "label": 7}"#),
        create("create beyin", "", r#"{"target": "yeni", "actor": "brain"}"#),
        create("create iso üzerinden", "steward=iso", r#"{"target": "yeni"}"#),
        create("create bozuk ayar", "", r#"{"target": "yeni"}"#)
            .files(&[("settings.json", "{bozuk")])
            .defer(),
        create("create ayarda dict olmayan", "", r#"{"target": "yeni"}"#)
            .files(&[("settings.json", r#"{"stewards": {"iso": {"label": "x"}, "kotu": 5}}"#)]),
        create("create ayar boş dosya", "", r#"{"target": "yeni"}"#)
            .files(&[("settings.json", "")])
            .defer(),
        create("create dizin var", "", r#"{"target": "yeni"}"#)
            .files(&[("steward/stewards/yeni/state.json", "{}")]),
        remove("remove tipik", r#"{"target": "iso"}"#)
            .files(&[("steward/stewards/iso/projects.json", "{}")])
            .files(iso_files),
        remove("remove dizinsiz", r#"{"target": "rev"}"#),
        remove("remove default", r#"{"target": "default"}"#),
        remove("remove bilinmeyen", r#"{"target": "yok"}"#),
        remove("remove hedef yok", "{}"),
        remove("remove beyin", r#"{"target": "iso", "actor": "brain"}"#),
        remove("remove boşluklu", r#"{"target": " gen "}"#),
        remove("remove proje var", r#"{"target": "iso"}"#),
        remove("remove proje çok", r#"{"target": "iso"}"#).files(&[(
            "steward/stewards/iso/projects.json",
            r#"{"a": {}, "b": {}, "c": {}, "d": {}, "e": {}, "f": {}, "g": {}, "h": {}, "i": {}, "J": {}, "k": 5}"#,
        )]),
        remove("remove geçersiz kayıt sayılmaz", r#"{"target": "iso"}"#).files(&[(
            "steward/stewards/iso/projects.json",
            r#"{"Bad Name": {}, "x": 5}"#,
        )]),
        remove("remove bozuk projeler", r#"{"target": "iso"}"#)
            .files(&[("steward/stewards/iso/projects.json", "{bozuk")])
            .defer(),
        remove("remove beyin çalışıyor", r#"{"target": "iso"}"#)
            .files(&[("steward/stewards/iso/projects.json", "{}")])
            .ports(r#"{"running_brains": ["degnekci_iso"]}"#),
        remove("remove review çalışıyor", r#"{"target": "iso"}"#)
            .files(&[("steward/stewards/iso/projects.json", "{}")])
            .ports(r#"{"reviews": {"iso": ["a:b", "c", "d", "e", "f"]}}"#),
        remove("remove beyin bilinmiyor", r#"{"target": "iso"}"#)
            .ports(r#"{"unknown": ["brain_running"]}"#)
            .defer(),
        remove("remove aynı ad dizini", r#"{"target": "gen"}"#).files(&[
            ("steward/stewards/gen/state.json", "{}"),
            ("steward/stewards/.removed/gen-20270115_080000/x.txt", "eski"),
        ])
        .defer(),
        remove("remove dosya olarak dizin yok", r#"{"target": "gen"}"#)
            .files(&[("steward/stewards/gen/projects.json", "{}")]),
        remove("remove ayar bozuk", r#"{"target": "gen"}"#)
            .files(&[("settings.json", "{bozuk")])
            .defer(),
    ];
    run_all(v);
}

fn proj(name: &str, query: &'static str, body: &str) -> Sc {
    sc(name, "/api/steward/project", query, body)
}

#[test]
fn project_parity() {
    let gen_proj: &[(&str, &str)] = &[(
        "steward/stewards/gen/projects.json",
        r#"{"gp": {"phase": "planned"}}"#,
    )];
    let v = vec![
        proj(
            "yeni idea",
            "",
            r#"{"name": "fresh", "phase": "idea", "goal": "g", "priority": 1}"#,
        ),
        proj(
            "yeni planned roster",
            "",
            r#"{"name": "newp", "phase": "planned", "kind": "software", "cadence_minutes": 30}"#,
        ),
        proj(
            "yeni planning rosterda yok",
            "",
            r#"{"name": "fresh", "phase": "planning"}"#,
        ),
        proj("yeni varsayılan faz", "", r#"{"name": "fresh"}"#),
        proj(
            "güncelle",
            "",
            r#"{"name": "alpha", "goal": "yeni hedef", "priority": 5, "notes": "not"}"#,
        ),
        proj("ad boşluklu", "", r#"{"name": " alpha ", "notes": "x"}"#),
        proj("ad geçersiz", "", r#"{"name": "Alpha"}"#),
        proj("ad yok", "", "{}"),
        proj("ad sayı", "", r#"{"name": 5}"#),
        proj(
            "ad uzun",
            "",
            &format!(r#"{{"name": "{}"}}"#, "a".repeat(49)),
        ),
        proj(
            "faz geçersiz yok sayılır",
            "",
            r#"{"name": "alpha", "phase": "yok"}"#,
        ),
        proj("faz sayı", "", r#"{"name": "alpha", "phase": 5}"#),
        proj(
            "faz null",
            "",
            r#"{"name": "alpha", "phase": null, "goal": "g"}"#,
        ),
        proj("faz paused", "", r#"{"name": "alpha", "phase": "paused"}"#),
        proj(
            "faz paused insan",
            "",
            r#"{"name": "alpha", "phase": "paused", "actor": "cli"}"#,
        ),
        proj(
            "faz paused uzantı",
            "",
            r#"{"name": "alpha", "phase": "paused", "actor": "extension"}"#,
        ),
        proj(
            "faz paused beta",
            "",
            r#"{"name": "beta", "phase": "paused"}"#,
        ),
        proj("faz done", "", r#"{"name": "alpha", "phase": "done"}"#),
        proj(
            "faz planned beta",
            "",
            r#"{"name": "beta", "phase": "planned"}"#,
        )
        .ports(r#"{"labels": {"beta": ["stuck", "waiting-owner"]}, "reopen": ["beta"]}"#),
        proj(
            "faz planning done1",
            "",
            r#"{"name": "done1", "phase": "planning"}"#,
        ),
        proj(
            "faz planned etiketsiz",
            "",
            r#"{"name": "beta", "phase": "planned"}"#,
        ),
        proj(
            "faz reopen yok",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        ),
        proj(
            "faz reopen var",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .ports(r#"{"reopen": ["alpha"]}"#),
        proj(
            "faz reopen beyin",
            "",
            r#"{"name": "alpha", "phase": "planned", "actor": "brain"}"#,
        )
        .ports(r#"{"reopen": ["alpha"]}"#),
        proj(
            "no_work kaydı düşer",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[(
            "steward/state.json",
            r#"{"no_work_paused": {"alpha": 1, "beta": 2}, "z": 1}"#,
        )]),
        proj(
            "no_work son kayıt",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[(
            "steward/state.json",
            r#"{"no_work_paused": {"alpha": 1}, "z": 1}"#,
        )]),
        proj(
            "no_work null kayıt",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[(
            "steward/state.json",
            r#"{"no_work_paused": {"alpha": null}}"#,
        )]),
        proj(
            "no_work yok",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[("steward/state.json", r#"{"no_work_paused": {"x": 1}}"#)]),
        proj(
            "no_work dict değil",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[("steward/state.json", r#"{"no_work_paused": [1]}"#)])
        .defer(),
        proj(
            "no_work boş liste",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[("steward/state.json", r#"{"no_work_paused": []}"#)]),
        proj(
            "durum liste",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[("steward/state.json", "[1]")]),
        proj(
            "pause_close yazılır",
            "",
            r#"{"name": "alpha", "phase": "paused"}"#,
        )
        .files(&[("steward/state.json", r#"{"pause_close": {"x": 5}, "k": 1}"#)]),
        proj(
            "pause_close yok",
            "",
            r#"{"name": "alpha", "phase": "paused"}"#,
        )
        .files(&[("steward/state.json", r#"{"k": 1}"#)]),
        proj(
            "pause_close dict değil",
            "",
            r#"{"name": "alpha", "phase": "paused"}"#,
        )
        .files(&[("steward/state.json", r#"{"pause_close": [1]}"#)]),
        proj(
            "pause_close durumsuz",
            "",
            r#"{"name": "alpha", "phase": "paused"}"#,
        ),
        proj(
            "öncelik yazı",
            "",
            r#"{"name": "alpha", "priority": " 3 "}"#,
        ),
        proj("öncelik büyük", "", r#"{"name": "alpha", "priority": 99}"#),
        proj("öncelik eksi", "", r#"{"name": "alpha", "priority": -4}"#),
        proj(
            "öncelik ondalık",
            "",
            r#"{"name": "alpha", "priority": 2.9}"#,
        ),
        proj("öncelik bool", "", r#"{"name": "alpha", "priority": true}"#),
        proj(
            "öncelik yazı geçersiz",
            "",
            r#"{"name": "alpha", "priority": "x"}"#,
        ),
        proj("öncelik liste", "", r#"{"name": "alpha", "priority": [1]}"#),
        proj(
            "öncelik dev",
            "",
            r#"{"name": "alpha", "priority": 99999999999999999999999}"#,
        ),
        proj("öncelik inf", "", r#"{"name": "alpha", "priority": 1e999}"#).defer(),
        proj(
            "sıklık eksi",
            "",
            r#"{"name": "alpha", "cadence_minutes": -5}"#,
        ),
        proj(
            "sıklık sıfır",
            "",
            r#"{"name": "alpha", "cadence_minutes": 0}"#,
        ),
        proj(
            "sıklık dev",
            "",
            r#"{"name": "alpha", "cadence_minutes": 99999999999999999999999}"#,
        ),
        proj(
            "sıklık yazı",
            "",
            r#"{"name": "alpha", "cadence_minutes": "90"}"#,
        ),
        proj("tür geçerli", "", r#"{"name": "alpha", "kind": "book"}"#),
        proj("tür boş", "", r#"{"name": "alpha", "kind": ""}"#),
        proj("tür geçersiz", "", r#"{"name": "alpha", "kind": "yok"}"#),
        proj("tür sayı", "", r#"{"name": "alpha", "kind": 5}"#),
        proj("hedef sayı", "", r#"{"name": "alpha", "goal": 5}"#),
        proj(
            "hedef null",
            "",
            r#"{"name": "alpha", "goal": null, "notes": "n"}"#,
        ),
        proj("model sayı", "", r#"{"name": "alpha", "model": 5}"#),
        proj(
            "model yazı",
            "",
            r#"{"name": "alpha", "model": "claude-sonnet-5-5", "effort": "medium"}"#,
        ),
        proj("effort liste", "", r#"{"name": "alpha", "effort": []}"#),
        proj("not sayı", "", r#"{"name": "alpha", "notes": 12}"#),
        proj("not liste", "", r#"{"name": "alpha", "notes": [1, "a"]}"#),
        proj(
            "not uzun",
            "",
            &format!(r#"{{"name": "alpha", "notes": "{}"}}"#, "ç".repeat(4100)),
        ),
        proj(
            "yalnız görev on",
            "",
            r#"{"name": "alpha", "only_task": "on"}"#,
        ),
        proj(
            "yalnız görev bool",
            "",
            r#"{"name": "alpha", "only_task": false}"#,
        ),
        proj("yalnız görev 1", "", r#"{"name": "alpha", "only_task": 1}"#),
        proj("yalnız görev 2", "", r#"{"name": "alpha", "only_task": 2}"#),
        proj(
            "yalnız görev yazı",
            "",
            r#"{"name": "alpha", "only_task": " TRUE "}"#,
        ),
        proj(
            "yalnız görev bozuk",
            "",
            r#"{"name": "alpha", "only_task": "belki"}"#,
        ),
        proj(
            "yalnız görev ondalık",
            "",
            r#"{"name": "alpha", "only_task": 1.0}"#,
        ),
        proj(
            "yalnız görev beyin",
            "",
            r#"{"name": "alpha", "only_task": true, "actor": "brain"}"#,
        ),
        proj(
            "beyin yeni ad",
            "",
            r#"{"name": "fresh", "actor": "brain", "goal": "g"}"#,
        ),
        proj(
            "beyin host",
            "",
            r#"{"name": "alpha", "host": "node_b", "actor": "brain"}"#,
        ),
        proj(
            "beyin faz idea",
            "",
            r#"{"name": "alpha", "phase": "idea", "actor": "brain"}"#,
        ),
        proj(
            "beyin faz done",
            "",
            r#"{"name": "alpha", "phase": "done", "actor": "brain"}"#,
        ),
        proj(
            "beyin faz paused",
            "",
            r#"{"name": "alpha", "phase": "paused", "actor": "brain", "reason": "x"}"#,
        )
        .defer(),
        proj(
            "beyin faz done pasif proje",
            "",
            r#"{"name": "beta", "phase": "done", "actor": "brain"}"#,
        ),
        proj(
            "beyin faz planned",
            "",
            r#"{"name": "beta", "phase": "planned", "actor": "brain"}"#,
        ),
        proj(
            "beyin model üst kademe steward",
            "",
            r#"{"name": "alpha", "model": "claude-opus-5-5", "actor": "brain"}"#,
        ),
        proj(
            "beyin effort üst kademe generic",
            "steward=gen",
            r#"{"name": "gp", "effort": "high", "actor": "brain"}"#,
        )
        .files(gen_proj)
        .defer(),
        proj(
            "beyin model sonnet generic",
            "steward=gen",
            r#"{"name": "gp", "model": "claude-sonnet-5-5", "actor": "brain"}"#,
        )
        .files(gen_proj),
        proj(
            "insan model opus generic",
            "steward=gen",
            r#"{"name": "gp", "model": "claude-opus-5-5"}"#,
        )
        .files(gen_proj),
        proj(
            "beyin model unicode",
            "steward=gen",
            r#"{"name": "gp", "model": "opuſ", "actor": "brain"}"#,
        )
        .files(gen_proj)
        .defer(),
        proj("host yerel", "", r#"{"name": "alpha", "host": "local"}"#),
        proj(
            "host aynı uzak",
            "",
            r#"{"name": "ucuz", "host": "node_b", "goal": "g"}"#,
        )
        .ports(r#"{"hosts": ["node_b"]}"#),
        proj("host bilinmeyen", "", r#"{"name": "alpha", "host": "yok"}"#),
        proj("host değişir", "", r#"{"name": "alpha", "host": "node_b"}"#)
            .ports(r#"{"hosts": ["node_b"]}"#)
            .defer(),
        proj("host null değişir", "", r#"{"name": "ucuz", "host": null}"#).defer(),
        proj(
            "host yeni proje",
            "",
            r#"{"name": "rem", "host": "node_b", "phase": "idea"}"#,
        )
        .ports(r#"{"hosts": ["node_b"]}"#),
        proj(
            "host yeni proje planned",
            "",
            r#"{"name": "rem", "host": "node_b", "phase": "planned"}"#,
        )
        .ports(r#"{"hosts": ["node_b"], "remote_roster": ["rem@node_b"]}"#),
        proj(
            "host yeni proje planned rosterda yok",
            "",
            r#"{"name": "rem", "host": "node_b", "phase": "planned"}"#,
        )
        .ports(r#"{"hosts": ["node_b"]}"#),
        proj(
            "uzak proje planned",
            "",
            r#"{"name": "ucuz", "phase": "planned"}"#,
        )
        .ports(r#"{"remote_roster": ["ucuz@node_b"]}"#),
        proj(
            "uzak proje planned rosterda yok",
            "",
            r#"{"name": "ucuz", "phase": "planning"}"#,
        ),
        proj("başkasının projesi", "", r#"{"name": "isop", "goal": "g"}"#),
        proj(
            "kendi iso",
            "steward=iso",
            r#"{"name": "isop", "goal": "g"}"#,
        ),
        proj(
            "iso yeni",
            "steward=iso",
            r#"{"name": "isonew", "phase": "idea"}"#,
        ),
        proj("önek uyarısı", "", r#"{"name": "ncs", "phase": "idea"}"#),
        proj(
            "önek uyarısı uzantı",
            "",
            r#"{"name": "ncs22", "phase": "idea"}"#,
        ),
        proj(
            "rezerve beyin",
            "",
            r#"{"name": "degnekci", "phase": "idea"}"#,
        ),
        proj(
            "rezerve beyin öneki",
            "",
            r#"{"name": "deg", "phase": "idea"}"#,
        ),
        proj(
            "rezerve beyin kimliği",
            "",
            r#"{"name": "degnekci_iso", "phase": "idea"}"#,
        ),
        proj(
            "rezerve servis",
            "",
            r#"{"name": "varaka_x", "phase": "idea"}"#,
        ),
        proj(
            "rezerve servis exact",
            "",
            r#"{"name": "exa_x", "phase": "idea"}"#,
        ),
        proj(
            "rezerve servis exact tam",
            "",
            r#"{"name": "exa", "phase": "idea"}"#,
        ),
        proj(
            "reviewer kimliği",
            "steward=rev",
            r#"{"name": "rp", "phase": "idea"}"#,
        ),
        proj("kart ile", "", r#"{"name": "alpha", "goal": "k"}"#).files(&[(
            "steward/cards/alpha.json",
            r#"{"next_step": "sonraki", "updated_at": 12.5}"#,
        )]),
        proj("kart bozuk sayı", "", r#"{"name": "alpha", "goal": "k"}"#)
            .files(&[("steward/cards/alpha.json", r#"{"updated_at": "x"}"#)])
            .defer(),
        proj("projeler bozuk", "", r#"{"name": "alpha"}"#)
            .files(&[("steward/projects.json", "{bozuk")])
            .defer(),
        proj("projeler yok", "", r#"{"name": "fresh", "phase": "idea"}"#)
            .files(&[("steward/projects.json", "null")]),
        proj(
            "projeler liste",
            "",
            r#"{"name": "fresh", "phase": "idea"}"#,
        )
        .files(&[("steward/projects.json", "[1]")]),
        proj("kayıt türü bozuk faz", "", r#"{"name": "alpha"}"#)
            .files(&[("steward/projects.json", r#"{"alpha": {"phase": ["x"]}}"#)])
            .defer(),
        proj("kayıt host sayı", "", r#"{"name": "alpha"}"#)
            .files(&[("steward/projects.json", r#"{"alpha": {"host": 5}}"#)])
            .defer(),
        proj("bilinmeyen kimlik", "steward=yok", r#"{"name": "alpha"}"#).defer(),
        proj("rust motoru", "steward=eng", r#"{"name": "alpha"}"#).defer(),
        proj(
            "roster yok aktif faz",
            "",
            r#"{"name": "alpha", "phase": "planned"}"#,
        )
        .files(&[("roster.tsv", "name\tcwd\tmodel\tcli\n")]),
    ];
    run_all(v);
}

fn reg(name: &str, query: &'static str, body: &str) -> Sc {
    sc(name, "/api/steward/register", query, body)
}

#[test]
fn register_parity() {
    let res: &[(&str, &str)] = &[
        ("res/a.txt", "birinci kaynak"),
        ("res/b.md", "ikinci ç"),
        ("res/.env", "SECRET=1"),
        ("res/my_token.txt", "t"),
        ("res/id_rsa", "k"),
        ("res/cert.PEM", "pem"),
        ("res/api-key.txt", "k"),
        ("res/dizin/x", "x"),
        ("res/ç.txt", "ascii dışı ad"),
        ("res/Credentials.json", "c"),
    ];
    let v = vec![
        reg("tipik", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "goal": "Bir amaç"}"#),
        reg("amaçsız", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip"}"#),
        reg("klasör var git var", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "goal": "g"}"#)
            .root(&[("work/yenip/.git/HEAD", "ref")]),
        reg("goal.md var ekler", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "goal": "ikinci"}"#)
            .root(&[("work/yenip/GOAL.md", "eski içerik\n")]),
        reg("goal.md var amaçsız", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip"}"#)
            .root(&[("work/yenip/GOAL.md", "eski içerik\n")]),
        reg("kaynaklar", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "goal": "g", "resources": ["@ROOT@/res/a.txt", "@ROOT@/res/b.md", "@ROOT@/res/yok.txt", " ", "@ROOT@/res/dizin"]}"#)
            .root(res),
        // R2-01: kaynak zaten hedefin kendisi: içerik aynı, `_copy_resource` adı yeniden kullanır (`copied`), içeriği silinmez
        reg("kaynak zaten kaynaklar altında", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/work/yenip/kaynaklar/a.txt", "@ROOT@/res/b.md"]}"#)
            .root(res)
            .root(&[("work/yenip/kaynaklar/a.txt", "korunacak içerik")]),
        // `_copy_resource`: aynı adlı FARKLI dosyanın üstüne yazılmaz, aynı içerik yinelenmez, hedef bağ izlenmez
        reg("kaynak aynı ad farklı içerik", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/a.txt", "@ROOT@/r2/a.txt", "@ROOT@/r3/a.txt", "@ROOT@/r3/uzantisiz", "@ROOT@/r3/.gizli"]}"#)
            .root(res)
            .root(&[
                ("work/yenip/kaynaklar/a.txt", "korunacak, farklı"),
                ("work/yenip/kaynaklar/uzantisiz", "korunacak"),
                ("work/yenip/kaynaklar/.gizli", "korunacak"),
                ("r2/a.txt", "ikinci dizinden"),
                ("r3/a.txt", "ikinci dizinden"),
                ("r3/uzantisiz", "yeni"),
                ("r3/.gizli", "yeni"),
            ]),
        reg("kaynak aynı ad dizin", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/a.txt"]}"#)
            .root(res)
            .root(&[("work/yenip/kaynaklar/a.txt/ic.txt", "dizin içi")]),
        reg("kaynak hedefi sembolik bağ", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/a.txt", "@ROOT@/res/b.md"]}"#)
            .root(res)
            .root(&[
                ("disari.txt", "dışarıda, ezilmez"),
                ("work/yenip/kaynaklar/a.txt", "@LINK@@ROOT@/disari.txt"),
                ("work/yenip/kaynaklar/b.md", "@LINK@@ROOT@/olmayan.md"),
            ]),
        reg("kaynak ikinci ad sembolik bağ", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/a.txt"]}"#)
            .root(res)
            .root(&[
                ("disari.txt", "dışarıda, ezilmez"),
                ("work/yenip/kaynaklar/a.txt", "farklı"),
                ("work/yenip/kaynaklar/a-2.txt", "@LINK@@ROOT@/disari.txt"),
            ]),
        reg("kaynaklar yazı", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": "@ROOT@/res/a.txt, @ROOT@/res/b.md\n@ROOT@/res/yok"}"#)
            .root(res),
        reg("kaynaklar engelli", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/.env", "@ROOT@/res/my_token.txt", "@ROOT@/res/id_rsa", "@ROOT@/res/cert.PEM", "@ROOT@/res/api-key.txt", "@ROOT@/res/a.txt"]}"#)
            .root(res)
            .defer_if(false),
        reg("kaynak ascii dışı ad", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/ç.txt"]}"#)
            .root(res)
            .defer(),
        reg("kaynak büyük harf credential", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/Credentials.json"]}"#)
            .root(res),
        reg("kaynak ev dizini", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["~/duz.txt", "~/.ssh/config"]}"#)
            .root(res),
        reg("kaynak kullanıcı yolu", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["~root/x"]}"#).defer(),
        reg("kaynak sayı", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": 5}"#).defer(),
        reg("kaynak sözlük", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": {"a": 1}}"#).defer(),
        reg("kaynak boş sözlük", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": {}}"#),
        reg("kaynak 51", "", &format!(r#"{{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": [{}]}}"#, (0..52).map(|i| format!("\"@ROOT@/res/yok{i}\"")).collect::<Vec<_>>().join(", "))),
        reg("lang en", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "goal": "A goal", "resources": ["@ROOT@/res/a.txt"]}"#)
            .root(res)
            .files(&[("settings.json", r#"{"steward": {"lang": "en"}}"#)]),
        reg("roster zaten", "", r#"{"name": "newp", "cwd": "@ROOT@/proj/newp", "model": " m1 ", "cli": " codex "}"#)
            .ports(r#"{"fleet": ["newp"]}"#),
        reg("roster kayıt hatası", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "goal": "g"}"#)
            .ports(r#"{"register_resp": {"ok": false, "error": "dir_not_found"}}"#),
        reg("roster kayıt yanıtı", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "model": "x", "cli": "agy"}"#)
            .ports(r#"{"register_resp": {"ok": true, "extra": [1, 2]}}"#),
        reg("faz ve alanlar", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "phase": "idea", "kind": "book", "priority": 1, "cadence_minutes": 10}"#),
        reg("faz geçersiz", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "phase": "yok", "kind": 5}"#),
        reg("fikir bağlanır", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "idea_id": "i1"}"#)
            .files(&[("steward/ideas.json", r#"[{"id": "i1", "text": "t", "created_at": 1}, {"id": "i2", "text": "u", "created_at": 2}]"#)]),
        reg("fikir yok", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "idea_id": "yok"}"#)
            .files(&[("steward/ideas.json", r#"[{"id": "i1", "text": "t", "created_at": 1}]"#)]),
        reg("fikir bozuk", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "idea_id": "i1"}"#)
            .files(&[("steward/ideas.json", "{bozuk")])
            .defer(),
        reg("ad geçersiz", "", r#"{"name": "Yenip", "cwd": "@ROOT@/work/yenip"}"#),
        reg("ad yok", "", r#"{"cwd": "@ROOT@/work/yenip"}"#),
        reg("cwd göreli", "", r#"{"name": "yenip", "cwd": "work/yenip"}"#),
        reg("cwd yok", "", r#"{"name": "yenip"}"#),
        reg("cwd boş", "", r#"{"name": "yenip", "cwd": "  "}"#),
        reg("cwd kullanıcı yolu", "", r#"{"name": "yenip", "cwd": "~root/x"}"#).defer(),
        reg("reviewer", "steward=rev", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip"}"#),
        reg("beyin generic üst model", "steward=gen", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "model": "claude-opus-5-5", "actor": "brain"}"#)
            .defer(),
        reg("beyin steward üst model", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "model": "claude-opus-5-5", "actor": "brain"}"#).files(&[("settings.json", ACT)]),
        reg("insan generic üst model", "steward=gen", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "model": "claude-opus-5-5"}"#),
        reg("başkasının adı", "", r#"{"name": "isop", "cwd": "@ROOT@/work/isop"}"#),
        reg("kendi adı", "", r#"{"name": "alpha", "cwd": "@ROOT@/proj/alpha", "goal": "yeniden"}"#),
        // kayıtlı projeye yeniden kayıt (P3-03): verilmeyen alanlar ezilmez, beynin faz kapısı aşılmaz
        reg("kendi adı paused fazsız", "", r#"{"name": "beta", "cwd": "@ROOT@/proj/beta", "priority": 1}"#),
        reg("kendi adı açık alanlar", "", r#"{"name": "alpha", "cwd": "@ROOT@/proj/alpha", "phase": "done", "kind": "book", "goal": "yeni"}"#),
        reg("kendi adı boş metinler", "", r#"{"name": "alpha", "cwd": "@ROOT@/proj/alpha", "phase": "yok", "kind": "", "goal": "  "}"#),
        reg("kendi adı aynı amaç iki kez", "", r#"{"name": "alpha", "cwd": "@ROOT@/proj/alpha", "goal": "yeniden"}"#)
            .root(&[("proj/alpha/GOAL.md", "# alpha — amaç\n\nyeniden\n")]),
        reg("beyin kayıtlıyı done yapamaz", "", r#"{"name": "alpha", "cwd": "@ROOT@/proj/alpha", "phase": "done", "goal": "x", "actor": "brain"}"#).files(&[("settings.json", ACT)]),
        reg("beyin aynı faz", "", r#"{"name": "alpha", "cwd": "@ROOT@/proj/alpha", "phase": "planned", "priority": 1, "actor": "brain"}"#).files(&[("settings.json", ACT)]),
        reg("beyin fazsız", "", r#"{"name": "beta", "cwd": "@ROOT@/proj/beta", "actor": "brain"}"#).files(&[("settings.json", ACT)]),
        reg("beyin panik", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "actor": "brain"}"#)
            .files(&[("settings.json", ACT), ("steward/PANIC", "x")])
            .defer(),
        reg("beyin observe", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "actor": "brain"}"#)
            .files(&[("settings.json", r#"{"steward": {"mode": "observe"}}"#)])
            .defer(),
        reg("rezerve beyin", "", r#"{"name": "degnekci", "cwd": "@ROOT@/work/d"}"#),
        reg("rezerve servis", "", r#"{"name": "varaka2", "cwd": "@ROOT@/work/v"}"#),
        reg("rezerve beyin kimliği", "", r#"{"name": "degnekci_gen", "cwd": "@ROOT@/work/v"}"#),
        reg("önek uyarısı", "", r#"{"name": "ncs", "cwd": "@ROOT@/work/ncs"}"#),
        reg("önek uyarısı iso", "steward=iso", r#"{"name": "isonew", "cwd": "@ROOT@/work/isonew"}"#),
        reg("klasör oluşturulamaz", "", r#"{"name": "yenip", "cwd": "@ROOT@/dosya/alt"}"#)
            .root(&[("dosya", "bu bir dosya")])
            .defer(),
        reg("bilinmeyen kimlik", "steward=yok", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip"}"#).defer(),
        reg("rust motoru", "steward=eng", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip"}"#).defer(),
        reg("projeler bozuk", "", r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip"}"#)
            .files(&[("steward/projects.json", "{bozuk")])
            .defer(),
        // uzak kol
        reg("uzak tipik", "", r#"{"name": "rem", "host": "node_b", "cwd": "/uzak/rem", "goal": "uzak amaç"}"#)
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["rem@node_b"]}"#),
        reg("uzak faz alanlar", "", r#"{"name": "rem", "host": " node_b ", "phase": "idea", "kind": "book", "priority": 2, "cadence_minutes": 5}"#)
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["rem@node_b"]}"#),
        reg("uzak kapı kapalı", "", r#"{"name": "rem", "host": "node_b"}"#)
            .ports(r#"{"hosts": ["node_b"], "remote_roster": ["rem@node_b"]}"#),
        reg("uzak rosterda yok", "", r#"{"name": "rem", "host": "node_b"}"#)
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"]}"#),
        reg("uzak bilinen host uyuşmaz", "", r#"{"name": "ucuz", "host": "baska"}"#)
            .ports(r#"{"hosts": ["node_b", "baska"], "gate_hosts": ["baska"], "remote_roster": ["ucuz@baska"]}"#),
        reg("uzak bilinen host kendiliğinden", "", r#"{"name": "ucuz", "goal": "g"}"#)
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["ucuz@node_b"]}"#),
        reg("uzak kayıtlı alanlar kalır", "", r#"{"name": "ucuz", "priority": 1}"#)
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["ucuz@node_b"]}"#),
        reg("uzak beyin done yapamaz", "", r#"{"name": "ucuz", "phase": "done", "actor": "brain"}"#)
            .files(&[("settings.json", ACT)])
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["ucuz@node_b"]}"#),
        reg("uzak başkasının adı", "", r#"{"name": "isop", "host": "node_b"}"#)
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["isop@node_b"]}"#),
        reg("uzak rezerve", "", r#"{"name": "degnekci_x", "host": "node_b"}"#)
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["degnekci_x@node_b"]}"#),
        reg("uzak fikir", "", r#"{"name": "rem", "host": "node_b", "idea_id": "i1"}"#)
            .files(&[("steward/ideas.json", r#"[{"id": "i1", "text": "t", "created_at": 1}]"#)])
            .ports(r#"{"hosts": ["node_b"], "gate_hosts": ["node_b"], "remote_roster": ["rem@node_b"]}"#),
        reg("uzak host bilinmeyen kayıt", "", r#"{"name": "rem", "host": "node_b"}"#)
            .ports(r#"{"gate_hosts": ["node_b"], "remote_roster": ["rem@node_b"]}"#),
        reg("uzak reviewer", "steward=rev", r#"{"name": "rem", "host": "node_b"}"#),
        reg("uzak host local", "", r#"{"name": "yenip", "host": "local", "cwd": "@ROOT@/work/yenip"}"#),
        reg("uzak ad geçersiz", "", r#"{"name": "Rem", "host": "node_b"}"#),
    ];
    run_all(v);
}

/// R2-01: hedefi gösteren sembolik ve sabit bağ da aynı dosyadır; içerik kesilmez, var olan ad `copied`e girer (Python gibi).
#[test]
fn register_does_not_truncate_linked_resource() {
    shared_home();
    let sc = reg(
        "bağlı kaynak",
        "",
        r#"{"name": "yenip", "cwd": "@ROOT@/work/yenip", "resources": ["@ROOT@/res/sym.txt", "@ROOT@/res/hard.txt"]}"#,
    )
    .root(&[
        ("work/yenip/kaynaklar/sym.txt", "korunacak"),
        ("work/yenip/kaynaklar/hard.txt", "korunacak"),
        ("res/baska.txt", "x"),
    ]);
    let e = fresh(Backend::Files, &sc);
    let (res, dst) = (e.root.join("res"), e.root.join("work/yenip/kaynaklar"));
    std::os::unix::fs::symlink(dst.join("sym.txt"), res.join("sym.txt")).unwrap();
    std::fs::hard_link(dst.join("hard.txt"), res.join("hard.txt")).unwrap();
    let body = sc.body.replace("@ROOT@", &e.root.to_string_lossy());
    let (r, _) = rust_set(
        &e,
        Backend::Files,
        sc.path,
        sc.query,
        &Json::parse(&body).unwrap(),
        &Json::parse("{}").unwrap(),
    );
    let r = r.expect("Rust cevaplamalı");
    assert_eq!(r.get("ok"), Some(&Json::Bool(true)), "{r:?}");
    assert_eq!(
        r.get("copied"),
        Some(&Json::Array(vec![
            Json::from("sym.txt"),
            Json::from("hard.txt")
        ])),
        "{r:?}"
    );
    for n in ["sym.txt", "hard.txt"] {
        assert_eq!(
            std::fs::read_to_string(dst.join(n)).unwrap(),
            "korunacak",
            "{n}"
        );
    }
}

impl Sc {
    fn defer_if(self, d: bool) -> Sc {
        if d {
            self.defer()
        } else {
            self
        }
    }
}

#[test]
fn hook_routes_only_local_post_set_paths() {
    use cops_auth::authz::RequestView;
    use cops_ep_steward::post::SET_PATHS;
    use cops_ep_steward::sethook::{StewardSetHook, ACTIVATION_FILE};
    use cops_proxy::gate::{RouteHook, WakeSink};
    use std::sync::Arc;
    struct NoWake;
    impl WakeSink for NoWake {
        fn wake(&self) {}
    }
    shared_home();
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    let view = |method: &str, path: &str, hdr: &[(&str, &str)]| RequestView {
        method: method.into(),
        path: path.into(),
        raw_query: String::new(),
        headers: hdr
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        client_ip: "127.0.0.1".parse().unwrap(),
        peer_loopback: true,
    };
    let docs = Arc::new(cops_state::StateDocs::isolated(
        e.dir(),
        Some(Backend::Files),
        "",
    ));
    let ports: Arc<dyn cops_ep_steward::setports::SetPorts> =
        Arc::new(common::set::FakeSet::new(&Json::parse("{}").unwrap()));
    let hook = StewardSetHook::new(docs.clone(), Arc::new(NoWake), ports.clone(), false);
    assert_eq!(ACTIVATION_FILE, "front_steward_set_local");
    assert_eq!(hook.paths().len(), SET_PATHS.len());
    for p in SET_PATHS {
        // R2-03: sınır Python'un `MAX_JSON_BODY_BYTES`ı (aşan gövde Python'a gidemez, 413 olur)
        assert_eq!(
            hook.route(&view("POST", p, &[])),
            Some(2 * 1024 * 1024),
            "{p}"
        );
        assert!(hook.route(&view("GET", p, &[])).is_none(), "{p}");
        assert!(
            hook.route(&view("POST", p, &[("X-Cops-Fwd-User", "u")]))
                .is_none(),
            "{p}"
        );
    }
    // mevcut POST kancasının yolları ve GET uçları bu kancaya girmez
    for p in [
        "/api/steward/note",
        "/api/steward/identity/transfer",
        "/api/steward/state",
        "/api/steward/up",
    ] {
        assert!(hook.route(&view("POST", p, &[])).is_none(), "{p}");
    }
    let multi = StewardSetHook::new(docs, Arc::new(NoWake), ports, true);
    assert!(multi
        .route(&view("POST", "/api/steward/config", &[]))
        .is_none());
    assert!(hook.may_pass_body());
    // R2-04: `brain` açılışı varsayılan 60 sn rota sınırını aşabilir
    assert!(hook.timeout() >= std::time::Duration::from_secs(600));
    // mevcut D/D+ POST yollarıyla çakışma yok
    for p in cops_ep_steward::post::D_PATHS
        .iter()
        .chain(cops_ep_steward::post::D_PLUS_PATHS.iter())
    {
        assert!(!SET_PATHS.contains(p), "{p}");
    }
}

#[test]
fn set_paths_handle_nothing_else() {
    shared_home();
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    let (r, calls) = rust_set(
        &e,
        Backend::Files,
        "/api/steward/note",
        "",
        &Json::parse(r#"{"project": "a", "text": "x"}"#).unwrap(),
        &Json::parse("{}").unwrap(),
    );
    assert_eq!(r, None);
    assert_eq!(calls, Json::Array(vec![]));
}
