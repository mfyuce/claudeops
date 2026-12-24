//! Dilim 75 (R1-04): `cops-stewardd` POST yüzü ([`handle_engine`]) ile ön kapı işleyicilerinin K1 ayrımı, Python'a bırakılanların HİÇBİR
//! ŞEY yazmadığı ve yazdıktan sonra vazgeçmenin `Partial` olduğu. Davranış eşliği (Python kehanetli) `post_d`/`setting_post`/`ctl_post`te.
use cops_ep_steward::ctlports::UpPorts;
use cops_ep_steward::post::{
    engine_serves, engine_sid, handle, handle_ctl, handle_engine, handle_plus, handle_set, Clock,
    EngineOut, EnginePorts, CTL_PATHS, D_PATHS, D_PLUS_PATHS, SET_PATHS,
};
use cops_ep_steward::setports::NoSetPorts;
use cops_state::{Backend, Json, StateDir, StateDocs};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SETTINGS: &str = r#"{"steward": {"enabled": "off", "engine": "rust"}, "stewards": {"iso": {"enabled": "off"}, "rst": {"engine": "rust"}}}"#;

struct W {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    docs: Arc<StateDocs>,
}

fn world() -> W {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("state");
    std::fs::create_dir_all(dir.join("steward/stewards/iso")).unwrap();
    std::fs::write(dir.join("settings.json"), SETTINGS).unwrap();
    for root in ["steward", "steward/stewards/iso"] {
        let name = if root == "steward" { "p1" } else { "p2" };
        std::fs::write(
            dir.join(root).join("projects.json"),
            format!(r#"{{"{name}": {{"phase": "planned", "priority": 1}}}}"#),
        )
        .unwrap();
    }
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(&dir),
        Some(Backend::Files),
        "",
    ));
    W {
        _tmp: tmp,
        dir,
        docs,
    }
}

fn clock() -> Clock {
    Clock {
        now: 1_800_000_000.0,
        stamp: "2027-01-15T08:00:00".into(),
        id_suffix: "20270115_080000_abcd".into(),
    }
}

fn j(t: &str) -> Json {
    Json::parse(t).unwrap()
}

/// Durum dizinindeki dosyalar (kilit dosyaları hariç).
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if !p.to_string_lossy().ends_with("lock") {
                let body = std::fs::read(&p).unwrap();
                out.insert(p, body);
            }
        }
    }
    out
}

/// `UpPorts`: beyin kapısı hep `None` ("bağlı ama cevap vermedi").
fn engine(w: &W, path: &str, body: &str, brain: bool) -> EngineOut {
    engine_with(w, path, body, brain, false)
}

fn engine_with(w: &W, path: &str, body: &str, brain: bool, shutdown: bool) -> EngineOut {
    let ctl = UpPorts {
        docs: w.docs.clone(),
    };
    let resolve = |_: &str, n: &str| Some(n.to_string());
    handle_engine(
        &w.docs,
        path,
        "",
        &j(body),
        &clock(),
        &EnginePorts {
            resolve: &resolve,
            scan: None,
            set: &NoSetPorts,
            ctl: &ctl,
            brain,
            shutdown,
            owns: &|s| s == "bizde",
        },
    )
}

fn ok(out: &EngineOut) -> bool {
    matches!(out, EngineOut::Reply(v) if v.get("ok") == Some(&Json::Bool(true)))
}

