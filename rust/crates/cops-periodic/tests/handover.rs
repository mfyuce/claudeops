//! C7 dilim 4: devir mekanizması KANITI: Python ve Rust zamanlayıcı aynı işi aynı dakikada ASLA koşmaz.
//! Python tarafı = `periodic.is_due(load_config()[iş], durum)` (gerçek Python, dosya baytlarından); Rust tarafı = `rust_due`.
//! Her devir/geri alma adımından sonra (çökme noktaları dahil) 24 saatlik dakika dakika benzetimde `python_due && rust_due` hiç doğru olmaz.
//! Varsayılan (devir yok): Rust hiçbir işi koşmaz.
use cops_periodic::handover::{
    handback, handback_upto, handover, handover_upto, python_due, rust_due, HandoverError,
    HANDOVER_JOBS,
};
use cops_periodic::schedule::Env;
use cops_periodic::state::State;
use cops_state::StateDir;
use std::path::{Path, PathBuf};
use std::process::Command;

const ENV: Env = Env {
    disk_used_pct: None,
};
const T0: f64 = 1_700_000_000.0;

fn setup(seed: Option<&str>) -> (tempfile::TempDir, StateDir, State) {
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    if let Some(s) = seed {
        std::fs::write(dir.join("periodic.json"), s).unwrap();
    }
    let st = State::open(&d.path().join("periodic.db")).unwrap();
    (d, dir, st)
}

/// 24 saat, dakikada bir: (Python koştu sayısı, Rust koştu sayısı); çift koşu = panik.
fn sim(dir: &StateDir, st: &State, job: &str) -> (u32, u32) {
    let (mut p, mut r) = (0, 0);
    for m in 0..24 * 60 {
        let now = T0 + f64::from(m) * 60.0;
        let (pd, rd) = (
            python_due(dir, job, now, &ENV).unwrap(),
            rust_due(dir, st, job, now, &ENV).unwrap(),
        );
        assert!(!(pd && rd), "{job}: dakika {m} İKİ TARAF DA koşar");
        p += u32::from(pd);
        r += u32::from(rd);
    }
    (p, r)
}

const PY: &str = r#"
import sys, json, os, datetime
sys.path.insert(0, sys.argv[1])
from claudeops import periodic
periodic.CONFIG_JSON = os.path.join(sys.argv[2], "periodic.json")
periodic.STATE_JSON = os.path.join(sys.argv[2], "periodic_state.json")
cfgs = periodic.load_config()
now = datetime.datetime.fromtimestamp(float(sys.argv[3]))
print(json.dumps({n: periodic.is_due(cfgs[n], {}, now) for n in sys.argv[4:]}))
"#;

