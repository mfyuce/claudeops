//! W92 `POST /api/snapshot/save` paritesi: AYNI vektörde Python `web._snapshot_save` (tests/probe_save.py: gerçek
//! `_live_snapshot_entries`/`_live_mirror_entries`/`snapshot.save_snapshot`/`statedocs`/`claude_provider.last_assistant_*`;
//! yalnız süreç taramaları ve `time.time` yamalı) ile Rust `snapshot_save` (sahte tarama + gerçek `Live`/`RealProbe` transkript
//! okuyucusu, gerçek `snapshot_entries` yükleyici) yanıtı + `snapshots.json*` dosyaları (bayt bayt, `.corrupt-<sha8>` kopyaları
//! dahil) + DB `snapshots` belgesi eşit olmalı. Gerçek süreç/tmux/xwininfo/wmctrl/canlı dizin YOK (Python `HOME`/`CLAUDEOPS_DIR` geçici).
mod common;
use common::Env;
use cops_ep_session::{snapshot_save, transcript_model_effort, SaveEnv, Saved};
use cops_procscan::Session;
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::cost::CostRefusal;
use cops_providers::pyjson::Py;
use cops_providers::real::docs::DocStore;
use cops_providers::real::probe::{CostGate, HomeProjects, SearchUrl};
use cops_providers::real::{Env as PEnv, RealDeps, RealProbe};
use cops_providers::{Live, Paths, Settings};
use cops_state::{Backend, Json, StateDocs};
use std::sync::Arc;

const PROBE: &str = include_str!("probe_save.py");
const NOW: f64 = 1_765_700_000.123_456;

#[derive(Clone)]
struct S {
    name: &'static str,
    cwd: &'static str,
    model: Option<&'static str>,
    mode: Option<&'static str>,
    effort: Option<&'static str>,
    cli: &'static str,
    sid: Option<&'static str>,
}

fn s(name: &'static str, cli: &'static str) -> S {
    S {
        name,
        cwd: "/tmp/p",
        model: Some("argv-model"),
        mode: Some("auto"),
        effort: Some("medium"),
        cli,
        sid: None,
    }
}

fn sid(mut x: S, id: &'static str) -> S {
    x.sid = Some(id);
    x
}

struct V {
    tag: &'static str,
    backend: &'static str,
    /// `snapshots.json` metni.
    file: Option<String>,
    /// `last_snapshot.json` metni (legacy).
    legacy: Option<&'static str>,
    /// DB `snapshots` belgesi (JSON metni), Python ile tohumlanır.
    db_seed: Option<&'static str>,
    sessions: Vec<S>,
    mirrors: Vec<&'static str>,
    /// `(cwd, sid, dosya içeriği)`: `~/.claude/projects/<kodlanmış cwd>/<sid>.jsonl`.
    jsonl: Vec<(&'static str, &'static str, String)>,
    now: f64,
}

fn v(tag: &'static str) -> V {
    V {
        tag,
        backend: "files",
        file: None,
        legacy: None,
        db_seed: None,
        sessions: vec![],
        mirrors: vec![],
        jsonl: vec![],
        now: NOW,
    }
}

fn with(mut x: V, f: impl FnOnce(&mut V)) -> V {
    f(&mut x);
    x
}