#[test]
fn each_identity_is_written_by_exactly_one_side() {
    let w = world();
    let resolve = |_: &str, n: &str| Some(n.to_string());
    let front = |path: &str, body: &str| {
        let (b, c) = (j(body), clock());
        let ctl = UpPorts {
            docs: w.docs.clone(),
        };
        handle(&w.docs, path, "", &b, &c)
            .or_else(|| handle_plus(&w.docs, path, "", &b, &c, &resolve))
            .or_else(|| handle_set(&w.docs, path, "", &b, &c, &NoSetPorts))
            .or_else(|| handle_ctl(&w.docs, path, "", &b, &c, &ctl))
    };
    // (yol, Rust kimliği `default`, Python kimliği `iso`)
    for (path, rust, python) in [
        (
            "/api/steward/idea",
            r#"{"text": "a"}"#,
            r#"{"steward": "iso", "text": "a"}"#,
        ),
        (
            "/api/steward/note",
            r#"{"name": "p1", "text": "n"}"#,
            r#"{"steward": "iso", "name": "p2", "text": "n"}"#,
        ),
        (
            "/api/steward/skip",
            r#"{"name": "p1"}"#,
            r#"{"steward": "iso", "name": "p2"}"#,
        ),
        (
            "/api/steward/config",
            // makine geneli anahtar (`MACHINE_KEYS`) Python kimliğinde reddedilir: kimliğe özel olanı kullan
            r#"{"key": "mode", "value": "observe"}"#,
            r#"{"steward": "iso", "key": "mode", "value": "observe"}"#,
        ),
        (
            "/api/steward/up",
            r#"{"no_brain": true}"#,
            r#"{"steward": "iso", "no_brain": true}"#,
        ),
    ] {
        let before = files(&w.dir);
        assert_eq!(front(path, rust), None, "{path}");
        assert_eq!(engine(&w, path, python, true), EngineOut::Pass, "{path}");
        assert_eq!(files(&w.dir), before, "{path}: ret yazmaz");
        assert!(ok(&engine(&w, path, rust, true)), "{path}");
        assert_eq!(
            front(path, python).and_then(|v| v.get("ok").cloned()),
            Some(Json::Bool(true)),
            "{path}"
        );
    }
    // ACİL DURDURMA K1'den bağımsız ve hep ön kapıda/Python'da
    assert!(front("/api/steward/panic", r#"{"on": true}"#).is_some());
    assert!(w.dir.join("steward/PANIC").exists());
    let sid = |b: &str| engine_sid(&w.docs, "", &j(b));
    assert_eq!(sid("{}").as_deref(), Some("default"));
    assert_eq!(sid(r#"{"steward": "rst"}"#).as_deref(), Some("rst"));
    assert_eq!(sid(r#"{"steward": "iso"}"#), None);
    assert_eq!(sid(r#"{"steward": "yok"}"#), None);
}

#[test]
fn unported_requests_pass_without_writing() {
    let w = world();
    let before = files(&w.dir);
    for (path, body) in [
        ("/api/steward/tick", "{}"),
        ("/api/steward/tour", "{}"),
        ("/api/steward/panic", r#"{"on": true}"#),
        ("/api/steward/answer", r#"{"id": "q1", "answer": "x"}"#),
        ("/api/steward/review/lesson", "{}"),
        // kapatmayı ilerletecek adım bağlı değil (`EnginePorts::shutdown`)
        ("/api/steward/shutdown", "{}"),
        ("/api/steward/shutdown", r#"{"only": ["p1"]}"#),
        // hedefin kilidi bu süreçte değil (`EnginePorts::owns`)
        ("/api/steward/identity/remove", r#"{"target": "rst"}"#),
        ("/api/steward/brain", r#"{"action": "start"}"#),
        ("/api/steward/up", "{}"),
        // `NoSetPorts`: roster'ı bilmeyen kapı yan etkiden önce sorulur
        (
            "/api/steward/register",
            r#"{"name": "yeni", "cwd": "/nonexistent-cops-test/x"}"#,
        ),
    ] {
        assert_eq!(
            engine(&w, path, body, false),
            EngineOut::Pass,
            "{path} {body}"
        );
    }
    assert_eq!(files(&w.dir), before);
    assert!(ok(&engine(
        &w,
        "/api/steward/shutdown",
        r#"{"status": true}"#,
        false
    )));
    for gate in ["shadow", "on", "off"] {
        let body = format!(r#"{{"key": "ask_gate", "value": "{gate}"}}"#);
        let r = engine(&w, "/api/steward/config", &body, false);
        assert!(ok(&r), "{gate}: {r:?}");
        let s = std::fs::read_to_string(w.dir.join("settings.json")).unwrap();
        assert!(s.contains(&format!(r#""ask_gate": "{gate}""#)), "{s}");
    }
    // beynin yasak isteği yazmadan reddedilir (Python'a bırakılmaz)
    for path in ["/api/steward/shutdown", "/api/steward/up"] {
        let r = engine(&w, path, r#"{"actor": "brain"}"#, false);
        assert!(matches!(&r, EngineOut::Reply(v) if v.get("ok") == Some(&Json::Bool(false))));
    }
}

/// `up` ayarı yazdıktan sonra beyin kapısı cevap vermezse istek Python'a yinelenmez.
#[test]
fn giving_up_after_a_write_is_partial() {
    let w = world();
    assert_eq!(
        engine(&w, "/api/steward/up", "{}", true),
        EngineOut::Partial
    );
    let s = std::fs::read_to_string(w.dir.join("settings.json")).unwrap();
    let on = j(&s);
    assert_eq!(
        on.get("steward")
            .and_then(|b| b.get("enabled"))
            .and_then(Json::as_str),
        Some("on")
    );
    // işaret istekler arasında taşınmaz
    assert_eq!(engine(&w, "/api/steward/tick", "{}", true), EngineOut::Pass);
    assert_eq!(
        engine(&w, "/api/steward/note", r#"{"steward": "iso"}"#, true),
        EngineOut::Pass
    );
}

/// Kapatma yalnız ilerletecek adım bağlıyken ve kapsamda uzak proje yokken başlatılır (davranış eşliği `ctl_post`te).
#[test]
fn shutdown_starts_only_when_the_engine_can_finish_it() {
    let w = world();
    std::fs::write(
        w.dir.join("steward/projects.json"),
        r#"{"p1": {"phase": "planned", "host": "local"}, "uzak": {"phase": "planned", "host": "node_b"}}"#,
    )
    .unwrap();
    let state = || {
        let t = std::fs::read_to_string(w.dir.join("steward/state.json")).unwrap_or("{}".into());
        j(&t)
    };
    let before = files(&w.dir);
    let path = "/api/steward/shutdown";
    for body in ["{}", r#"{"only": ["uzak"]}"#, r#"{"only": ["p1", "uzak"]}"#] {
        let out = engine_with(&w, path, body, true, true);
        assert_eq!(out, EngineOut::Pass, "{body}");
    }
    assert_eq!(
        engine_with(&w, path, r#"{"only": ["p1"]}"#, true, false),
        EngineOut::Pass
    );
    assert_eq!(files(&w.dir), before);
    // yalnız yerel proje: kısmi kapatma başlar, proje `paused`
    assert!(ok(&engine_with(
        &w,
        path,
        r#"{"only": ["p1"]}"#,
        true,
        true
    )));
    let sd = state().get("shutdown").cloned().unwrap();
    assert!(sd.to_compact().contains(r#""only": ["p1"]"#), "{sd:?}");
    let projects = std::fs::read_to_string(w.dir.join("steward/projects.json")).unwrap();
    assert!(projects.contains("paused"), "{projects}");

    let w = world();
    assert!(ok(&engine_with(&w, path, "{}", true, true)));
    let s = std::fs::read_to_string(w.dir.join("settings.json")).unwrap();
    let off = j(&s);
    let enabled = off.get("steward").and_then(|b| b.get("enabled"));
    assert_eq!(enabled.and_then(Json::as_str), Some("off"));
    let t = std::fs::read_to_string(w.dir.join("steward/state.json")).unwrap();
    assert!(
        t.contains("\"shutdown\"") && t.contains("\"human_off\""),
        "{t}"
    );
}

#[test]
fn served_paths() {
    let all = D_PATHS
        .iter()
        .chain(&D_PLUS_PATHS)
        .chain(&SET_PATHS)
        .chain(&CTL_PATHS);
    let mut served: Vec<&str> = all.copied().filter(|p| engine_serves(p)).collect();
    served.sort_unstable();
    let short: Vec<&str> = served
        .iter()
        .map(|p| p.trim_start_matches("/api/steward/"))
        .collect();
    assert_eq!(
        short,
        [
            "brain",
            "config",
            "enable",
            "idea",
            "identity/create",
            "identity/remove",
            "identity/transfer",
            "job/ack",
            "job/submit",
            "loop-reset",
            "note",
            "project",
            "project/remove",
            "quota",
            "register",
            "service/add",
            "service/rm",
            "shutdown",
            "skip",
            "up",
        ]
    );
}
