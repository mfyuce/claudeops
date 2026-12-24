//! G7 dilim 47: DENETİM POST uçlarının (`shutdown`, `tick`, `tour`, `up`, `job/submit`, `review/exclude`) gerçek
//! `web_steward.http_post` ile BAYT BAYT paritesi (yanıt + yazılan belgeler/ayar/günlük + dual/db satırları + dış dünya çağrı
//! günlüğü). Düzen `tests/setting_post.rs` ile AYNI: Python ve Rust AYNI başlangıç dünyasıyla iki ayrı yalıtılmış dizinde koşar
//! (`@ROOT@` her tarafta kendi kökü olur); saat sabit; dış dünya ([`CtlPorts`]) senaryo belgesiyle iki tarafa AYNI verilir.
//! Kehanet: `ORACLE_PY` ya da bu ağaçın `py/`si (main'in `py/`si ile de geçer). Hızlı yineleme: `COPS_CTL_ONLY=<ad parçası>`,
//! `COPS_CTL_BACKEND=files|dual|db`.
mod common;
use common::ctl::{python_ctl, rust_ctl, FakeCtl};
use common::set::{norm_json, shared_home, state_of};
use common::*;
use cops_state::{Backend, Json};
use std::sync::atomic::{AtomicUsize, Ordering};

const SETTINGS: &str = r#"{"stewards": {"iso": {"label": "Isolasyon", "enabled": "on", "mode": "act"}, "rev": {"role": "reviewer"}, "revb": {"role": "reviewer", "review_excluded": "agy/a,evren/b"}, "gen": {"role": "generic"}, "eng": {"engine": "rust"}}, "steward": {"enabled": "off", "mode": "observe", "tick_seconds": "60"}}"#;
const PROJECTS: &str = r#"{
 "alpha": {"phase": "planned", "priority": 2, "goal": "bir", "notes": "n", "visits": 3, "zzz": 1},
 "beta": {"phase": "paused", "priority": 4},
 "done1": {"phase": "done"},
 "dupe": {"phase": "planned"},
 "ucuz": {"phase": "planned", "host": "node_b"},
 "bad name!": {"phase": "planned"},
 "bozuk": 5
}"#;
const ISO_PROJECTS: &str = r#"{"isop": {"phase": "planned"}, "ncs2": {"phase": "planning"}, "dupe": {"phase": "planned"}}"#;
const SERVICES: &str = r#"{"varaka": {"url": "http://127.0.0.1:1/x", "match": "prefix"}, "exa": {"url": "http://127.0.0.1:1/y", "match": "exact"}}"#;

struct Sc {
    name: String,
    path: &'static str,
    query: &'static str,
    body: String,
    files: Vec<(String, String)>,
    root_files: Vec<(String, String)>,
    links: Vec<(String, String)>,
    ports: String,
    /// Rust `None` döner ve HİÇBİR şey yazmaz (Python'a bırakılan durum).
    defer: bool,
    /// Rust `None` döner ama yazımdan SONRA (Python tekrar koşar: idempotent); durum karşılaştırılmaz.
    partial: bool,
}

