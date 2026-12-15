//! D6 parite: tick yan işleri (`Side`) ve `review_store.py` karşılıkları, Python kehanetiyle (`parity/side_golden.py` ->
//! `fixtures/side.json`) bire bir. Git: GERÇEK geçici depolar + BARE yerel uzaklar (file://), `gh`/`glab` SAHTE ikili (PATH yalnız
//! geçici `bin/`); ağ yok (`GIT_ALLOW_PROTOCOL=file`), gerçek uzağa push YOK, proje deposuna git yazımı YOK. Karşılaştırılan: dönüşler,
//! `log_event`/bildirim/export/okuyucu çağrıları, `findings.json`, `state.json`, durum+depo ağacı, git çıktıları (commit karmaları dahil:
//! aynı ağaç + ileti + sabit yazar/tarih = aynı karma), çağrı günlüğü (git/gh/glab argv çoklu kümesi).
mod common;
use common::{same, SERIAL};
use cops_periodic::chat_backup::redact as chat_redact;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::gitrun::{Exec, ExecOut, RealExec};
use cops_review_run::revstore::{self, VisCache};
use cops_review_run::side::{
    body_sensitive, export_sensitive, is_sensitive, redacted_row, Side, SideCfg, SideHost,
    VerdictReader,
};
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/side.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/side.json")).unwrap()
}

fn to_j(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

fn from_j(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

fn sv(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// Python `norm`: kök yolu ve ortadan kesilmiş kök parçaları `@ROOT@`; `would`/`held` listeleri sıralı.
fn norm(v: &Value, root: &str) -> Value {
    static RX: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"[A-Za-z0-9_/.\-]*cops-parity-[A-Za-z0-9_]{8}").unwrap()
    });
    match v {
        Value::String(t) => {
            let mut x = RX
                .replace_all(&t.replace(root, "@ROOT@"), "@ROOT@")
                .into_owned();
            for (k, v) in tokens() {
                x = x.replace(&v, k);
            }
            Value::String(x)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| norm(x, root)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    let n = norm(x, root);
                    let n = match (k.as_str(), &n) {
                        ("would" | "held", Value::Array(a)) => {
                            let mut a = a.clone();
                            a.sort_by_key(|x| x.to_string());
                            Value::Array(a)
                        }
                        _ => n,
                    };
                    (k.clone(), n)
                })
                .collect(),
        ),
        x => x.clone(),
    }
}

