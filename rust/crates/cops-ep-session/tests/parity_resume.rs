//! W99 `POST /api/snapshot/resume` paritesi: AYNI vektörde Python `web._snapshot_resume` (tests/probe_resume.py: gerçek
//! `_snapshot_resume`/`_start`/`_register_project`/`record_instance`, yan etkili her şey yamalı, çağrı günlüğü) ile Rust
//! `snapshot_resume` (+ `plan_start`/`apply_start`, sahte `Host`) yanıtı + YAN ETKİ GÜNLÜĞÜ + roster/models/instances dosyaları
//! bayt bayt eşit olmalı. Gerçek süreç/tmux/ağ/canlı dizin YOK (Python `HOME`/`CLAUDEOPS_DIR` geçici).
//! Günlük biçimi `parity_exec.rs` ile aynı (çeviri tablosu orada). Spawn edilen oturum her iki tarafta taramaya EKLENİR
//! (sonraki `_start`/`_register_project` taze taramada görür); ilk canlı tarama (`live_names`) döngüden önce alınır, bayat kalır.
mod common;
use common::Env;
use cops_ep_session::{
    parse_saved_at, snapshot_resume, Call, Ctx, Host, KillResult, Opened, Proc, ResumeEnv, Resumed,
    SavedAt, SpawnErr,
};
use cops_state::instances::Instances;
use cops_state::{Backend, Json, StateDocs};
use std::cell::{Cell, RefCell};

const PROBE: &str = include_str!("probe_resume.py");
const R: &str = "name\tcwd\tmodel\tcli\nacik\t/tmp\tm1\tclaude\nkapali\t/tmp\tm2\tcodex\n#emekli\t/tmp\tm3\tclaude\n";
const M: &str = "name\tmodel\nacik\tm1\n#kapali\tm2\n#emekli\tm3\n";
const INST: &str = "acik20261206";

type P = (&'static str, &'static str, u32, &'static str, &'static str);
const A: P = ("acik", "acik", 100, "/tmp", "claude");
const A7: P = ("acik20261207", "acik", 101, "/tmp", "claude");
const A7V: P = ("acik20261207", "acik", 101, "/var", "claude");

#[derive(Clone, Copy)]
struct K {
    lock_err: bool,
    spawn_err: &'static [&'static str],
    nowait: &'static [&'static str],
    died: &'static [&'static str],
    trust: &'static [(&'static str, &'static str)],
}

const OK: K = K {
    lock_err: false,
    spawn_err: &[],
    nowait: &[],
    died: &[],
    trust: &[],
};

struct V {
    tag: &'static str,
    /// `snapshots.json` metni (boş = dosya yok).
    snaps: String,
    body: &'static str,
    running: &'static [P],
    seed_instance: bool,
    lang: &'static str,
    k: K,
}

fn v(tag: &'static str, snaps: impl Into<String>, body: &'static str) -> V {
    V {
        tag,
        snaps: snaps.into(),
        body,
        running: &[],
        seed_instance: false,
        lang: "tr",
        k: OK,
    }
}

const ACIK: &str = r#"{"name":"acik","cwd":"/tmp","model":"m1","permission_mode":"auto","effort":"high","cli":"claude"}"#;

