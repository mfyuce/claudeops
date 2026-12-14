//! D5 self doğrulama: GERÇEK `Runner::self_verify` + `recover_self_verify` + `RealReviewEnv::spawn_piped` SAHTE doğrulayıcı ikilisiyle
//! (Python `parity/verify_golden.py` = GERÇEK `web_review.self_verify`). Gerçek claude/codex/agy/ucli ÇALIŞMAZ, abonelik/kota yanmaz.
//! Karşılaştırılan: dönüş, `findings.json`, `log_event` çağrıları (sıralı), çağrı günlüğü (argv + ortam ADLARI + anahtar UZUNLUĞU),
//! süreç sızıntısı, agy izole HOME. Anahtar değeri durum ağacında/çağrı günlüğünde/olaylarda aranır (YOK).
mod common;
use common::*;
use cops_review_run::selfverify::{SelfVerifyCfg, VerifyResult};
use cops_review_run::verify::{verify_agy_slot, VerifyCfg};
use cops_state::json::{Json, Map};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/verify.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/verify.json")).unwrap()
}

/// `web_review.verify_candidates(cfg, project)`: projenin `new` bulguları; önem, rapor dosyası, ref sırasıyla; en çok 20; `id` eklenir.
fn verify_candidates(findings: &Value, project: &str) -> Vec<Map> {
    let mut rows: Vec<Value> = findings
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| v["project"] == project && v["state"] == "new")
        .map(|(k, v)| {
            let mut v = v.clone();
            v.as_object_mut().unwrap().insert("id".into(), json!(k));
            v
        })
        .collect();
    let key =
        |r: &Value, k: &str, d: &str| r.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
    rows.sort_by_key(|r| {
        (
            key(r, "severity", "P9"),
            key(r, "review_file", ""),
            key(r, "ref", ""),
        )
    });
    rows.truncate(20);
    rows.iter()
        .map(|r| match Json::parse(&r.to_string()).unwrap() {
            Json::Object(m) => m,
            _ => unreachable!(),
        })
        .collect()
}

fn ret_json(r: &VerifyResult) -> Value {
    let opt = |s: &str| if s.is_empty() { Value::Null } else { json!(s) };
    json!({
        "ok": r.ok, "code": r.code, "error": r.error,
        "project": opt(&r.project), "session": opt(&r.session),
        "findings": if r.ok { json!(r.findings) } else { Value::Null },
    })
}

fn same_ret(name: &str, tag: &str, got: &Value, want: &Value) {
    // Python `.get`: başarıda `error`/`code` anahtarı yok (None); hatada `project`/`session`/`findings` yok
    let fix = |v: &Value| {
        let mut v = v.clone();
        for k in ["error", "code"] {
            if v[k] == json!("") {
                v[k] = Value::Null;
            }
        }
        v
    };
    assert!(
        same(&fix(got), &fix(want)),
        "{name}: {tag}\n got {got}\nwant {want}"
    );
}