/// Sahte sırlar fixture'a girmez: yer tutucu -> değer (Python `TOKENS` ile AYNI sıra).
fn tokens() -> [(&'static str, String); 4] {
    [
        (
            "@SK@",
            ["sk-ant-api03-", "Zq7Wv9Rt3Yp5Lm8Kd2", "Nb4Xc6"].concat(),
        ),
        ("@PW@", format!("{}xx", "Hunter2".repeat(3))),
        ("@PWL@", "hunter2".repeat(3)),
        ("@TK@", ["Zq7Wv9Rt3Yp5", "Lm8Kd2"].concat()),
    ]
}

fn sub(v: &Value, root: &str) -> Value {
    match v {
        Value::String(t) => Value::String(subs(t, root)),
        Value::Array(a) => Value::Array(a.iter().map(|x| sub(x, root)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (subs(k, root), sub(x, root)))
                .collect(),
        ),
        x => x.clone(),
    }
}

fn subs(t: &str, root: &str) -> String {
    let mut x = t.replace("@ROOT@", root);
    for (k, v) in tokens() {
        x = x.replace(k, &v);
    }
    x
}

// ───────────────────────── betikli Exec (görünürlük/dest_guard vektörleri) ─────────────────────────────────────────

struct ScriptExec {
    script: HashMap<String, Value>,
    calls: Mutex<Vec<Value>>,
}

impl Exec for ScriptExec {
    fn exec(&self, argv: &[String], timeout: Duration) -> ExecOut {
        self.calls
            .lock()
            .unwrap()
            .push(json!([argv, timeout.as_secs_f64()]));
        let key = argv.join(" ");
        let none = json!({"rc": 128, "err": "unscripted"});
        let s = self.script.get(&key).unwrap_or(&none);
        if s.get("timeout").is_some() {
            return ExecOut::Timeout;
        }
        if s.get("oserror").is_some() {
            return ExecOut::OsError;
        }
        ExecOut::Done {
            code: s.get("rc").and_then(Value::as_i64).unwrap_or(0) as i32,
            stdout: s.get("out").and_then(Value::as_str).unwrap_or("").into(),
            stderr: s.get("err").and_then(Value::as_str).unwrap_or("").into(),
        }
    }
}

fn new_root(fx: &Value) -> tempfile::TempDir {
    // Python `mkdtemp(prefix="cops-parity-")` ile AYNI uzunlukta kök (`out[-200:]` kesimi yola bağlı)
    let t = tempfile::Builder::new()
        .prefix("cops-parity-")
        .rand_bytes(8)
        .tempdir()
        .unwrap();
    let want = fx["root_len"].as_u64().unwrap() as usize;
    assert_eq!(
        t.path().to_str().unwrap().len(),
        want,
        "kök yol uzunluğu Python kehanetiyle aynı olmalı (TMPDIR değişmiş mi?)"
    );
    t
}

fn run_direct(v: &Value) {
    let name = sv(&v["name"]);
    let calls = v["in"]["calls"].as_array().unwrap();
    let want = v["py"]["res"].as_array().unwrap();
    for (c, w) in calls.iter().zip(want) {
        let c = &sub(c, "");
        let fnn = sv(&c[0]);
        let a = &c[1];
        let got: Value = match fnn {
            "parse_remote" => {
                let (h, s) = revstore::parse_remote(sv(a));
                json!([h, s])
            }
            "scan_text" => {
                let scan = |t: &str| cops_review_run::side::mask(t);
                json!(revstore::scan_text(sv(a), sv(&c[2]), &scan))
            }
            "is_fable_path" => json!(revstore::is_fable_path(sv(a))),
            "severity_counts" => {
                let m = revstore::severity_counts(sv(a));
                json!(m)
            }
            "is_sensitive" | "body_sensitive" | "export_sensitive" => {
                let Json::Object(m) = to_j(a) else { panic!() };
                json!(match fnn {
                    "is_sensitive" => is_sensitive(&m),
                    "body_sensitive" => body_sensitive(&m),
                    _ => export_sensitive(&m),
                })
            }
            "redacted_row" => {
                let Json::Object(m) = to_j(a) else { panic!() };
                match redacted_row(&m, sv(&c[2])) {
                    Some(r) => from_j(&Json::Object(r)),
                    None => Value::Null,
                }
            }
            other => panic!("{name}: bilinmeyen {other}"),
        };
        assert!(same(&got, w), "{name}: {c}\n got {got}\nwant {w}");
    }
}

fn run_vis(v: &Value, fx: &Value) {
    let name = sv(&v["name"]);
    let t = new_root(fx);
    let root = t.path().to_str().unwrap().to_string();
    for d in v["in"]["dirs"].as_array().unwrap() {
        std::fs::create_dir_all(subs(sv(d), &root)).unwrap();
    }
    let script: HashMap<String, Value> = v["in"]["script"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, x)| (subs(k, &root), sub(x, &root)))
        .collect();
    let ex = ScriptExec {
        script,
        calls: Mutex::new(vec![]),
    };
    let cache = VisCache::new();
    for (st, want) in v["in"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .zip(v["py"]["steps"].as_array().unwrap())
    {
        let now = st
            .get("now")
            .and_then(Value::as_f64)
            .unwrap_or(fx["now"].as_f64().unwrap());
        let args: Vec<String> = st
            .get("args")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|x| subs(sv(x), &root)).collect())
            .unwrap_or_default();
        let before = ex.calls.lock().unwrap().len();
        let ret: Value = match sv(&st["fn"]) {
            "remote_visibility" => json!(revstore::remote_visibility(&args[0], &args[1], &ex)),
            "repo_visibility" => json!(revstore::repo_visibility(&args[0], &ex, &cache, now)),
            "gitdir_visibility" => json!(revstore::gitdir_visibility(&args[0], &ex)),
            "dest_guard" => {
                let (ok, why) = revstore::dest_guard(&args[0], &ex, &cache, now);
                json!([ok, why])
            }
            "cache_len" => json!(cache.len()),
            "cache_clear" => {
                cache.clear();
                Value::Null
            }
            o => panic!("{o}"),
        };
        let calls = Value::Array(ex.calls.lock().unwrap()[before..].to_vec());
        let got = json!({"ret": norm(&ret, &root), "calls": norm(&calls, &root)});
        assert!(same(&got, want), "{name}: {st}\n got {got}\nwant {want}");
    }
}

