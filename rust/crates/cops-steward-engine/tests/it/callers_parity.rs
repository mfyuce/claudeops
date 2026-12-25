//! C8 B5: `callers.rs` (çağıran girdilerinin gerçek uygulamaları) Python ile aynı (`parity/callers_golden.py`, kehanet = main `py/`):
//! `_cwd_resolver` / `_project_cwd`, `steward_config(sid).mode == "observe"`, `time.strftime("%Y-%m-%d")` (çeşitli `TZ`, DST ve yerel
//! gece yarısı sınırları, her `TZ` ayrı süreçte: chrono saat dilimi önbelleği iş parçacığı başına ve 1 sn'de bir yenilenir),
//! `append_qa(now=None)`; ayrıca `StoreWriter` `.lock` flock'unun GERÇEK Python süreciyle aynı dosya/semantik olduğu ve engine'de
//! durum belgelerine `StoreWriter` dışından yazan kod olmadığı (denetim).
use cops_state::fsutil::FileLock;
use cops_state::{StateDir, StateDocs};
use cops_steward_engine::callers::*;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::storewrite::{urandom_hex, StoreWriter};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Süreç içi yerel saat testleri UTC ister (golden `TZ=UTC`); bir kez ayarlanır. Çok `TZ`'li vektörler ÇOCUK süreçlerde koşar.
fn utc() {
    static O: std::sync::Once = std::sync::Once::new();
    O.call_once(|| std::env::set_var("TZ", "UTC"));
}

fn golden() -> Value {
    serde_json::from_str(include_str!("../../fixtures/callers_golden.json")).unwrap()
}

fn materialize(dir: &Path, files: &Value, dirs: &Value) {
    for (rel, data) in files.as_object().unwrap() {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data.as_str().unwrap()).unwrap();
    }
    for rel in dirs.as_array().unwrap() {
        std::fs::create_dir_all(dir.join(rel.as_str().unwrap())).unwrap();
    }
}

// ---- (1) cwd çözücüleri ------------------------------------------------------------------------------------------------------

#[test]
fn cwd_resolver_matches_python() {
    let g = golden();
    let mut compared = 0;
    for w in g["cwd"].as_array().unwrap() {
        let wn = w["name"].as_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), &w["files"], &w["dirs"]);
        let snap = CwdResolver::snapshot(tmp.path());
        if w.get("resolver_err").is_some() {
            // Python `fleet_status` eylemi istisna verir: Rust anlık görüntüyü KURMAZ (sonuç uydurulmaz)
            assert!(snap.is_err(), "{wn}: Python hata verdi, Rust kurdu");
            compared += 1;
            continue;
        }
        let r = snap.unwrap_or_else(|e| panic!("{wn}: {e}"));
        let f = r.as_fn();
        for (q, want) in w["queries"]
            .as_array()
            .unwrap()
            .iter()
            .zip(w["resolver"].as_array().unwrap())
        {
            let q = q.as_str().unwrap();
            let ctx = format!("{wn} {q:?}");
            if let Some(v) = want.get("v") {
                assert_eq!(r.try_resolve(q).as_deref(), v.as_str(), "{ctx}");
                assert_eq!(f(q), v.as_str().unwrap(), "{ctx} as_fn");
            } else if want.get("nonstr").is_some() {
                // Python dize olmayan değeri döndürür; Rust uydurmaz (None), kapanış "" (kapalı düşer)
                assert_eq!(r.try_resolve(q), None, "{ctx}");
                assert_eq!(r.resolve(q), "", "{ctx}");
            } else {
                panic!("{ctx}: beklenmeyen Python sonucu {want}");
            }
            compared += 1;
        }
    }
    assert!(compared > 60, "az karsilastirma: {compared}");
}