fn run_one(fx: &Value, v: &Value, d: &std::path::Path) {
    let name = s(&v["name"]);
    let inp = &v["in"];
    let l = Lay { d: d.to_path_buf() };
    let root = l.d.to_str().unwrap().to_string();
    // sahte ikililer (claude yok = `no_bin`)
    reset(&l, &inp["fake"]);
    if inp["no_bin"].as_bool().unwrap() {
        std::fs::remove_file(l.bin().join("claude")).unwrap();
    }
    if !inp["keys"].as_bool().unwrap() {
        std::fs::remove_file(l.home().join(".claude/claudeops/ucli_api_key")).unwrap();
    }
    // Python'un tohumladığı bulgular
    let pre = {
        let t = serde_json::to_string(&v["pre"])
            .unwrap()
            .replace("@ROOT@", &root);
        serde_json::from_str::<Value>(&t).unwrap()
    };
    std::fs::create_dir_all(l.steward()).unwrap();
    std::fs::write(
        l.steward().join("findings.json"),
        serde_json::to_string_pretty(&pre).unwrap(),
    )
    .unwrap();
    let now = fx["now"].as_f64().unwrap();
    let w = world(
        &l,
        &[],
        1.0,
        Some(now),
        Some(Duration::from_secs_f64(inp["timeout"].as_f64().unwrap())),
    );
    for k in inp["jobs"].as_array().unwrap() {
        w.runner.insert_job_for_test(s(k));
    }
    let cfg = SelfVerifyCfg {
        verify: VerifyCfg {
            review_verify_provider: s(&inp["provider"]).into(),
            review_verify_model: s(&inp["model"]).into(),
            review_claude_effort: s(&inp["effort"]).into(),
            review_codex_effort: s(&fx["cfg"]["review_codex_effort"]).into(),
            review_agy_allow: s(&inp["agy_allow"]).into(),
            review_agy_jail: fx["cfg"]["review_agy_jail"].as_bool().unwrap(),
            review_codex_models: s(&inp["codex_models"]).into(),
            review_evren_models: s(&inp["evren_models"]).into(),
            review_agy_models: s(&inp["agy_models"]).into(),
        },
        lang: s(&inp["lang"]).into(),
    };
    let findings_now = || -> Value {
        serde_json::from_str(&rd(&l.steward().join("findings.json")).unwrap()).unwrap()
    };
    let mut rows = verify_candidates(&findings_now(), "proj");
    if let Some(n) = inp["rows_n"].as_u64() {
        rows.truncate(n as usize);
    }
    let cwd = if inp["cwd_missing"].as_bool().unwrap() {
        format!("{root}/proj-yok")
    } else {
        format!("{root}/proj")
    };
    let slot = verify_agy_slot(&cwd);
    let (mut ret, mut ret2, mut n) = (Value::Null, Value::Null, Value::Null);
    match s(&inp["action"]) {
        "run" => {
            ret = ret_json(&w.runner.self_verify(&cfg, "proj", &cwd, &rows, false));
        }
        "twice" => {
            let mut r = w.runner.self_verify(&cfg, "proj", &cwd, &rows, true);
            ret = ret_json(&r);
            ret2 = ret_json(&w.runner.self_verify(&cfg, "proj", &cwd, &rows, true));
            r.handle
                .take()
                .expect("arka plan iş parçacığı")
                .join()
                .unwrap();
        }
        "recover" => n = json!(w.runner.recover_self_verify()),
        "recover_live" => {
            let mut r = w.runner.self_verify(&cfg, "proj", &cwd, &rows, true);
            ret = ret_json(&r);
            n = json!(w.runner.recover_self_verify());
            r.handle
                .take()
                .expect("arka plan iş parçacığı")
                .join()
                .unwrap();
        }
        a => panic!("{name}: bilinmeyen eylem {a}"),
    }
    assert!(
        !w.runner.self_verify_running("proj"),
        "{name}: doğrulama iş parçacığı bitti"
    );
    // çağrı günlüğü + sızıntı
    let mut calls = vec![];
    let mut pids = vec![];
    for ln in rd(&l.bin().join("calls.jsonl")).unwrap_or_default().lines() {
        let mut e: Value = serde_json::from_str(ln).unwrap();
        pids.push(
            e.as_object_mut()
                .unwrap()
                .remove("pid")
                .unwrap()
                .as_i64()
                .unwrap(),
        );
        calls.push(norm(&e, &root));
    }
    let end = Instant::now() + Duration::from_secs(20);
    let mut leaks: Vec<i64> = pids.iter().copied().filter(|p| alive(*p)).collect();
    while !leaks.is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
        leaks.retain(|p| alive(*p));
    }
    assert!(leaks.is_empty(), "{name}: sızan süreç {leaks:?}");
    let slotn = |x: &Value| -> Value {
        serde_json::from_str(
            &x.to_string()
                .replace(&format!("agy_home_{slot}"), "agy_home_@SLOT@"),
        )
        .unwrap()
    };
    let events: Vec<Value> = w
        .settings
        .events
        .lock()
        .unwrap()
        .iter()
        .map(|(e, f)| norm(&json!([e, to_json(f)]), &root))
        .collect();
    let fnd = norm(&find_norm(&findings_now()), &root);
    let agy_home: Vec<String> = {
        let mut v: Vec<String> = std::fs::read_dir(l.steward())
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with("agy_home"))
                    .map(|n| n.replace(&format!("agy_home_{slot}"), "agy_home_@SLOT@"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    };
    let py = &v["py"];
    same_ret(name, "ret", &ret, &py["ret"]);
    same_ret(name, "ret2", &ret2, &py["ret2"]);
    assert_eq!(n, py["n"], "{name}: kurtarılan sayı");
    assert!(
        same(&slotn(&json!(calls)), &py["calls"]),
        "{name}: çağrı günlüğü\n got {}\nwant {}",
        slotn(&json!(calls)),
        py["calls"]
    );
    assert!(
        same(&fnd, &py["findings"]),
        "{name}: findings\n got {}\nwant {}",
        serde_json::to_string_pretty(&fnd).unwrap(),
        serde_json::to_string_pretty(&py["findings"]).unwrap()
    );
    assert!(
        same(&slotn(&json!(events)), &py["events"]),
        "{name}: olaylar\n got {}\nwant {}",
        slotn(&json!(events)),
        py["events"]
    );
    assert_eq!(json!(agy_home), py["agy_home"], "{name}: agy HOME");
    assert_eq!(
        json!(w.runner.running_keys()),
        py["jobs"],
        "{name}: iş kayıtları"
    );
    // anahtar sızıntı denetimi: durum ağacında, çağrı günlüğünde, olaylarda ve Debug'ta ham sahte anahtar YOK
    let sk = "sk-VERIFY-Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2";
    let mut all = vec![l.bin().join("calls.jsonl")];
    fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rdir) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rdir.flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                collect(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    collect(&l.state(), &mut all);
    for f in all {
        assert!(
            !rd(&f).unwrap_or_default().contains(sk),
            "{name}: anahtar sızıntısı {}",
            f.display()
        );
    }
    assert!(!format!("{events:?}{ret:?}").contains(sk));
    assert!(
        !w.runner.self_verify_running(""),
        "{name}: iş parçacığı kaldı"
    );
}

#[test]
fn self_verify_matches_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let base = tempfile::tempdir().unwrap();
    let only = std::env::var("VERIFY_ONLY").ok();
    let mut n = 0;
    for v in fx["vectors"].as_array().unwrap() {
        if only.as_deref().is_some_and(|o| !s(&v["name"]).contains(o)) {
            continue;
        }
        n += 1;
        run_one(&fx, v, base.path());
    }
    if only.is_none() {
        assert!(n >= 15, "doğrulama vektör sayısı {n}");
    }
}

fn _assert_sync<T: Sync + Send>() {}
#[test]
fn self_verify_types_are_sync() {
    _assert_sync::<cops_review_run::runner::Runner>();
    _assert_sync::<SelfVerifyCfg>();
    _assert_sync::<cops_review_run::guards::OpenRuns>();
}