fn run_fable(v: &Value, fx: &Value) {
    let name = sv(&v["name"]);
    let t = new_root(fx);
    let root = t.path().join("store").join("reviews");
    std::fs::create_dir_all(&root).unwrap();
    for (rel, txt) in v["in"]["files"].as_object().unwrap() {
        write(&root.join(rel), sv(txt));
    }
    let r = root.to_str().unwrap();
    for (st, want) in v["in"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .zip(v["py"]["res"].as_array().unwrap())
    {
        let got = match sv(&st["fn"]) {
            "fable_reports" => json!(revstore::fable_reports(r)
                .iter()
                .map(|x| json!({"rel": x.rel, "project": x.project, "model": x.model, "effort": x.effort, "ts": x.ts}))
                .collect::<Vec<_>>()),
            "build_fable_index" => json!(revstore::build_fable_index(
                r,
                st.get("previous").and_then(Value::as_str).unwrap_or("")
            )),
            "write_fable_index" => json!(revstore::write_fable_index(r).unwrap()),
            "read_index" => match std::fs::read_to_string(root.join(revstore::FABLE_INDEX)) {
                Ok(t) => json!(t),
                Err(_) => Value::Null,
            },
            "write" => {
                write(&root.join(sv(&st["path"])), sv(&st["text"]));
                Value::Null
            }
            "mark_read" => {
                let p = root.join(revstore::FABLE_INDEX);
                let t = std::fs::read_to_string(&p).unwrap();
                write(&p, &t.replacen("- [ ] ", "- [x] ", 1));
                Value::Null
            }
            o => panic!("{o}"),
        };
        assert!(same(&got, want), "{name}: {st}\n got {got}\nwant {want}");
    }
}

fn write(p: &Path, text: &str) {
    use std::io::Write;
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let mut f = std::fs::File::create(p).unwrap();
    f.write_all(text.as_bytes()).unwrap();
    f.sync_all().unwrap();
}

// ───────────────────────── dünya vektörleri ───────────────────────────────────────────────────────────────────────

struct Reader {
    map: HashMap<String, Option<(String, String)>>,
    reads: Arc<Mutex<Vec<String>>>,
}

impl VerdictReader for Reader {
    fn read(&self, project: &str) -> Option<(String, String)> {
        self.reads.lock().unwrap().push(project.to_string());
        self.map.get(project).cloned().flatten()
    }
}

#[derive(Default)]
struct Rec {
    events: Vec<Value>,
    notify: Vec<Value>,
    export: Vec<Value>,
}

struct Host {
    rec: Mutex<Rec>,
    reader: Option<Reader>,
    remote: Result<HashSet<String>, ()>,
    notify_q: Mutex<Vec<Value>>,
    export_tab: HashMap<String, Value>,
    exec: RealExec,
}

impl SideHost for Host {
    fn log_event(&self, _root: &str, event: &str, fields: Vec<(String, Json)>) {
        let mut m = Map::new();
        for (k, v) in fields {
            m.insert(k, v);
        }
        self.rec
            .lock()
            .unwrap()
            .events
            .push(json!([event, from_j(&Json::Object(m))]));
    }
    fn notify_phone(&self, text: &str, title: Option<&str>) -> Result<bool, String> {
        self.rec.lock().unwrap().notify.push(json!([text, title]));
        let mut q = self.notify_q.lock().unwrap();
        let r = if q.is_empty() {
            json!(true)
        } else {
            q.remove(0)
        };
        match r {
            Value::String(s) if s == "raise" => Err("RuntimeError('ntfy boom')".into()),
            Value::Bool(b) => Ok(b),
            o => panic!("{o}"),
        }
    }
    fn verdict_reader(&self) -> Option<&dyn VerdictReader> {
        self.reader.as_ref().map(|r| r as &dyn VerdictReader)
    }
    fn remote_projects(&self) -> Result<HashSet<String>, String> {
        self.remote
            .clone()
            .map_err(|()| "RuntimeError('own boom')".to_string())
    }
    fn export_local(
        &self,
        project: &str,
        fname: &str,
        now: f64,
        by: &str,
        states: &[&str],
    ) -> Result<Json, String> {
        self.rec
            .lock()
            .unwrap()
            .export
            .push(json!([project, fname, now, by, states]));
        let none = json!({"ok": false});
        let r = self
            .export_tab
            .get(&format!("{project}|{fname}"))
            .unwrap_or(&none);
        if let Some(m) = r.get("raise").and_then(Value::as_str) {
            return Err(format!("RuntimeError('{m}')"));
        }
        Ok(to_j(r))
    }
    fn mask_chat(&self, text: &str) -> Option<String> {
        chat_redact(text).ok().map(|r| r.0)
    }
    fn exec(&self) -> &dyn Exec {
        &self.exec
    }
}

struct Env {
    root: String,
    bin: PathBuf,
    git_env: Vec<(String, String)>,
}

impl Env {
    /// `sh()`: Python `subprocess.run(argv, env=os.environ)`; ortam yalnız PATH/LANG/TZ/HOME + GIT_*.
    fn sh(&self, argv: &Value) -> Value {
        let argv: Vec<String> = argv
            .as_array()
            .unwrap()
            .iter()
            .map(|a| subs(sv(a), &self.root))
            .collect();
        let bin = self.bin.to_str().unwrap();
        let prog = self.bin.join(&argv[0]);
        let prog = if prog.exists() {
            prog
        } else {
            PathBuf::from(&argv[0])
        };
        let mut cmd = std::process::Command::new(prog);
        cmd.args(&argv[1..])
            .env_clear()
            .env("PATH", bin)
            .env("LANG", "C.UTF-8")
            .env("TZ", "UTC")
            .env("HOME", format!("{}/home", self.root))
            .current_dir(&self.root);
        for (k, v) in &self.git_env {
            cmd.env(k, v);
        }
        let o = cmd.output().unwrap();
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        json!([
            o.status.code().unwrap_or(-1),
            norm(&json!(out.trim()), &self.root)
        ])
    }
}

fn find_git() -> String {
    ["/usr/bin/git", "/bin/git", "/usr/local/bin/git"]
        .iter()
        .find(|p| Path::new(p).exists())
        .expect("git yok")
        .to_string()
}

fn install_bin(fx: &Value, bin: &Path, vis: &Value) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin.join("vis")).unwrap();
    for (tool, body) in fx["bin_scripts"].as_object().unwrap() {
        let body = sv(body)
            .replace("@BIN@", bin.to_str().unwrap())
            .replace("@GIT@", &find_git());
        let p = bin.join(tool);
        write(&p, &body);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for (key, v) in vis.as_object().unwrap() {
        let (tool, slug) = key.split_once(':').unwrap();
        let base = bin
            .join("vis")
            .join(format!("{tool}_{}", slug.replace('/', "_")));
        for (ext, k) in [("out", "out"), ("err", "err")] {
            if let Some(t) = v.get(k).and_then(Value::as_str) {
                write(&PathBuf::from(format!("{}.{ext}", base.display())), t);
            }
        }
        if let Some(rc) = v.get("rc") {
            write(
                &PathBuf::from(format!("{}.rc", base.display())),
                &rc.to_string(),
            );
        }
    }
}

