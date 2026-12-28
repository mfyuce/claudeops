//! W76 `POST /api/diag/ask` paritesi: AYNI vektörde Python `web._diag_ask` (tests/probe_diag.py: gerçek `_diag_ask`,
//! `_generate_new_chat_name`, `_all_known_names`, `record_instance`, `forget_instance`; yan etkili her şey yamalı, çağrı günlüğü) ile Rust
//! `plan_diag_ask` + `apply_diag_ask` (sahte `Host`/`DiagEnv`) yanıtı + YAN ETKİ GÜNLÜĞÜ (kilit, spawn kwargs'ı İSTEM METNİ DAHİL, bekleme,
//! `diag_log("ask")`) + roster/models/instances dosyaları bayt bayt eşit olmalı. Gerçek süreç/tmux/ağ/canlı dizin YOK.
//! Günlük biçimi `parity_resume.rs` ile aynı; `diag_log` yalnız `diag|ask|cli=..|name=..` (`_diag_ask`ın tek olayı).
mod common;
use common::Env;
use cops_ep_session::{
    apply_diag_ask, plan_diag_ask, Asked, Call, Ctx, DiagEnv, Host, KillResult, Opened, Proc,
    SpawnErr,
};
use cops_state::instances::Instances;
use cops_state::{Backend, Json, StateDocs};
use serde_json::json;
use std::cell::RefCell;

const PROBE: &str = include_str!("probe_diag.py");
const R: &str = "name\tcwd\tmodel\tcli\nacik\t/tmp\tm1\tclaude\nkapali\t/tmp\tm2\tcodex\n#emekli\t/tmp\tm3\tclaude\n";
const M: &str = "name\tmodel\nacik\tm1\n#kapali\tm2\n#emekli\tm3\n";
const REPO: &str = "/srv/repo-x";

type P = (&'static str, &'static str, u32, &'static str, &'static str);

#[derive(Clone, Copy, Default)]
struct K {
    lock_err: bool,
    spawn_err: bool,
    nowait: bool,
    no_tmux: bool,
    send_fail: bool,
}

#[derive(Clone)]
struct St {
    web_pid: i64,
    uptime: i64,
    gt: Option<(i64, i64)>,
    windowless: Option<Vec<&'static str>>,
}

fn st() -> St {
    St {
        web_pid: 4242,
        uptime: 777,
        gt: Some((99, 12)),
        windowless: None,
    }
}

struct V {
    tag: &'static str,
    body: String,
    running: &'static [P],
    seed: &'static [&'static str],
    lang: &'static str,
    k: K,
    st: St,
    tail: Vec<String>,
}

fn v(tag: &'static str, body: impl Into<String>) -> V {
    V {
        tag,
        body: body.into(),
        running: &[],
        seed: &[],
        lang: "tr",
        k: K::default(),
        st: st(),
        tail: vec![],
    }
}

fn tail(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!("2026-12-06 10:{i:02} event_{i} name=x{i} \"q\" | pipe"))
        .collect()
}