fn real_python_due(dir: &Path) -> serde_json::Value {
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let base = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    let mut args: Vec<String> = HANDOVER_JOBS.iter().map(|s| s.to_string()).collect();
    args.insert(0, format!("{}", T0));
    let o = Command::new("python3")
        .args(["-c", PY])
        .arg::<PathBuf>(py)
        .arg(dir)
        .args(args)
        .env_clear()
        .env("HOME", dir)
        .env("CLAUDEOPS_DIR", dir)
        .env("PATH", "/usr/bin:/bin")
        .env(
            "PYTHONUSERBASE",
            String::from_utf8(base.stdout).unwrap().trim(),
        )
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn default_is_all_python_rust_never_runs() {
    let (d, dir, st) = setup(None);
    for j in HANDOVER_JOBS {
        let (p, r) = sim(&dir, &st, j);
        assert!(p > 0, "{j}: Python koşmalı (varsayılan açık işler)");
        assert_eq!(r, 0, "{j}: devir yokken Rust koşmaz");
    }
    let real = real_python_due(d.path());
    for j in HANDOVER_JOBS {
        assert_eq!(
            real[j],
            python_due(&dir, j, T0, &ENV).unwrap(),
            "{j}: gerçek Python == Rust python_due"
        );
    }
}

#[test]
fn handover_steps_never_double_run_and_end_state_is_rust_only() {
    for stop in 1..=3u8 {
        let (_d, dir, st) = setup(None);
        handover_upto(&dir, &st, "orphan_watch", stop).unwrap();
        let (p, r) = sim(&dir, &st, "orphan_watch");
        match stop {
            1 => assert!(p > 0 && r == 0, "adım 1: Python sürer, Rust kapalı"),
            2 => assert!(
                p == 0 && r == 0,
                "adım 2: ikisi de kapalı (iş kaçar, çift koşmaz)"
            ),
            _ => assert!(p == 0 && r > 0, "adım 3: yalnız Rust"),
        }
    }
}

#[test]
fn handback_steps_never_double_run_and_end_state_is_python_only() {
    for stop in 1..=3u8 {
        let (_d, dir, st) = setup(None);
        handover_upto(&dir, &st, "host_probe", 3).unwrap();
        handback_upto(&dir, &st, "host_probe", stop).unwrap();
        let (p, r) = sim(&dir, &st, "host_probe");
        match stop {
            1 | 2 if stop == 1 => assert!(p == 0 && r == 0, "geri alma 1: ikisi de kapalı"),
            2 => assert!(p > 0 && r == 0, "geri alma 2: Python açık, Rust kapalı"),
            _ => assert!(p > 0 && r == 0, "geri alma 3: yalnız Python"),
        }
    }
    let (_d, dir, st) = setup(None);
    handover_upto(&dir, &st, "model_watch", 3).unwrap();
    handback(&dir, &st, "model_watch").unwrap();
    assert!(st.owners().unwrap().is_empty());
}

#[test]
fn real_python_agrees_after_handover_and_other_jobs_untouched() {
    let (d, dir, st) = setup(Some(
        r#"{"jobs":{"host_probe":{"interval_hours":1}},"other":[1]}"#,
    ));
    handover(&dir, &st, "orphan_watch").unwrap();
    let real = real_python_due(d.path());
    assert_eq!(
        real["orphan_watch"], false,
        "Python devredilen işi koşmamalı"
    );
    for j in ["host_probe", "model_watch", "usage_refresh"] {
        assert_eq!(
            real[j],
            python_due(&dir, j, T0, &ENV).unwrap(),
            "{j}: devredilmeyen iş Python'da sürer"
        );
    }
    assert_eq!(
        real["host_probe"], true,
        "interval<24s iş hep zamanı gelmiş"
    );
    for j in HANDOVER_JOBS {
        sim(&dir, &st, j);
    }
    assert!(rust_due(&dir, &st, "orphan_watch", T0, &ENV).unwrap());
    assert!(!rust_due(&dir, &st, "host_probe", T0, &ENV).unwrap());
    // dosyadaki öteki ayarlar korunur
    let raw = std::fs::read_to_string(dir.join("periodic.json")).unwrap();
    assert!(raw.contains("\"other\"") && raw.contains("\"interval_hours\": 1"));
}

#[test]
fn enabled_off_before_handover_stays_off_everywhere() {
    let (_d, dir, st) = setup(Some(r#"{"jobs":{"usage_refresh":{"enabled":"off"}}}"#));
    handover_upto(&dir, &st, "usage_refresh", 3).unwrap();
    let (p, r) = sim(&dir, &st, "usage_refresh");
    assert_eq!((p, r), (0, 0), "kapalı iş devirle açılmaz");
    handback(&dir, &st, "usage_refresh").unwrap();
    assert_eq!(
        sim(&dir, &st, "usage_refresh"),
        (0, 0),
        "geri alınca da kapalı kalır"
    );
}

#[test]
fn only_the_quartet_and_no_double_handover() {
    let (_d, dir, st) = setup(None);
    // dilim 11: `memory_prv`/`disk_clean` devredilebilir; `chat_backup` BİLEREK değil (READY'de yok: NoHooks + dump_db = hiç koşmaz)
    for j in ["chat_backup", "nojob"] {
        assert!(
            matches!(handover(&dir, &st, j), Err(HandoverError::NotAllowed(_))),
            "{j}"
        );
    }
    // dörtlünün hepsinin Rust yürütücüsü var (yürütücüsüz iş devredilemez)
    for j in HANDOVER_JOBS {
        assert!(cops_periodic::exec::READY.contains(&j), "{j}");
    }
    handover(&dir, &st, "orphan_watch").unwrap();
    assert_eq!(
        handover(&dir, &st, "orphan_watch"),
        Err(HandoverError::AlreadyOwned)
    );
    assert_eq!(
        handback(&dir, &st, "host_probe"),
        Err(HandoverError::NotOwned)
    );
}

#[test]
fn corrupt_config_refuses_without_writing() {
    let (_d, dir, st) = setup(Some("{bozuk"));
    assert!(matches!(
        handover(&dir, &st, "orphan_watch"),
        Err(HandoverError::Io(_))
    ));
    assert_eq!(
        std::fs::read_to_string(dir.join("periodic.json")).unwrap(),
        "{bozuk"
    );
}

#[test]
fn rust_enabled_toggle_via_api_keeps_file_marker() {
    use cops_periodic::api::{overview, post, Ctx, Reply};
    let (_d, dir, st) = setup(None);
    handover_upto(&dir, &st, "host_probe", 3).unwrap();
    let c = Ctx {
        dir: &dir,
        state: &st,
        now: T0,
        env: ENV,
    };
    let r = post(
        &c,
        br#"{"action":"set","id":"host_probe","fields":{"enabled":"off"}}"#,
    );
    assert!(matches!(r, Reply::Json { status: 200, .. }));
    assert_eq!(sim(&dir, &st, "host_probe"), (0, 0));
    let file = std::fs::read_to_string(dir.join("periodic.json")).unwrap();
    assert!(
        file.contains("\"enabled\": \"off\""),
        "dosya devir işareti kalır"
    );
    post(
        &c,
        br#"{"action":"set","id":"host_probe","fields":{"enabled":"on"}}"#,
    );
    let (p, r) = sim(&dir, &st, "host_probe");
    assert!(p == 0 && r > 0);
    let Reply::Json { body, .. } = overview(&c) else {
        panic!()
    };
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v["jobs"]["host_probe"]["config"]["enabled"], "on",
        "panel Rust'ın değerini görür"
    );
}