fn calls_log(bin: &Path, root: &str) -> Value {
    let text = std::fs::read_to_string(bin.join("calls.log")).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for ln in text.lines() {
        let parts: Vec<String> = ln.split('\x1f').map(str::to_string).collect();
        let mut argv = parts.clone();
        if parts[0] == "git" {
            if let Some(i) = parts.iter().rposition(|p| p == "--") {
                let any = ["add", "commit", "reset"]
                    .iter()
                    .any(|p| parts.iter().any(|q| q == p));
                if ["-f", "-q", "--only", "--"].contains(&parts[i - 1].as_str()) || any {
                    let mut tail: Vec<String> = parts[i + 1..].to_vec();
                    tail.sort();
                    argv = parts[..=i].to_vec();
                    argv.extend(tail);
                }
            }
        }
        out.push(
            norm(&json!(argv.join(" ")), root)
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    out.sort();
    json!(out)
}

fn tree_snapshot(root: &Path) -> Value {
    let mut out = serde_json::Map::new();
    for base in ["state/steward", "store", "tbd", "proj"] {
        walk(root, &root.join(base), &mut out);
    }
    Value::Object(out)
}

fn walk(root: &Path, dir: &Path, out: &mut serde_json::Map<String, Value>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut es: Vec<_> = rd.flatten().collect();
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let ft = e.file_type().unwrap();
        if ft.is_dir() {
            if name != ".git" {
                walk(root, &p, out);
            }
            continue;
        }
        if [".lock", "log.jsonl", "findings.json", "state.json"].contains(&name.as_str())
            || name.ends_with(".corrupt")
        {
            continue;
        }
        let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
        if ft.is_symlink() {
            out.insert(
                rel,
                json!(format!("-> {}", std::fs::read_link(&p).unwrap().display())),
            );
        } else {
            out.insert(
                rel,
                json!(String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned()),
            );
        }
    }
}

fn cfg_of(c: &Value) -> SideCfg {
    SideCfg {
        review_auto_approve: c["review_auto_approve"].as_i64().unwrap(),
        review_before_tbd_dir: sv(&c["review_before_tbd_dir"]).into(),
        review_store_dir: sv(&c["review_store_dir"]).into(),
        review_store_commit: c["review_store_commit"].as_bool().unwrap(),
        review_store_git_dir: sv(&c["review_store_git_dir"]).into(),
        review_auto_export: c["review_auto_export"].as_bool().unwrap(),
    }
}

fn strs(v: &[String]) -> Value {
    json!(v)
}

fn run_world(v: &Value, fx: &Value) {
    let name = sv(&v["name"]);
    let t = new_root(fx);
    let root = t.path().to_str().unwrap().to_string();
    let spec = sub(&v["in"], &root);
    let bin = t.path().join("bin");
    std::fs::create_dir_all(t.path().join("home")).unwrap();
    install_bin(fx, &bin, &spec["vis"]);
    let steward = t.path().join("state/steward");
    std::fs::create_dir_all(&steward).unwrap();
    if !spec["findings"].is_null() {
        write(
            &steward.join("findings.json"),
            &serde_json::to_string_pretty(&spec["findings"]).unwrap(),
        );
    }
    if !spec["state"].is_null() {
        write(&steward.join("state.json"), &spec["state"].to_string());
    }
    for (rel, txt) in spec["files"].as_object().unwrap() {
        write(&t.path().join(rel), sv(txt));
    }
    let mut git_env: Vec<(String, String)> = fx["git_env"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, x)| (k.clone(), sv(x).to_string()))
        .collect();
    git_env.push((
        "GIT_CEILING_DIRECTORIES".into(),
        t.path().parent().unwrap().to_str().unwrap().into(),
    ));
    let env = Env {
        root: root.clone(),
        bin: bin.clone(),
        git_env: git_env.clone(),
    };
    for c in spec["setup"].as_array().unwrap() {
        let r = env.sh(c);
        assert_eq!(r[0], 0, "{name}: kurulum {c}: {r}");
    }
    std::fs::write(bin.join("calls.log"), "").unwrap();
    let h = &spec["hooks"];
    let reads = Arc::new(Mutex::new(Vec::<String>::new()));
    let reader = h.get("reader").filter(|r| !r.is_null()).map(|r| Reader {
        map: r
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, x)| {
                (
                    k.clone(),
                    x.as_array()
                        .map(|a| (sv(&a[0]).to_string(), sv(&a[1]).to_string())),
                )
            })
            .collect(),
        reads: reads.clone(),
    });
    let remote = match h.get("remote") {
        Some(Value::String(_)) => Err(()),
        Some(Value::Array(a)) => Ok(a.iter().map(|x| sv(x).to_string()).collect()),
        _ => Ok(HashSet::new()),
    };
    let mut ex_env = vec![
        ("HOME".to_string(), format!("{root}/home")),
        ("TZ".to_string(), "UTC".to_string()),
    ];
    ex_env.extend(git_env);
    let host = Arc::new(Host {
        rec: Mutex::default(),
        reader,
        remote,
        notify_q: Mutex::new(
            h.get("notify")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        ),
        export_tab: h
            .get("export")
            .and_then(Value::as_object)
            .map(|o| o.iter().map(|(k, x)| (k.clone(), x.clone())).collect())
            .unwrap_or_default(),
        exec: RealExec::new(bin.to_str().unwrap(), ex_env),
    });
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(t.path().join("state")),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs.clone(), ReviewPaths::at(&steward)));
    let mut side = Side::new(store.clone(), docs.clone(), host.clone());
    let mut cfg = cfg_of(&spec["cfg"]);
    let mut steps_out: Vec<Value> = Vec::new();
    let fnow = fx["now"].as_f64().unwrap();
    for st in spec["steps"].as_array().unwrap() {
        let f = sv(&st["fn"]);
        let now = st.get("now").and_then(Value::as_f64).unwrap_or(fnow);
        {
            let mut r = host.rec.lock().unwrap();
            *r = Rec::default();
        }
        reads.lock().unwrap().clear();
        let strs_ret = |r: Result<Vec<String>, cops_review_core::error::Error>| match r {
            Ok(v) => strs(&v),
            Err(_) => json!({"raised": true}),
        };
        let ret: Value = match f {
            "process_verdicts" => strs_ret(side.process_verdicts(now)),
            "auto_approve" => strs_ret(side.auto_approve(&cfg, now)),
            "before_tbd" => strs_ret(side.before_tbd(&cfg, now)),
            "auto_export" => strs_ret(side.auto_export(&cfg, now)),
            "manual_export_needed" => {
                Value::Array(side.manual_export_needed().iter().map(from_j).collect())
            }
            "store_reports" => match side.store_reports(&cfg, now) {
                Ok(mut v) => {
                    v.sort();
                    strs(&v)
                }
                Err(e) => panic!("{name}: store_reports {e}"),
            },
            "store_commit" => match side.store_commit(
                &cfg,
                now,
                st.get("force").is_some_and(|x| x.as_bool() == Some(true)),
            ) {
                Ok(n) => json!(n),
                Err(e) => panic!("{name}: store_commit {e}"),
            },
            "write" => {
                write(&t.path().join(sv(&st["path"])), sv(&st["text"]));
                Value::Null
            }
            "replace" => {
                let p = t.path().join(sv(&st["path"]));
                let txt = std::fs::read_to_string(&p).unwrap();
                write(&p, &txt.replacen(sv(&st["old"]), sv(&st["new"]), 1));
                Value::Null
            }
            "rm" => {
                std::fs::remove_file(t.path().join(sv(&st["path"]))).unwrap();
                Value::Null
            }
            "symlink" => {
                std::os::unix::fs::symlink(sv(&st["target"]), t.path().join(sv(&st["path"])))
                    .unwrap();
                Value::Null
            }
            "cmd" => env.sh(&st["argv"]),
            "set_findings" => {
                write(
                    &steward.join("findings.json"),
                    &serde_json::to_string_pretty(&st["data"]).unwrap(),
                );
                Value::Null
            }
            "set_cfg" => {
                let mut c = cfg_json(&cfg);
                for (k, x) in sub(&st["values"], &root).as_object().unwrap() {
                    c[k] = x.clone();
                }
                cfg = cfg_of(&c);
                Value::Null
            }
            "restart" => {
                side = Side::new(store.clone(), docs.clone(), host.clone());
                Value::Null
            }
            o => panic!("{name}: bilinmeyen adım {o}"),
        };
        let r = host.rec.lock().unwrap();
        steps_out.push(json!({
            "ret": ret, "events": r.events, "notify": r.notify, "export": r.export,
            "reader": reads.lock().unwrap().clone(),
        }));
    }
    let want_steps = &v["py"]["steps"];
    let got_steps = norm(&Value::Array(steps_out), &root);
    let want_steps = sub(want_steps, &root);
    let want_steps = norm(&want_steps, &root);
    assert!(
        same(&got_steps, &want_steps),
        "{name}: adımlar\n got {}\nwant {}",
        serde_json::to_string_pretty(&got_steps).unwrap(),
        serde_json::to_string_pretty(&want_steps).unwrap()
    );
    let fnd: Value = std::fs::read_to_string(steward.join("findings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}));
    let stt: Value = std::fs::read_to_string(steward.join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let snaps: Vec<Value> = spec["snap"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| env.sh(c))
        .collect();
    let got = json!({
        "findings": norm(&fnd, &root), "state": norm(&stt, &root), "tree": norm(&tree_snapshot(t.path()), &root),
        "snap": snaps, "calls": calls_log(&bin, &root),
    });
    for k in ["findings", "state", "tree", "snap", "calls"] {
        let want = norm(&sub(&v["py"][k], &root), &root);
        assert!(
            same(&got[k], &want),
            "{name}: {k}\n got {}\nwant {}",
            serde_json::to_string_pretty(&got[k]).unwrap(),
            serde_json::to_string_pretty(&want).unwrap()
        );
    }
}

fn cfg_json(c: &SideCfg) -> Value {
    json!({
        "review_auto_approve": c.review_auto_approve, "review_before_tbd_dir": c.review_before_tbd_dir,
        "review_store_dir": c.review_store_dir, "review_store_commit": c.review_store_commit,
        "review_store_git_dir": c.review_store_git_dir, "review_auto_export": c.review_auto_export,
    })
}

/// Bu sürecin doğrudan çocukları (`/proc/<pid>/stat` ppid alanı; fd bağlarına dokunulmaz).
fn children() -> Vec<String> {
    let me = std::process::id().to_string();
    let mut out = Vec::new();
    for e in std::fs::read_dir("/proc").unwrap().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(s) = std::fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        let Some(i) = s.rfind(')') else { continue };
        let f: Vec<&str> = s[i + 1..].split_whitespace().collect();
        if f.get(1) == Some(&me.as_str()) {
            out.push(format!("{name}:{s}"));
        }
    }
    out
}

#[test]
fn side_vectors_match_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // `before_tbd` dosya adındaki yerel tarih: Python kehaneti TZ=UTC ile üretildi
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let mut n = std::collections::BTreeMap::<String, usize>::new();
    for v in fx["vectors"].as_array().unwrap() {
        let kind = sv(&v["kind"]).to_string();
        match kind.as_str() {
            "direct" => run_direct(v),
            "vis" => run_vis(v, &fx),
            "fable" => run_fable(v, &fx),
            "world" => run_world(v, &fx),
            o => panic!("{o}"),
        }
        *n.entry(kind).or_default() += 1;
    }
    eprintln!("D6 side vektörleri: {n:?}");
    assert!(n.values().sum::<usize>() >= 70);
    assert!(children().is_empty(), "sızan alt süreç: {:?}", children());
}