#[test]
fn project_cwd_real_matches_python() {
    let g = golden();
    let mut compared = 0;
    let mut deferred = 0;
    for w in g["cwd"].as_array().unwrap() {
        let wn = w["name"].as_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), &w["files"], &w["dirs"]);
        let docs = StateDocs::new(StateDir::at(tmp.path()));
        // boş sahte /proc: canlı tarama "hiç oturum yok" (Python tarafında `find_sessions` = [])
        let proc_root = tmp.path().join("fake-proc");
        std::fs::create_dir_all(&proc_root).unwrap();
        let mut scan = cops_procscan::Config::for_dirs(&tmp.path().join("home"), tmp.path());
        scan.proc_root = proc_root;
        for (q, want) in w["queries"]
            .as_array()
            .unwrap()
            .iter()
            .zip(w["project_cwd"].as_array().unwrap())
        {
            let q = q.as_str().unwrap();
            let ctx = format!("{wn} {q:?}");
            let got = project_cwd_real(&docs, q, &scan);
            match (got, want.get("v")) {
                (Some(g), Some(v)) => {
                    assert_eq!(Some(g.as_str()), v.as_str(), "{ctx}");
                    compared += 1;
                }
                (None, _) => {
                    // Rust bilerek Python'a bırakır: dize olmayan doğru değer, Python hatası, `\n` içeren ad, bozuk
                    // ayar/projects.json (`projdir::name_host` okunamayan belgede cevap uydurmaz)
                    assert!(
                        want.get("nonstr").is_some()
                            || want.get("err").is_some()
                            || q.contains('\n')
                            || wn.starts_with("bozuk"),
                        "{ctx}: beklenmedik None (python={want})"
                    );
                    deferred += 1;
                }
                (Some(g), None) => panic!("{ctx}: python {want}, rust {g:?}"),
            }
        }
    }
    assert!(compared > 60, "az karsilastirma: {compared}");
    assert!(deferred > 0);
}

/// Tarama kökü okunamıyorsa tarama gereken ad `None` (boş liste sanılıp yanlış `""` dönmez); fleet/instance/uzak ad taramaya
/// hiç bakmaz.
#[test]
fn project_cwd_real_unreadable_scan_defers() {
    let g = golden();
    let w = &g["cwd"][0];
    let tmp = tempfile::tempdir().unwrap();
    materialize(tmp.path(), &w["files"], &w["dirs"]);
    let docs = StateDocs::new(StateDir::at(tmp.path()));
    let mut scan = cops_procscan::Config::for_dirs(&tmp.path().join("home"), tmp.path());
    scan.proc_root = tmp.path().join("yok-boyle-bir-proc");
    assert_eq!(project_cwd_real(&docs, "bilinmeyen", &scan), None);
    assert_eq!(
        project_cwd_real(&docs, "fleetp", &scan).as_deref(),
        Some("/f/p")
    );
    assert_eq!(
        project_cwd_real(&docs, "instonly", &scan).as_deref(),
        Some("/i/io")
    );
    assert_eq!(project_cwd_real(&docs, "rem", &scan).as_deref(), Some(""));
}

