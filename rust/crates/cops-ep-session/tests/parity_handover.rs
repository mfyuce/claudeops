//! `POST /api/handover` ve `POST /api/compact` UYGULAYICI paritesi: AYNI vektörde Python (tests/probe_handover.py: gerçek `web._handover`,
//! `web._compact`, `handover.apply_handover_downgrades` + gerçek `prompt_cache_is_warm`/`default_handover_effort`/`_effort_step`/
//! `_downgrade_steps`, gerçek sağlayıcı karar işlevleri, gerçek `_fleet_status`; sanal saat, tmux, canlı geçişler, `dismiss_stray_dialog`,
//! transkript, ayarlar, `claude_defaults.preserved`, `diag_log` yamalı) ile Rust `handover_apply` (sahte `HandoverIo`; planlayıcı kapıları
//! gerçek `ops.rs`) dönen sözlük, tanılama satırları ve dış dünya çağrı günlüğü (sırayla) + son sanal saat bakımından bayt bayt eşit olmalı.
//! Gerçek süreç/tmux/ağ/canlı dizin YOK. Vektör = hem Python'un hem sahte Rust portlarının yorumladığı `spec` (JSON); `{"raise":"Tür: ileti"}`
//! değeri o çağrıda Python istisnası fırlatır.
mod common;
use common::Env;
use cops_ep_session::handover_apply::{
    apply_compact, apply_handover, apply_handover_downgrades, count_compact_summaries, Guard,
    HandoverIo, SessionFacts,
};
use cops_ep_session::ho_stop::{PyExc, R};
use cops_ep_session::{Ctx, Proc};
use cops_providers::{Cli, DismissOutcome, PaneSendError, SwitchOutcome};
use cops_state::{Backend, Json};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::process::{Command, Stdio};

const PROBE: &str = include_str!("probe_handover.py");
const ROSTER: &str =
    "name\tcwd\tmodel\tcli\nacik\t/tmp\tm1\tclaude\nkapali\t/tmp\tm2\tcodex\n#emekli\t/tmp\tm3\tclaude\n";
const MODELS: &str = "name\tmodel\nacik\tm1\n#kapali\tm2\n#emekli\tm3\n";
const T0: f64 = 1_700_000_000.0;

// ---- yardımcılar ----

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

/// Python `%g` (yalnız üssüz aralık).
fn g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let exp = x.abs().log10().floor() as i32;
    assert!((-4..6).contains(&exp), "g: üs biçimi desteklenmiyor: {x}");
    let decimals = (5 - exp).max(0) as usize;
    let s = format!("{x:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn pyopt<T: ToString>(o: Option<T>) -> String {
    o.map_or("None".to_string(), |v| v.to_string())
}

fn val(v: &Value) -> R<Value> {
    if let Some(r) = v.get("raise").and_then(Value::as_str) {
        let (ty, msg) = r.split_once(": ").unwrap_or((r, ""));
        return Err(PyExc::new(ty, msg));
    }
    Ok(v.clone())
}

fn switch_of(v: &Value) -> SwitchOutcome {
    match v.as_str() {
        None => SwitchOutcome::Unsupported,
        Some("done") => SwitchOutcome::Done { confirmed: true },
        Some("busy") => SwitchOutcome::Busy,
        Some("draft") => SwitchOutcome::Draft,
        Some("dialog") => SwitchOutcome::DialogOpen,
        Some("unreadable") => SwitchOutcome::Unreadable,
        Some("send_failed") => SwitchOutcome::SendFailed(PaneSendError::Failed),
        Some("unconfirmed") => SwitchOutcome::Unconfirmed {
            confirmed: false,
            key_error: None,
        },
        Some(o) => panic!("bilinmeyen sonuç {o}"),
    }
}

// ---- Rust tarafı: sahte portlar ----

struct Fake {
    spec: Value,
    log: RefCell<Vec<String>>,
    t: Cell<f64>,
    n: Cell<usize>,
    panes: Cell<usize>,
}

impl Fake {
    fn new(spec: Value) -> Fake {
        Fake {
            spec,
            log: RefCell::new(vec![]),
            t: Cell::new(0.0),
            n: Cell::new(0),
            panes: Cell::new(0),
        }
    }
    fn l(&self, s: impl Into<String>) {
        self.log.borrow_mut().push(s.into());
    }
}

struct LockLog<'a>(&'a Fake, String);
impl Drop for LockLog<'_> {
    fn drop(&mut self) {
        self.0.l(format!("unlock|{}", self.1));
    }
}

struct GuardLog<'a>(&'a Fake);
impl Drop for GuardLog<'_> {
    fn drop(&mut self) {
        self.0.l("preserved_end");
    }
}