fn row(model: &str, effort: Option<&str>, extra: &str) -> String {
    let eff = effort.map_or(String::new(), |e| format!(r#""effort":{e},"#));
    format!(
        r#"{{"type":"assistant",{eff}"timestamp":"2026-12-15T08:00:00Z",{extra}"message":{{"model":"{model}"}}}}"#
    )
}

fn lines(rows: &[String]) -> String {
    rows.iter().map(|r| format!("{r}\n")).collect()
}

/// `n` eski kayıtlı geçmiş (`saved_at` 1..=n, oturum sayısı i%3).
fn history(n: usize) -> String {
    let items: Vec<String> = (1..=n)
        .map(|i| {
            let sess: Vec<String> = (0..i % 3)
                .map(|k| format!(r#"{{"name":"e{i}x{k}","cwd":"/c","model":"m","permission_mode":"auto","effort":"low","cli":"claude"}}"#))
                .collect();
            format!(
                r#"{{"saved_at":{i}.5,"kind":"{}","sessions":[{}],"mirrors":[]}}"#,
                if i % 2 == 0 { "closing" } else { "manual" },
                sess.join(",")
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

const ONE: &str = r#"[{"saved_at":100,"kind":"manual","sessions":[{"name":"eski","cwd":"/c","model":"m","permission_mode":"auto","effort":"low","cli":"claude"}],"mirrors":[]}]"#;
const LEGACY: &str = r#"{"saved_at":55.25,"sessions":[{"name":"leg","cwd":"/l","model":"m","permission_mode":"auto","effort":"low","cli":"claude"}]}"#;

fn vectors() -> Vec<V> {
    let live = || {
        lines(&[
            row("claude-old", Some("\"low\""), ""),
            row("claude-live", Some("\"xhigh\""), ""),
        ])
    };
    vec![
        v("bos-filo-dosya-yok"),
        with(v("tek-claude-argv-sid-yok"), |x| {
            x.sessions = vec![s("a", "claude")]
        }),
        with(v("claude-canli-model-jsonl"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![("/tmp/p", "s1", live())];
        }),
        with(v("claude-sid-var-jsonl-yok-argv"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
        }),
        with(v("claude-jsonl-baska-sid-argv"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![("/tmp/p", "s2", live())];
        }),
        with(v("claude-model-var-effort-yok"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![("/tmp/p", "s1", lines(&[row("m-yalniz", None, "")]))];
        }),
        with(v("claude-effort-onceki-modelden-tasinmaz"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![(
                "/tmp/p",
                "s1",
                lines(&[
                    row("model-a", Some("\"low\""), ""),
                    row("model-b", None, ""),
                ]),
            )];
        }),
        with(v("claude-synthetic-ve-sidechain-atlanir"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![(
                "/tmp/p",
                "s1",
                lines(&[
                    row("gercek", Some("\"high\""), ""),
                    row("<synthetic>", Some("\"max\""), ""),
                    row("yan-ajan", Some("\"min\""), r#""isSidechain":true,"#),
                ]),
            )];
        }),
        with(v("claude-jsonl-bozuk-satirlar"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![(
                "/tmp/p",
                "s1",
                format!(
                    "{}\nbozuk {{\n[1,2]\n\"x\"\n\n{}\n{{\"type\":\"user\"}}\n",
                    row("onceki", Some("\"low\""), ""),
                    row("sonraki", Some("\"high\""), "")
                ),
            )];
        }),
        with(v("claude-jsonl-bos-dosya-argv"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![("/tmp/p", "s1", String::new())];
        }),
        with(v("claude-effort-sayisal-yok-sayilir"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "s1")];
            x.jsonl = vec![("/tmp/p", "s1", lines(&[row("m1", Some("3"), "")]))];
        }),
        with(v("claude-sid-bolu-argv"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "../x")];
            x.jsonl = vec![("/tmp/p", "x", live())];
        }),
        with(v("claude-sid-bos-metin"), |x| {
            x.sessions = vec![sid(s("a", "claude"), "")];
            x.jsonl = vec![("/tmp/p", "", live())];
        }),
        with(v("claude-model-yok-argv-none"), |x| {
            let mut a = sid(s("a", "claude"), "s1");
            a.model = None;
            a.mode = None;
            a.effort = None;
            x.sessions = vec![a];
        }),
        with(v("claude-jsonl-cwd-turkce-kodlama"), |x| {
            let mut a = sid(s("a", "claude"), "s9");
            a.cwd = "/tmp/veri_madenciliği.x";
            x.sessions = vec![a];
            x.jsonl = vec![("/tmp/veri_madenciliği.x", "s9", live())];
        }),
        with(v("diger-cli-jsonl-yok-sayilir"), |x| {
            x.sessions = vec![
                sid(s("u", "ucli"), "s1"),
                sid(s("g", "agy"), "s1"),
                sid(s("c", "copilot"), "s1"),
                sid(s("x", "codex"), "s1"),
            ];
            x.jsonl = vec![("/tmp/p", "s1", live())];
        }),
        with(v("cok-oturum-karisik-none-alanlar"), |x| {
            let mut n = s("n", "codex");
            n.model = None;
            n.mode = None;
            n.effort = None;
            x.sessions = vec![
                sid(s("a", "claude"), "s1"),
                n,
                s("a", "claude"),
                s("Üni-çöğ", "claude"),
            ];
            x.jsonl = vec![("/tmp/p", "s1", live())];
        }),
        with(v("mirror-uzak-yerel-siralama"), |x| {
            x.sessions = vec![s("a", "claude")];
            x.mirrors = vec!["zeta:b", "local:yerel", "alfa:z", "alfa:a", "acme:ad:ek"];
        }),
        with(v("mirror-yalniz-yerel"), |x| {
            x.mirrors = vec!["local:a", "local:b"];
        }),
        with(v("mirror-bozuk-spec"), |x| {
            x.mirrors = vec!["nocolon", ":bos-host", "bos-ad:", "h:ad"];
        }),
        with(v("tekrar-kayit-gecmise-eklenir"), |x| {
            x.file = Some(ONE.into());
            x.sessions = vec![s("a", "claude")];
        }),
        with(v("budama-49-50-olur"), |x| {
            x.file = Some(history(49));
        }),
        with(v("budama-50-en-eski-duser"), |x| {
            x.file = Some(history(50));
        }),
        with(v("budama-60-son-50"), |x| {
            x.file = Some(history(60));
            x.sessions = vec![s("a", "claude")];
        }),
        with(v("dict-olmayan-ogeler-duser"), |x| {
            x.file = Some(format!("[1,\"x\",null,{},[2]]", &ONE[1..ONE.len() - 1]));
        }),
        with(v("float-biçimleri-korunur"), |x| {
            x.file = Some(
                r#"[{"saved_at":1e16,"kind":"manual","sessions":[],"mirrors":[]},{"saved_at":2.0,"kind":"closing","sessions":[{"name":"a","cwd":"/c","model":null,"permission_mode":null,"effort":null,"cli":"x","ekstra":1.50}]},{"saved_at":12345678901234567890}]"#.into(),
            );
            x.now = 1_765_700_000.0;
        }),
        with(v("bozuk-json-kanit-kopyasi"), |x| {
            x.file = Some("{bozuk".into());
            x.sessions = vec![s("a", "claude")];
        }),
        with(v("liste-degil-json-kanit-kopyasi"), |x| {
            x.file = Some(r#"{"saved_at": 1}"#.into());
        }),
        with(v("bos-dosya-kopya-yok"), |x| {
            x.file = Some(String::new());
        }),
        with(v("bosluk-dosya-kopya-yok"), |x| {
            x.file = Some(" \n\t\u{b}\u{c}\r\n".into());
        }),
        with(v("legacy-goc-bir-kereligine"), |x| {
            x.legacy = Some(LEGACY);
            x.sessions = vec![s("a", "claude")];
        }),
        with(v("legacy-saved-at-yok-simdiki-zaman"), |x| {
            x.legacy = Some(r#"{"sessions":[]}"#);
        }),
        with(v("legacy-var-snapshots-var-dirilmez"), |x| {
            x.legacy = Some(LEGACY);
            x.file = Some(ONE.into());
        }),
        with(v("legacy-bozuk-yok-sayilir"), |x| {
            x.legacy = Some("{bozuk");
        }),
        with(v("legacy-var-snapshots-bozuk-dirilmez"), |x| {
            x.legacy = Some(LEGACY);
            x.file = Some("[bozuk".into());
        }),
        with(v("dual-dosya-yok"), |x| {
            x.backend = "dual";
            x.sessions = vec![s("a", "claude")];
        }),
        with(v("dual-dosya-var"), |x| {
            x.backend = "dual";
            x.file = Some(ONE.into());
            x.sessions = vec![s("a", "claude")];
        }),
        with(v("dual-db-farkli-dosya-dogruluk-kaynagi"), |x| {
            x.backend = "dual";
            x.file = Some(ONE.into());
            x.db_seed = Some(r#"[{"saved_at":7,"kind":"closing","sessions":[]}]"#);
        }),
        with(v("db-yok"), |x| {
            x.backend = "db";
            x.mirrors = vec!["h:a"];
        }),
        with(v("db-dosya-var-tembel-ice-aktarim"), |x| {
            x.backend = "db";
            x.file = Some(ONE.into());
            x.sessions = vec![s("a", "claude")];
        }),
        with(v("db-db-dosyadan-farkli-db-kazanir"), |x| {
            x.backend = "db";
            x.file = Some(ONE.into());
            x.db_seed = Some(r#"[{"saved_at":7,"kind":"closing","sessions":[]}]"#);
        }),
        with(v("db-bozuk-dosya-db-var-kopya-yazilir"), |x| {
            x.backend = "db";
            x.file = Some("{bozuk".into());
            x.db_seed = Some(r#"[{"saved_at":7,"kind":"closing","sessions":[]}]"#);
        }),
        with(v("db-bozuk-dosya-db-yok"), |x| {
            x.backend = "db";
            x.file = Some("{bozuk".into());
        }),
        with(v("db-budama-60"), |x| {
            x.backend = "db";
            x.file = Some(history(60));
        }),
    ]
}

// ---- Rust tarafı ----

struct NoDocs;
impl DocStore for NoDocs {
    fn read(&self, _: &str, _: &str) -> Option<Py> {
        None
    }
    fn write(&self, _: &str, _: &str, _: &Py) -> Result<(), String> {
        Ok(())
    }
}
struct NoCost;
impl CostGate for NoCost {
    fn check_and_reserve(&self, _: &str) -> Result<(), CostRefusal> {
        Ok(())
    }
    fn release(&self, _: &str) {}
}
struct NoSearch;
impl SearchUrl for NoSearch {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

struct FakeSave<'a> {
    docs: &'a StateDocs,
    now: f64,
    sessions: Vec<Session>,
    mirrors: Vec<String>,
    home: String,
    state: String,
}

impl SaveEnv for FakeSave<'_> {
    fn docs(&self) -> &StateDocs {
        self.docs
    }
    fn now(&self) -> f64 {
        self.now
    }
    fn scan(&self) -> Option<Vec<Session>> {
        Some(self.sessions.clone())
    }
    fn transcript_model_effort(&self, cwd: &str, sid: &str) -> (Option<String>, Option<String>) {
        let paths = Paths {
            claudeops_dir: self.state.clone(),
            home: self.home.clone(),
            repo_dir: "/r".into(),
        };
        let deps = RealDeps {
            docs: Arc::new(NoDocs),
            projects: Arc::new(HomeProjects::new(&self.home)),
            cost: Arc::new(NoCost),
            search: Arc::new(NoSearch),
            help: Arc::default(),
            panel_port: None,
        };
        let probe = RealProbe::new(paths.clone(), PEnv::fixed::<&str, &str>([]), deps);
        let settings = Settings::default();
        let live = Live {
            settings: &settings,
            paths: &paths,
            probe: &probe,
            clock: Clock {
                now: self.now,
                zone: Zone::Fixed(0),
            },
        };
        transcript_model_effort(&live, cwd, sid)
    }
    fn mirrors(&self) -> Vec<String> {
        self.mirrors.clone()
    }
    fn load_all(&self, now: f64) -> Option<Vec<Json>> {
        cops_ep_status::snapshot_entries(self.docs, now).ok()
    }
}

fn backend_of(s: &str) -> Backend {
    match s {
        "dual" => Backend::Dual,
        "db" => Backend::Db,
        _ => Backend::Files,
    }
}

fn session(r: &S) -> Session {
    Session {
        name: r.name.into(),
        cwd: r.cwd.into(),
        model: r.model.map(Into::into),
        permission_mode: r.mode.map(Into::into),
        effort: r.effort.map(Into::into),
        cli: r.cli.into(),
        sid: r.sid.map(Into::into),
        ..Default::default()
    }
}

fn setup(e: &Env, v: &V) {
    if let Some(f) = &v.file {
        e.write("snapshots.json", f);
    }
    if let Some(l) = v.legacy {
        e.write("last_snapshot.json", l);
    }
    for (cwd, sid, body) in &v.jsonl {
        let dir = format!(
            "home/.claude/projects/{}/{sid}.jsonl",
            cops_procscan::transcript::encode_cwd(cwd)
        );
        e.write(&dir, body);
    }
    // DB dosyası hep önceden var (canlıda böyle; Rust DB'yi YARATMAZ, db kipinde yoksa Python'a bırakır): `snapshots` belgesi
    // tohumlanır ya da ilgisiz bir belgeyle yalnız şema yaratılır.
    if v.backend != "files" {
        let (name, body) = v.db_seed.map_or(("zz_seed", "1"), |b| ("snapshots", b));
        e.py_in(
            "db",
            "from claudeops.store import default_store\nd = json.loads(sys.stdin.read())\ndefault_store().set_doc(d[0], d[1])",
            &format!("[\"{name}\", {body}]"),
        );
    }
}

fn state_files(e: &Env) -> Json {
    let mut names: Vec<String> = std::fs::read_dir(&e.state)
        .unwrap()
        .filter_map(|x| x.ok())
        .map(|x| x.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("snapshots.json") && !n.ends_with(".lock"))
        .collect();
    names.sort();
    let mut m = cops_state::Map::new();
    for n in names {
        m.insert(n.clone(), Json::from(e.read(&n)));
    }
    Json::Object(m)
}

fn rust_side(v: &V) -> Json {
    let e = Env::new();
    setup(&e, v);
    let docs = e.docs(backend_of(v.backend));
    let env = FakeSave {
        docs: &docs,
        now: v.now,
        sessions: v.sessions.iter().map(session).collect(),
        mirrors: v.mirrors.iter().map(|m| (*m).to_string()).collect(),
        home: e.root.join("home").to_string_lossy().to_string(),
        state: e.state.to_string_lossy().to_string(),
    };
    let reply = match snapshot_save(&env) {
        Saved::Reply(j) => j,
        Saved::Defer(why) => panic!("{}: beklenmedik Python'a bırakma: {why}", v.tag),
    };
    let db = if v.backend == "files" {
        Json::Null
    } else {
        docs.store()
            .unwrap()
            .get_doc("snapshots")
            .unwrap()
            .unwrap_or(Json::Null)
    };
    let mut m = cops_state::Map::new();
    m.insert("r".into(), reply);
    m.insert("files".into(), state_files(&e));
    m.insert("db".into(), db);
    Json::Object(m)
}

// ---- Python tarafı ----

fn oracle(v: &V) -> Json {
    let e = Env::new();
    setup(&e, v);
    let rows: Vec<serde_json::Value> = v
        .sessions
        .iter()
        .map(|r| {
            serde_json::json!({"name": r.name, "cwd": r.cwd, "model": r.model, "permission_mode": r.mode,
                "effort": r.effort, "cli": r.cli, "sid": r.sid})
        })
        .collect();
    let spec = serde_json::json!({"lang": "tr", "backend": v.backend, "now": v.now, "sessions": rows, "mirrors": v.mirrors});
    Json::parse(e.py_in(v.backend, PROBE, &spec.to_string()).trim_end()).unwrap()
}

#[test]
fn snapshot_save_matches_python() {
    let all = vectors();
    assert!(all.len() >= 25, "en az 25 vektör");
    let mut bad = Vec::new();
    for v in all {
        let want = oracle(&v);
        let got = rust_side(&v);
        if got.to_compact() != want.to_compact() {
            bad.push(format!(
                "{}:\n  rust   {}\n  python {}",
                v.tag,
                got.to_compact(),
                want.to_compact()
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// Yan etkisiz Python'a bırakma: tarama düştü ya da agy öğrenmesi (`scan` = `None`) hiçbir dosya yazmaz.
#[test]
fn scan_failure_defers_without_side_effects() {
    struct Down<'a>(&'a StateDocs);
    impl SaveEnv for Down<'_> {
        fn docs(&self) -> &StateDocs {
            self.0
        }
        fn now(&self) -> f64 {
            panic!("tarama düşünce zaman bile okunmaz")
        }
        fn scan(&self) -> Option<Vec<Session>> {
            None
        }
        fn transcript_model_effort(&self, _: &str, _: &str) -> (Option<String>, Option<String>) {
            panic!()
        }
        fn mirrors(&self) -> Vec<String> {
            vec![]
        }
        fn load_all(&self, _: f64) -> Option<Vec<Json>> {
            panic!()
        }
    }
    let e = Env::new();
    e.write("snapshots.json", "{bozuk");
    let docs = e.docs(Backend::Files);
    assert_eq!(snapshot_save(&Down(&docs)), Saved::Defer("scan"));
    assert_eq!(e.read("snapshots.json"), "{bozuk");
    assert_eq!(
        state_files(&e).to_compact(),
        r#"{"snapshots.json": "{bozuk"}"#
    );
}

/// Okunamayan geçmiş (`load_all` = `None`) ve kalıcı DB yazma hatası: Python'a bırak, `snapshots.json` ezilmez.
#[test]
fn load_and_write_failures_defer_and_keep_file() {
    let e = Env::new();
    e.write("snapshots.json", ONE);
    let docs = e.docs(Backend::Files);
    struct NoLoad<'a>(&'a StateDocs);
    impl SaveEnv for NoLoad<'_> {
        fn docs(&self) -> &StateDocs {
            self.0
        }
        fn now(&self) -> f64 {
            NOW
        }
        fn scan(&self) -> Option<Vec<Session>> {
            Some(vec![])
        }
        fn transcript_model_effort(&self, _: &str, _: &str) -> (Option<String>, Option<String>) {
            (None, None)
        }
        fn mirrors(&self) -> Vec<String> {
            vec![]
        }
        fn load_all(&self, _: f64) -> Option<Vec<Json>> {
            None
        }
    }
    assert_eq!(snapshot_save(&NoLoad(&docs)), Saved::Defer("load"));
    assert_eq!(e.read("snapshots.json"), ONE);

    // db kipi, DB dosyası YOK (Rust DB yaratmaz): kalıcı hata -> Python'a bırak (Python DB'yi yaratıp yazar), dosya ezilmez
    let e = Env::new();
    e.write("snapshots.json", ONE);
    let docs = e.docs(Backend::Db);
    let env = FakeSave {
        docs: &docs,
        now: NOW,
        sessions: vec![],
        mirrors: vec![],
        home: e.root.join("home").to_string_lossy().to_string(),
        state: e.state.to_string_lossy().to_string(),
    };
    assert_eq!(snapshot_save(&env), Saved::Defer("write"));
    assert_eq!(e.read("snapshots.json"), ONE);
    assert!(
        !e.state.join("claudeops.db").exists(),
        "Rust DB yaratmamalı"
    );
}