fn vectors() -> Vec<V> {
    let long: String = "Çok uzun soru ğüşiöç satır\nikinci | boru ".repeat(400);
    let long_body = json!({"cli": "claude", "extra_question": long}).to_string();
    vec![
        v("varsayilan-bos-govde", "{}"),
        v("cli-codex", r#"{"cli":"codex"}"#),
        v(
            "cli-agy-soru",
            r#"{"cli":"agy","extra_question":"neden pencere acilmiyor?"}"#,
        ),
        v(
            "cli-shell-bosluklu",
            r#"{"cli":"  shell  ","extra_question":"x"}"#,
        ),
        v("cli-copilot", r#"{"cli":"copilot"}"#),
        v("cli-bilinmeyen-claude-olur", r#"{"cli":"bogus"}"#),
        v("cli-null-None-metni", r#"{"cli":null}"#),
        v("cli-sayi", r#"{"cli":1}"#),
        v("cli-true", r#"{"cli":true}"#),
        v("cli-bos-metin", r#"{"cli":""}"#),
        v(
            "soru-kenar-bosluklari-soyulur",
            "{\"extra_question\":\"  \\n bir soru\\t \"}",
        ),
        v("soru-yalniz-bosluk", "{\"extra_question\":\" \\n\\t \"}"),
        v("soru-bos", r#"{"extra_question":""}"#),
        v("soru-null-None-metni", r#"{"extra_question":null}"#),
        v("soru-sayi", r#"{"extra_question":5}"#),
        v("soru-dizi-repr", r#"{"extra_question":["a",1,null,true]}"#),
        v("soru-nesne-repr", r#"{"extra_question":{"k":"v'x"}}"#),
        v("soru-uzun-kirpilmaz", long_body),
        v(
            "soru-unicode",
            r#"{"extra_question":"Türkçe İıŞşĞğ ☃   sonu"}"#,
        ),
        V {
            running: &[("diag20261206", "diag20261206", 100, "/tmp", "claude")],
            ..v("ad-cakisma-calisan-oturum", "{}")
        },
        V {
            running: &[("diag20261206_1", "diag20261206", 100, "/tmp", "claude")],
            ..v("ad-cakisma-taban-adi", "{}")
        },
        V {
            seed: &["diag20261206", "diag20261206_1"],
            ..v("ad-cakisma-instance-iki-kez", "{}")
        },
        V {
            running: &[("diag20261206", "diag20261206", 100, "/tmp", "claude")],
            seed: &["diag20261206_1", "diag20261206_2"],
            ..v("ad-cakisma-uc-kaynak", r#"{"cli":"codex"}"#)
        },
        V {
            st: St { gt: None, ..st() },
            ..v("gt-yok-calismiyor", "{}")
        },
        V {
            st: St {
                windowless: Some(vec!["a", "b20261206", "c"]),
                ..st()
            },
            ..v("penceresiz-oturumlar", "{}")
        },
        V {
            st: St {
                windowless: Some(vec![]),
                ..st()
            },
            ..v("penceresiz-bos-liste-satir-yok", "{}")
        },
        V {
            tail: tail(3),
            ..v("diag-log-uc-satir", r#"{"extra_question":"s"}"#)
        },
        V {
            tail: tail(15),
            ..v("diag-log-son-on-satir", "{}")
        },
        V {
            tail: tail(10),
            ..v("diag-log-tam-on", "{}")
        },
        V {
            st: St {
                web_pid: 1,
                uptime: 0,
                gt: Some((7, 0)),
                windowless: Some(vec!["w"]),
            },
            tail: tail(2),
            ..v(
                "hepsi-bir-arada",
                r#"{"cli":"agy","extra_question":"hepsi"}"#,
            )
        },
        V {
            k: K {
                lock_err: true,
                ..K::default()
            },
            ..v("kilit-zaman-asimi-kayit-kalir", "{}")
        },
        V {
            k: K {
                spawn_err: true,
                ..K::default()
            },
            ..v("spawn-reddi-kayit-silinir", "{}")
        },
        V {
            k: K {
                nowait: true,
                ..K::default()
            },
            ..v("acilmadi-kayit-kalir", r#"{"cli":"codex"}"#)
        },
        V {
            lang: "en",
            ..v("ingilizce-basari", "{}")
        },
        V {
            lang: "en",
            k: K {
                nowait: true,
                ..K::default()
            },
            ..v("ingilizce-acilmadi", "{}")
        },
        V {
            k: K {
                spawn_err: true,
                ..K::default()
            },
            lang: "en",
            ..v("ingilizce-spawn-reddi", r#"{"cli":"shell"}"#)
        },
        V {
            k: K {
                send_fail: true,
                ..K::default()
            },
            ..v("soru-gitmedi", "{}")
        },
        V {
            k: K {
                send_fail: true,
                ..K::default()
            },
            lang: "en",
            ..v("ingilizce-soru-gitmedi", "{}")
        },
        V {
            k: K {
                no_tmux: true,
                ..K::default()
            },
            ..v("tmux-yok-soru-argv", r#"{"extra_question":"s"}"#)
        },
        v("host-yok-sayilir", r#"{"host":"node_b","cli":"codex"}"#),
        v(
            "cli-opts-yok-sayilir",
            r#"{"cli_opts":{"a":1},"cli":"agy"}"#,
        ),
        v("lang-govdede-yok-sayilir", r#"{"lang":"fr"}"#),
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

struct FakeEnv {
    no_tmux: bool,
    st: St,
    tail: Vec<String>,
}

impl DiagEnv for FakeEnv {
    fn repo_dir(&self) -> String {
        REPO.into()
    }
    fn web_pid(&self) -> i64 {
        self.st.web_pid
    }
    fn web_uptime_seconds(&self) -> i64 {
        self.st.uptime
    }
    fn gnome_terminal(&self) -> Option<(i64, i64)> {
        self.st.gt
    }
    fn windowless(&self) -> Vec<String> {
        self.st
            .windowless
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(String::from)
            .collect()
    }
    fn defers_first_prompt(&self, cli: &str) -> bool {
        cli == "claude" && !self.no_tmux
    }
    fn diag_tail(&self, n: usize) -> Vec<String> {
        let from = self.tail.len().saturating_sub(n);
        self.tail[from..].to_vec()
    }
}

struct FakeHost<'a> {
    docs: &'a StateDocs,
    log: RefCell<Vec<String>>,
    k: K,
}

impl FakeHost<'_> {
    fn l(&self, s: impl Into<String>) {
        self.log.borrow_mut().push(s.into());
    }
}

impl Host for FakeHost<'_> {
    fn lock(&self, t: f64) -> Result<(), String> {
        if self.k.lock_err {
            return Err("guard lock timeout".into());
        }
        self.l(format!("lock|{t}"));
        Ok(())
    }
    fn unlock(&self) {
        self.l("unlock");
    }
    fn scan(&self) -> Vec<Proc> {
        panic!("diag/ask taramaz (kilit içi yeniden çözüm yok)")
    }
    fn spawn(&self, a: &[(String, String)]) -> Result<String, SpawnErr> {
        // `first_prompt` spawn argümanı DEĞİL: Python'da `_send_first_prompt` çağrısı olarak ayrıca günlüğe düşer.
        let mut kv: Vec<_> = a
            .iter()
            .filter(|(k, _)| k != "first_prompt")
            .cloned()
            .collect();
        kv.sort();
        self.l(format!(
            "spawn|{}",
            kv.iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("|")
        ));
        if self.k.spawn_err {
            return Err(SpawnErr::Refused(
                Json::parse(r#"{"ok":false,"error":"kota yok"}"#).unwrap(),
            ));
        }
        Ok("new".into())
    }
    fn trust(&self, _n: &str, _reg: bool) -> String {
        panic!("diag/ask güven diyaloğuna bakmaz")
    }
    fn send_first_prompt(&self, n: &str, cli: &str, text: &str, timeout: f64) -> String {
        self.l(format!(
            "first_prompt|{n}|{cli}|{}|{timeout}",
            serde_json::to_string(text).unwrap()
        ));
        if self.k.send_fail {
            "dialog:trust".into()
        } else {
            String::new()
        }
    }
    fn wait_open(&self, _n: &str) -> Opened {
        panic!("diag/ask erken ölüm izlemez (yalnız wait_stable)")
    }
    fn wait_stable(&self, n: &str) -> bool {
        self.l(format!("wait_stable|{n}"));
        !self.k.nowait
    }
    fn kill(&self, _pid: u32, _n: &str) -> KillResult {
        panic!("diag/ask öldürmez")
    }
    fn parent_closed(&self, _n: &str) {
        panic!("diag/ask parent_closed çağırmaz")
    }
    fn send_keys(&self, _n: &str, _t: &str) {
        panic!("diag/ask tuş göndermez")
    }
    fn release_quota(&self, _n: &str) {
        panic!("diag/ask kota geri vermez (Python da vermez)")
    }
    fn mark_started(&self, _n: &str, _c: &str, _m: &str, _mode: &str, _e: &str) {
        panic!("diag/ask mark_started çağırmaz")
    }
    fn forget_instance(&self, n: &str) {
        Instances::new(self.docs).forget(n).unwrap();
    }
    fn commit_record(&self, _n: &str) {}
    fn log(&self, e: &str) {
        panic!("diag/ask düz tanılama yazmaz: {e}")
    }
    fn diag(&self, event: &str, fields: Vec<(&'static str, serde_json::Value)>) {
        let mut f: Vec<(&str, String)> = fields
            .iter()
            .map(|(k, v)| (*k, v.as_str().unwrap_or_default().to_string()))
            .collect();
        f.sort();
        self.l(format!(
            "diag|{event}{}",
            f.iter()
                .map(|(k, v)| format!("|{k}={v}"))
                .collect::<String>()
        ));
    }
    fn forget_roster_rows(&self, _n: &str) {}
    fn sleep(&self, _s: f64) {}
    fn registered(&self, _n: &str) -> bool {
        false
    }
}

fn setup(e: &Env, v: &V) {
    e.write("roster.tsv", R);
    e.write("models.tsv", M);
    let _ = v;
}

fn seed(e: &Env, names: &[&str]) {
    for n in names {
        e.py(
            "files",
            &format!(
                "from claudeops import instances as i\n\
                 i.record_instance('{n}', blueprint=None, cwd='/tmp', cli='claude', model='m', permission_mode='auto', effort='medium', origin='diag')"
            ),
        );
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

fn with_ctx(docs: &StateDocs, lang: &str, running: &[Proc], f: &mut dyn FnMut(&Ctx)) {
    let (dm, de) = (|c: &str| format!("dm-{c}"), |c: &str| format!("eff-{c}"));
    let ctx = Ctx {
        docs,
        lang,
        running,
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
        first_permission_mode: &|c| format!("pm-{c}"),
        prepare_input: &|_, t| t.to_string(),
        handover_message: &|_| String::new(),
    };
    f(&ctx);
}

fn rust_side(v: &V) -> Json {
    let e = Env::new();
    setup(&e, v);
    seed(&e, v.seed);
    let docs = e.docs(Backend::Files);
    let body = Json::parse(&v.body).unwrap();
    let env = FakeEnv {
        no_tmux: v.k.no_tmux,
        st: v.st.clone(),
        tail: v.tail.clone(),
    };
    let host = FakeHost {
        docs: &docs,
        log: RefCell::new(vec![]),
        k: v.k,
    };
    let running = procs(v.running);
    let mut reply = Json::Null;
    with_ctx(&docs, v.lang, &running, &mut |ctx| {
        reply = match plan_diag_ask(ctx, &env, &body) {
            Asked::Plan(p) => apply_diag_ask(&host, v.lang, &p).reply,
            Asked::Defer(why) => panic!("{}: beklenmedik Python'a bırakma: {why}", v.tag),
        };
    });
    let log = host.log.borrow().clone();
    snapshot(&e, &reply, log)
}

// ---- Python tarafı ----

fn oracle(v: &V) -> Json {
    let e = Env::new();
    setup(&e, v);
    let rows: Vec<serde_json::Value> = v
        .running
        .iter()
        .map(|(n, b, pid, cwd, cli)| json!([n, b, pid, cwd, cli]))
        .collect();
    let spec = json!({
        "lang": v.lang,
        "running": rows,
        "seed": v.seed,
        "repo_dir": REPO,
        "knobs": {
            "lock_err": if v.k.lock_err { "guard lock timeout" } else { "" },
            "spawn_err": v.k.spawn_err,
            "nowait": v.k.nowait,
            "no_tmux": v.k.no_tmux,
            "send_fail": if v.k.send_fail { "dialog:trust" } else { "" },
        },
        "status": {
            "web_pid": v.st.web_pid,
            "web_uptime_seconds": v.st.uptime,
            "gt": v.st.gt.map(|(p, u)| json!({"pid": p, "uptime_seconds": u})),
            "windowless": v.st.windowless,
        },
        "tail": v.tail,
        "body": serde_json::from_str::<serde_json::Value>(&v.body).unwrap(),
    });
    // tohumlama (Python kaydı) probe içinde de yapılır; Rust tarafıyla aynı dosya durumu için buradaki `seed` YAPILMAZ.
    Json::parse(e.py_in("files", PROBE, &spec.to_string()).trim_end()).unwrap()
}

#[test]
fn diag_ask_matches_python() {
    let all = vectors();
    assert!(all.len() >= 20, "en az 20 vektör");
    let mut bad = Vec::new();
    for v in &all {
        let want = oracle(v);
        let got = rust_side(v);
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
        "{} vektör ayrıştı (toplam {}):\n{}",
        bad.len(),
        all.len(),
        bad.join("\n")
    );
}

/// ucli açılışı Python'a bırakılır: HİÇBİR yan etki yok (instance kaydı yazılmaz, günlük boş).
#[test]
fn ucli_defers_without_side_effects() {
    for body in [
        r#"{"cli":"ucli"}"#,
        r#"{"cli":" ucli ","extra_question":"x"}"#,
    ] {
        let e = Env::new();
        e.write("roster.tsv", R);
        e.write("models.tsv", M);
        let docs = e.docs(Backend::Files);
        let env = FakeEnv {
            no_tmux: false,
            st: st(),
            tail: vec![],
        };
        let mut out = None;
        with_ctx(&docs, "tr", &[], &mut |ctx| {
            out = Some(plan_diag_ask(ctx, &env, &Json::parse(body).unwrap()));
        });
        assert!(matches!(out, Some(Asked::Defer(_))), "{body}");
        assert!(
            !e.state.join("instances.json").exists(),
            "{body}: kayıt yazıldı"
        );
    }
}

/// Planlanan açılış: tek `Spawn`, anahtar kümesi Python `spawn_session(...)` çağrısıyla aynı (`cli_opts`/`hidden`/`dry_run` YOK).
#[test]
fn plan_has_python_spawn_keys() {
    let e = Env::new();
    e.write("roster.tsv", R);
    e.write("models.tsv", M);
    let docs = e.docs(Backend::Files);
    let env = FakeEnv {
        no_tmux: false,
        st: st(),
        tail: vec![],
    };
    let mut plan = None;
    with_ctx(&docs, "tr", &[], &mut |ctx| {
        plan = Some(plan_diag_ask(ctx, &env, &Json::parse("{}").unwrap()));
    });
    let Some(Asked::Plan(p)) = plan else {
        panic!("plan yok")
    };
    let Call::Spawn(kv) = &p.calls[0] else {
        panic!("spawn yok")
    };
    let mut keys: Vec<&str> = kv.iter().map(|(k, _)| k.as_str()).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "cli",
            "cwd",
            "display",
            "effort",
            "first_prompt",
            "force_new",
            "model",
            "name",
            "permission_mode",
            "prompt"
        ]
    );
    // claude: soru argv'ye girmez (C5).
    assert!(kv.iter().any(|(k, v)| k == "prompt" && v == "None"));
    assert_eq!(p.calls.len(), 1);
}