fn sc(name: &str, path: &'static str, query: &'static str, body: &str) -> Sc {
    Sc {
        name: name.into(),
        path,
        query,
        body: body.into(),
        files: vec![],
        root_files: vec![],
        links: vec![],
        ports: "{}".into(),
        defer: false,
        partial: false,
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
    fn link(mut self, rel: &str, target: &str) -> Sc {
        self.links.push((rel.into(), target.into()));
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
    fn partial(mut self) -> Sc {
        self.partial = true;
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
    for (rel, data) in &sc.files {
        e.write(rel, sub(data));
    }
    // proje klasörleri (job/submit dosya çözümü)
    for (rel, data) in [
        ("proj/alpha/data.sql", "select 1;"),
        ("proj/alpha/sub/a.txt", "a"),
        ("proj/alpha/sub/b.txt", "b"),
        ("outside/secret.txt", "gizli"),
    ] {
        let p = e.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    for (rel, data) in &sc.root_files {
        let p = e.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, sub(data)).unwrap();
    }
    for (rel, target) in &sc.links {
        let p = e.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(sub(target), p).unwrap();
    }
    e
}

fn cut(s: &str) -> String {
    s.chars().take(700).collect()
}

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

const EFFECTS: [&str; 7] = [
    "tick_once",
    "run_tour",
    "brain_start",
    "reopen_models",
    "submit_job",
    "note_dry",
    "notify_approvals",
];

fn run_one(b: Backend, sc: &Sc) -> Result<(), String> {
    let (pe, re) = (fresh(b, sc), fresh(b, sc));
    // boş gövde: `copsd` kancası `{}` verir (Python `http_post` de `data={}` ile aynı)
    let body_of = |e: &Env| {
        let b = sc.body.replace("@ROOT@", &e.root.to_string_lossy());
        Json::parse(if b.trim().is_empty() { "{}" } else { &b }).unwrap()
    };
    let scn_of =
        |e: &Env| Json::parse(&sc.ports.replace("@ROOT@", &e.root.to_string_lossy())).unwrap();
    let tag = format!("{b:?} {}", sc.name);
    if sc.partial {
        let (r, _) = rust_ctl(&re, b, sc.path, sc.query, &body_of(&re), &scn_of(&re));
        return match r {
            None => Ok(()),
            Some(r) => Err(format!(
                "{tag}: Python'a bırakılmalıydı, Rust cevapladı: {}",
                cut(&r.to_compact())
            )),
        };
    }
    if sc.defer {
        let files = |v: Vec<(String, String)>| -> Vec<(String, String)> {
            calm(v)
                .into_iter()
                .filter(|(k, _)| !k.starts_with("db:"))
                .collect()
        };
        let before = files(state_of(&re, b));
        let (r, calls) = rust_ctl(&re, b, sc.path, sc.query, &body_of(&re), &scn_of(&re));
        if let Some(r) = r {
            return Err(format!(
                "{tag}: Python'a bırakılmalıydı, Rust cevapladı: {}",
                cut(&r.to_compact())
            ));
        }
        let effects = calls.as_array().unwrap().iter().any(|c| {
            c.as_array()
                .and_then(|a| a.first())
                .and_then(Json::as_str)
                .is_some_and(|n| EFFECTS.contains(&n))
        });
        if effects {
            return Err(format!(
                "{tag}: yan etkili kapı çağrıldı: {}",
                cut(&calls.to_compact())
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
    let py = python_ctl(&pe, b, sc.path, sc.query, &body_of(&pe), &scn_of(&pe));
    if py.get("r").and_then(|r| r.get("__exc__")).is_some() {
        return Err(format!(
            "{tag}: Python istisna verdi: {}",
            cut(&py.to_compact())
        ));
    }
    let (r, calls) = rust_ctl(&re, b, sc.path, sc.query, &body_of(&re), &scn_of(&re));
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
    // yan etkili çağrılar SIRAYLA; salt okuma kapıları (`project_cwd`) sıralı küme
    let split = |e: &Env, calls: &Json| -> (String, Vec<String>) {
        let (mut eff, mut ro) = (Vec::new(), Vec::new());
        for c in calls.as_array().unwrap() {
            let name = c
                .as_array()
                .and_then(|a| a.first())
                .and_then(Json::as_str)
                .unwrap_or("");
            let line = norm_json(e, c);
            if EFFECTS.contains(&name) {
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
    let only = std::env::var("COPS_CTL_ONLY").ok();
    let backend = std::env::var("COPS_CTL_BACKEND").ok();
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

// ── shutdown ─────────────────────────────────────────────────────────────────────────────────────────────────────────

fn sd(name: &str, query: &'static str, body: &str) -> Sc {
    sc(name, "/api/steward/shutdown", query, body)
}

#[test]
fn shutdown_parity() {
    let running =
        r#"{"shutdown": {"started": 5.0, "items": {"alpha": {"stage": "waiting"}}}, "keep": 1}"#;
    let v = vec![
        sd("tam kapatma", "", "{}"),
        sd("tam kapatma boş gövde", "", ""),
        sd("tam kapatma iso", "steward=iso", "{}"),
        sd("tam kapatma iso gövde", "", r#"{"steward": "iso"}"#),
        sd("tam kapatma reviewer", "steward=rev", "{}"),
        sd("tam kapatma generic", "steward=gen", "{}"),
        sd("kapatma beyin", "", r#"{"actor": "brain"}"#),
        sd("kapatma beyin durum", "", r#"{"actor": "brain", "status": true}"#),
        sd("kapatma sürüyor", "", "{}").files(&[("steward/state.json", running)]),
        sd("kapatma sürüyor kısmi", "", r#"{"only": ["alpha"]}"#)
            .files(&[("steward/state.json", running)]),
        // süren KISMİ kapatma: tam istek yükseltir, yeni liste eklenir, kapsanan liste `already` (P2-05)
        sd("kısmi sürerken tam", "", r#"{"modes": {"beta": "keep"}}"#).files(&[(
            "steward/state.json",
            r#"{"shutdown": {"started": 5.0, "items": {"alpha": {"stage": "ho"}, "x": {"stage": "busy_left"}, "y": {"stage": "ho_timeout"}}, "modes": {"alpha": "keep"}, "only": ["alpha"], "prev_phase": {"alpha": "planned"}, "init": true}, "keep": 1}"#,
        )]),
        sd("kısmi sürerken başka only", "", r#"{"only": ["beta"]}"#).files(&[(
            "steward/state.json",
            r#"{"shutdown": {"started": 5.0, "items": {"alpha": {"stage": "ho"}}, "only": ["alpha"], "prev_phase": {"alpha": "idea"}, "init": true}}"#,
        )]),
        sd("kısmi sürerken aynı only", "", r#"{"only": ["alpha"]}"#).files(&[(
            "steward/state.json",
            r#"{"shutdown": {"started": 5.0, "items": {}, "only": ["alpha", "beta"], "init": true}}"#,
        )]),
        sd("tam sürerken yeniden açılmış kimlik", "steward=iso", "{}").files(&[(
            "steward/stewards/iso/state.json",
            r#"{"shutdown": {"started": 5.0, "items": {}, "init": true}}"#,
        )]),
        sd("kapatma bitmiş yeniden", "", "{}").files(&[(
            "steward/state.json",
            r#"{"shutdown": {"started": 5.0, "items": {}, "done": true}, "keep": 1}"#,
        )]),
        sd("kapatma boş shutdown", "", "{}")
            .files(&[("steward/state.json", r#"{"shutdown": {}, "x": [1]}"#)]),
        sd("kapatma shutdown null", "", "{}")
            .files(&[("steward/state.json", r#"{"shutdown": null}"#)]),
        sd("kapatma shutdown liste", "", "{}")
            .files(&[("steward/state.json", r#"{"shutdown": [1]}"#)])
            .defer(),
        sd("kapatma shutdown sıfır", "", "{}")
            .files(&[("steward/state.json", r#"{"shutdown": 0}"#)]),
        sd("kapatma durum belgesi liste", "", "{}")
            .files(&[("steward/state.json", "[1]")]),
        sd("kapatma bozuk durum", "", "{}")
            .files(&[("steward/state.json", "{bozuk")])
            .defer(),
        sd("kapatma bozuk ayar", "", "{}")
            .files(&[("settings.json", "{bozuk")])
            .defer(),
        sd("kapatma ayar boş dosya", "", "{}")
            .files(&[("settings.json", "")])
            .defer(),
        sd("kapatma engine rust", "steward=eng", "{}").defer(),
        sd("kapatma bilinmeyen kimlik", "steward=yok", "{}").defer(),
        sd("modes keep", "", r#"{"modes": {"alpha": "keep", "beta": "stop", "x": "keep"}}"#),
        sd("modes yalnız stop", "", r#"{"modes": {"alpha": "stop"}}"#),
        sd("modes liste", "", r#"{"modes": ["keep"]}"#),
        sd("modes null", "", r#"{"modes": null}"#),
        sd("modes boş", "", r#"{"modes": {}}"#),
        sd("modes sayı değeri", "", r#"{"modes": {"alpha": 1, "beta": "KEEP"}}"#),
        sd("only alpha", "", r#"{"only": ["alpha"]}"#),
        sd("only iki", "", r#"{"only": ["beta", "alpha"]}"#),
        sd("only yinelenen", "", r#"{"only": ["alpha", "alpha", " alpha "]}"#),
        sd("only boşluklar", "", r#"{"only": ["  ", "alpha", ""]}"#),
        sd("only keep", "", r#"{"only": ["alpha"], "modes": {"alpha": "keep"}}"#),
        sd("only bilinmeyen", "", r#"{"only": ["alpha", "yok", "yok2"]}"#),
        sd("only bilinmeyen tek", "", r#"{"only": ["yok"]}"#),
        sd("only iso", "steward=iso", r#"{"only": ["isop", "ncs2"]}"#),
        sd("only iso başkasının", "steward=iso", r#"{"only": ["alpha"]}"#),
        sd("only dize", "", r#"{"only": "alpha"}"#),
        sd("only dize tek harf", "", r#"{"only": "a"}"#),
        sd("only sözlük", "", r#"{"only": {"alpha": 1, "beta": 2}}"#),
        sd("only sayı", "", r#"{"only": 5}"#).defer(),
        sd("only true", "", r#"{"only": true}"#).defer(),
        sd("only sıfır", "", r#"{"only": 0}"#),
        sd("only boş liste", "", r#"{"only": []}"#),
        sd("only null", "", r#"{"only": null}"#),
        sd("only sayı öğe", "", r#"{"only": [5, "alpha"]}"#),
        sd("only iç içe", "", r#"{"only": [["alpha"]]}"#),
        sd("only done", "", r#"{"only": ["done1"]}"#),
        sd("only host'lu", "", r#"{"only": ["ucuz"]}"#),
        sd("only no_work_paused", "", r#"{"only": ["alpha"]}"#).files(&[(
            "steward/state.json",
            r#"{"no_work_paused": {"alpha": {"at": 1}, "beta": {"at": 2}}}"#,
        )]),
        sd("only no_work_paused tek", "", r#"{"only": ["alpha"]}"#)
            .files(&[("steward/state.json", r#"{"no_work_paused": {"alpha": {"at": 1}}}"#)]),
        sd("only çakışan proje", "", r#"{"only": ["dupe"]}"#).defer(),
        sd("only reviewer", "steward=rev", r#"{"only": ["alpha"]}"#),
        sd("only bozuk projeler", "", r#"{"only": ["alpha"]}"#)
            .files(&[("steward/projects.json", "{bozuk")])
            .defer(),
        sd("only proje yok", "", r#"{"only": ["alpha"]}"#)
            .files(&[("steward/projects.json", "[]")]),
        sd("only host değişmeyen", "", r#"{"only": ["ucuz", "alpha"]}"#),
        sd("durum yok", "", r#"{"status": true}"#),
        sd("durum sürüyor", "", r#"{"status": 1}"#).files(&[("steward/state.json", running)]),
        sd("durum bitmiş", "", r#"{"status": "x"}"#).files(&[(
            "steward/state.json",
            r#"{"shutdown": {"started": 5.0, "done": 1, "items": {"a": {"stage": "closed"}, "b": {}}}}"#,
        )]),
        sd("durum items yok", "", r#"{"status": true}"#)
            .files(&[("steward/state.json", r#"{"shutdown": {"started": 1}}"#)]),
        sd("durum items boş liste", "", r#"{"status": true}"#)
            .files(&[("steward/state.json", r#"{"shutdown": {"items": []}}"#)]),
        sd("durum items dolu liste", "", r#"{"status": true}"#)
            .files(&[("steward/state.json", r#"{"shutdown": {"items": [1]}}"#)])
            .defer(),
        sd("durum item sözlük değil", "", r#"{"status": true}"#)
            .files(&[("steward/state.json", r#"{"shutdown": {"items": {"a": 5}}}"#)])
            .defer(),
        sd("durum shutdown liste", "", r#"{"status": true}"#)
            .files(&[("steward/state.json", r#"{"shutdown": [1]}"#)])
            .defer(),
        sd("durum iso", "steward=iso", r#"{"status": true}"#)
            .files(&[("steward/stewards/iso/state.json", running)]),
        sd("durum yanlış kimlik", "steward=iso", r#"{"status": true}"#)
            .files(&[("steward/state.json", running)]),
        sd("durum bozuk", "", r#"{"status": true}"#)
            .files(&[("steward/state.json", "{bozuk")])
            .defer(),
    ];
    run_all(v);
}

// ── tick / tour ──────────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn tick_tour_parity() {
    let mut v = Vec::new();
    for (ep, key) in [("tick", "tick_resp"), ("tour", "tour_resp")] {
        let path: &'static str = if ep == "tick" {
            "/api/steward/tick"
        } else {
            "/api/steward/tour"
        };
        v.push(sc(&format!("{ep} varsayılan"), path, "", "{}"));
        v.push(sc(&format!("{ep} boş gövde"), path, "", ""));
        v.push(sc(&format!("{ep} iso sorgu"), path, "steward=iso", "{}"));
        v.push(sc(
            &format!("{ep} iso gövde"),
            path,
            "",
            r#"{"steward": "iso"}"#,
        ));
        v.push(sc(
            &format!("{ep} gövde sorgudan üstün"),
            path,
            "steward=rev",
            r#"{"steward": "iso"}"#,
        ));
        v.push(sc(&format!("{ep} reviewer"), path, "steward=rev", "{}"));
        v.push(
            sc(&format!("{ep} yanıt"), path, "", r#"{"actor": "brain"}"#).ports(&format!(
                r#"{{"{key}": {{"ok": true, "actions": 3, "x": [1, 2], "ü": "ş"}}}}"#
            )),
        );
        v.push(
            sc(&format!("{ep} hata yanıtı"), path, "", "{}")
                .ports(&format!(r#"{{"{key}": {{"ok": false, "error": "busy"}}}}"#)),
        );
        v.push(sc(&format!("{ep} engine rust"), path, "steward=eng", "{}").defer());
        v.push(
            sc(
                &format!("{ep} bilinmeyen kimlik"),
                path,
                "steward=yok",
                "{}",
            )
            .defer(),
        );
        v.push(
            sc(
                &format!("{ep} geçersiz kimlik"),
                path,
                "",
                r#"{"steward": 5}"#,
            )
            .defer(),
        );
        v.push(
            sc(&format!("{ep} port bilinmiyor"), path, "", "{}")
                .ports(&format!(r#"{{"unknown": ["{ep}"]}}"#))
                .partial(),
        );
        v.push(
            sc(&format!("{ep} bozuk ayar"), path, "", "{}")
                .files(&[("settings.json", "{bozuk")])
                .defer(),
        );
    }
    run_all(v);
}

// ── up ───────────────────────────────────────────────────────────────────────────────────────────────────────────────

fn up(name: &str, query: &'static str, body: &str) -> Sc {
    sc(name, "/api/steward/up", query, body)
}

#[test]
fn up_parity() {
    let v = vec![
        up("up varsayılan", "", "{}"),
        up("up boş gövde", "", ""),
        up("up geri açılan", "", "{}").ports(r#"{"reopen": ["alpha", "beta"]}"#),
        up("up hepsi", "", "{}").ports(r#"{"reopen": ["alpha", "beta", "done1", "dupe", "ucuz"]}"#),
        up("up no_brain", "", r#"{"no_brain": true}"#),
        up("up no_brain dize", "", r#"{"no_brain": "evet"}"#),
        up("up no_brain sıfır", "", r#"{"no_brain": 0}"#),
        up("up no_brain boş dize", "", r#"{"no_brain": ""}"#),
        up("up no_brain geri açılan", "", r#"{"no_brain": 1}"#)
            .ports(r#"{"reopen": ["beta"]}"#),
        up("up beyin yanıtı", "", "{}").ports(
            r#"{"brain_resp": {"ok": true, "started": "degnekci", "pid": 12, "note": "ü"}}"#,
        ),
        up("up beyin hata", "", "{}")
            .ports(r#"{"brain_resp": {"ok": false, "error": "no claude"}}"#),
        up("up beyin aktör", "", r#"{"actor": "brain"}"#),
        up("up beyin aktör no_brain", "", r#"{"actor": "brain", "no_brain": true}"#),
        up("up iso", "steward=iso", "{}").ports(r#"{"reopen": ["isop"]}"#),
        up("up iso gövde", "", r#"{"steward": "iso"}"#).ports(r#"{"reopen": ["ncs2"]}"#),
        up("up reviewer", "steward=rev", "{}"),
        up("up generic", "steward=gen", "{}"),
        up("up zaten açık", "", "{}").files(&[(
            "settings.json",
            r#"{"steward": {"enabled": "on", "mode": "act", "tick_seconds": "30"}}"#,
        )]),
        up("up ayar yok", "", "{}").files(&[("settings.json", "")]).defer(),
        up("up projeler yok", "", "{}").files(&[("steward/projects.json", "{}")]),
        up("up projeler liste", "", "{}").files(&[("steward/projects.json", "[1]")]),
        up("up geçersiz kayıtlar", "", "{}")
            .files(&[(
                "steward/projects.json",
                r#"{"alpha": {"phase": "x"}, "Bad": {}, "zed": {"phase": "done"}, "n": 5, "a b": {}}"#,
            )])
            .ports(r#"{"reopen": ["alpha", "zed"]}"#),
        up("up sıralama", "", "{}")
            .files(&[(
                "steward/projects.json",
                r#"{"zed": {}, "alpha": {}, "mid": {"phase": "paused"}, "Éx": {}}"#,
            )])
            .ports(r#"{"reopen": ["zed", "mid", "alpha"]}"#),
        up("up bozuk projeler", "", "{}")
            .files(&[("steward/projects.json", "{bozuk")])
            .defer(),
        up("up bozuk ayar", "", "{}")
            .files(&[("settings.json", "{bozuk")])
            .defer(),
        up("up engine rust", "steward=eng", "{}").defer(),
        up("up bilinmeyen kimlik", "steward=yok", "{}").defer(),
        up("up reopen bilinmiyor", "", "{}")
            .ports(r#"{"unknown": ["reopen"]}"#)
            .partial(),
        up("up beyin bilinmiyor", "", "{}")
            .ports(r#"{"unknown": ["brain"]}"#)
            .partial(),
        up("up no_brain reopen bilinmiyor", "", r#"{"no_brain": true}"#)
            .ports(r#"{"unknown": ["reopen"]}"#)
            .partial(),
    ];
    run_all(v);
}

// ── review/exclude ───────────────────────────────────────────────────────────────────────────────────────────────────

fn rx(name: &str, query: &'static str, body: &str) -> Sc {
    sc(name, "/api/steward/review/exclude", query, body)
}

#[test]
fn review_exclude_parity() {
    let v = vec![
        rx("default reviewer değil", "", r#"{"target": "agy/a"}"#),
        rx("iso reviewer değil", "steward=iso", r#"{"target": "agy/a"}"#),
        rx("generic reviewer değil", "steward=gen", r#"{"target": "agy/a"}"#),
        rx("reviewer exclude", "steward=rev", r#"{"target": "agy/a"}"#),
        rx("reviewer exclude gövde", "", r#"{"target": "agy/a", "steward": "rev"}"#),
        rx(
            "reviewer exclude açık",
            "steward=rev",
            r#"{"target": "agy/a", "action": "exclude"}"#,
        ),
        rx(
            "reviewer include yok",
            "steward=rev",
            r#"{"target": "agy/a", "action": "include"}"#,
        ),
        rx("revb exclude yeni", "steward=revb", r#"{"target": "claude/opus@high"}"#),
        rx("revb exclude var", "steward=revb", r#"{"target": "agy/a"}"#),
        rx(
            "revb include",
            "steward=revb",
            r#"{"target": "agy/a", "action": "include"}"#,
        ),
        rx(
            "revb include son",
            "steward=revb",
            r#"{"target": "evren/b", "action": "include"}"#,
        ),
        rx(
            "revb include ikisi de",
            "steward=revb",
            r#"{"target": "agy/a", "action": "include"}"#,
        )
        .files(&[(
            "settings.json",
            r#"{"stewards": {"revb": {"role": "reviewer", "review_excluded": "agy/a"}}}"#,
        )]),
        rx(
            "revb boşluklu liste",
            "steward=revb",
            r#"{"target": "codex/x"}"#,
        )
        .files(&[(
            "settings.json",
            r#"{"stewards": {"revb": {"role": "reviewer", "review_excluded": " a/b , ,a/b, c/d "}}}"#,
        )]),
        rx("hedef boşluklu", "steward=rev", r#"{"target": "  agy/a  "}"#),
        rx("hedef noktalı", "steward=rev", r#"{"target": "evren/glm-5.3:x_y"}"#),
        rx("hedef tireli", "steward=rev", r#"{"target": "a-b/c-d"}"#),
        rx("hedef eğik çok", "steward=rev", r#"{"target": "a/b/c"}"#),
        rx("hedef yalnız eğik", "steward=rev", r#"{"target": "/"}"#),
        rx("hedef eğik yok", "steward=rev", r#"{"target": "agy"}"#),
        rx("hedef boş", "steward=rev", r#"{"target": ""}"#),
        rx("hedef yok", "steward=rev", "{}"),
        rx("hedef sayı", "steward=rev", r#"{"target": 5}"#),
        rx("hedef liste", "steward=rev", r#"{"target": ["a/b"]}"#),
        rx("hedef boşluk içinde", "steward=rev", r#"{"target": "a b/c"}"#),
        rx("hedef ASCII dışı", "steward=rev", r#"{"target": "agy/ş"}"#),
        rx("hedef virgül", "steward=rev", r#"{"target": "a/b,c/d"}"#),
        rx("hedef satır sonu", "steward=rev", "{\"target\": \"a/b\\n\"}"),
        rx("hedef iç satır sonu", "steward=rev", "{\"target\": \"a\\n/b\"}"),
        rx(
            "eylem geçersiz",
            "steward=rev",
            r#"{"target": "agy/a", "action": "toggle"}"#,
        ),
        rx(
            "eylem büyük harf",
            "steward=rev",
            r#"{"target": "agy/a", "action": "Exclude"}"#,
        ),
        rx(
            "eylem boşluklu",
            "steward=rev",
            r#"{"target": "agy/a", "action": " exclude"}"#,
        ),
        rx(
            "eylem boş",
            "steward=rev",
            r#"{"target": "agy/a", "action": ""}"#,
        ),
        rx(
            "eylem sayı",
            "steward=rev",
            r#"{"target": "agy/a", "action": 1}"#,
        ),
        rx(
            "eylem null",
            "steward=rev",
            r#"{"target": "agy/a", "action": null}"#,
        ),
        rx(
            "beyin",
            "steward=rev",
            r#"{"target": "agy/a", "actor": "brain"}"#,
        ),
        rx("beyin default", "", r#"{"target": "agy/a", "actor": "brain"}"#),
        rx(
            "insan aktör",
            "steward=rev",
            r#"{"target": "agy/a", "actor": "human"}"#,
        ),
        rx("engine rust", "steward=eng", r#"{"target": "agy/a"}"#).defer(),
        rx("bilinmeyen kimlik", "steward=yok", r#"{"target": "agy/a"}"#).defer(),
        rx("bozuk ayar", "steward=rev", r#"{"target": "agy/a"}"#)
            .files(&[("settings.json", "{bozuk")])
            .defer(),
        rx("ayar boş dosya", "steward=rev", r#"{"target": "agy/a"}"#)
            .files(&[("settings.json", "")])
            .defer(),
        rx("ayar sayı değer", "steward=revb", r#"{"target": "x/y"}"#).files(&[(
            "settings.json",
            r#"{"stewards": {"revb": {"role": "reviewer", "review_excluded": 5}}}"#,
        )]),
        rx("rol büyük harf", "steward=rev", r#"{"target": "agy/a"}"#).files(&[(
            "settings.json",
            r#"{"stewards": {"rev": {"role": " reviewer "}}}"#,
        )]),
        rx("rol geçersiz", "steward=rev", r#"{"target": "agy/a"}"#)
            .files(&[("settings.json", r#"{"stewards": {"rev": {"role": "admin"}}}"#)]),
    ];
    run_all(v);
}

// ── job/submit ───────────────────────────────────────────────────────────────────────────────────────────────────────

fn js(name: &str, body: &str) -> Sc {
    sc(name, "/api/steward/job/submit", "", body)
}

fn cwd_alpha() -> &'static str {
    r#"{"cwd": {"alpha": "@ROOT@/proj/alpha"}}"#
}

#[test]
fn job_submit_parity() {
    let big_spec = format!(
        r#"{{"project": "alpha", "kind": "embed", "spec_text": "{}"}}"#,
        "x".repeat(200_001)
    );
    let ok_spec = format!(
        r#"{{"project": "alpha", "kind": "embed", "spec_text": "{}"}}"#,
        "ü".repeat(200_000)
    );
    // 51 farklı dosya (en çok 50)
    let many: Vec<(String, String)> = (0..51)
        .map(|i| (format!("proj/alpha/m/f{i}.txt"), "x".to_string()))
        .collect();
    let many_names: Vec<String> = (0..51).map(|i| format!("\"m/f{i}.txt\"")).collect();
    let fifty_names: Vec<String> = (0..50).map(|i| format!("\"m/f{i}.txt\"")).collect();
    let many_body = format!(
        r#"{{"project": "alpha", "kind": "embed", "files": [{}]}}"#,
        many_names.join(",")
    );
    let fifty_body = format!(
        r#"{{"project": "alpha", "kind": "embed", "files": [{}]}}"#,
        fifty_names.join(",")
    );
    let many_refs: Vec<(&str, &str)> = many.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let awaiting = r#"{"submit_resp": {"ok": true, "id": "7", "state": "awaiting_approval", "job": {"a": 1}}}"#;
    let mut v = vec![
        js("tipik", r#"{"project": "alpha", "kind": "embed"}"#),
        js("tüm alanlar", r#"{"project": " alpha ", "kind": " embed_x1 ", "params": {"a": [1, 2], "b": "ü"}, "spec_text": "metin ş", "service": "varaka", "priority": 3, "approval_ref": "AR-1", "reason": "r"}"#),
        js("boş gövde", ""),
        js("proje yok", r#"{"kind": "embed"}"#),
        js("proje geçersiz", r#"{"project": "Alpha", "kind": "embed"}"#),
        js("proje geçersiz boşluk", r#"{"project": "al pha", "kind": "embed"}"#),
        js("proje sayı", r#"{"project": 5, "kind": "embed"}"#),
        js("tür yok", r#"{"project": "alpha"}"#),
        js("tür büyük harf", r#"{"project": "alpha", "kind": "Embed"}"#),
        js("tür rakamla başlar", r#"{"project": "alpha", "kind": "1x"}"#),
        js("tür tire", r#"{"project": "alpha", "kind": "a-b"}"#),
        js("tür tek harf", r#"{"project": "alpha", "kind": "e"}"#),
        js("tür 48", &format!(r#"{{"project": "alpha", "kind": "e{}"}}"#, "a".repeat(47))),
        js("tür 49", &format!(r#"{{"project": "alpha", "kind": "e{}"}}"#, "a".repeat(48))),
        js("tür satır sonu", "{\"project\": \"alpha\", \"kind\": \"embed\\n\"}"),
        js("tür iç boşluk", r#"{"project": "alpha", "kind": "em bed"}"#),
        js("sahip değil bilinmeyen", r#"{"project": "zzz", "kind": "embed"}"#),
        js("sahip değil bilinmeyen beyin", r#"{"project": "zzz", "kind": "embed", "actor": "brain"}"#),
        js("sahip değil bilinmeyen aktör sayı", r#"{"project": "zzz", "kind": "embed", "actor": 5}"#),
        js("sahip değil bilinmeyen aktör boş", r#"{"project": "zzz", "kind": "embed", "actor": ""}"#),
        js("sahip değil iso projesi", r#"{"project": "isop", "kind": "embed"}"#),
        js("sahip değil çakışan", r#"{"project": "dupe", "kind": "embed"}"#),
        js("sahip değil çakışan iso", r#"{"project": "dupe", "kind": "embed", "steward": "iso"}"#),
        js("iso kendi projesi", r#"{"project": "isop", "kind": "embed", "steward": "iso"}"#),
        js("iso başkasının", r#"{"project": "alpha", "kind": "embed", "steward": "iso"}"#),
        js("reviewer", r#"{"project": "alpha", "kind": "embed", "steward": "rev"}"#),
        js("engine rust", r#"{"project": "alpha", "kind": "embed", "steward": "eng"}"#).defer(),
        js("bilinmeyen kimlik", r#"{"project": "alpha", "kind": "embed", "steward": "yok"}"#).defer(),
        js("host'lu proje", r#"{"project": "ucuz", "kind": "embed"}"#),
        js("paused proje", r#"{"project": "beta", "kind": "embed"}"#),
        js("done proje", r#"{"project": "done1", "kind": "embed"}"#),
        js("params liste", r#"{"project": "alpha", "kind": "embed", "params": [1]}"#),
        js("params dize", r#"{"project": "alpha", "kind": "embed", "params": "x"}"#),
        js("params null", r#"{"project": "alpha", "kind": "embed", "params": null}"#),
        js("params sıfır", r#"{"project": "alpha", "kind": "embed", "params": 0}"#),
        js("params boş liste", r#"{"project": "alpha", "kind": "embed", "params": []}"#),
        js("params iç içe", r#"{"project": "alpha", "kind": "embed", "params": {"a": {"b": [1.5, null, true]}, "z": 1e3}}"#),
        js("spec sayı", r#"{"project": "alpha", "kind": "embed", "spec_text": 5}"#),
        js("spec null", r#"{"project": "alpha", "kind": "embed", "spec_text": null}"#),
        js("spec boş", r#"{"project": "alpha", "kind": "embed", "spec_text": ""}"#),
        js("spec liste", r#"{"project": "alpha", "kind": "embed", "spec_text": []}"#),
        js("files dize", r#"{"project": "alpha", "kind": "embed", "files": "a.txt"}"#),
        js("files sözlük", r#"{"project": "alpha", "kind": "embed", "files": {}}"#),
        js("files null", r#"{"project": "alpha", "kind": "embed", "files": null}"#),
        js("files boş", r#"{"project": "alpha", "kind": "embed", "files": []}"#),
        js("spec çok uzun", &big_spec),
        js("spec sınırda", &ok_spec),
        js("hizmet verilen", r#"{"project": "alpha", "kind": "embed", "service": "exa"}"#),
        js("hizmet boşluklu", r#"{"project": "alpha", "kind": "embed", "service": " exa "}"#),
        js("hizmet yok", r#"{"project": "alpha", "kind": "embed", "service": "yok"}"#),
        js("hizmet geçersiz ad", r#"{"project": "alpha", "kind": "embed", "service": "Yok Ad"}"#),
        js("hizmet sayı", r#"{"project": "alpha", "kind": "embed", "service": 5}"#),
        js("hizmet sıfır", r#"{"project": "alpha", "kind": "embed", "service": 0}"#),
        js("hizmet dosyası yok", r#"{"project": "alpha", "kind": "embed"}"#)
            .root(&[]).files(&[("steward/services.json", "{}")]),
        js("hizmet iki varaka yok", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("steward/services.json", r#"{"a": {"url": "http://x"}, "b": {"url": "http://y"}}"#)]),
        js("hizmet tek varaka dışı", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("steward/services.json", r#"{"solo": {"url": "http://x"}}"#)]),
        js("hizmet tek varaka dışı açık", r#"{"project": "alpha", "kind": "embed", "service": "solo"}"#)
            .files(&[("steward/services.json", r#"{"solo": {"url": "http://x"}, "ikinci": {}}"#)]),
        js("hizmet kayıt sözlük değil", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("steward/services.json", r#"{"varaka": 5, "exa": {"url": "u"}}"#)]),
        js("hizmet dosyası liste", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("steward/services.json", "[1]")]),
        js("hizmet dosyası bozuk", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("steward/services.json", "{bozuk")])
            .defer(),
        js("proje belgesi bozuk", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("steward/projects.json", "{bozuk")])
            .defer(),
        js("proje belgesi yok", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("steward/projects.json", "[]")]),
        js("ayar bozuk", r#"{"project": "alpha", "kind": "embed"}"#)
            .files(&[("settings.json", "{bozuk")])
            .defer(),
        js("öncelik tam sayı", r#"{"project": "alpha", "kind": "embed", "priority": 7}"#),
        js("öncelik eksi", r#"{"project": "alpha", "kind": "embed", "priority": -2}"#),
        js("öncelik sıfır", r#"{"project": "alpha", "kind": "embed", "priority": 0}"#),
        js("öncelik bool", r#"{"project": "alpha", "kind": "embed", "priority": true}"#),
        js("öncelik ondalık", r#"{"project": "alpha", "kind": "embed", "priority": 2.0}"#),
        js("öncelik dize", r#"{"project": "alpha", "kind": "embed", "priority": "2"}"#),
        js("öncelik null", r#"{"project": "alpha", "kind": "embed", "priority": null}"#),
        js("öncelik dev", r#"{"project": "alpha", "kind": "embed", "priority": 123456789012345678901234567890}"#).defer(),
        js("onay ref sayı", r#"{"project": "alpha", "kind": "embed", "approval_ref": 5}"#),
        js("onay ref sıfır", r#"{"project": "alpha", "kind": "embed", "approval_ref": 0}"#),
        js("onay ref liste", r#"{"project": "alpha", "kind": "embed", "approval_ref": ["x"]}"#),
        js("yanıt onay bekliyor", r#"{"project": "alpha", "kind": "embed"}"#).ports(awaiting),
        js("yanıt onay bekliyor alanlı", r#"{"project": "alpha", "kind": "embed"}"#).ports(
            r#"{"submit_resp": {"awaiting_approval": false, "ok": true, "message": "x", "state": "awaiting_approval"}}"#,
        ),
        js("yanıt kuyrukta", r#"{"project": "alpha", "kind": "embed"}"#)
            .ports(r#"{"submit_resp": {"ok": true, "id": "9", "state": "queued"}}"#),
        js("yanıt hata", r#"{"project": "alpha", "kind": "embed"}"#)
            .ports(r#"{"submit_resp": {"ok": false, "error": "varaka: HTTP 400", "status": 400}}"#),
        js("yanıt ok yanlış onay", r#"{"project": "alpha", "kind": "embed"}"#)
            .ports(r#"{"submit_resp": {"ok": false, "state": "awaiting_approval"}}"#),
        js("yanıt ok sayı onay", r#"{"project": "alpha", "kind": "embed"}"#)
            .ports(r#"{"submit_resp": {"ok": 1, "state": "awaiting_approval"}}"#),
        js("yanıt dedup", r#"{"project": "alpha", "kind": "embed"}"#)
            .ports(r#"{"submit_resp": {"ok": true, "id": "3", "state": "done", "deduplicated": true}}"#),
        js("port gönderim bilinmiyor", r#"{"project": "alpha", "kind": "embed"}"#)
            .ports(r#"{"unknown": ["submit"]}"#)
            .partial(),
        // dosyalar
        js("dosya göreli", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql"]}"#)
            .ports(cwd_alpha()),
        js("dosya iki", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql", "sub/a.txt", "sub/b.txt"]}"#)
            .ports(cwd_alpha()),
        js("dosya mutlak", r#"{"project": "alpha", "kind": "embed", "files": ["@ROOT@/proj/alpha/sub/a.txt"]}"#)
            .ports(cwd_alpha()),
        js("dosya aynı farklı yazım", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql", "./data.sql", "sub/../data.sql", "@ROOT@/proj/alpha/data.sql", "sub//../data.sql"]}"#)
            .ports(cwd_alpha()),
        js("dosya yok", r#"{"project": "alpha", "kind": "embed", "files": ["yok.txt"]}"#)
            .ports(cwd_alpha()),
        js("dosya yok iç", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql", "yok/yok.txt", "sub/a.txt"]}"#)
            .ports(cwd_alpha()),
        js("dosya dizin", r#"{"project": "alpha", "kind": "embed", "files": ["sub"]}"#)
            .ports(cwd_alpha()),
        js("dosya kök dizin", r#"{"project": "alpha", "kind": "embed", "files": ["."]}"#)
            .ports(cwd_alpha()),
        js("dosya dışarı mutlak", r#"{"project": "alpha", "kind": "embed", "files": ["@ROOT@/outside/secret.txt"]}"#)
            .ports(cwd_alpha()),
        js("dosya dışarı üst", r#"{"project": "alpha", "kind": "embed", "files": ["../../outside/secret.txt"]}"#)
            .ports(cwd_alpha()),
        js("dosya dışarı üst olmayan", r#"{"project": "alpha", "kind": "embed", "files": ["../../outside/yok.txt"]}"#)
            .ports(cwd_alpha()),
        js("dosya dışarı üst iç", r#"{"project": "alpha", "kind": "embed", "files": ["sub/../../x"]}"#)
            .ports(cwd_alpha()),
        js("dosya önek tuzağı", r#"{"project": "alpha", "kind": "embed", "files": ["@ROOT@/proj/alpha2/x.txt"]}"#)
            .root(&[("proj/alpha2/x.txt", "x")])
            .ports(cwd_alpha()),
        js("dosya sembolik içeri", r#"{"project": "alpha", "kind": "embed", "files": ["ln_in"]}"#)
            .link("proj/alpha/ln_in", "@ROOT@/proj/alpha/sub/a.txt")
            .ports(cwd_alpha()),
        js("dosya sembolik göreli", r#"{"project": "alpha", "kind": "embed", "files": ["ln_rel", "sub/a.txt"]}"#)
            .link("proj/alpha/ln_rel", "sub/a.txt")
            .ports(cwd_alpha()),
        js("dosya sembolik dışarı", r#"{"project": "alpha", "kind": "embed", "files": ["ln_out"]}"#)
            .link("proj/alpha/ln_out", "@ROOT@/outside/secret.txt")
            .ports(cwd_alpha()),
        js("dosya sembolik dizin dışarı", r#"{"project": "alpha", "kind": "embed", "files": ["ln_dir/secret.txt"]}"#)
            .link("proj/alpha/ln_dir", "@ROOT@/outside")
            .ports(cwd_alpha()),
        js("dosya sembolik kırık", r#"{"project": "alpha", "kind": "embed", "files": ["ln_broken"]}"#)
            .link("proj/alpha/ln_broken", "@ROOT@/proj/alpha/yok.txt")
            .ports(cwd_alpha()),
        js("dosya sembolik zincir", r#"{"project": "alpha", "kind": "embed", "files": ["ln_a"]}"#)
            .link("proj/alpha/ln_a", "ln_b")
            .link("proj/alpha/ln_b", "sub/b.txt")
            .ports(cwd_alpha()),
        js("dosya sembolik üst", r#"{"project": "alpha", "kind": "embed", "files": ["sub/ln_up"]}"#)
            .link("proj/alpha/sub/ln_up", "../data.sql")
            .ports(cwd_alpha()),
        js("dosya proje klasörü sembolik", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql", "a.txt"]}"#)
            .link("proj/alink", "@ROOT@/proj/alpha")
            .root(&[("proj/alpha/a.txt", "a")])
            .ports(r#"{"cwd": {"alpha": "@ROOT@/proj/alink"}}"#),
        js("dosya sayı öğe", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql", 5]}"#)
            .ports(cwd_alpha()),
        js("dosya null öğe", r#"{"project": "alpha", "kind": "embed", "files": [null]}"#)
            .ports(cwd_alpha()),
        js("dosya boş öğe", r#"{"project": "alpha", "kind": "embed", "files": [""]}"#)
            .ports(cwd_alpha()),
        js("dosya NUL", "{\"project\": \"alpha\", \"kind\": \"embed\", \"files\": [\"a\\u0000b\"]}")
            .ports(cwd_alpha()),
        js("dosya klasör bilinmiyor", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql"]}"#),
        js("dosya klasör yok", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql"]}"#)
            .ports(r#"{"cwd": {"alpha": "@ROOT@/proj/yok"}}"#),
        js("dosya klasör dosya", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql"]}"#)
            .ports(r#"{"cwd": {"alpha": "@ROOT@/proj/alpha/data.sql"}}"#),
        js("dosya klasör göreli", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql"]}"#)
            .ports(r#"{"cwd": {"alpha": "proj/alpha"}}"#)
            .defer(),
        js("dosya klasör NUL", "{\"project\": \"alpha\", \"kind\": \"embed\", \"files\": [\"data.sql\"]}")
            .ports("{\"cwd\": {\"alpha\": \"a\\u0000b\"}}"),
        js("dosya klasör bitişik eğik", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql"]}"#)
            .ports(r#"{"cwd": {"alpha": "@ROOT@/proj/alpha/"}}"#),
        js("dosya klasör nokta", r#"{"project": "alpha", "kind": "embed", "files": ["data.sql"]}"#)
            .ports(r#"{"cwd": {"alpha": "@ROOT@/proj/./alpha/../alpha"}}"#),
        js("dosya host'lu proje", r#"{"project": "ucuz", "kind": "embed", "files": ["data.sql"]}"#),
        js("dosya elli bir", &many_body).root(&many_refs).ports(cwd_alpha()),
        js("dosya elli", &fifty_body).root(&many_refs).ports(cwd_alpha()),
        js("dosya iso", r#"{"project": "isop", "kind": "embed", "steward": "iso", "files": ["x.sql"]}"#)
            .root(&[("proj/isop/x.sql", "s")])
            .ports(r#"{"cwd": {"isop": "@ROOT@/proj/isop"}}"#),
        // beyin + observe
        js("beyin observe kuru", r#"{"project": "alpha", "kind": "embed", "actor": "brain", "reason": "neden"}"#),
        js("beyin observe kuru dosyalı", r#"{"project": "alpha", "kind": "embed", "actor": "brain", "files": ["data.sql", "sub/a.txt"]}"#)
            .ports(cwd_alpha()),
        js("beyin observe dosya hatası", r#"{"project": "alpha", "kind": "embed", "actor": "brain", "files": ["yok"]}"#)
            .ports(cwd_alpha()),
        js("beyin observe uzun neden", &format!(r#"{{"project": "alpha", "kind": "embed", "actor": "brain", "reason": "{}"}}"#, "ş".repeat(300))),
        js("beyin observe hizmet uzun", &format!(r#"{{"project": "alpha", "kind": "embed", "actor": "brain", "service": "exa", "reason": "{}"}}"#, "r".repeat(10))),
        js("beyin observe neden sayı", r#"{"project": "alpha", "kind": "embed", "actor": "brain", "reason": 5}"#),
        js("beyin observe neden yok", r#"{"project": "alpha", "kind": "embed", "actor": "brain", "reason": null}"#),
        js("beyin observe host'lu", r#"{"project": "ucuz", "kind": "embed", "actor": "brain"}"#),
        js("beyin act gönderir", r#"{"project": "alpha", "kind": "embed", "actor": "brain"}"#)
            .files(&[("settings.json", r#"{"steward": {"mode": "act"}}"#)]),
        js("beyin act onay bekliyor", r#"{"project": "alpha", "kind": "embed", "actor": "brain"}"#)
            .files(&[("settings.json", r#"{"steward": {"mode": "act"}}"#)])
            .ports(awaiting),
        js("beyin iso act gönderir", r#"{"project": "isop", "kind": "embed", "actor": "brain", "steward": "iso"}"#),
        js("beyin iso observe", r#"{"project": "isop", "kind": "embed", "actor": "brain", "steward": "iso"}"#)
            .files(&[("settings.json", r#"{"stewards": {"iso": {"mode": "observe"}}}"#)]),
        js("beyin bilinmeyen kip", r#"{"project": "alpha", "kind": "embed", "actor": "brain"}"#)
            .files(&[("settings.json", r#"{"steward": {"mode": "yok"}}"#)]),
        js("beyin panik kuru", r#"{"project": "isop", "kind": "embed", "actor": "brain", "steward": "iso"}"#)
            .files(&[("steward/PANIC", "x")]),
        js("insan panik gönderir", r#"{"project": "alpha", "kind": "embed"}"#).files(&[("steward/PANIC", "x")]),
        js("insan observe gönderir", r#"{"project": "alpha", "kind": "embed", "actor": "human"}"#),
        js("beyin değil aktör", r#"{"project": "alpha", "kind": "embed", "actor": "Brain"}"#),
        js("kuru gün tekrar", r#"{"project": "alpha", "kind": "embed", "actor": "brain"}"#)
            .files(&[("steward/log.jsonl", "")]),
    ];
    // başka bir kimliğin hizmeti: iso kendi dizininde
    v.push(
        js(
            "iso hizmet yok iso",
            r#"{"project": "isop", "kind": "embed", "steward": "iso"}"#,
        )
        .files(&[("steward/services.json", "{}")]),
    );
    run_all(v);
}

// ── kanca ve yol testleri ────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn hook_routes_only_local_post_ctl_paths() {
    use cops_auth::authz::RequestView;
    use cops_ep_steward::ctlhook::{StewardCtlHook, ACTIVATION_FILE};
    use cops_ep_steward::post::CTL_PATHS;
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
    let ports: Arc<dyn cops_ep_steward::ctlports::CtlPorts> =
        Arc::new(FakeCtl::new(&Json::parse("{}").unwrap()));
    let hook = StewardCtlHook::new(docs.clone(), Arc::new(NoWake), ports.clone(), false);
    assert_eq!(ACTIVATION_FILE, "front_steward_ctl_local");
    assert_eq!(hook.paths().len(), CTL_PATHS.len());
    assert_eq!(CTL_PATHS.len(), 6);
    for p in CTL_PATHS {
        // R2-03: sınır Python'un `MAX_JSON_BODY_BYTES`ı (`spec_text` 200.000 karaktere dek geçerli)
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
    // diğer POST kancalarının ve GET uçlarının yolları bu kancaya girmez
    for p in [
        "/api/steward/note",
        "/api/steward/identity/transfer",
        "/api/steward/state",
        "/api/steward/config",
        "/api/steward/brain",
        "/api/steward/review/run",
        "/api/steward/review/cancel",
        "/api/steward/review/verify",
        "/api/steward/ask",
        "/api/steward/answer",
        "/api/steward/directive",
    ] {
        assert!(hook.route(&view("POST", p, &[])).is_none(), "{p}");
    }
    let multi = StewardCtlHook::new(docs, Arc::new(NoWake), ports, true);
    assert!(multi.route(&view("POST", "/api/steward/up", &[])).is_none());
    assert!(hook.may_pass_body());
    // R2-04: `up`/`tick` varsayılan 60 sn rota sınırını aşabilir
    assert!(hook.timeout() >= std::time::Duration::from_secs(600));
    // mevcut POST kancalarının yollarıyla çakışma yok
    for p in cops_ep_steward::post::D_PATHS
        .iter()
        .chain(cops_ep_steward::post::D_PLUS_PATHS.iter())
        .chain(cops_ep_steward::post::SET_PATHS.iter())
    {
        assert!(!CTL_PATHS.contains(p), "{p}");
    }
}

/// R2-04: istek görevi iptal edilse de (süre sınırı) bloklayan iş biter ve `/ws` yayını yine uyandırılır.
#[test]
fn aborted_request_still_wakes_when_the_work_finishes() {
    use cops_auth::authz::RequestView;
    use cops_ep_steward::ctlhook::StewardCtlHook;
    use cops_ep_steward::ctlports::{CtlPorts, JobSubmit};
    use cops_proxy::gate::{RouteHook, RouteRequest, WakeSink};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    struct Wake(Mutex<Sender<()>>);
    impl WakeSink for Wake {
        fn wake(&self) {
            self.0.lock().unwrap().send(()).unwrap();
        }
    }
    /// `tick`: başladığını bildirir, bırakılana kadar bekler.
    struct Slow {
        started: Mutex<Sender<()>>,
        release: Mutex<Receiver<()>>,
    }
    impl CtlPorts for Slow {
        fn tick_manual(&self, _: &str) -> Option<Json> {
            self.started.lock().unwrap().send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(60))
                .unwrap();
            Some(Json::parse(r#"{"ok": true}"#).unwrap())
        }
        fn tour_forced(&self, _: &str) -> Option<Json> {
            None
        }
        fn brain_start(&self, _: &str) -> Option<Json> {
            None
        }
        fn reopen_models(&self, _: &str) -> Option<bool> {
            None
        }
        fn project_cwd(&self, _: &str) -> Option<String> {
            None
        }
        fn note_dry(&self, _: &str, _: &Json) {}
        fn submit_job(&self, _: &JobSubmit) -> Option<Json> {
            None
        }
        fn notify_approvals(&self, _: &str) {}
    }
    shared_home();
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    let docs = Arc::new(cops_state::StateDocs::isolated(
        e.dir(),
        Some(Backend::Files),
        "",
    ));
    let (wake_tx, wake_rx) = channel();
    let (started_tx, started_rx) = channel();
    let (release_tx, release_rx) = channel();
    let ports = Arc::new(Slow {
        started: Mutex::new(started_tx),
        release: Mutex::new(release_rx),
    });
    let hook = Arc::new(StewardCtlHook::new(
        docs,
        Arc::new(Wake(Mutex::new(wake_tx))),
        ports,
        false,
    ));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let task = rt.spawn(async move {
        hook.handle_or_pass_body(RouteRequest {
            view: RequestView {
                method: "POST".into(),
                path: "/api/steward/tick".into(),
                raw_query: String::new(),
                headers: vec![],
                client_ip: "127.0.0.1".parse().unwrap(),
                peer_loopback: true,
            },
            body: Ok(Default::default()),
            https: false,
        })
        .await
    });
    started_rx.recv_timeout(Duration::from_secs(60)).unwrap();
    task.abort();
    assert!(rt.block_on(task).unwrap_err().is_cancelled());
    release_tx.send(()).unwrap();
    wake_rx
        .recv_timeout(Duration::from_secs(60))
        .expect("iş bitince uyandırılmalı");
}

#[test]
fn ctl_paths_handle_nothing_else() {
    shared_home();
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    for p in [
        "/api/steward/note",
        "/api/steward/config",
        "/api/steward/ask",
    ] {
        let (r, calls) = rust_ctl(
            &e,
            Backend::Files,
            p,
            "",
            &Json::parse(r#"{"project": "a", "text": "x"}"#).unwrap(),
            &Json::parse("{}").unwrap(),
        );
        assert_eq!(r, None, "{p}");
        assert_eq!(calls, Json::Array(vec![]), "{p}");
    }
}
