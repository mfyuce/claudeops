//! C7 dilim 3: `config`/`api` ↔ Python `periodic` (`api_action`, `overview`, varsayılanlar). Aynı tohum dosyasıyla Python ve Rust
//! koşturulur; yanıt (durum + gövde BAYT) ve `periodic.json` baytı eşit olmalı. Rust `Pass` verirse dosya DEĞİŞMEMİŞ olmalı ve
//! vaka `PASS_OK` listesinde bulunmalı (test boşa dönmesin diye yalnız bilinen biçimler Pass edebilir).
use cops_periodic::api::{overview, post, Ctx, Reply};
use cops_periodic::config::defaults;
use cops_periodic::schedule::Env;
use cops_periodic::state::State;
use cops_state::json::Json;
use cops_state::StateDir;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json, os, tempfile
sys.path.insert(0, sys.argv[1])
from claudeops import periodic
cases = json.load(sys.stdin)
out = []
if sys.argv[2] == "defaults":
    json.dump({"jobs": {n: j.defaults for n, j in periodic.JOBS.items()}, "custom": periodic.CUSTOM_DEFAULTS, "light": sorted(periodic.LIGHT_JOBS)}, sys.stdout)
    sys.exit(0)
for c in cases:
    d = tempfile.mkdtemp()
    periodic.CONFIG_JSON = os.path.join(d, "periodic.json")
    periodic.STATE_JSON = os.path.join(d, "periodic_state.json")
    if c.get("file") is not None:
        open(periodic.CONFIG_JSON, "w").write(c["file"])
    if c.get("state") is not None:
        open(periodic.STATE_JSON, "w").write(c["state"])
    if c["kind"] == "post":
        data = json.loads(c["body"]) if c["body"] else {}
        res = periodic.api_action(data if isinstance(data, dict) else {})
        status = 200 if res.get("ok") else 400
    else:
        res = periodic.overview()
        status = 200 if res["ok"] else 500
    f = open(periodic.CONFIG_JSON).read() if os.path.exists(periodic.CONFIG_JSON) else None
    out.append({"status": status, "body": json.dumps(res).replace(d, "@D@"), "file": f})
json.dump(out, sys.stdout)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn python(mode: &str, cases: &Json) -> Json {
    let home = tempfile::tempdir().unwrap();
    let mut ch = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .arg(mode)
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDEOPS_DIR", home.path())
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(cases.to_compact().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    Json::parse(&String::from_utf8(o.stdout).unwrap()).unwrap()
}

#[test]
fn defaults_match_python_no_drift() {
    let py = python("defaults", &Json::Array(vec![]));
    let d = defaults();
    let mut jobs = cops_state::json::Map::new();
    for (n, m) in &d.jobs {
        jobs.insert(n.clone(), Json::Object(m.clone()));
    }
    let mut mine = cops_state::json::Map::new();
    mine.insert("jobs".into(), Json::Object(jobs));
    mine.insert("custom".into(), Json::Object(d.custom.clone()));
    mine.insert(
        "light".into(),
        Json::Array(d.light.iter().map(|s| Json::Str(s.clone())).collect()),
    );
    assert_eq!(
        Json::Object(mine).to_compact(),
        py.to_compact(),
        "Python JOBS varsayılanları değişti: rust/crates/cops-periodic/data/defaults.json'u yeniden üret"
    );
}

const SEED: &str = r#"{
  "jobs": {"chat_backup": {"enabled": "on", "interval_hours": 12}, "host_probe": {"interval_hours": 1}},
  "custom": {"mine": {"kind": "command", "command": "echo hi", "enabled": "on"}},
  "other": [1, 2]
}"#;

/// B5: JSON ama biçimi bozuk ayar.
const BAD_SHAPES: [&str; 6] = [
    "[]",
    "null",
    r#"{"jobs": null}"#,
    r#"{"custom": 3}"#,
    r#"{"jobs": {"disk_clean": "off"}}"#,
    r#"{"jobs": {"yabanci": 1, "orphan_watch": []}}"#,
];

fn post_case(file: Option<&str>, body: &str) -> Json {
    let mut m = cops_state::json::Map::new();
    m.insert("kind".into(), "post".into());
    m.insert("body".into(), body.into());
    m.insert("file".into(), file.map_or(Json::Null, Json::from));
    Json::Object(m)
}

