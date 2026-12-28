//! Y6 UYGULAYICI paritesi: AYNI vektörde Python `web._start/_stop/_new_chat/_adopt` (tests/probe.py, `trace=true`: her yan etki
//! çağrısı günlüğe) ile Rust `apply_start/apply_stop/apply_reopen/apply_adopt`ın (sahte `Host`) YAN ETKİ GÜNLÜĞÜ + yanıt + roster/
//! models/instances dosyaları bayt bayt eşit olmalı. (`parity_session.rs` planlayıcıyı, `executor.rs` elle yazılmış sırayı sınar.)
//! Python yalnız geçici `HOME`/`CLAUDEOPS_DIR` ile (`common::Env`), tüm yan etki yapan işlevler yamalı; gerçek süreç/tmux/ağ YOK.
//!
//! ÇEVİRİ TABLOSU (ortak ölçüt biçim: `ad|alan|...`; sol Python günlük satırı, sağ Rust `Host` metodu):
//!   guard_lock(60)           `lock|60`            <-> Host::lock(60.0)      (zaman aşımı: ikisi de satır YAZMAZ, kilit alınmadı)
//!   with-çıkışı              `unlock`             <-> Host::unlock
//!   spawn_session(**kw)      `spawn|k=v|...`      <-> Host::spawn(args)     (anahtar sıralı; adopt'ta kuru çalıştırma `dry_run=True` dahil)
//!   trust_dialog.handle      `trust|ad|True/False`<-> Host::trust(ad, kayıtlı)
//!   _wait_stable             `wait_stable|ad`     <-> Host::wait_open(ad)'ın İLK yarısı (adopt'ta Host::wait_stable)
//!   _died_within             `died_within|ad`     <-> Host::wait_open'ın İKİNCİ yarısı (yalnız bekleme başarılıysa)
//!   kill_session_and_parent  `kill|pid=..|name=..`<-> Host::kill
//!   web_agents.parent_closed `parent_closed|ad`   <-> Host::parent_closed
//!   ucli_cost.release        `release|ad`         <-> Host::release_quota
//!   inst_mod.mark_started    `mark_started|ad|cli|model|mod|effort` <-> Host::mark_started
//!   diag_log                 `diag|olay` (YALNIZ start_refused, adopt_preflight_refused, adopt_refused; diğer tanılama olayları
//!                            Host sözleşmesinde yok) <-> Host::log
//!   time.sleep(6)            `sleep|6`            <-> Host::sleep
//!   inst_mod.forget_instance / adopt'ta kaydın hiç yazılmaması: günlükte YOK; Fake `forget_instance`/`forget_roster_rows`
//!                            GERÇEK `cops-state` silmesini yapar, eşitlik DOSYA durumunda (instances.json/roster.tsv/models.tsv) sınanır.
//!   Host::commit_record      günlükte YOK (planlayıcı kaydı önden yazar; Python açılıştan sonra yazar: gözlenen son durum aynı olmalı).
mod common;
use common::Env;
use cops_ep_session::{
    apply_adopt, apply_reopen, apply_start, apply_stop, plan_adopt, plan_new_chat, plan_start,
    plan_stop, Call, Ctx, Host, KillResult, Opened, Plan, Proc, SpawnErr,
};
use cops_state::instances::Instances;
use cops_state::roster::{Roster, Tsv};
use cops_state::{Backend, Json, StateDocs};
use std::cell::RefCell;

const PROBE: &str = include_str!("probe.py");
const R: &str = "name\tcwd\tmodel\tcli\nacik\t/tmp\tm1\tclaude\nkapali\t/tmp\tm2\tcodex\n#emekli\t/tmp\tm3\tclaude\n";
const M: &str = "name\tmodel\nacik\tm1\n#kapali\tm2\n#emekli\tm3\n";
const INST: &str = "acik20261206";

type P = (&'static str, &'static str, u32, &'static str, &'static str);
const A: P = ("acik", "acik", 100, "/tmp", "claude");
const A2: P = ("acik20261206", "acik", 101, "/tmp", "claude");
const A3: P = ("acik20261206_1", "acik", 102, "/tmp", "claude");
const A200: P = ("acik", "acik", 200, "/tmp", "claude");
const Z: P = ("zzz", "zzz", 104, "/tmp", "claude");

/// Python'un yamalı yan etki davranışı (`probe.py` `knobs`); Rust `Fake` aynı değerlerle kurulur.
#[derive(Clone, Copy)]
struct K {
    lock_err: bool,
    /// "" | "dry" | "real" | "all"
    spawn_err_on: &'static str,
    trust: &'static str,
    wait: bool,
    died: bool,
    /// "clean" | "forced" | "already_dead"
    kill: &'static str,
}