/// Güvenlik: public/doğrulanamayan depoya HİÇBİR şey yazılmaz/itilmez. Kehanet ağacı (Python) ile Rust'ın eşitliği yukarıda
/// kanıtlandı; burada reddedilen senaryolarda hedef/uzak ağaçların BOŞ olduğu ve fixture'da sır değeri olmadığı sabitlenir.
#[test]
fn side_denials_write_nothing_and_fixture_has_no_secrets() {
    let fx = fixture();
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/side.json"))
        .unwrap();
    for (_, v) in tokens() {
        assert!(!raw.contains(&v), "fixture sır değeri taşıyor");
    }
    let mut seen = 0;
    for v in fx["vectors"].as_array().unwrap() {
        let n = sv(&v["name"]);
        if n.starts_with("store_reports") && n.contains("reddedilir") {
            assert!(
                v["py"]["tree"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|k| !k.starts_with("store/reviews/")),
                "{n}: public depoya kopya yazılmış"
            );
            seen += 1;
        }
        if n.starts_with("store_commit prv remote public")
            || n.starts_with("store_commit prv remote gh hata")
        {
            // uzak ref listesi BOŞ, commit YOK
            for st in v["py"]["steps"].as_array().unwrap() {
                assert_eq!(st["ret"], json!(0), "{n}");
            }
            assert!(
                v["py"]["snap"][2][1].as_str().unwrap().is_empty()
                    || v["py"]["snap"][2][0] != json!(0),
                "{n}: uzakta ref var"
            );
            assert_ne!(v["py"]["snap"][1][0], json!(0), "{n}: commit oluşmuş");
            seen += 1;
        }
    }
    assert!(seen >= 3);
}

#[test]
fn side_types_are_sync() {
    fn assert_sync<T: Sync + Send>() {}
    assert_sync::<Side>();
    assert_sync::<RealExec>();
    assert_sync::<VisCache>();
    let _: fn(&dyn SideHost) = |_| {};
}