#[test]
fn from_parts_rules() {
    let mut inst = cops_state::Map::new();
    inst.insert(
        "a".into(),
        cops_state::Json::parse(r#"{"cwd": "/i/a"}"#).unwrap(),
    );
    inst.insert(
        "e".into(),
        cops_state::Json::parse(r#"{"cwd": "/i/e"}"#).unwrap(),
    );
    inst.insert(
        "n".into(),
        cops_state::Json::parse(r#"{"cwd": 5}"#).unwrap(),
    );
    let r = CwdResolver::from_parts(
        [
            ("f".to_string(), "/f".to_string()),
            ("e".to_string(), String::new()),
        ]
        .into(),
        ["rem".to_string(), "f".to_string()].into(),
        inst,
    );
    assert_eq!(r.try_resolve("rem").as_deref(), Some("")); // uzak: hiçbir şey
    assert_eq!(r.try_resolve("f").as_deref(), Some("")); // uzak, fleet'te de olsa
    assert_eq!(r.try_resolve("e").as_deref(), Some("/i/e")); // boş fleet cwd düşer, instance'a bakılır
    assert_eq!(r.try_resolve("a").as_deref(), Some("/i/a"));
    assert_eq!(r.try_resolve("n"), None);
    assert_eq!(r.resolve("n"), "");
    assert_eq!(r.try_resolve("yok").as_deref(), Some(""));
}

// ---- (2) observe -------------------------------------------------------------------------------------------------------------

#[test]
fn observe_matches_python() {
    let g = golden();
    let mut compared = 0;
    for w in g["mode"].as_array().unwrap() {
        let wn = w["name"].as_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        materialize(tmp.path(), &w["files"], &json!([]));
        if w["panic"] == true {
            std::fs::create_dir_all(tmp.path().join("steward")).unwrap();
            std::fs::write(tmp.path().join("steward/PANIC"), "x").unwrap();
        }
        let reader = Reader::new(tmp.path());
        for (sid, want) in w["sids"]
            .as_array()
            .unwrap()
            .iter()
            .zip(w["res"].as_array().unwrap())
        {
            let sid = sid.as_str().unwrap();
            let ctx = format!("{wn} sid={sid:?}");
            let got = observe_of_sid(&reader, sid);
            match want.get("observe") {
                // bozuk settings.json dahil: Python varsayılana düşer, Rust aynısını yapar
                Some(b) => assert_eq!(
                    got.as_ref().ok().map(|x| Value::Bool(*x)),
                    Some(b.clone()),
                    "{ctx}: {got:?}"
                ),
                None => assert!(got.is_err(), "{ctx}: Python hata ({want}), Rust {got:?}"),
            }
            compared += 1;
        }
    }
    assert!(compared > 200, "az karsilastirma: {compared}");
}

#[test]
fn observe_of_cfg() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("settings.json"),
        r#"{"steward": {"mode": "act"}}"#,
    )
    .unwrap();
    let r = Reader::new(tmp.path());
    let s = r.settings().unwrap();
    let mut cfg = r.config(&s, "default").unwrap();
    assert!(!observe_of(&cfg));
    cfg.mode = "observe".into();
    assert!(observe_of(&cfg));
    cfg.mode = "OBSERVE".into(); // çekirdek Config zaten normalleşmiş gelir; ham karşılaştırma Python `==` gibi
    assert!(!observe_of(&cfg));
}

// ---- (3) yerel tarih (TZ, DST) -----------------------------------------------------------------------------------------------

/// Çocuk kip: `TZ` süreç başlarken verilmiş olur, chrono onu ilk kullanımda okur. Normal koşuda hemen döner.
#[test]
fn tz_child() {
    let Ok(v) = std::env::var("CALLERS_TZ_VECTORS") else {
        return;
    };
    let nows: Vec<Value> = serde_json::from_str(&v).unwrap();
    let out: Vec<Value> = nows
        .iter()
        .map(|n| {
            let f = match n {
                Value::String(s) => s.parse::<f64>().unwrap(),
                v => v.as_f64().unwrap(),
            };
            local_stamp(f).map_or(Value::Null, Value::String)
        })
        .collect();
    println!("CALLERS_STAMPS={}", Value::Array(out));
}

fn stamps_in_child(tz: Option<&str>, nows: &Value) -> Vec<Value> {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args([
        "--exact",
        "callers_parity::tz_child",
        "--nocapture",
        "--test-threads=1",
    ])
    .env("CALLERS_TZ_VECTORS", nows.to_string());
    match tz {
        Some(t) => c.env("TZ", t),
        None => c.env_remove("TZ"),
    };
    let o = c.output().unwrap();
    assert!(
        o.status.success(),
        "cocuk basarisiz: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out = String::from_utf8(o.stdout).unwrap();
    let line = out
        .lines()
        .find_map(|l| {
            l.find("CALLERS_STAMPS=")
                .map(|i| &l[i + "CALLERS_STAMPS=".len()..])
        })
        .unwrap_or_else(|| panic!("isaret yok: {out}"));
    serde_json::from_str::<Value>(line)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn local_stamp_matches_python_across_timezones() {
    let g = golden();
    let mut compared = 0;
    let utc_res = g["tz"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tz"] == "UTC")
        .map(|t| t["res"].clone())
        .unwrap();
    for t in g["tz"].as_array().unwrap() {
        let tz = t["tz"].as_str();
        let got = stamps_in_child(tz, &t["nows"]);
        if tz == Some("Nowhere/Invalid") {
            // BİLİNÇLİ FARK: tanınmayan `TZ` adında glibc (Python) UTC kullanır, chrono sistem saat dilimine (`/etc/localtime`) düşer.
            // Üretimde `TZ` yok ya da geçerlidir; yine de ikisinden biri olmalı (üçüncü bir sonuç olamaz).
            let sys = stamps_in_child(None, &t["nows"]);
            let utc: Vec<Value> = utc_res
                .as_array()
                .unwrap()
                .iter()
                .take(got.len())
                .cloned()
                .collect();
            assert!(
                got == sys || got[..utc.len().min(24)] == utc[..utc.len().min(24)],
                "TZ=Invalid: ne sistem ne UTC"
            );
            continue;
        }
        for ((n, w), g) in t["nows"]
            .as_array()
            .unwrap()
            .iter()
            .zip(t["res"].as_array().unwrap())
            .zip(&got)
        {
            assert_eq!(g, w, "TZ={tz:?} now={n}");
            compared += 1;
        }
    }
    assert!(compared > 1500, "az karsilastirma: {compared}");
}

/// `TZ` yok: makinenin kendi yerel saat dilimi; Python'la AYNI makinede canlı karşılaştırma.
#[test]
fn local_stamp_without_tz_matches_live_python() {
    let nows = json!([
        0,
        1700000000.0,
        1710000000.5,
        1720000000.0,
        1730000000.0,
        -1,
        1767225599.0,
        1767225600.0
    ]);
    let got = stamps_in_child(None, &nows);
    let py = Command::new("python3")
        .args([
            "-I",
            "-c",
            "import sys,json,time\nprint(json.dumps([time.strftime('%Y-%m-%d', time.localtime(x)) for x in json.loads(sys.stdin.read())]))",
        ])
        .env_remove("TZ")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    let mut py = py;
    py.stdin
        .take()
        .unwrap()
        .write_all(nows.to_string().as_bytes())
        .unwrap();
    let o = py.wait_with_output().unwrap();
    let want: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(Value::Array(got), want);
}

/// Dalgalanmayan birim kuralları (TZ bağımsız yüzey).
#[test]
fn local_stamp_edge_inputs() {
    utc();
    assert_eq!(local_stamp(f64::NAN), None);
    assert_eq!(local_stamp(f64::INFINITY), None);
    assert_eq!(local_stamp(f64::NEG_INFINITY), None);
    assert_eq!(local_stamp(1e300), None);
    assert!(local_stamp(1700000000.0).is_some());
    struct Fixed(f64);
    impl Clock for Fixed {
        fn now(&self) -> f64 {
            self.0
        }
    }
    assert_eq!(today_stamp(&Fixed(1700000000.0)), local_stamp(1700000000.0));
}

// ---- (4) saat kaynağı --------------------------------------------------------------------------------------------------------

#[test]
fn real_now_tracks_python_time_time() {
    let t0 = real_now();
    let o = Command::new("python3")
        .args(["-I", "-c", "import time; print(repr(time.time()))"])
        .output()
        .unwrap();
    let t1 = real_now();
    let py: f64 = String::from_utf8(o.stdout).unwrap().trim().parse().unwrap();
    assert!(t0 <= py && py <= t1, "{t0} <= {py} <= {t1}");
    assert!(t1 - t0 < 30.0);
    assert!(
        t0 > 1.7e9,
        "epoch saniyesi olmali (float, alt saniye dahil): {t0}"
    );
    // alt saniye var (tamsayı değil) ve aralıkta monoton
    let (a, b) = (real_now(), real_now());
    assert!(b >= a);
    assert!((SystemClock.now() - real_now()).abs() < 1.0);
}

struct FixedClock(f64);
impl Clock for FixedClock {
    fn now(&self) -> f64 {
        self.0
    }
}

#[test]
fn append_qa_now_none_matches_python() {
    utc(); // golden TZ=UTC (bu ikilide başka TZ testi aynı iş parçacığında koşmaz: çocuk süreçler)
    let g = golden();
    let tmp = tempfile::tempdir().unwrap();
    for c in g["qa"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let base = tmp.path().join(name);
        std::fs::create_dir_all(format!("{}-prv", base.display())).unwrap();
        let f = format!("{}-prv/SORU-CEVAP.md", base.display());
        std::fs::write(&f, "# QA\n").unwrap();
        let now = c["now"].as_f64(); // "none" -> None
        let ok = append_qa_with(
            base.to_str().unwrap(),
            "answer",
            "cli",
            c["text"].as_str().unwrap(),
            c["ref"].as_str().unwrap(),
            now,
            &FixedClock(c["clock"].as_f64().unwrap()),
        );
        assert_eq!(Value::Bool(ok), c["res"], "{name}");
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            c["after"].as_str().unwrap(),
            "{name}"
        );
    }
}

/// `now=None`: gerçek saat okunur; satırın damgası [önce, sonra] dakikalarından biri.
#[test]
fn append_qa_real_clock_stamps_current_minute() {
    utc();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("p");
    std::fs::create_dir_all(format!("{}-prv", base.display())).unwrap();
    let f = format!("{}-prv/SORU-CEVAP.md", base.display());
    std::fs::write(&f, "").unwrap();
    let before = real_now();
    assert!(append_qa_at(
        base.to_str().unwrap(),
        "answer",
        "cli",
        "x",
        "",
        None
    ));
    let after = real_now();
    let stamp = |t: f64| {
        use chrono::TimeZone;
        chrono::Utc
            .timestamp_opt(t as i64, 0)
            .unwrap()
            .format("%Y-%m-%d %H:%M")
            .to_string()
    };
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(
        text == format!("- {} [answer] cli: x\n", stamp(before))
            || text == format!("- {} [answer] cli: x\n", stamp(after)),
        "{text}"
    );
}

// ---- (5) StoreWriter: tek yazım yolu + Python ile AYNI `.lock` flock ---------------------------------------------------------

fn oracle_py() -> PathBuf {
    match std::env::var_os("ORACLE_PY") {
        Some(p) => PathBuf::from(p),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../py")
            .canonicalize()
            .unwrap(),
    }
}

/// Gerçek Python süreci (geçici durum dizini + HOME; gerçek `~/.claude`a dokunmaz).
fn python(state: &Path, home: &Path, code: &str) -> Command {
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let mut c = Command::new("python3");
    c.args([
        "-B",
        "-c",
        &format!("import sys, time\nsys.path.insert(0, sys.argv[1])\n{code}"),
    ])
    .arg(oracle_py())
    .env_clear()
    .env("PATH", std::env::var_os("PATH").unwrap_or_default())
    .env("LANG", "C.UTF-8")
    .env("HOME", home)
    .env("CLAUDEOPS_DIR", state)
    .env("CLAUDEOPS_EXTENSIONS", "")
    .env("PYTHONUSERBASE", userbase)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    c
}

struct Sandbox {
    _t: tempfile::TempDir,
    state: PathBuf,
    home: PathBuf,
}

fn sandbox() -> Sandbox {
    let t = tempfile::tempdir().unwrap();
    let state = t.path().join("state");
    let home = t.path().join("home");
    std::fs::create_dir_all(state.join("steward")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    Sandbox { _t: t, state, home }
}

fn ideas_json_texts(state: &Path) -> Vec<String> {
    let t = std::fs::read_to_string(state.join("steward/ideas.json")).unwrap_or_default();
    serde_json::from_str::<Value>(&t)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|i| i["text"].as_str().unwrap().to_string())
        .collect()
}

fn add_idea(state: &Path, text: &str) -> Result<(), String> {
    StoreWriter::new(state, "default")
        .add_idea(text, "test", "", real_now(), &mut |n| urandom_hex(n))
        .map(|_| ())
}

/// Python `steward_lock` tutarken Rust `StoreWriter` BEKLER, bırakılınca yazar (kayıp güncelleme yok).
#[test]
fn rust_waits_for_python_held_lock_then_writes() {
    let sb = sandbox();
    let mut py = python(
        &sb.state,
        &sb.home,
        "from claudeops import steward as sw\nwith sw.steward_lock('default'):\n    print('LOCKED', flush=True)\n    time.sleep(2.5)\nprint('RELEASED', flush=True)",
    )
    .spawn()
    .unwrap();
    let mut out = BufReader::new(py.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "LOCKED", "python: {line}");
    let t = Instant::now();
    add_idea(&sb.state, "rust-bekledi").expect("kilit bırakılınca yazmalı");
    let waited = t.elapsed();
    assert!(
        waited >= Duration::from_millis(1500),
        "beklemedi: {waited:?}"
    );
    assert!(waited < Duration::from_secs(9), "çok bekledi: {waited:?}");
    assert_eq!(ideas_json_texts(&sb.state), ["rust-bekledi"]);
    assert!(py.wait().unwrap().success());
    // Python kaydı okur
    let o = python(
        &sb.state,
        &sb.home,
        "from claudeops import steward as sw\nprint([i.text for i in sw.load_ideas('default')])",
    )
    .output()
    .unwrap();
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("rust-bekledi"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// Python kilidi Rust'ın 10 sn bekleme sınırından uzun tutarsa Rust `Err` verir ve HİÇBİR ŞEY yazmaz.
#[test]
fn rust_times_out_when_python_holds_too_long() {
    let sb = sandbox();
    let mut py = python(
        &sb.state,
        &sb.home,
        "from claudeops import steward as sw\nwith sw.steward_lock('default'):\n    print('LOCKED', flush=True)\n    time.sleep(11.8)\nprint('RELEASED', flush=True)",
    )
    .spawn()
    .unwrap();
    let mut out = BufReader::new(py.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "LOCKED");
    let t = Instant::now();
    let r = add_idea(&sb.state, "yazilmamali");
    let waited = t.elapsed();
    assert!(r.as_ref().is_err_and(|e| e.contains("lock")), "{r:?}");
    assert!(
        waited >= Duration::from_millis(9500) && waited < Duration::from_millis(11500),
        "{waited:?}"
    );
    assert!(
        ideas_json_texts(&sb.state).is_empty(),
        "zaman aşımında yazdı"
    );
    assert!(py.wait().unwrap().success()); // süreç öldürülmez: kendi kendine biter
                                           // kilit bırakılınca aynı çağrı başarılı
    add_idea(&sb.state, "sonra").unwrap();
    assert_eq!(ideas_json_texts(&sb.state), ["sonra"]);
}

/// Tersi: Rust `<kök>/.lock`u tutarken Python `steward_lock` zaman aşımına uğrar (`LockTimeout`), bırakılınca alır. Aynı dosya.
#[test]
fn python_blocked_by_rust_held_lock() {
    let sb = sandbox();
    let probe = "from claudeops import steward as sw\ntry:\n    with sw.steward_lock('default', timeout=1.0):\n        print('ACQUIRED')\nexcept sw.LockTimeout:\n    print('TIMEOUT')";
    let lock_path = sb.state.join("steward/.lock");
    let held = FileLock::exclusive_within(&lock_path, Duration::from_secs(1)).unwrap();
    let o = python(&sb.state, &sb.home, probe).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        "TIMEOUT",
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    drop(held);
    let o = python(&sb.state, &sb.home, probe).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        "ACQUIRED",
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// Aynı fikir listesine Python (gerçek `add_idea`) ve Rust (3 iş parçacığı, `StoreWriter`) AYNI ANDA yazar: hiçbir güncelleme kaybolmaz.
#[test]
fn concurrent_python_and_rust_writers_lose_no_update() {
    const PY_N: usize = 150;
    const RS_THREADS: usize = 3;
    const RS_N: usize = 50;
    let sb = sandbox();
    let code = format!(
        "from claudeops import steward as sw\nprint('START', flush=True)\nfor i in range({PY_N}):\n    for _t in range(6):\n        try:\n            sw.add_idea('py%d' % i, 'test', paths='default')\n            break\n        except sw.LockTimeout:\n            if _t == 5:\n                raise\n    time.sleep(0.002)\nprint('DONE', flush=True)"
    );
    let mut py = python(&sb.state, &sb.home, &code).spawn().unwrap();
    let mut out = BufReader::new(py.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "START");
    let ths: Vec<_> = (0..RS_THREADS)
        .map(|t| {
            let st = sb.state.clone();
            std::thread::spawn(move || {
                for i in 0..RS_N {
                    // Yük altında 10 sn kilit bekleme dolabilir (başarısız yazım dosyaya HİÇ dokunmaz):
                    // özellik "kayıp güncelleme yok", bu yüzden zaman aşımında yeniden dene.
                    let name = format!("rs{t}_{i}");
                    let mut tries = 0;
                    while let Err(e) = add_idea(&st, &name) {
                        tries += 1;
                        assert!(
                            e.contains("steward lock timeout") && tries < 6,
                            "rust yazimi: {e:?}"
                        );
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
        })
        .collect();
    for t in ths {
        t.join().unwrap();
    }
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut out, &mut rest).unwrap();
    let status = py.wait().unwrap();
    assert!(status.success(), "python: {rest}");
    let texts = ideas_json_texts(&sb.state);
    assert_eq!(texts.len(), PY_N + RS_THREADS * RS_N, "kayıp güncelleme");
    let set: std::collections::HashSet<_> = texts.iter().collect();
    assert_eq!(set.len(), texts.len(), "yinelenen");
    for i in 0..PY_N {
        assert!(set.contains(&format!("py{i}")), "py{i} kayip");
    }
    for t in 0..RS_THREADS {
        for i in 0..RS_N {
            assert!(set.contains(&format!("rs{t}_{i}")), "rs{t}_{i} kayip");
        }
    }
}

// ---- (5b) denetim: engine'de durum belgesine StoreWriter dışından yazan kod var mı -------------------------------------------

/// `src/` altında dosya yazan çağrıları (`fs::write`, `File::create`, `OpenOptions`, `atomic_write*`, `fs::rename`, `docs.write`) bulur.
/// Her dosya bu listede GEREKÇESİYLE olmalı; yeni bir yazıcı çıkarsa test düşer ve gözden geçirmeyi zorlar. Durum belgeleri
/// (`state/questions/ideas/projects/jobs/cards/deliveries/quota`) YALNIZ `storewrite.rs`.
const WRITERS: &[(&str, &str)] = &[
    ("storewrite.rs", "TEK durum yazıcısı: state/questions/ideas/projects/jobs (`save`, `.lock` altında), cards (`save_card`), deliveries/quota (`save_root_json`)"),
    ("engine.rs", "ayar bayrağı `engine` (`docs.write(\"settings\")`, FileLock::acquire) + `.engine.lock` süreç kilidi (LOCK_EX tutulur)"),
    ("ticktail.rs", "`daily/<tarih>.md` özeti + `log.jsonl` katlama/devir (Python `atomic_write_text`/`rotate_log` ile aynı, kilitsiz)"),
    ("question_detail.rs", "`question_detail_cache.json` ÖNBELLEĞİ (durum belgesi değil; Python da doğrudan yazar)"),
    ("brainws.rs", "beyin ÇALIŞMA ALANI dosyaları (`CLAUDE.md` yeniden üretimi, `NOTLAR.md` kapanış notu eki; Python `ensure_workspace`/`_brain_close_note` ile aynı, durum belgesi değil)"),
    ("tourrun.rs", "tur istemi dosyası (`<dir>/...` tek yön, durum belgesi değil)"),
    ("shadowdb.rs", "motorun KENDİ gölge db'si (`steward_engine.db`)"),
    ("tododoc.rs", "PROJE belgesi (`TODO.md`/`TOBEDECIDED.md`) ekleme"),
    ("todofs.rs", "PROJE belgesi `write_doc` (`persist.rs`, `realfx.rs`, `ideaexport.rs` bunu çağırır)"),
    ("directive_in.rs", "PROJE belgesi satır ekleme (`todo_record_directive`); `deliveries.json` StoreWriter üzerinden"),
    ("realfx.rs", "PROJE belgesi `atomic_write_text`"),
    ("ntfy.rs", "curl'e yapılandırma (stdin borusu), dosya değil"),
    ("varaka_http.rs", "soket yazımı, dosya değil"),
    ("httpface.rs", "iç HTTP yüzü: yalnız TCP soketine yanıt başlığı/gövdesi (`write_all`), dosya değil"),
    ("statusfile.rs", "yalnız #[cfg(test)] geçici dosyalar; üretim kodu durum dosyasını yalnız okur"),
    ("brainws.rs", "beyin çalışma alanı dosyaları: `CLAUDE.md` (kalıcı belge, durum belgesi değil), `NOTLAR.md` ekleme, `brain_mcp.json` nabzı (durum belgesi değil, `steward.touch_brain_mcp` ile aynı)"),
    ("mcpsteward.rs", "MCP stdio sunucusu: yalnız stdout'a JSON-RPC yanıt satırı (`write_all`), dosya yazmaz"),
    ("worldx.rs", "yalnız #[cfg(test)] geçici dosyalar"),
    ("facts.rs", "yalnız #[cfg(test)] geçici dosyalar"),
    ("brainws.rs", "rs/proc G8a: beyin ÇALIŞMA ALANI dosyaları (`CLAUDE.md`/`NOTLAR.md`; Python `ensure_workspace` ile aynı), durum belgesi değil"),
];

fn src_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            src_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn only_storewriter_writes_state_documents() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    src_files(&src, &mut files);
    let needles = [
        "fs::write(",
        "File::create(",
        "OpenOptions::new()",
        "atomic_write",
        "fs::rename(",
        ".write_all(",
        "docs.write(",
        ".write(&name",
        ".write(&docname",
    ];
    let state_docs = [
        "\"state.json\"",
        "\"questions.json\"",
        "\"ideas.json\"",
        "\"projects.json\"",
        "\"jobs.json\"",
    ];
    let mut writers = std::collections::BTreeSet::new();
    for f in &files {
        let rel = f.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
        if rel == "callers.rs" {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        let code: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        if code.iter().any(|l| needles.iter().any(|n| l.contains(n))) {
            writers.insert(rel.clone());
        }
        // durum belgesi adı yazan koddan başka dosyada yazma çağrısıyla BİRLİKTE geçmemeli (okuma serbest: reader/shadow/...)
        if rel != "storewrite.rs"
            && code
                .iter()
                .any(|l| state_docs.iter().any(|n| l.contains(n)))
            && code.iter().any(|l| needles.iter().any(|n| l.contains(n)))
            && !["engine.rs", "worldx.rs", "facts.rs"].contains(&rel.as_str())
        {
            panic!("{rel}: durum belgesi adı + yazma çağrısı aynı dosyada; StoreWriter'a taşıyın ya da gözden geçirip listeye yazın");
        }
    }
    let allowed: std::collections::BTreeSet<String> =
        WRITERS.iter().map(|(f, _)| f.to_string()).collect();
    let unexpected: Vec<_> = writers.difference(&allowed).collect();
    assert!(
        unexpected.is_empty(),
        "yeni dosya yazıcıları (gözden geçirip WRITERS'a gerekçeyle ekleyin): {unexpected:?}"
    );
}

// ---- (6) bütünleşik: ExportInputs, ExportCtx'e takılır ---------------------------------------------------------------------------

mod export {
    use super::*;
    use cops_steward_engine::ideaexport::{idea_export, ExportCtx};
    use cops_steward_engine::remotesess::RemoteIo;
    use cops_steward_engine::tododoc::DocEnv;
    use std::collections::HashSet;

    struct NoRemote;
    impl RemoteIo for NoRemote {
        fn rows(&mut self, _h: &str) -> Option<Vec<serde_json::Map<String, Value>>> {
            None
        }
        fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
            panic!("yerel projede uzak yazım olmamalı")
        }
    }

    fn setup(mode: &str) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let proj = d.join("work/p1");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("TODO.md"), "# TODO\n").unwrap();
        std::fs::write(
            d.join("settings.json"),
            json!({"steward": {"mode": mode}}).to_string(),
        )
        .unwrap();
        std::fs::create_dir_all(d.join("steward")).unwrap();
        std::fs::write(
            d.join("steward/projects.json"),
            json!({"p1": {"name": "p1", "phase": "planned"}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            d.join("steward/ideas.json"),
            json!([{"id": "i1", "text": "bir fikir", "created_at": 1.0, "status": "new", "project": "p1", "source": "", "exported": [], "reason": ""}])
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            d.join("roster.tsv"),
            format!("name\tcwd\tmodel\tcli\np1\t{}\tm\n", proj.display()),
        )
        .unwrap();
        std::fs::write(d.join("models.tsv"), "name\tmodel\np1\tm\n").unwrap();
        (tmp, proj)
    }

    fn run(mode: &str, actor: &str) -> (Value, String, ExportInputs) {
        let (tmp, proj) = setup(mode);
        let d = tmp.path();
        let clock = FixedClock(1700000000.0);
        let inp = ExportInputs::load(d, "default", &clock).unwrap();
        let writer = StoreWriter::new(d, "default");
        let reader = writer.reader();
        let s = reader.settings().unwrap();
        let cfg = reader.config(&s, "default").unwrap();
        let index = reader.ownership_index(&s).unwrap();
        let world = reader.world(
            "default",
            &cfg,
            &index,
            &reader.state("default").unwrap_or_default(),
            None,
        );
        let known: HashSet<String> = HashSet::new();
        let owned = serde_json::Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: false,
            known_hosts: &known,
            owned: &owned,
        };
        let res = {
            let cwd_of = inp.cwd.as_fn();
            let ctx = ExportCtx {
                env: &env,
                writer: &writer,
                sid: "default",
                observe: inp.observe,
                stamp: &inp.stamp,
                now: inp.now,
                cwd_of: &cwd_of,
            };
            idea_export(
                &ctx,
                &mut NoRemote,
                &json!({"id": "i1", "kind": "todo", "actor": actor}),
            )
        };
        (
            res,
            std::fs::read_to_string(proj.join("TODO.md")).unwrap(),
            inp,
        )
    }

    #[test]
    fn inputs_feed_idea_export() {
        utc();
        // act + brain: gerçek yazım, damga yerel tarih
        let (res, todo, inp) = run("act", "brain");
        assert_eq!(res["ok"], true, "{res}");
        assert!(!inp.observe);
        assert_eq!(inp.stamp, "2023-11-14");
        assert_eq!(
            inp.cwd
                .try_resolve("p1")
                .as_deref()
                .map(|c| c.ends_with("work/p1")),
            Some(true)
        );
        assert!(
            todo.contains("bir fikir") && todo.contains("2023-11-14"),
            "{todo}"
        );
        // observe: Python `http_idea_export` kuru koşuyu YALNIZ uzak projelerde uygular, yerel klasöre observe+brain de yazar
        // (`ideaexport.rs` aynen taşıdı); burada observe girdisinin doğru okunduğu doğrulanır
        let (res, todo, inp) = run("observe", "brain");
        assert!(inp.observe);
        assert_eq!(res["ok"], true, "{res}");
        assert!(todo.contains("bir fikir"), "{todo}");
        let (_res, todo, _) = run("observe", "human");
        assert!(todo.contains("bir fikir"), "{todo}");
    }
}