impl HandoverIo for Fake {
    fn wall(&self) -> f64 {
        T0 + self.t.get()
    }
    fn monotonic(&self) -> f64 {
        5000.0 + self.t.get()
    }
    fn sleep(&self, secs: f64) {
        self.l(format!("sleep|{}", g(secs)));
        self.t.set(self.t.get() + secs);
    }
    fn diag(&self, event: &str, fields: Vec<(&'static str, Value)>) {
        let mut f = fields;
        f.sort_by(|a, b| a.0.cmp(b.0));
        self.l(format!(
            "diag|{event}{}",
            f.iter()
                .map(|(k, v)| format!("|{k}={}", serde_json::to_string(v).unwrap()))
                .collect::<String>()
        ));
    }
    fn session_facts(&self, p: &Proc) -> SessionFacts {
        let row = self.spec["running"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r[2].as_u64() == Some(u64::from(p.pid)))
            .expect("satır");
        let o = |v: &Value| v.as_str().map(String::from);
        SessionFacts {
            model: o(&row[5]),
            sid: o(&row[6]),
            effort: o(&row[7]),
        }
    }
    fn setting(&self, key: &str) -> Json {
        self.l(format!("setting|{key}"));
        self.spec["settings"].get(key).map_or(Json::Null, jv)
    }
    fn preserve_defaults(&self) -> Box<dyn Guard + '_> {
        self.l("preserved_begin");
        Box::new(GuardLog(self))
    }
    fn live_model(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<u32>,
    ) -> R<String> {
        self.l(format!(
            "live_model|{cli}|{cwd}|{}|{fallback}|{}",
            pyopt(sid),
            pyopt(pid)
        ));
        let v = val(&self.spec["live_model"])?;
        Ok(v.as_str().unwrap_or(fallback).to_string())
    }
    fn live_effort(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<u32>,
    ) -> R<String> {
        self.l(format!(
            "live_effort|{cli}|{cwd}|{}|{fallback}|{}",
            pyopt(sid),
            pyopt(pid)
        ));
        let v = val(&self.spec["live_effort"])?;
        Ok(v.as_str().unwrap_or(fallback).to_string())
    }
    fn last_request_epoch(
        &self,
        _cli: &str,
        cwd: &str,
        sid: Option<&str>,
        pid: Option<u32>,
    ) -> R<Option<f64>> {
        self.l(format!("epoch|{cwd}|{}|{}", pyopt(sid), pyopt(pid)));
        let a = val(&self.spec["epoch"])?;
        Ok(a.as_f64().map(|a| T0 - a))
    }
    fn apply_model_switch(&self, name: &str, target: &str) -> R<SwitchOutcome> {
        self.l(format!("model_sw|{name}|{target}"));
        Ok(switch_of(&val(&self.spec["model_sw"])?))
    }
    fn apply_effort_switch(&self, name: &str, target: &str) -> R<SwitchOutcome> {
        self.l(format!("effort_sw|{name}|{target}"));
        Ok(switch_of(&val(&self.spec["effort_sw"])?))
    }
    fn dismiss_stray_dialog(&self, name: &str) -> R<DismissOutcome> {
        self.l(format!("dismiss|{name}"));
        Ok(match val(&self.spec["dismiss"])?.as_str() {
            None => DismissOutcome::NotSeen,
            Some("done") => DismissOutcome::Closed,
            Some(_) => DismissOutcome::LeftOpen { key_error: None },
        })
    }
    fn send_keys(&self, name: &str, text: &str, settle: f64) -> bool {
        self.l(format!(
            "send|{name}|{}|{}",
            serde_json::to_string(text).unwrap(),
            g(settle)
        ));
        self.spec["send"].as_bool().unwrap()
    }
    fn submit_pending(&self, name: &str, text: &str) -> bool {
        self.l(format!(
            "submit|{name}|{}",
            serde_json::to_string(text).unwrap()
        ));
        self.spec["submit"].as_bool().unwrap()
    }
    fn jsonl_path(&self, cwd: &str, sid: Option<&str>) -> Option<String> {
        self.l(format!("jsonl|{cwd}|{}", pyopt(sid)));
        let none = self.spec["nojsonl"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c.as_str() == Some(cwd));
        (!none).then(|| "/x.jsonl".to_string())
    }
    fn count_compact_summaries(&self, path: &str) -> usize {
        self.l(format!("count|{path}"));
        let c = self.spec["counts"].as_array().unwrap();
        let i = self.n.get().min(c.len() - 1);
        self.n.set(self.n.get() + 1);
        c[i].as_u64().unwrap() as usize
    }
    fn send_lock(&self, name: &str) -> Option<Box<dyn Guard + '_>> {
        self.l(format!("lock|{name}"));
        if self.spec["busy"].as_bool() == Some(true) {
            return None;
        }
        Some(Box::new(LockLog(self, name.to_string())))
    }
    fn pane_refusal(&self, name: &str, cli: &str) -> &'static str {
        self.l(format!("pane|{name}|{cli}"));
        let i = self.panes.get();
        self.panes.set(i + 1);
        match self.spec["pane"].get(i).and_then(Value::as_str) {
            Some("secret_prompt") => "secret_prompt",
            Some("question_open") => "question_open",
            Some("input_draft") => "input_draft",
            _ => "",
        }
    }
}

fn procs_of(spec: &Value) -> Vec<Proc> {
    spec["running"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| Proc {
            name: r[0].as_str().unwrap().into(),
            base: r[1].as_str().unwrap().into(),
            pid: r[2].as_u64().unwrap() as u32,
            cwd: r[3].as_str().unwrap().into(),
            cli: r[4].as_str().unwrap().into(),
            model: r[5].as_str().unwrap_or("").into(),
            sid: r[6].as_str().unwrap_or("").into(),
        })
        .collect()
}

fn setup(e: &Env) {
    e.write("roster.tsv", ROSTER);
    e.write("models.tsv", MODELS);
}