/// Tek kayıtlı `snapshots.json` (saved_at 100, boş mirrors).
fn snap(entries: &str) -> String {
    format!(r#"[{{"saved_at":100,"kind":"manual","sessions":[{entries}],"mirrors":[]}}]"#)
}

fn vectors() -> Vec<V> {
    vec![
        v("dosya-yok-no-snapshot", "", "{}"),
        v("saved-at-var-dosya-yok", "", r#"{"saved_at":5}"#),
        v(
            "saved-at-eslesmiyor",
            snap(r#"{"name":"acik","cwd":"/tmp"}"#),
            r#"{"saved_at":99}"#,
        ),
        v(
            "son-kayit-bos-oturum",
            r#"[{"saved_at":1,"kind":"manual","sessions":[]}]"#,
            "{}",
        ),
        v(
            "iki-kayit-sonuncu-secilir",
            r#"[{"saved_at":1.5,"kind":"manual","sessions":[{"name":"acik","cwd":"/tmp","model":"ilk"}]},{"saved_at":2.5,"kind":"closing","sessions":[{"name":"acik","cwd":"/tmp","model":"son"}]}]"#,
            "{}",
        ),
        v(
            "saved-at-metin-ve-eski-kayit",
            r#"[{"saved_at":100,"kind":"manual","sessions":[{"name":"acik","cwd":"/tmp","model":"eski"}]},{"saved_at":200,"kind":"closing","sessions":[]}]"#,
            r#"{"saved_at":"100"}"#,
        ),
        v(
            "saved-at-float-esit",
            r#"[{"saved_at":1.5,"kind":"manual","sessions":[{"name":"acik","cwd":"/tmp","model":"x"}]},{"saved_at":9,"sessions":[]}]"#,
            r#"{"saved_at":1.5}"#,
        ),
        v(
            "saved-at-gecersiz-metin",
            snap(ACIK),
            r#"{"saved_at":"abc"}"#,
        ),
        v("saved-at-dizi", snap(ACIK), r#"{"saved_at":[1]}"#),
        v(
            "saved-at-true-bir-e-esit",
            r#"[{"saved_at":1,"kind":"manual","sessions":[{"name":"acik","cwd":"/tmp","model":"b"}]}]"#,
            r#"{"saved_at":true}"#,
        ),
        v("saved-at-nan", snap(ACIK), r#"{"saved_at":"nan"}"#),
        V {
            running: &[A],
            ..v("zaten-calisiyor", snap(ACIK), "{}")
        },
        V {
            running: &[A7],
            ..v(
                "superseded-ayni-taban-ayni-cwd",
                snap(r#"{"name":"acik20261206","cwd":"/tmp","model":"m1","cli":"claude"}"#),
                "{}",
            )
        },
        V {
            running: &[A7V],
            ..v(
                "superseded-degil-cwd-farkli-instance-kaydi",
                snap(
                    r#"{"name":"acik20261206","cwd":"/tmp","model":"m1","permission_mode":"plan","effort":"low","cli":"claude"}"#,
                ),
                "{}",
            )
        },
        v(
            "turev-ad-instance-blueprint-cikarimi",
            snap(
                r#"{"name":"acik20261206","cwd":"/tmp","model":"m1","permission_mode":"auto","effort":"high","cli":"claude"}"#,
            ),
            "{}",
        ),
        v(
            "turev-diag-oneki-blueprint-yok",
            snap(r#"{"name":"diag20261206","cwd":"/tmp","model":"m1","cli":"claude"}"#),
            "{}",
        ),
        v(
            "turev-ad-bilinmeyen-cli-claude-olur",
            snap(r#"{"name":"yeni20261206","cwd":"/tmp","model":"m9","cli":"bogus"}"#),
            "{}",
        ),
        v(
            "blueprint-kaydi-yeni",
            snap(
                r#"{"name":"yeniproj","cwd":"/tmp","model":"mx","permission_mode":"auto","effort":"low","cli":"codex"}"#,
            ),
            "{}",
        ),
        v(
            "blueprint-kaydi-gecersiz-ad",
            snap(r#"{"name":"Bad-Name","cwd":"/tmp","model":"mx","cli":"claude"}"#),
            "{}",
        ),
        v(
            "blueprint-kaydi-klasor-yok",
            snap(
                r#"{"name":"yeniproj","cwd":"/nonexistent-cops-w99","model":"mx","cli":"claude"}"#,
            ),
            "{}",
        ),
        v(
            "blueprint-kaydi-bos-cwd",
            snap(r#"{"name":"yeniproj","model":"mx","cli":"claude"}"#),
            "{}",
        ),
        v(
            "blueprint-kaydi-model-kotu-karakter",
            snap(r#"{"name":"yeniproj","cwd":"/tmp","model":"a\tb","cli":"claude"}"#),
            "{}",
        ),
        v(
            "kapali-blueprint-aktive-edilir",
            snap(
                r#"{"name":"kapali","cwd":"/tmp","model":"m2","permission_mode":"auto","effort":"medium","cli":"codex"}"#,
            ),
            "{}",
        ),
        v(
            "emekli-blueprint-aktive-edilir",
            snap(r#"{"name":"emekli","cwd":"/tmp","model":"m3","cli":"claude"}"#),
            "{}",
        ),
        v("aktif-blueprint-snapshot-alanlariyla", snap(ACIK), "{}"),
        V {
            seed_instance: true,
            ..v(
                "var-olan-instance-mark-started",
                snap(
                    r#"{"name":"acik20261206","cwd":"/tmp","model":"mi","permission_mode":"plan","effort":"low","cli":"claude"}"#,
                ),
                "{}",
            )
        },
        V {
            k: K {
                nowait: &["acik"],
                ..OK
            },
            ..v("start-no-proc", snap(ACIK), "{}")
        },
        V {
            k: K {
                died: &["acik"],
                ..OK
            },
            ..v("start-erken-olum", snap(ACIK), "{}")
        },
        V {
            k: K {
                spawn_err: &["acik"],
                ..OK
            },
            ..v("start-spawn-reddi", snap(ACIK), "{}")
        },
        V {
            k: K {
                trust: &[("acik", "unregistered")],
                ..OK
            },
            ..v("start-guven-kayitsiz", snap(ACIK), "{}")
        },
        V {
            k: K {
                lock_err: true,
                ..OK
            },
            ..v("start-kilit-zaman-asimi", snap(ACIK), "{}")
        },
        V {
            running: &[A],
            ..v(
                "karisik-liste-sayaclar",
                snap(
                    r#"{"name":"","cwd":"/tmp"},{"name":"acik","cwd":"/tmp"},{"name":"yeniproj","cwd":"/tmp","model":"mx","cli":"claude"},{"name":"kapali","cwd":"/tmp","model":"m2","cli":"codex"},{"name":"Bad","cwd":"/tmp"},{"name":"yeniproj","cwd":"/tmp","model":"mx","cli":"claude"},{"name":"  ","cwd":"/tmp"}"#,
                ),
                "{}",
            )
        },
        v(
            "ayni-ad-iki-kez-bayat-fleet",
            snap(
                r#"{"name":"acik","cwd":"/tmp","model":"m1","cli":"claude"},{"name":"acik","cwd":"/tmp","model":"m1","cli":"claude"}"#,
            ),
            "{}",
        ),
        v("hidden-true", snap(ACIK), r#"{"hidden":true}"#),
        v(
            "dizge-olmayan-alanlar",
            snap(
                r#"{"name":5,"cwd":null,"model":7,"cli":false},{"name":"acik","cwd":0,"model":{},"permission_mode":[],"effort":3}"#,
            ),
            "{}",
        ),
        V {
            lang: "en",
            ..v(
                "ingilizce-hata-metinleri",
                snap(
                    r#"{"name":"Bad-Name","cwd":"/tmp"},{"name":"yeniproj","cwd":"/nonexistent-cops-w99"}"#,
                ),
                "{}",
            )
        },
        V {
            lang: "en",
            ..v("ingilizce-no-snapshot", "", "{}")
        },
        v(
            "bozuk-snapshots-dosyasi-liste-degil",
            r#"{"saved_at":1}"#,
            "{}",
        ),
        v(
            "sozluk-olmayan-kayit-dusurulur",
            r#"[3,{"saved_at":100,"sessions":[{"name":"acik","cwd":"/tmp","model":"m1"}]},"x"]"#,
            "{}",
        ),
    ]
}

// ---- Rust tarafı ----

fn procs(rows: &[P]) -> Vec<Proc> {
    rows.iter()
        .map(|(n, b, pid, cwd, cli)| Proc {
            name: n.to_string(),
            base: b.to_string(),
            pid: *pid,
            cwd: cwd.to_string(),
            cli: cli.to_string(),
            sid: String::new(),
            model: "m".into(),
        })
        .collect()
}

struct FakeEnv<'a> {
    docs: &'a StateDocs,
    lang: &'a str,
    live: RefCell<Vec<Proc>>,
    log: RefCell<Vec<String>>,
    k: K,
    pid: Cell<u32>,
}

struct FakeHost<'a, 'b>(&'b FakeEnv<'a>);

impl FakeEnv<'_> {
    fn l(&self, s: impl Into<String>) {
        self.log.borrow_mut().push(s.into());
    }
}

fn refusal() -> SpawnErr {
    SpawnErr::Refused(Json::parse(r#"{"ok":false,"error":"kota yok"}"#).unwrap())
}

fn fmt_call(c: &Call) -> String {
    let Call::Spawn(kv) = c else {
        panic!("yalnız spawn")
    };
    let mut kv = kv.clone();
    kv.sort();
    format!(
        "spawn|{}",
        kv.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("|")
    )
}

impl Host for FakeHost<'_, '_> {
    fn lock(&self, t: f64) -> Result<(), String> {
        if self.0.k.lock_err {
            return Err("guard lock timeout".into());
        }
        self.0.l(format!("lock|{t}"));
        Ok(())
    }
    fn unlock(&self) {
        self.0.l("unlock");
    }
    fn scan(&self) -> Vec<Proc> {
        self.0.live.borrow().clone()
    }
    fn spawn(&self, a: &[(String, String)]) -> Result<String, SpawnErr> {
        self.0.l(fmt_call(&Call::Spawn(a.to_vec())));
        let get = |k: &str| {
            a.iter()
                .find(|(x, _)| x == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let name = get("name");
        if self.0.k.spawn_err.contains(&name.as_str()) {
            return Err(refusal());
        }
        self.0.pid.set(self.0.pid.get() + 1);
        self.0.live.borrow_mut().push(Proc {
            base: name.clone(),
            name,
            pid: self.0.pid.get(),
            cwd: get("cwd"),
            cli: get("cli"),
            sid: String::new(),
            model: "m".into(),
        });
        Ok("new".into())
    }
    fn trust(&self, n: &str, reg: bool) -> String {
        self.0
            .l(format!("trust|{n}|{}", if reg { "True" } else { "False" }));
        self.0
            .k
            .trust
            .iter()
            .find(|(x, _)| *x == n)
            .map_or("none", |(_, r)| r)
            .to_string()
    }
    fn wait_open(&self, n: &str) -> Opened {
        self.0.l(format!("wait_stable|{n}"));
        if self.0.k.nowait.contains(&n) {
            return Opened::NoProc;
        }
        self.0.l(format!("died_within|{n}"));
        if self.0.k.died.contains(&n) {
            Opened::DiedEarly
        } else {
            Opened::Yes
        }
    }
    fn kill(&self, _pid: u32, _n: &str) -> KillResult {
        panic!("resume öldürmez")
    }
    fn parent_closed(&self, _n: &str) {
        panic!("resume parent_closed çağırmaz")
    }
    fn send_keys(&self, _n: &str, _t: &str) {
        panic!("resume tuş göndermez")
    }
    fn release_quota(&self, n: &str) {
        self.0.l(format!("release|{n}"));
    }
    fn mark_started(&self, n: &str, cli: &str, m: &str, mode: &str, e: &str) {
        self.0.l(format!("mark_started|{n}|{cli}|{m}|{mode}|{e}"));
    }
    fn forget_instance(&self, _n: &str) {
        panic!("resume forget_instance çağırmaz")
    }
    fn commit_record(&self, _n: &str) {}
    fn log(&self, e: &str) {
        self.0.l(format!("diag|{e}"));
    }
    fn forget_roster_rows(&self, _n: &str) {}
    fn sleep(&self, _s: f64) {}
    fn registered(&self, n: &str) -> bool {
        !matches!(Instances::new(self.0.docs).get(n), None | Some(Json::Null))
    }
}

impl ResumeEnv for FakeEnv<'_> {
    fn docs(&self) -> &StateDocs {
        self.docs
    }
    fn lang(&self) -> &str {
        self.lang
    }
    fn scan(&self) -> Vec<Proc> {
        self.live.borrow().clone()
    }
    fn default_model(&self, _cli: &str) -> String {
        "dm".into()
    }
    fn with_start(&self, f: &mut dyn FnMut(&Ctx, &dyn Host)) {
        let running = self.live.borrow().clone();
        let (dm, de) = (|_: &str| "dm".to_string(), |_: &str| "medium".to_string());
        let ctx = Ctx {
            docs: self.docs,
            lang: self.lang,
            running: &running,
            display: ":0",
            default_model: &dm,
            default_effort: &de,
            resolved_model: &|_, stored| stored.to_string(),
            today: "20261206",
            host_session: &|_, _| None,
            tmux_backed: &|_| true,
            has_conversation: &|_| true,
            open_dialog: &|_| String::new(),
            compact_command: &|_| None,
            has_jsonl: &|_, _| true,
            first_permission_mode: &|_| "auto".to_string(),
            prepare_input: &|_, t| t.to_string(),
            handover_message: &|_| String::new(),
        };
        f(&ctx, &FakeHost(self));
    }
}

fn seed_instance(e: &Env) {
    let code = format!(
        "from claudeops import instances as i\n\
         i.record_instance('{INST}', blueprint='acik', cwd='/tmp', cli='claude', model='m1', permission_mode='auto', effort='medium', origin='new_chat')"
    );
    e.py("files", &code);
}

fn setup(e: &Env, v: &V) {
    e.write("roster.tsv", R);
    e.write("models.tsv", M);
    if !v.snaps.is_empty() {
        e.write("snapshots.json", &v.snaps);
    }
    if v.seed_instance {
        seed_instance(e);
    }
}

fn snapshot(e: &Env, reply: &Json, calls: Vec<String>) -> Json {
    let rd = |n: &str| match std::fs::read_to_string(e.state.join(n)) {
        Ok(s) => Json::from(s),
        Err(_) => Json::Null,
    };
    let mut m = cops_state::Map::new();
    m.insert("r".into(), reply.clone());
    m.insert(
        "calls".into(),
        Json::Array(calls.into_iter().map(Json::from).collect()),
    );
    m.insert("roster".into(), rd("roster.tsv"));
    m.insert("models".into(), rd("models.tsv"));
    m.insert(
        "instances".into(),
        match std::fs::read_to_string(e.state.join("instances.json")) {
            Ok(t) => {
                let mut d = Json::parse(&t).unwrap();
                if let Json::Object(top) = &mut d {
                    if let Some(Json::Object(items)) = top.get_mut("instances") {
                        for v in items.values_mut() {
                            if let Json::Object(o) = v {
                                o.insert("created_at".into(), Json::Int(0));
                            }
                        }
                    }
                }
                d
            }
            Err(_) => Json::Null,
        },
    );
    Json::Object(m)
}

/// `snapshot._load_all` (dosya biçimi: liste değilse boş; dict olmayan öğeler düşer).
fn load_all(text: &str) -> Vec<Json> {
    match Json::parse(text) {
        Ok(Json::Array(a)) => a.into_iter().filter(|s| s.as_object().is_some()).collect(),
        _ => vec![],
    }
}

fn rust_side(v: &V) -> Json {
    let e = Env::new();
    setup(&e, v);
    let docs = e.docs(Backend::Files);
    let body = Json::parse(v.body).unwrap();
    let env = FakeEnv {
        docs: &docs,
        lang: v.lang,
        live: RefCell::new(procs(v.running)),
        log: RefCell::new(vec![]),
        k: v.k,
        pid: Cell::new(5000),
    };
    // do_POST dağıtımı: saved_at dönüşümü
    let reply = match parse_saved_at(&body) {
        SavedAt::Invalid => {
            let mut m = cops_state::Map::new();
            m.insert("ok".into(), Json::Bool(false));
            m.insert("error".into(), Json::from("saved_at must be a number"));
            Json::Object(m)
        }
        SavedAt::Unsupported => panic!("{}: BigInt saved_at vektörü yok", v.tag),
        sa => {
            let at = match sa {
                SavedAt::At(t) => Some(t),
                _ => None,
            };
            let hidden = body.get("hidden").is_some_and(Json::truthy);
            match snapshot_resume(&env, &load_all(&v.snaps), at, hidden) {
                Resumed::Reply(j) => j,
                Resumed::Defer(why) => panic!("{}: beklenmedik Python'a bırakma: {why}", v.tag),
            }
        }
    };
    let log = env.log.borrow().clone();
    snapshot(&e, &reply, log)
}

// ---- Python tarafı ----

fn knobs_json(k: &K) -> String {
    let list = |a: &[&str]| {
        format!(
            "[{}]",
            a.iter()
                .map(|x| format!("\"{x}\""))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let trust = k
        .trust
        .iter()
        .map(|(n, r)| format!("\"{n}\":\"{r}\""))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"lock_err\":{},\"spawn_err\":{},\"nowait\":{},\"died\":{},\"trust\":{{{}}}}}",
        if k.lock_err {
            "\"guard lock timeout\""
        } else {
            "\"\""
        },
        list(k.spawn_err),
        list(k.nowait),
        list(k.died),
        trust
    )
}

fn oracle(v: &V) -> Json {
    let e = Env::new();
    setup(&e, v);
    let rows = v
        .running
        .iter()
        .map(|(n, b, pid, cwd, cli)| format!("[\"{n}\",\"{b}\",{pid},\"{cwd}\",\"{cli}\"]"))
        .collect::<Vec<_>>()
        .join(",");
    let spec = format!(
        "{{\"lang\":\"{}\",\"running\":[{}],\"knobs\":{},\"body\":{}}}",
        v.lang,
        rows,
        knobs_json(&v.k),
        v.body
    );
    Json::parse(e.py_in("files", PROBE, &spec).trim_end()).unwrap()
}

#[test]
fn snapshot_resume_matches_python() {
    let all = vectors();
    assert!(all.len() >= 20, "en az 20 vektör");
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

/// Python'a BIRAKILANLAR: hiçbir yan etki yapılmadan `Defer` (dosyalar ve günlük dokunulmamış).
#[test]
fn unsupported_shapes_defer_without_side_effects() {
    let cases: Vec<(&str, String)> = vec![
        (
            "mirrors-dolu",
            r#"[{"saved_at":100,"sessions":[{"name":"acik","cwd":"/tmp"}],"mirrors":[{"host":"h","name":"n"}]}]"#.into(),
        ),
        (
            "yalniz-mirror",
            r#"[{"saved_at":100,"sessions":[],"mirrors":[{"host":"h","name":"n"}]}]"#.into(),
        ),
        (
            "ucli-oturum",
            snap(r#"{"name":"acik","cwd":"/tmp","cli":"ucli"},{"name":"yeniproj","cwd":"/tmp","cli":"claude"}"#),
        ),
        (
            "ucli-yeni-blueprint",
            snap(r#"{"name":"yeniuc","cwd":"/tmp","cli":" ucli "}"#),
        ),
        (
            "ucli-turev",
            snap(r#"{"name":"yeni20261206","cwd":"/tmp","cli":"ucli"}"#),
        ),
        (
            "sessions-liste-degil",
            r#"[{"saved_at":100,"sessions":"x"}]"#.into(),
        ),
        (
            "oge-sozluk-degil",
            r#"[{"saved_at":100,"sessions":[3]}]"#.into(),
        ),
        (
            "mirrors-liste-degil",
            r#"[{"saved_at":100,"sessions":[{"name":"acik"}],"mirrors":"x"}]"#.into(),
        ),
    ];
    for (tag, snaps) in cases {
        let e = Env::new();
        e.write("roster.tsv", R);
        e.write("models.tsv", M);
        e.write("snapshots.json", &snaps);
        let docs = e.docs(Backend::Files);
        let env = FakeEnv {
            docs: &docs,
            lang: "tr",
            live: RefCell::new(vec![]),
            log: RefCell::new(vec![]),
            k: OK,
            pid: Cell::new(5000),
        };
        let r = snapshot_resume(&env, &load_all(&snaps), None, false);
        assert!(matches!(r, Resumed::Defer(_)), "{tag}: {r:?}");
        assert!(env.log.borrow().is_empty(), "{tag}: yan etki");
        assert_eq!(e.read("roster.tsv"), R, "{tag}");
        assert!(!e.state.join("instances.json").exists(), "{tag}");
    }
}

/// `ucli` OLMAYAN bir satır Python'a gitmeyi gerektirmez (yalnız seçilecek cli ucli ise).
#[test]
fn non_ucli_entry_with_ucli_text_elsewhere_is_served() {
    // `acik` zaten çalışıyor (ucli denetimi atlanır), `kapali` codex
    let snaps = snap(
        r#"{"name":"acik","cwd":"/tmp","cli":"ucli"},{"name":"kapali","cwd":"/tmp","cli":"codex"}"#,
    );
    let e = Env::new();
    e.write("roster.tsv", R);
    e.write("models.tsv", M);
    let docs = e.docs(Backend::Files);
    let env = FakeEnv {
        docs: &docs,
        lang: "tr",
        live: RefCell::new(procs(&[A])),
        log: RefCell::new(vec![]),
        k: OK,
        pid: Cell::new(5000),
    };
    let Resumed::Reply(r) = snapshot_resume(&env, &load_all(&snaps), None, false) else {
        panic!("Python'a bırakılmamalıydı")
    };
    assert_eq!(
        r.get("started").and_then(Json::as_i64),
        Some(1),
        "{}",
        r.to_compact()
    );
    assert_eq!(r.get("already_running").and_then(Json::as_i64), Some(1));
}