const OK: K = K {
    lock_err: false,
    spawn_err_on: "",
    trust: "none",
    wait: true,
    died: false,
    kill: "clean",
};

struct X {
    tag: &'static str,
    call: &'static str,
    /// Python `_find_running_for_action` çağrı sırasına göre taramalar: [0] = ön çözüm (planlayıcı), [1] = kilit içi yeniden çözüm.
    scans: &'static [&'static [P]],
    body: &'static str,
    /// Python tarafında instance kaydı (`mark_started` yolu).
    seed_instance: bool,
    k: K,
}

const fn x(tag: &'static str, call: &'static str, body: &'static str) -> X {
    X {
        tag,
        call,
        scans: &[&[]],
        body,
        seed_instance: false,
        k: OK,
    }
}

fn vectors() -> Vec<X> {
    vec![
        // ---- start ----
        x("start-ok-blueprint", "start", r#"{"name":"acik"}"#),
        X {
            seed_instance: true,
            ..x(
                "start-ok-instance-mark-started",
                "start",
                r#"{"name":"acik20261206"}"#,
            )
        },
        X {
            k: K {
                lock_err: true,
                ..OK
            },
            ..x("start-kilit-zaman-asimi", "start", r#"{"name":"acik"}"#)
        },
        X {
            k: K {
                spawn_err_on: "real",
                ..OK
            },
            ..x("start-spawn-reddi", "start", r#"{"name":"acik"}"#)
        },
        X {
            k: K { wait: false, ..OK },
            ..x("start-no-proc", "start", r#"{"name":"acik"}"#)
        },
        X {
            k: K { died: true, ..OK },
            ..x("start-erken-olum", "start", r#"{"name":"acik"}"#)
        },
        X {
            k: K {
                trust: "unregistered",
                ..OK
            },
            ..x("start-guven-kayitsiz", "start", r#"{"name":"acik"}"#)
        },
        x(
            "start-codex-guven-yok",
            "start",
            r#"{"name":"acik","cli":"codex"}"#,
        ),
        // ---- stop ----
        X {
            scans: &[&[A], &[A]],
            ..x("stop-tam-ad", "stop", r#"{"name":"acik"}"#)
        },
        X {
            scans: &[&[A], &[A]],
            k: K {
                lock_err: true,
                ..OK
            },
            ..x("stop-kilit-zaman-asimi", "stop", r#"{"name":"acik"}"#)
        },
        X {
            scans: &[&[A2], &[A2, A3]],
            ..x(
                "stop-yeniden-cozumde-belirsiz",
                "stop",
                r#"{"name":"acik"}"#,
            )
        },
        X {
            scans: &[&[A], &[]],
            ..x("stop-yeniden-cozumde-gitmis", "stop", r#"{"name":"acik"}"#)
        },
        X {
            scans: &[&[A], &[A200]],
            ..x("stop-pid-yeniden-kullanildi", "stop", r#"{"name":"acik"}"#)
        },
        X {
            scans: &[&[A], &[A2]],
            ..x(
                "stop-exact-yeniden-cozumde-tam-ad-yok",
                "stop",
                r#"{"name":"acik","exact":true}"#,
            )
        },
        X {
            scans: &[&[A], &[A]],
            k: K {
                kill: "already_dead",
                ..OK
            },
            ..x("stop-zaten-olu", "stop", r#"{"name":"acik"}"#)
        },
        // ---- new-chat ----
        x("nc-ok", "newchat", r#"{"name":"acik"}"#),
        X {
            k: K { wait: false, ..OK },
            ..x("nc-acilmadi", "newchat", r#"{"name":"acik"}"#)
        },
        X {
            k: K {
                spawn_err_on: "real",
                ..OK
            },
            ..x("nc-spawn-reddi", "newchat", r#"{"name":"acik"}"#)
        },
        X {
            k: K {
                lock_err: true,
                ..OK
            },
            ..x("nc-kilit-zaman-asimi", "newchat", r#"{"name":"acik"}"#)
        },
        // ---- adopt ----
        X {
            scans: &[&[Z], &[Z]],
            ..x(
                "ad-yeni-ad-ok",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni","model":"mx"}"#,
            )
        },
        X {
            scans: &[&[Z], &[Z]],
            k: K {
                kill: "already_dead",
                ..OK
            },
            ..x(
                "ad-zaten-olu-bekleme-yok",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni"}"#,
            )
        },
        X {
            scans: &[&[Z], &[Z]],
            k: K {
                spawn_err_on: "dry",
                ..OK
            },
            ..x(
                "ad-on-dogrulama-reddi",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni"}"#,
            )
        },
        X {
            scans: &[&[Z], &[Z]],
            k: K { wait: false, ..OK },
            ..x(
                "ad-yeniden-acilmadi-kayit-geri",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni"}"#,
            )
        },
        X {
            scans: &[&[Z], &[Z]],
            k: K {
                spawn_err_on: "real",
                ..OK
            },
            ..x(
                "ad-spawn-reddi-oldurmeden-sonra",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni"}"#,
            )
        },
        X {
            scans: &[&[Z], &[]],
            ..x(
                "ad-yeniden-cozumde-gitmis",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni"}"#,
            )
        },
    ]
}

// ---- Rust tarafı ----

struct Fake<'a> {
    docs: &'a StateDocs,
    log: RefCell<Vec<String>>,
    k: K,
    scans: RefCell<Vec<Vec<Proc>>>,
}

impl Fake<'_> {
    fn l(&self, s: impl Into<String>) {
        self.log.borrow_mut().push(s.into());
    }
}

fn refusal() -> SpawnErr {
    SpawnErr::Refused(Json::parse(r#"{"ok":false,"error":"kota yok"}"#).unwrap())
}

impl Host for Fake<'_> {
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
        let mut s = self.scans.borrow_mut();
        if s.len() > 1 {
            s.remove(0)
        } else {
            s[0].clone()
        }
    }
    fn spawn(&self, a: &[(String, String)]) -> Result<String, SpawnErr> {
        self.l(fmt_call(&Call::Spawn(a.to_vec())));
        let dry = a.iter().any(|(k, v)| k == "dry_run" && v == "True");
        let on = self.k.spawn_err_on;
        if on == "all" || (on == "dry" && dry) || (on == "real" && !dry && !on.is_empty()) {
            return Err(refusal());
        }
        Ok("new".into())
    }
    fn trust(&self, n: &str, reg: bool) -> String {
        self.l(format!("trust|{n}|{}", if reg { "True" } else { "False" }));
        self.k.trust.into()
    }
    fn wait_open(&self, n: &str) -> Opened {
        self.l(format!("wait_stable|{n}"));
        if !self.k.wait {
            return Opened::NoProc;
        }
        self.l(format!("died_within|{n}"));
        if self.k.died {
            Opened::DiedEarly
        } else {
            Opened::Yes
        }
    }
    fn wait_stable(&self, n: &str) -> bool {
        self.l(format!("wait_stable|{n}"));
        self.k.wait
    }
    fn kill(&self, pid: u32, n: &str) -> KillResult {
        self.l(format!("kill|pid={pid}|name={n}"));
        match self.k.kill {
            "forced" => KillResult::Forced,
            "already_dead" => KillResult::AlreadyDead,
            _ => KillResult::Clean,
        }
    }
    fn parent_closed(&self, n: &str) {
        self.l(format!("parent_closed|{n}"));
    }
    fn send_keys(&self, n: &str, t: &str) {
        self.l(format!("send|{n}|{t}"));
    }
    fn release_quota(&self, n: &str) {
        self.l(format!("release|{n}"));
    }
    fn mark_started(&self, n: &str, cli: &str, m: &str, mode: &str, e: &str) {
        self.l(format!("mark_started|{n}|{cli}|{m}|{mode}|{e}"));
    }
    fn forget_instance(&self, n: &str) {
        Instances::new(self.docs).forget(n).unwrap();
    }
    fn commit_record(&self, _n: &str) {}
    fn log(&self, e: &str) {
        self.l(format!("diag|{e}"));
    }
    fn sleep(&self, secs: f64) {
        self.l(format!("sleep|{secs}"));
    }
    fn forget_roster_rows(&self, n: &str) {
        let g = Roster::new(self.docs).lock().unwrap();
        g.remove(Tsv::Roster, n).unwrap();
        g.remove(Tsv::Models, n).unwrap();
    }
    fn registered(&self, n: &str) -> bool {
        !matches!(Instances::new(self.docs).get(n), None | Some(Json::Null))
    }
}

/// Python `str()` biçiminde, anahtarı sıralı tek satır (`probe.py` günlük biçimi).
fn fmt_call(c: &Call) -> String {
    match c {
        Call::Spawn(kv) => {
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
        Call::Kill { pid, name } => format!("kill|pid={pid}|name={name}"),
        Call::ParentClosed(n) => format!("parent_closed|{n}"),
        Call::SendKeys { name, text } => format!("send|{name}|{text}"),
    }
}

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

fn seed_instance(e: &Env) {
    let code = format!(
        "from claudeops import instances as i\n\
         i.record_instance('{INST}', blueprint='acik', cwd='/tmp', cli='claude', model='m1', permission_mode='auto', effort='medium', origin='new_chat')"
    );
    e.py("files", &code);
}

fn setup(e: &Env, v: &X) {
    e.write("roster.tsv", R);
    e.write("models.tsv", M);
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

fn rust_side(v: &X) -> Json {
    let e = Env::new();
    setup(&e, v);
    let docs = e.docs(Backend::Files);
    let first = procs(v.scans[0]);
    let (dm, de) = (|_: &str| "dm".to_string(), |_: &str| "medium".to_string());
    let ctx = Ctx {
        docs: &docs,
        lang: "tr",
        running: &first,
        display: ":0",
        default_model: &dm,
        default_effort: &de,
        resolved_model: &|_, stored| stored.to_string(),
        today: "20261206",
        tmux_backed: &|pid| pid != 999,
        host_session: &|_, _| None,
        has_conversation: &|cli| cli != "shell",
        open_dialog: &|_| String::new(),
        compact_command: &|cli| (cli == "claude").then(|| "/compact".to_string()),
        has_jsonl: &|cwd, _| cwd != "/nojsonl",
        first_permission_mode: &|_| "auto".to_string(),
        prepare_input: &|_, t| t.to_string(),
        handover_message: &|_| "HO-TR".into(),
    };
    let body = Json::parse(v.body).unwrap();
    let name = body
        .get("name")
        .or_else(|| body.get("old_name"))
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string();
    let exact = matches!(body.get("exact"), Some(Json::Bool(true)));
    let h = Fake {
        docs: &docs,
        log: RefCell::new(vec![]),
        k: v.k,
        scans: RefCell::new(
            v.scans[1..]
                .iter()
                .map(|r| procs(r))
                .collect::<Vec<_>>()
                .into_iter()
                .collect(),
        ),
    };
    if h.scans.borrow().is_empty() {
        h.scans.borrow_mut().push(vec![]);
    }
    let plan: Plan;
    let reply = match v.call {
        "start" => {
            plan = plan_start(&ctx, &body);
            apply_start(&h, "tr", &plan, v.seed_instance).reply
        }
        "stop" => {
            plan = plan_stop(&ctx, &body);
            if plan.calls.iter().any(|c| matches!(c, Call::Kill { .. })) {
                apply_stop(&h, "tr", &plan, &name, exact).reply
            } else {
                plan.reply.clone()
            }
        }
        "newchat" => {
            plan = plan_new_chat(&ctx, &body);
            apply_reopen(&h, "tr", &plan, false).reply
        }
        _ => {
            plan = plan_adopt(&ctx, &body);
            apply_adopt(&h, "tr", &plan, &name).reply
        }
    };
    assert!(plan.implemented, "{}: planlayıcı uygulanmadı", v.tag);
    let log = h.log.borrow().clone();
    snapshot(&e, &reply, log)
}

// ---- Python tarafı ----

fn knobs_json(k: &K) -> String {
    format!(
        "{{\"lock_err\":{},\"spawn_err_on\":\"{}\",\"trust\":\"{}\",\"wait\":{},\"died\":{},\"kill\":\"{}\"}}",
        if k.lock_err { "\"guard lock timeout\"" } else { "\"\"" },
        k.spawn_err_on,
        k.trust,
        k.wait,
        k.died,
        k.kill
    )
}

fn oracle(v: &X) -> Json {
    let e = Env::new();
    setup(&e, v);
    let rows = |rs: &[P]| {
        rs.iter()
            .map(|(n, b, pid, cwd, cli)| format!("[\"{n}\",\"{b}\",{pid},\"{cwd}\",\"{cli}\"]"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let scans: Vec<String> = v.scans.iter().map(|s| format!("[{}]", rows(s))).collect();
    let spec = format!(
        "{{\"call\":\"{}\",\"lang\":\"tr\",\"trace\":true,\"running\":[{}],\"scans\":[{}],\"knobs\":{},\"body\":{}}}",
        v.call,
        rows(v.scans[0]),
        scans.join(","),
        knobs_json(&v.k),
        v.body
    );
    Json::parse(e.py_in("files", PROBE, &spec).trim_end()).unwrap()
}

#[test]
fn executor_side_effect_log_matches_python() {
    let mut bad = Vec::new();
    for v in vectors() {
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