fn rust_side(spec: &Value, e: &Env) -> Json {
    let fake = Fake::new(spec.clone());
    let docs = e.docs(Backend::Files);
    let running = procs_of(spec);
    let non_tmux: Vec<u64> = spec["non_tmux"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    let reason = spec["open_dialog"].as_str().unwrap().to_string();
    let lang = spec["lang"].as_str().unwrap();
    let dialogs = Cell::new(0u32);
    let ctx = Ctx {
        docs: &docs,
        lang,
        running: &running,
        display: ":0",
        default_model: &|_| "dm".to_string(),
        default_effort: &|_| "medium".to_string(),
        resolved_model: &|_, stored| stored.to_string(),
        today: "20261206",
        host_session: &|_, _| None,
        tmux_backed: &|pid| {
            fake.l(format!("tmux_backed|{pid}"));
            !non_tmux.contains(&u64::from(pid))
        },
        has_conversation: &|cli| Cli::parse(cli).has_conversation(),
        open_dialog: &|p| {
            fake.l(format!("open_dialog|{}", p.pid));
            dialogs.set(dialogs.get() + 1);
            match spec["open_dialog_later"].as_str() {
                Some(later) if dialogs.get() > 1 => later.to_string(),
                _ => reason.clone(),
            }
        },
        compact_command: &|cli| Cli::parse(cli).compact_command().map(String::from),
        has_jsonl: &|_, _| true,
        first_permission_mode: &|_| "auto".to_string(),
        prepare_input: &|cli, t| Cli::parse(cli).prepare_input(t).into_owned(),
        handover_message: &|l| {
            if l == "en" {
                "HO-EN".into()
            } else {
                "HO-TR".into()
            }
        },
    };
    let body = jv(&spec["body"]);
    let extra = body.get("extra").and_then(Json::as_str).unwrap_or("");
    let r: R<Json> = match spec["call"].as_str().unwrap() {
        "handover" => apply_handover(&ctx, &fake, &body, extra),
        "compact" => apply_compact(&ctx, &fake, &body),
        "downgrade" => {
            let d = &spec["direct"];
            let o = |k: &str| d[k].as_str();
            apply_handover_downgrades(
                &fake,
                o("name").unwrap(),
                o("cli").unwrap(),
                o("cwd").unwrap(),
                o("sid"),
                o("spawn_model"),
                o("spawn_effort"),
                d["pid"].as_u64().map(|p| p as u32),
                d["now"].as_f64(),
            )
            .map(|x| x.to_json())
        }
        o => panic!("call? {o}"),
    };
    let r = match r {
        Ok(j) => j,
        Err(e) => {
            let mut m = cops_state::Map::new();
            m.insert("raised".into(), Json::from(e.repr()));
            Json::Object(m)
        }
    };
    let mut m = cops_state::Map::new();
    m.insert("r".into(), r);
    m.insert(
        "log".into(),
        Json::Array(fake.log.borrow().iter().cloned().map(Json::from).collect()),
    );
    m.insert("t".into(), Json::Float(fake.t.get()));
    Json::Object(m)
}

// ---- Python tarafı ----

fn run_py(e: &Env, code: &str, stdin: &str) -> String {
    let py = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let prelude = "import sys, json, os\nsys.path.insert(0, sys.argv[1])\n";
    let mut child = Command::new("python3")
        .args(["-B", "-c", &format!("{prelude}{code}")])
        .arg(py)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("PYTHONHASHSEED", "0")
        .env("HOME", e.root.join("home"))
        .env("CLAUDEOPS_DIR", &e.state)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("PYTHONUSERBASE", userbase)
        .env("CLAUDEOPS_STORE_BACKEND", "files")
        .current_dir(&e.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("python3");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python hata:\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

fn oracle(spec: &Value, e: &Env) -> Json {
    Json::parse(run_py(e, PROBE, &spec.to_string()).trim_end()).unwrap()
}

// ---- vektörler ----

fn base() -> Value {
    json!({
        "call": "handover", "lang": "tr", "body": {"name": "acik"},
        "running": [["acik", "acik", 100, "/w", "claude", "claude-opus-5", "S1", "xhigh"]],
        "non_tmux": [], "open_dialog": "", "settings": {},
        "live_model": "claude-opus-5", "live_effort": "xhigh",
        "epoch": 7200, "model_sw": "done", "effort_sw": "done", "dismiss": null,
        "send": true, "submit": true, "nojsonl": [], "counts": [0],
        "direct": {"name": "acik", "cli": "claude", "cwd": "/w", "sid": "S1",
                   "spawn_model": "claude-opus-5", "spawn_effort": "xhigh", "pid": 100, "now": null}
    })
}

/// `base()` üstüne üst düzey anahtar yaması.
fn sp(patch: Value) -> Value {
    let mut b = base();
    for (k, v) in patch.as_object().unwrap() {
        b[k] = v.clone();
    }
    b
}

fn row(name: &str, base: &str, pid: u32, cwd: &str, cli: &str) -> Value {
    json!([name, base, pid, cwd, cli, "claude-opus-5", "S1", "xhigh"])
}

fn dg(patch: Value) -> Value {
    let mut d = base()["direct"].clone();
    for (k, v) in patch.as_object().unwrap() {
        d[k] = v.clone();
    }
    sp(json!({"call": "downgrade", "direct": d}))
}

fn vectors() -> Vec<(String, Value)> {
    let mut v: Vec<(String, Value)> = vec![];
    let mut add = |tag: &str, s: Value| v.push((tag.to_string(), s));
    // ---- handover: model kararı ----
    add("h-opus-soguk-tr", sp(json!({})));
    add("h-opus-soguk-en", sp(json!({"lang": "en"})));
    add(
        "h-extra",
        sp(json!({"body": {"name": "acik", "extra": "soru 1\nsoru 2"}})),
    );
    add("h-opus-sicak-model-korunur", sp(json!({"epoch": 100})));
    add("h-sinir-3299-sicak", sp(json!({"epoch": 3299})));
    add("h-sinir-3300-soguk", sp(json!({"epoch": 3300})));
    add("h-sinir-3301-soguk", sp(json!({"epoch": 3301})));
    add("h-gelecek-damga-sicak", sp(json!({"epoch": -50})));
    add("h-epoch-yok-bilinmiyor", sp(json!({"epoch": null})));
    add(
        "h-epoch-hata",
        sp(json!({"epoch": {"raise": "OSError: disk gitti"}})),
    );
    add(
        "h-epoch-hata-uzun-200-keser",
        sp(json!({"epoch": {"raise": format!("RuntimeError: {}", "ş".repeat(300))}})),
    );
    add(
        "h-onbellek-bilinci-kapali",
        sp(json!({"epoch": 100, "settings": {"handover_cache_aware": false}})),
    );
    add(
        "h-onbellek-bilinci-true",
        sp(json!({"epoch": 100, "settings": {"handover_cache_aware": true}})),
    );
    add(
        "h-onbellek-bilinci-sifir-hala-acik",
        sp(json!({"epoch": 100, "settings": {"handover_cache_aware": 0}})),
    );
    add(
        "h-onbellek-bilinci-null-acik",
        sp(json!({"epoch": 100, "settings": {"handover_cache_aware": null}})),
    );
    add(
        "h-model-sonnet-dokunma",
        sp(json!({"live_model": "claude-sonnet-5-5", "live_effort": "high"})),
    );
    add(
        "h-model-fable-soguk",
        sp(json!({"live_model": "claude-fable-5-1"})),
    );
    add(
        "h-model-fable-sicak",
        sp(json!({"live_model": "claude-fable-5-1", "epoch": 10})),
    );
    add(
        "h-model-haiku-dokunma",
        sp(json!({"live_model": "claude-haiku-4"})),
    );
    add(
        "h-model-bos-canli-yok-yedek-bos",
        sp(json!({
            "live_model": null,
            "running": [["acik", "acik", 100, "/w", "claude", null, "S1", "xhigh"]]})),
    );
    add(
        "h-model-canli-yok-yedek-opus",
        sp(json!({"live_model": null})),
    );
    add("h-model-meshgul", sp(json!({"model_sw": "busy"})));
    add("h-model-desteklenmiyor-none", sp(json!({"model_sw": null})));
    for o in [
        "draft",
        "dialog",
        "unreadable",
        "send_failed",
        "unconfirmed",
    ] {
        add(&format!("h-model-engel-{o}"), sp(json!({"model_sw": o})));
    }
    add(
        "h-model-engel-en",
        sp(json!({"model_sw": "draft", "lang": "en"})),
    );
    add(
        "h-model-engel-dismiss-done",
        sp(json!({"model_sw": "dialog", "dismiss": "done"})),
    );
    add(
        "h-model-gecis-istisna",
        sp(json!({"model_sw": {"raise": "RuntimeError: tmux olmu"}})),
    );
    add(
        "h-canli-model-istisna",
        sp(json!({"live_model": {"raise": "OSError: jsonl"}})),
    );
    // ---- handover: effort kararı ----
    add("h-effort-yok-esit", sp(json!({"live_effort": "high"})));
    add("h-effort-altinda-low", sp(json!({"live_effort": "low"})));
    add(
        "h-effort-altinda-medium",
        sp(json!({"live_effort": "medium"})),
    );
    add("h-effort-bilinmeyen", sp(json!({"live_effort": "weird"})));
    add("h-effort-max-high-e", sp(json!({"live_effort": "max"})));
    add(
        "h-effort-canli-yok-yedek-spawn",
        sp(json!({
            "live_effort": null,
            "running": [["acik", "acik", 100, "/w", "claude", "claude-opus-5", "S1", "max"]]})),
    );
    add(
        "h-effort-canli-yok-yedek-yok",
        sp(json!({
            "live_effort": null,
            "running": [["acik", "acik", 100, "/w", "claude", "claude-opus-5", "S1", null]]})),
    );
    add("h-effort-meshgul", sp(json!({"effort_sw": "busy"})));
    add(
        "h-effort-desteklenmiyor-none",
        sp(json!({"effort_sw": null})),
    );
    for o in [
        "draft",
        "dialog",
        "unreadable",
        "send_failed",
        "unconfirmed",
    ] {
        add(&format!("h-effort-engel-{o}"), sp(json!({"effort_sw": o})));
    }
    add(
        "h-effort-gecis-istisna-effort-error",
        sp(json!({"effort_sw": {"raise": "RuntimeError: tmux"}})),
    );
    add(
        "h-effort-canli-istisna-komut-oncesi",
        sp(json!({"live_effort": {"raise": "ValueError: bozuk"}})),
    );
    add(
        "h-effort-onbellek-bozulur-sonnet5",
        sp(json!({"live_model": "claude-sonnet-5", "epoch": 100, "live_effort": "max"})),
    );
    add(
        "h-effort-sonnet5-soguk-uygulanir",
        sp(json!({"live_model": "claude-sonnet-5", "epoch": 9000, "live_effort": "max"})),
    );
    add(
        "h-effort-sonnet55-sicak-uygulanir",
        sp(json!({"live_model": "claude-sonnet-5-5", "epoch": 100, "live_effort": "max"})),
    );
    add(
        "h-effort-opus4-sicak-onbellek-bozulur",
        sp(json!({"live_model": "claude-opus-4", "epoch": 100})),
    );
    add(
        "h-effort-opus5-sicak-model-korunur-effort-uygulanir",
        sp(json!({"live_model": "claude-opus-5", "epoch": 100})),
    );
    add(
        "h-effort-ayar-max-ustunde-degil",
        sp(json!({"settings": {"handover_effort": "max"}})),
    );
    add(
        "h-effort-ayar-xhigh",
        sp(json!({"settings": {"handover_effort": "xhigh"}, "live_effort": "max"})),
    );
    add(
        "h-effort-ayar-gecersiz-high",
        sp(json!({"settings": {"handover_effort": "bogus"}})),
    );
    add(
        "h-effort-ayar-dizge-degil",
        sp(json!({"settings": {"handover_effort": 5}})),
    );
    add(
        "h-effort-ayar-medium",
        sp(json!({"settings": {"handover_effort": "medium"}})),
    );
    // ---- handover: gönderim ----
    add("h-gonderim-yapistirma-yok", sp(json!({"send": false})));
    add("h-gonderim-submit-yok", sp(json!({"submit": false})));
    add(
        "h-gonderim-submit-yok-en",
        sp(json!({"submit": false, "lang": "en"})),
    );
    add(
        "h-dismiss-istisna",
        sp(json!({"dismiss": {"raise": "OSError: x"}})),
    );
    add(
        "h-dismiss-engelde-istisna",
        sp(json!({"model_sw": "draft", "dismiss": {"raise": "OSError: x"}})),
    );
    add(
        "h-dismiss-unconfirmed",
        sp(json!({"dismiss": "unconfirmed"})),
    );
    add(
        "h-sid-yok",
        sp(
            json!({"running": [["acik", "acik", 100, "/w", "claude", "claude-opus-5", null, "xhigh"]]}),
        ),
    );
    // ---- handover: kapılar ----
    add("h-calismiyor", sp(json!({"running": []})));
    add(
        "h-belirsiz",
        sp(json!({"running": [
            row("acik20261206", "acik", 101, "/w", "claude"),
            row("acik20261206_1", "acik", 102, "/w", "claude")]})),
    );
    add(
        "h-tek-taban-cozulur",
        sp(json!({"running": [row("acik20261206", "acik", 101, "/w", "claude")]})),
    );
    add(
        "h-exact-taban-reddedilir",
        sp(json!({
            "body": {"name": "acik", "exact": true},
            "running": [row("acik20261206", "acik", 101, "/w", "claude")]})),
    );
    add(
        "h-exact-tam-ad",
        sp(json!({"body": {"name": "acik", "exact": true}})),
    );
    add("h-tmux-degil", sp(json!({"non_tmux": [100]})));
    add(
        "h-tmux-degil-en",
        sp(json!({"non_tmux": [100], "lang": "en"})),
    );
    add(
        "h-konusma-yok-shell",
        sp(json!({"running": [row("acik", "acik", 100, "/w", "shell")]})),
    );
    add("h-soru-acik", sp(json!({"open_dialog": "session:x"})));
    add(
        "h-soru-acik-en",
        sp(json!({"open_dialog": "tmux:Do you want", "lang": "en"})),
    );
    // ---- handover: diğer cli'lar ----
    add(
        "h-codex",
        sp(json!({
            "running": [row("acik", "acik", 100, "/w", "codex")],
            "live_model": "gpt-6", "live_effort": "max"})),
    );
    add(
        "h-agy",
        sp(json!({"running": [row("acik", "acik", 100, "/w", "agy")]})),
    );
    add(
        "h-copilot",
        sp(json!({"running": [row("acik", "acik", 100, "/w", "copilot")]})),
    );
    add(
        "h-ucli-mesaj-tek-satir",
        sp(json!({
            "running": [row("acik", "acik", 100, "/w", "ucli")],
            "body": {"name": "acik", "extra": "bir\n\tiki   üç"}})),
    );
    add(
        "h-bilinmeyen-cli-claude-saglayici-ham-ad-sarmalamaz",
        sp(json!({"running": [row("acik", "acik", 100, "/w", "foo")]})),
    );
    // ---- gönderim kapısı: kilit, ekran, geçiş sırasında değişen ekran ----
    add("h-kilit-dolu", sp(json!({"busy": true})));
    add("h-kilit-dolu-en", sp(json!({"busy": true, "lang": "en"})));
    for code in ["secret_prompt", "question_open", "input_draft"] {
        add(&format!("h-ekran-{code}"), sp(json!({"pane": [code]})));
        add(
            &format!("h-ekran-gecisten-sonra-{code}"),
            sp(json!({"pane": ["", code]})),
        );
    }
    add(
        "h-taslak-gecis-yokken-sonradan",
        sp(
            json!({"pane": ["", "input_draft"], "live_model": "claude-sonnet-5-5", "live_effort": "high"}),
        ),
    );
    add(
        "h-diyalog-gecisten-sonra",
        sp(json!({"open_dialog_later": "session:x"})),
    );
    for (tag, patch) in [
        ("c-kilit-dolu", json!({"busy": true})),
        ("c-soru-acik", json!({"open_dialog": "session:x"})),
        ("c-ekran-taslak", json!({"pane": ["input_draft"]})),
        (
            "c-ekran-diyalog-en",
            json!({"pane": ["question_open"], "lang": "en"}),
        ),
        ("c-ekran-parola", json!({"pane": ["secret_prompt"]})),
    ] {
        let mut b = sp(json!({"call": "compact"}));
        for (k, v) in patch.as_object().unwrap() {
            b[k] = v.clone();
        }
        add(tag, b);
    }
    // ---- doğrudan apply_handover_downgrades ----
    add("d-opus-soguk", dg(json!({})));
    add("d-simdi-verilen-sicak", dg(json!({"now": 1_700_000_100.0})));
    add(
        "d-simdi-verilen-soguk",
        dg(json!({"now": 1_700_010_000.0, "spawn_model": "x"})),
    );
    add("d-pid-sid-yok", dg(json!({"pid": null, "sid": null})));
    add(
        "d-spawn-yok",
        dg(json!({"spawn_model": null, "spawn_effort": null, "pid": 5})),
    );
    add("d-codex", dg(json!({"cli": "codex"})));
    add("d-shell", dg(json!({"cli": "shell"})));
    add("d-ucli", dg(json!({"cli": "ucli"})));
    add("d-engel-model", {
        let mut s = dg(json!({}));
        s["model_sw"] = json!("unconfirmed");
        s
    });
    // ---- compact ----
    let c = |patch: Value| {
        let mut b = sp(json!({"call": "compact"}));
        for (k, v) in patch.as_object().unwrap() {
            b[k] = v.clone();
        }
        b
    };
    add("c-aninda-biter", c(json!({"counts": [0, 1]})));
    add("c-taban-sifir-degil", c(json!({"counts": [4, 4, 4, 5]})));
    add("c-bes-yoklamada", c(json!({"counts": [3, 3, 3, 3, 3, 4]})));
    add("c-sinirda-90-yoklama-biter", {
        let mut counts = vec![json!(0); 90];
        counts.push(json!(1));
        c(json!({"counts": counts}))
    });
    add("c-91-yoklama-zaman-asimi", {
        let mut counts = vec![json!(0); 91];
        counts.push(json!(1));
        c(json!({"counts": counts}))
    });
    add("c-zaman-asimi-tr", c(json!({"counts": [2]})));
    add("c-zaman-asimi-en", c(json!({"counts": [2], "lang": "en"})));
    add("c-sayi-azalir-zaman-asimi", c(json!({"counts": [5, 4]})));
    add("c-gonderilemedi", c(json!({"send": false})));
    add(
        "c-gonderilemedi-en",
        c(json!({"send": false, "lang": "en"})),
    );
    add("c-jsonl-yok-fleet-cwd", c(json!({"nojsonl": ["/tmp"]})));
    add(
        "c-jsonl-yok-canli-cwd",
        c(json!({
            "running": [row("yeni", "yeni", 100, "/w", "claude")],
            "nojsonl": ["/w"]})),
    );
    add(
        "c-fleet-yok-canli-cwd-kullanilir",
        c(json!({
            "body": {"name": "yeni"},
            "running": [row("yeni", "yeni", 100, "/w", "claude")],
            "counts": [0, 1]})),
    );
    add(
        "c-fleet-cli-codex-desteklenmiyor",
        c(json!({
            "body": {"name": "kapali"},
            "running": [row("kapali", "kapali", 100, "/w", "claude")]})),
    );
    add(
        "c-canli-codex-fleet-yok-desteklenmiyor",
        c(json!({
            "body": {"name": "yeni"},
            "running": [row("yeni", "yeni", 100, "/w", "codex")]})),
    );
    add(
        "c-desteklenmiyor-en",
        c(json!({
            "body": {"name": "yeni"}, "lang": "en",
            "running": [row("yeni", "yeni", 100, "/w", "codex")]})),
    );
    add("c-calismiyor", c(json!({"running": []})));
    add(
        "c-belirsiz",
        c(json!({"running": [
            row("acik20261206", "acik", 101, "/w", "claude"),
            row("acik20261206_1", "acik", 102, "/w", "claude")]})),
    );
    add(
        "c-tek-taban-cozulur",
        c(json!({
            "running": [row("acik20261206", "acik", 101, "/w", "claude")],
            "counts": [0, 1]})),
    );
    add(
        "c-sid-yok",
        c(json!({
            "running": [["acik", "acik", 100, "/w", "claude", "claude-opus-5", null, "xhigh"]],
            "counts": [0, 1]})),
    );
    v
}

#[test]
fn handover_compact_apply_matches_python() {
    let all = vectors();
    assert!(all.len() >= 80, "en az 80 vektör ({})", all.len());
    // Mutasyon koşuları için: `PARITY_FILTER=a,b` yalnız etiketi bu parçalardan birini içeren vektörleri koşar.
    let filter: Vec<String> = std::env::var("PARITY_FILTER")
        .map(|f| f.split(',').map(String::from).collect())
        .unwrap_or_default();
    let mut bad = Vec::new();
    for (tag, spec) in &all {
        if !filter.is_empty() && !filter.iter().any(|f| tag.contains(f.as_str())) {
            continue;
        }
        let e = Env::new();
        setup(&e);
        let want = oracle(spec, &e);
        let got = rust_side(spec, &e);
        if got.to_compact() != want.to_compact() {
            bad.push(format!(
                "{tag}:\n  rust   {}\n  python {}",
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

/// Kehanet gerçekten bir şey sınıyor mu: birkaç vektörün Python çıktısı beklenen biçimde (yanlış/boş kehanet koruması).
#[test]
fn oracle_sanity() {
    let by = |tag: &str| {
        let (_, s) = vectors().into_iter().find(|(t, _)| t == tag).unwrap();
        let e = Env::new();
        setup(&e);
        oracle(&s, &e)
    };
    let log = |j: &Json| -> Vec<String> {
        j.get("log")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .filter_map(|l| l.as_str().map(String::from))
            .collect()
    };
    let cold = by("h-opus-soguk-tr");
    assert_eq!(cold.get("r").unwrap().get("ok"), Some(&Json::Bool(true)));
    let l = log(&cold);
    assert!(l.contains(&"model_sw|acik|sonnet".to_string()));
    assert!(l.contains(&"effort_sw|acik|high".to_string()));
    assert_eq!(l.first().map(String::as_str), Some("tmux_backed|100"));
    // kilit son adımdan sonra bırakılır
    assert_eq!(
        &l[l.len() - 2..],
        ["diag|handover_done|name=\"acik\"", "unlock|acik"]
    );
    let warm = by("h-opus-sicak-model-korunur");
    assert!(!log(&warm).iter().any(|x| x.starts_with("model_sw|")));
    assert!(log(&warm).iter().any(|x| x.contains("cache_warm")));
    let blocked = by("h-model-engel-draft");
    assert_eq!(
        blocked.get("r").unwrap().get("code").and_then(Json::as_str),
        Some("handover_switch_blocked")
    );
    assert!(!log(&blocked).iter().any(|x| x.starts_with("send|")));
    let timeout = by("c-zaman-asimi-tr");
    assert_eq!(
        timeout.get("r").unwrap().get("code").and_then(Json::as_str),
        Some("compact_timeout")
    );
    assert_eq!(log(&timeout).iter().filter(|x| *x == "sleep|2").count(), 90);
    assert_eq!(timeout.get("t"), Some(&Json::Float(180.0)));
}

// ---- birim testleri ----

/// `_count_compact_summaries` doğrudan: gerçek dosyalarla Python ile aynı sayı (geçersiz bayt atılır, yok/dizin = 0).
#[test]
fn count_compact_summaries_matches_python() {
    let e = Env::new();
    let dir = e.root.join("c");
    std::fs::create_dir_all(dir.join("klasor.jsonl")).unwrap();
    let needle = "\"isCompactSummary\":true";
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("bos.jsonl", vec![]),
        ("bir.jsonl", format!("{{{needle}}}\n").into_bytes()),
        (
            "uc.jsonl",
            format!("{needle}\n{needle}x{needle}\n\"isCompactSummary\":false\n").into_bytes(),
        ),
        (
            "ortusen.jsonl",
            format!("{needle}{needle}{needle}").into_bytes(),
        ),
        (
            "bozuk-bayt.jsonl",
            [
                needle.as_bytes(),
                b"\xff\xfe",
                needle.as_bytes(),
                b"\n\"isCompact\xffSummary\":true\n",
            ]
            .concat(),
        ),
        ("kesik-utf8.jsonl", [needle.as_bytes(), b"\xc3"].concat()),
        (
            "bosluklu.jsonl",
            "\"isCompactSummary\": true\n".to_string().into_bytes(),
        ),
    ];
    let mut paths: Vec<String> = vec![];
    for (n, b) in &files {
        let p = dir.join(n);
        std::fs::write(&p, b).unwrap();
        paths.push(p.to_string_lossy().into_owned());
    }
    paths.push(dir.join("yok.jsonl").to_string_lossy().into_owned());
    paths.push(dir.join("klasor.jsonl").to_string_lossy().into_owned());
    let out = run_py(
        &e,
        "import pathlib\nfrom claudeops.commands import web as w\n\
         print(json.dumps([w._count_compact_summaries(pathlib.Path(p)) for p in json.loads(sys.stdin.read())]))",
        &serde_json::to_string(&paths).unwrap(),
    );
    let want: Vec<usize> = serde_json::from_str(out.trim()).unwrap();
    let got: Vec<usize> = paths
        .iter()
        .map(|p| count_compact_summaries(std::path::Path::new(p)))
        .collect();
    assert_eq!(got, want, "{paths:?}");
    assert_eq!(want[2], 3);
    assert_eq!(want[3], 3);
}

/// `send_gate`: ekran kararı ve kilit yolu Python ile aynı; Rust'ın tuttuğu kilidi Python (web) alamaz, bırakınca alır.
#[test]
fn send_gate_matches_python() {
    use cops_ep_session::send_gate::{lock_path, screen_refusal, try_lock};
    let e = Env::new();
    let names = ["acik", "a b/ç", "..", "x%y:1", &"u".repeat(300)];
    let screens_py = "sys.path.insert(0, os.path.join(sys.argv[1], 'tests'))\n\
        import tui_screens as t, test_send_gate as g\n\
        from claudeops import send_gate as s\n\
        screens = [t.IDLE, t.SUGGESTION, t.DRAFT, t.BUSY, t.DIALOG, t.EFFORT, t.PERMISSION, g.ASK, g.ASK_UNDER_RULE,\n\
                   t.box('[Pasted text #1]'), t.box('a\\nb'), t.box('', history='1. a\\n2. b'), 'bash$ ls', '']\n\
        print(json.dumps({'screens': [[x, s.screen_refusal(x)] for x in screens],\n\
                          'paths': [s.lock_path(n) for n in json.loads(sys.stdin.read())]}))";
    let out = run_py(&e, screens_py, &serde_json::to_string(&names).unwrap());
    let want: Value = serde_json::from_str(out.trim()).unwrap();
    let rows = want["screens"].as_array().unwrap();
    for row in rows {
        let screen = row[0].as_str().unwrap();
        assert_eq!(
            screen_refusal(screen),
            row[1].as_str().unwrap(),
            "{screen:?}"
        );
    }
    for code in ["", "input_draft", "question_open"] {
        assert!(rows.iter().any(|r| r[1] == code), "vektör eksik: {code}");
    }
    let state = e.state.clone();
    let dir = std::path::Path::new(&state);
    for (name, path) in names.iter().zip(want["paths"].as_array().unwrap()) {
        assert_eq!(lock_path(dir, name).to_str(), path.as_str(), "{name}");
    }
    let take =
        "from claudeops import send_gate as s\nwith s.send_lock('acik') as got:\n    print(got)";
    let held = try_lock(dir, "acik").expect("boş kilit");
    assert!(try_lock(dir, "acik").is_none(), "ikinci Rust çağrısı");
    assert_eq!(run_py(&e, take, "").trim(), "False");
    drop(held);
    assert_eq!(run_py(&e, take, "").trim(), "True");
}

/// Bilinçli fark (modül başlığı): maske kaynaklı komut reddi `blocked` metnine `mask_unknown`/`masked` olarak girer
/// (Python hep `send_failed`). Mesaj yine GÖNDERİLMEZ ve diyalog kapatma denenir.
#[test]
fn mask_refusal_blocks_with_mask_reason() {
    for (err, text) in [
        (PaneSendError::MaskUnknown, "mask_unknown"),
        (PaneSendError::Masked, "masked"),
    ] {
        let e = Env::new();
        setup(&e);
        let spec = sp(json!({"model_sw": "send_failed"}));
        // sahte `send_failed` yerine maske hatası dönen port
        struct M(Fake, PaneSendError);
        impl HandoverIo for M {
            fn wall(&self) -> f64 {
                self.0.wall()
            }
            fn monotonic(&self) -> f64 {
                self.0.monotonic()
            }
            fn sleep(&self, s: f64) {
                self.0.sleep(s)
            }
            fn diag(&self, ev: &str, f: Vec<(&'static str, Value)>) {
                self.0.diag(ev, f)
            }
            fn session_facts(&self, p: &Proc) -> SessionFacts {
                self.0.session_facts(p)
            }
            fn setting(&self, k: &str) -> Json {
                self.0.setting(k)
            }
            fn preserve_defaults(&self) -> Box<dyn Guard + '_> {
                self.0.preserve_defaults()
            }
            fn live_model(
                &self,
                a: &str,
                b: &str,
                c: Option<&str>,
                d: &str,
                p: Option<u32>,
            ) -> R<String> {
                self.0.live_model(a, b, c, d, p)
            }
            fn live_effort(
                &self,
                a: &str,
                b: &str,
                c: Option<&str>,
                d: &str,
                p: Option<u32>,
            ) -> R<String> {
                self.0.live_effort(a, b, c, d, p)
            }
            fn last_request_epoch(
                &self,
                a: &str,
                b: &str,
                c: Option<&str>,
                p: Option<u32>,
            ) -> R<Option<f64>> {
                self.0.last_request_epoch(a, b, c, p)
            }
            fn apply_model_switch(&self, n: &str, t: &str) -> R<SwitchOutcome> {
                self.0.l(format!("model_sw|{n}|{t}"));
                Ok(SwitchOutcome::SendFailed(self.1))
            }
            fn apply_effort_switch(&self, n: &str, t: &str) -> R<SwitchOutcome> {
                self.0.apply_effort_switch(n, t)
            }
            fn dismiss_stray_dialog(&self, n: &str) -> R<DismissOutcome> {
                self.0.dismiss_stray_dialog(n)
            }
            fn send_keys(&self, n: &str, t: &str, s: f64) -> bool {
                self.0.send_keys(n, t, s)
            }
            fn submit_pending(&self, n: &str, t: &str) -> bool {
                self.0.submit_pending(n, t)
            }
            fn jsonl_path(&self, c: &str, s: Option<&str>) -> Option<String> {
                self.0.jsonl_path(c, s)
            }
            fn count_compact_summaries(&self, p: &str) -> usize {
                self.0.count_compact_summaries(p)
            }
            fn send_lock(&self, n: &str) -> Option<Box<dyn Guard + '_>> {
                self.0.send_lock(n)
            }
            fn pane_refusal(&self, n: &str, c: &str) -> &'static str {
                self.0.pane_refusal(n, c)
            }
        }
        let io = M(Fake::new(spec), err);
        let r = apply_handover_downgrades(
            &io,
            "acik",
            "claude",
            "/w",
            Some("S1"),
            Some("claude-opus-5"),
            Some("xhigh"),
            Some(100),
            None,
        )
        .unwrap();
        assert_eq!(r.blocked, format!("model:{text}"));
        assert!(io.0.log.borrow().iter().any(|l| l == "preserved_end"));
    }
}

/// Tutamaç hata yolunda da düşer (Python `with` bloğu istisnayla çıkar): `preserved_end` hata dönüşünden ÖNCE günlükte.
#[test]
fn guard_released_on_error_path() {
    let e = Env::new();
    setup(&e);
    let spec = sp(json!({"model_sw": {"raise": "RuntimeError: x"}}));
    let fake = Fake::new(spec);
    let r = apply_handover_downgrades(
        &fake,
        "acik",
        "claude",
        "/w",
        Some("S1"),
        Some("m"),
        None,
        Some(1),
        None,
    );
    assert!(r.is_err());
    let l = fake.log.borrow();
    assert_eq!(l.first().map(String::as_str), Some("preserved_begin"));
    assert_eq!(l.last().map(String::as_str), Some("preserved_end"));
}