/// (tohum, gövde, Rust Pass edebilir mi)
fn cases() -> Vec<(Option<&'static str>, String, bool)> {
    let mut v: Vec<(Option<&'static str>, String, bool)> = Vec::new();
    let seeds = [
        None,
        Some("{}"),
        Some(SEED),
        Some(r#"{"jobs": 5, "custom": []}"#), // bozuk biçim: her yazım reddedilir, dosya aynen kalır
    ];
    let bodies = [
        r#"{"action":"set","id":"chat_backup","fields":{"enabled":"off"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":""}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":"12","start":"07:15"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"start":"25:00"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"start":"7:00"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"schedule":"*/5 * * * *"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"schedule":"bad cron"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"nope":1}}"#,
        r#"{"action":"set","id":"nojob","fields":{"enabled":"on"}}"#,
        r#"{"action":"set","id":"","fields":{"enabled":"on"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":-1}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":"abc"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":true}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":0}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":[1]}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"remote_tgz_keep":3.5}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"remote_tgz_keep":"3"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"remote_tgz_keep":"3.5"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"remote_tgz_keep":0}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"remote_tgz_prune":"X"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"remote_tgz_prune":" ON "}}"#,
        r#"{"action":"set","id":"disk_clean","fields":{"mode":"maybe"}}"#,
        r#"{"action":"set","id":"disk_clean","fields":{"mode":"dry","hot_pct":95}}"#,
        r#"{"action":"set","id":"disk_clean","fields":{"cargo_roots":[1]}}"#,
        r#"{"action":"set","id":"disk_clean","fields":{"cargo_roots":["~/a","~/b"]}}"#,
        r#"{"action":"set","id":"disk_clean","fields":{"cargo_roots":""}}"#,
        r#"{"action":"set","id":"mine","fields":{"command":"ls","timeout_s":"30"}}"#,
        r#"{"action":"set","id":"mine","fields":{"command":" "}}"#,
        r#"{"action":"set","id":"mine","fields":{"kind":"prompt"}}"#,
        r#"{"action":"set","id":"disk_clean","fields":{"scratch_cargo_idle_days":"x"}}"#,
        r#"{"action":"set","id":"disk_clean","fields":{"scratch_cargo_idle_days":0}}"#,
        r#"{"action":"set","id":"mine","fields":{"cli":"codex"}}"#,
        r#"{"action":"set","id":"mine","fields":{"kind":"weird"}}"#,
        r#"{"action":"set","id":"orphan_watch","fields":{"enabled":"off","start":"01:02"}}"#,
        r#"{"action":"add","id":"newjob","fields":{"command":"echo x"}}"#,
        r#"{"action":"add","id":"newjob","fields":{"command":"echo x","enabled":"on","timeout_s":60}}"#,
        r#"{"action":"add","id":"newjob","fields":{}}"#,
        r#"{"action":"add","id":"Bad","fields":{"command":"x"}}"#,
        r#"{"action":"add","id":"chat_backup","fields":{"command":"x"}}"#,
        r#"{"action":"add","id":"mine","fields":{"command":"x"}}"#,
        r#"{"action":"add","id":"newjob","fields":{"command":"x","zzz":1,"yyy":2}}"#,
        r#"{"action":"add","id":"newjob","fields":{"kind":"prompt"}}"#,
        r#"{"action":"add","id":"newjob","fields":{"kind":"prompt","prompt":"merhaba","cli":"claude"}}"#,
        r#"{"action":"add","id":"newjob","fields":{"command":"x","cli":"codex"}}"#,
        r#"{"action":"add","id":"newjob","fields":{"command":"x","start":"99:99"}}"#,
        r#"{"action":"remove","id":"mine"}"#,
        r#"{"action":"remove","id":"ghost"}"#,
        r#"{"action":"remove","id":"host_probe"}"#,
        r#"{"action":"zzz","id":"x"}"#,
        r#"{"id":"x"}"#,
        r#"{"action":"add","id":"néw","fields":{"command":"x"}}"#,
    ];
    for s in seeds {
        for b in bodies {
            v.push((s, b.to_string(), false));
        }
    }
    // Rust'ın bilerek Python'a bıraktıkları
    for b in [
        r#"{"action":"run","id":"host_probe"}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"interval_hours":"1e3"}}"#,
        r#"{"action":"set","id":"chat_backup","fields":{"start":1.5}}"#,
        r#"{"action":"set","id":"chat_backup","fields":[["enabled","off"]]}"#,
        r#"{"action":"set","id":"x'y","fields":{}}"#,
    ] {
        v.push((Some(SEED), b.to_string(), true));
    }
    for f in BAD_SHAPES {
        for b in [
            r#"{"action":"set","id":"host_probe","fields":{"enabled":"off"}}"#,
            r#"{"action":"add","id":"yeni","fields":{"command":"true"}}"#,
            r#"{"action":"add","id":"Kötü","fields":{"command":"true"}}"#,
            r#"{"action":"remove","id":"yeni"}"#,
        ] {
            v.push((Some(f), b.to_string(), false));
        }
    }
    // ayrıştırılamayan dosya: ikisi de yazmaz; yanıtı Python verir
    v.push((
        Some("{bozuk"),
        r#"{"action":"set","id":"host_probe","fields":{"enabled":"off"}}"#.into(),
        true,
    ));
    v
}

/// Hata metnindeki geçici dizin yolu Python'unkiyle aynı imle değiştirilir.
fn no_path(r: Reply, d: &Path) -> Reply {
    match r {
        Reply::Json { status, body } => Reply::Json {
            status,
            body: body.replace(d.to_str().unwrap(), "@D@"),
        },
        p => p,
    }
}

fn rust_post(file: Option<&str>, body: &str) -> (Reply, Option<String>) {
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    if let Some(f) = file {
        std::fs::write(dir.join("periodic.json"), f).unwrap();
    }
    let st = State::open(&d.path().join("periodic.db")).unwrap();
    let c = Ctx {
        dir: &dir,
        state: &st,
        now: 1_700_000_000.0,
        env: Env {
            disk_used_pct: None,
        },
    };
    let r = no_path(post(&c, body.as_bytes()), d.path());
    let after = std::fs::read_to_string(dir.join("periodic.json")).ok();
    (r, after)
}

#[test]
fn post_matches_python_bytes() {
    let cs = cases();
    let py = python(
        "run",
        &Json::Array(cs.iter().map(|(f, b, _)| post_case(*f, b)).collect()),
    );
    let py = py.as_array().unwrap();
    let (mut handled, mut passed) = (0, 0);
    for ((file, body, may_pass), p) in cs.iter().zip(py) {
        let (r, after) = rust_post(*file, body);
        let pfile = p.get("file").and_then(Json::as_str).map(str::to_string);
        match r {
            Reply::Pass => {
                assert!(*may_pass, "beklenmedik Pass: {body} seed={file:?}");
                assert_eq!(after.as_deref(), *file, "Pass dosyaya dokundu: {body}");
                passed += 1;
            }
            Reply::Json { status, body: b } => {
                handled += 1;
                assert_eq!(
                    b,
                    p.get("body").and_then(Json::as_str).unwrap(),
                    "gövde: {body} seed={file:?}"
                );
                assert_eq!(
                    i64::from(status),
                    p.get("status").and_then(Json::as_i64).unwrap(),
                    "durum: {body}"
                );
                assert_eq!(after, pfile, "periodic.json: {body} seed={file:?}");
            }
        }
    }
    assert!(handled > 150, "işlenen az: {handled} (pass {passed})");
}

#[test]
fn overview_matches_python() {
    let state = r#"{"chat_backup": {"last_start": 1700000000, "last_end": 1700000100, "last_ok": true, "manifest": {"a": "b"}},
      "orphan_watch": {"detail": {"x": 1}, "cpu_prev": null}, "mine": {"last_ok": false, "fail_streak": 2}}"#;
    let mut files: Vec<Option<&str>> = vec![None, Some("{}"), Some(SEED)];
    files.push(Some(
        r#"{"jobs":{"host_probe":{"enabled":"off"},"model_watch":{"schedule":"*/10 * * * *"}}}"#,
    ));
    files.extend(BAD_SHAPES.iter().copied().map(Some));
    for f in files {
        for st in [None, Some(state)] {
            let mut m = cops_state::json::Map::new();
            m.insert("kind".into(), "get".into());
            m.insert("file".into(), f.map_or(Json::Null, Json::from));
            m.insert("state".into(), st.map_or(Json::Null, Json::from));
            let py = python("run", &Json::Array(vec![Json::Object(m)]));
            let ps = py.as_array().unwrap()[0]
                .get("status")
                .and_then(Json::as_i64);
            let pb = py.as_array().unwrap()[0]
                .get("body")
                .and_then(Json::as_str)
                .unwrap()
                .to_string();
            let d = tempfile::tempdir().unwrap();
            let dir = StateDir::at(d.path());
            if let Some(f) = f {
                std::fs::write(dir.join("periodic.json"), f).unwrap();
            }
            if let Some(s) = st {
                std::fs::write(dir.join("periodic_state.json"), s).unwrap();
            }
            let sdb = State::open(&d.path().join("periodic.db")).unwrap();
            let c = Ctx {
                dir: &dir,
                state: &sdb,
                now: cops_state::now(),
                env: Env {
                    disk_used_pct: cops_periodic::api::disk_used_pct(),
                },
            };
            let Reply::Json { status, body } = no_path(overview(&c), d.path()) else {
                panic!("overview Pass: {f:?}")
            };
            assert_eq!(Some(i64::from(status)), ps, "durum {f:?}");
            // `due` zamana bağlı: iki taraf aynı saniyede koşar; yine de yalnız `due` farkını tolere et.
            let (a, b) = (Json::parse(&body).unwrap(), Json::parse(&pb).unwrap());
            assert_eq!(strip_due(&a), strip_due(&b), "overview {f:?} {st:?}");
        }
    }
}

fn strip_due(j: &Json) -> String {
    let mut j = j.clone();
    if let Some(Json::Object(jobs)) = j.as_object_mut().and_then(|m| m.get_mut("jobs")) {
        for (_, v) in jobs.iter_mut() {
            if let Some(m) = v.as_object_mut() {
                m.shift_remove("due");
            }
        }
    }
    j.to_compact()
}
