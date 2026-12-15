//! D1 paritesi: `parity/argv_golden.py` (Python `web_review.py` kehaneti) -> `fixtures/argv.json`.
//! Her vektör Rust işleviyle yeniden hesaplanır ve bayt bayt karşılaştırılır; anahtar sızıntısı ve `Sync` ayrı testler.
use cops_review_core::targets::ReviewTarget;
use cops_review_run::argv::*;
use cops_review_run::job::*;
use cops_review_run::secret::{EnvPairs, Secret};
use cops_review_run::verify::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

const HOME: &str = "/H";

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/argv.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/argv.json")).unwrap()
}

fn st(v: &Value) -> String {
    v.as_str()
        .unwrap_or_else(|| panic!("dize bekleniyor: {v}"))
        .to_string()
}
fn sv(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(st).collect()
}
fn subst(s: &str, root: &str) -> String {
    s.replace("@ROOT@", root).replace("@HOME@", HOME)
}
/// JSON ağacındaki tüm dizelerde yer tutucuları değiştirir.
fn deep(v: &Value, root: &str) -> Value {
    match v {
        Value::String(s) => Value::String(subst(s, root)),
        Value::Array(a) => Value::Array(a.iter().map(|x| deep(x, root)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), deep(x, root))).collect())
        }
        x => x.clone(),
    }
}
fn pairs(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| (st(&p[0]), st(&p[1])))
        .collect()
}

struct Probe {
    sup: HashSet<String>,
    reasoning: HashMap<String, Vec<String>>,
}
impl UcliProbe for Probe {
    fn supports(&self, flag: &str) -> bool {
        self.sup.contains(flag)
    }
    fn reasoning_effort(&self, model: &str, level: &str) -> Option<String> {
        self.reasoning
            .get(model)
            .filter(|l| l.iter().any(|x| x == level))
            .map(|_| level.to_string())
    }
}

/// Python `FakeAgy` ikizi (`parity/argv_golden.py`): kademe tablosu fixture'dan.
struct Agy(HashMap<String, Vec<String>>);
impl AgyEffort for Agy {
    fn model_effort_levels(&self, model: &str) -> Vec<String> {
        self.0.get(model).cloned().unwrap_or_default()
    }
    fn resolve_effort(&self, model: &str, _requested: &str) -> String {
        match model {
            "gemini-nores" => String::new(),
            "gemini-3-flash" => "low".into(),
            _ => "high".into(),
        }
    }
}
fn agy_from(table: &Value) -> Agy {
    Agy(table
        .as_object()
        .unwrap()
        .iter()
        .map(|(m, v)| {
            (
                m.clone(),
                v["levels"]
                    .as_array()
                    .map(|a| a.iter().map(st).collect())
                    .unwrap_or_default(),
            )
        })
        .collect())
}

fn env_map(e: &EnvPairs) -> BTreeMap<String, String> {
    e.iter()
        .map(|(k, v)| (k.clone(), v.expose().to_string()))
        .collect()
}
fn env_json(e: &EnvPairs) -> Value {
    Value::Array(
        e.iter()
            .map(|(k, v)| serde_json::json!([k, v.expose()]))
            .collect(),
    )
}

fn opt_i(v: &Value, k: &str, dflt: Option<i64>) -> Option<i64> {
    match v.get(k) {
        None => dflt,
        Some(Value::Null) => None,
        Some(x) => x.as_i64(),
    }
}
fn geti(v: &Value, k: &str, d: i64) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(d)
}
fn gets(v: &Value, k: &str, d: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or(d).to_string()
}

fn job_cfg(c: &Value) -> JobCfg {
    let b = BudgetCfg {
        review_max_context_kib: geti(c, "review_max_context_kib", 0),
        review_max_read_kib: geti(c, "review_max_read_kib", 0),
        review_evren_script: gets(c, "review_evren_script", ""),
        review_max_compactions: geti(c, "review_max_compactions", 24),
        review_max_tool_calls: geti(c, "review_max_tool_calls", 30),
        review_max_wall_secs: opt_i(c, "review_max_wall_secs", Some(900)),
        review_request_timeout_secs: opt_i(c, "review_request_timeout_secs", Some(300)),
        review_timeout_minutes: c
            .get("review_timeout_minutes")
            .and_then(Value::as_f64)
            .unwrap_or(45.0),
        review_max_output_tokens: opt_i(c, "review_max_output_tokens", Some(32768)),
        review_evren_effort: gets(c, "review_evren_effort", "medium"),
    };
    let auth = gets(c, "review_claude_auth", "api");
    JobCfg {
        budget: b,
        review_claude_effort: gets(c, "review_claude_effort", "low"),
        review_codex_effort: gets(c, "review_codex_effort", "low"),
        review_copilot_effort: gets(c, "review_copilot_effort", "low"),
        claude_is_subscription: auth.trim().to_lowercase() == "subscription",
        review_agy_allow: gets(c, "review_agy_allow", ""),
        review_agy_jail: c
            .get("review_agy_jail")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    }
}

fn bin_of(n: &str) -> String {
    format!("/b/{n}")
}

fn run_job_vector(fx: &Value, v: &Value, root: &str) -> Result<(), String> {
    let inp = deep(&v["in"], root);
    let exp = deep(&v["out"], root);
    let cfg = job_cfg(&inp["cfg"]);
    let probe = Probe {
        sup: sv(&inp["supports"]).into_iter().collect(),
        reasoning: fx["reasoning"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(m, l)| (m.clone(), sv(l)))
            .collect(),
    };
    let target = ReviewTarget {
        mode: st(&inp["mode"]),
        model: st(&inp["model"]),
        slug: st(&inp["slug"]),
        effort: st(&inp["effort"]),
        lens: st(&inp["lens"]),
    };
    let key = Secret::new(st(&inp["key"]));
    let agy = agy_from(&fx["agy_table"]);
    let agy_models: Vec<String> = inp["agy_models"]
        .as_array()
        .map(|a| a.iter().map(st).collect())
        .unwrap_or_default();
    let default_log = subst(&st(&fx["agy_log_dir_default"]), root);
    let log = inp["agy_log_dir"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| default_log.clone());
    let key_file = format!("{HOME}/.claude/claudeops/anthropic_review_key");
    let rustup = format!("{HOME}/.rustup");
    let bwrap = inp["bwrap"].as_str().map(str::to_string);
    let resolver = |n: &str| bin_of(n);
    let host = JobHost {
        resolved_binary: &resolver,
        ucli_binary: "/f/ucli",
        probe: &probe,
        endpoint: "https://evren.test/v1",
        ucli_key: &key,
        anthropic_key: &key,
        anthropic_key_file: &key_file,
        agy_models: &agy_models,
        agy: &agy,
        bwrap: bwrap.as_deref(),
        root,
        rustup_home: inp["rustup"]
            .as_bool()
            .unwrap_or(false)
            .then_some(rustup.as_str()),
        agy_log_dir: &log,
        real_agy_log_dir: &default_log,
    };
    let prompt0 = subst(&st(&fx["prompts0"][st(&inp["prompt0"])]), root);
    let rpath = exp.get("file").and_then(Value::as_str).map(str::to_string);
    let cwd = format!("{root}/proj");
    // Python ucli_budget'tan ÖNCE dizini kurar (realpath var olan öneki çözer).
    if let Some(r) = &rpath {
        std::fs::create_dir_all(std::path::Path::new(r).parent().unwrap()).unwrap();
    }
    let rp = rpath
        .clone()
        .unwrap_or_else(|| format!("{root}/reviews/x/y.md"));
    let got = plan_job_argv(
        &JobInput {
            cfg: &cfg,
            cwd: &cwd,
            target: &target,
            prompt: &prompt0,
            rpath: &rp,
            lang: &st(&inp["lang"]),
            slot: 0,
        },
        &host,
    );
    match (got, exp.get("err")) {
        (Err(e), Some(x)) => (e == st(x))
            .then_some(())
            .ok_or(format!("hata iletisi: {e} != {x}")),
        (Ok(j), None) => {
            let want_argv = sv(&exp["argv"]);
            if j.argv != want_argv {
                return Err(format!("argv\n got {:?}\nwant {:?}", j.argv, want_argv));
            }
            let want_env: BTreeMap<String, String> = exp["env"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, x)| (k.clone(), st(x)))
                .collect();
            if env_map(&j.env_extra) != want_env {
                return Err(format!("env {:?} != {:?}", env_map(&j.env_extra), want_env));
            }
            let want_prompt = format!("{prompt0}{}", st(&exp["prompt_suffix"]));
            if j.prompt != want_prompt {
                return Err("istem eki farklı".into());
            }
            if j.agy_log_dir != st(&exp["agy_log_dir"]) {
                return Err(format!(
                    "agy_log_dir {} != {}",
                    j.agy_log_dir, exp["agy_log_dir"]
                ));
            }
            Ok(())
        }
        (g, w) => Err(format!("sonuç türü: {g:?} / {w:?}")),
    }
}

fn verify_cfg(c: &Value) -> VerifyCfg {
    VerifyCfg {
        review_verify_provider: gets(c, "review_verify_provider", ""),
        review_verify_model: gets(c, "review_verify_model", ""),
        review_claude_effort: gets(c, "review_claude_effort", ""),
        review_codex_effort: gets(c, "review_codex_effort", "low"),
        review_agy_allow: gets(c, "review_agy_allow", ""),
        review_agy_jail: c
            .get("review_agy_jail")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        review_codex_models: gets(c, "review_codex_models", ""),
        review_evren_models: gets(c, "review_evren_models", ""),
        review_agy_models: gets(c, "review_agy_models", ""),
    }
}

fn check(fx: &Value, v: &Value, root: &str) -> Result<(), String> {
    let f = st(&v["fn"]);
    let inp = deep(&v["in"], root);
    let out = deep(&v["out"], root);
    let eq = |got: Value| -> Result<(), String> {
        if got == out {
            Ok(())
        } else {
            Err(format!("\n got {got}\nwant {out}"))
        }
    };
    match f.as_str() {
        "claude_argv" => eq(serde_json::json!(claude_argv(
            &st(&inp["binary"]),
            &st(&inp["model"]),
            &st(&inp["effort"]),
            &st(&inp["prompt"]),
            inp["json_out"].as_bool().unwrap()
        ))),
        "codex_argv" => eq(serde_json::json!(codex_argv(
            &st(&inp["binary"]),
            &st(&inp["cwd"]),
            &st(&inp["model"]),
            &st(&inp["effort"]),
            &st(&inp["prompt"])
        ))),
        "copilot_argv" => eq(serde_json::json!(copilot_argv(
            &st(&inp["binary"]),
            &st(&inp["model"]),
            &st(&inp["effort"]),
            &st(&inp["prompt"])
        ))),
        "copilot_consts" => eq(serde_json::json!({
            "allow": COPILOT_ALLOW_SHELL, "deny_shell": copilot_deny_shell(), "deny": copilot_deny()})),
        "evren_argv" => {
            let (live, bud) = (sv(&inp["live_flags"]), sv(&inp["budget_flags"]));
            eq(serde_json::json!(evren_argv(&EvrenArgv {
                binary: &st(&inp["binary"]),
                cwd: &st(&inp["cwd"]),
                model: &st(&inp["model"]),
                prompt: &st(&inp["prompt"]),
                endpoint: &st(&inp["endpoint"]),
                supports_io: inp["supports_io"].as_bool().unwrap(),
                live_flags: &live,
                budget_flags: &bud,
                create_dir: &st(&inp["create_dir"]),
            })))
        }
        "agy_argv" => eq(serde_json::json!(agy_argv(
            &st(&inp["binary"]),
            &st(&inp["model"]),
            &st(&inp["prompt"]),
            &agy_from(&inp["table"])
        ))),
        "bwrap_jail" => eq(serde_json::json!(bwrap_jail(
            &sv(&inp["argv"]),
            &st(&inp["home"]),
            &st(&inp["bwrap"])
        ))),
        "effective_wall_secs" => eq(serde_json::json!(effective_wall_secs(
            inp["wall"].as_i64().unwrap(),
            inp["minutes"].as_f64().unwrap()
        ))),
        "clean_env" => {
            let extra: EnvPairs = inp["extra"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|p| (st(&p[0]), Secret::new(st(&p[1]))))
                        .collect()
                })
                .unwrap_or_default();
            eq(env_json(&clean_env(&pairs(&inp["base"]), &extra)))
        }
        "verify_provider" => eq(serde_json::json!(verify_provider(&verify_cfg(&inp["cfg"])))),
        "verify_model" => eq(serde_json::json!(verify_model(&verify_cfg(&inp["cfg"])))),
        "verify_agy_slot" => eq(serde_json::json!(verify_agy_slot(&st(&inp["cwd"])))),
        "verify_argv" => {
            let key = Secret::new(st(&inp["key"]));
            let agy = agy_from(&fx["agy_table"]);
            let rustup = format!("{HOME}/.rustup");
            let bw = inp["bwrap"].as_str().map(str::to_string);
            let probe = Probe {
                sup: HashSet::new(),
                reasoning: HashMap::new(),
            };
            let resolver = |n: &str| bin_of(n);
            let host = JobHost {
                resolved_binary: &resolver,
                ucli_binary: "/f/ucli",
                probe: &probe,
                endpoint: "https://evren.test/v1",
                ucli_key: &key,
                anthropic_key: &key,
                anthropic_key_file: "",
                agy_models: &[],
                agy: &agy,
                bwrap: bw.as_deref(),
                root,
                rustup_home: inp["rustup"].as_bool().unwrap().then_some(rustup.as_str()),
                agy_log_dir: "",
                real_agy_log_dir: "",
            };
            let got = match verify_argv(
                &verify_cfg(&inp["cfg"]),
                &st(&inp["cwd"]),
                &st(&inp["prompt"]),
                &host,
            ) {
                Ok((a, e)) => serde_json::json!({"argv": a, "env": env_json(&e)}),
                Err(e) => serde_json::json!({"err": e}),
            };
            eq(got)
        }
        "run_job" => run_job_vector(fx, v, root),
        other => Err(format!("bilinmeyen vektör: {other}")),
    }
}

#[test]
fn python_vectors_match() {
    let fx = fixture();
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap().join("rev");
    std::fs::create_dir_all(root.join("proj")).unwrap();
    let root = root.to_string_lossy().into_owned();
    let vectors = fx["vectors"].as_array().unwrap();
    assert!(vectors.len() >= 180, "vektör sayısı {}", vectors.len());
    let mut fails = Vec::new();
    for (i, v) in vectors.iter().enumerate() {
        if let Err(e) = check(&fx, v, &root) {
            fails.push(format!(
                "#{i} {} {}: {e}",
                v["fn"],
                v["in"].to_string().chars().take(160).collect::<String>()
            ));
        }
    }
    assert!(
        fails.is_empty(),
        "{} / {} vektör uyuşmadı:\n{}",
        fails.len(),
        vectors.len(),
        fails.iter().take(8).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn api_key_never_in_argv_or_debug() {
    let fx = fixture();
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut checked = 0;
    for v in fx["vectors"].as_array().unwrap() {
        if v["fn"] != "run_job" || v["out"].get("argv").is_none() {
            continue;
        }
        let key = st(&v["in"]["key"]);
        if key.is_empty() {
            continue;
        }
        assert!(key.starts_with("K-"));
        for a in sv(&v["out"]["argv"]) {
            assert!(!a.contains(&key), "anahtar argv'de");
        }
        checked += 1;
    }
    assert!(checked >= 100, "{checked}");
    // Rust tarafı: planın `Debug` çıktısı değeri basmaz; argv'de yok, ortamda var.
    let secret = Secret::new("sk-SECRET-VALUE-0123");
    let probe = Probe {
        sup: ["--effort".to_string()].into_iter().collect(),
        reasoning: HashMap::new(),
    };
    let agy = Agy(HashMap::new());
    let resolver = |n: &str| bin_of(n);
    let host = JobHost {
        resolved_binary: &resolver,
        ucli_binary: "/f/ucli",
        probe: &probe,
        endpoint: "https://e/v1",
        ucli_key: &secret,
        anthropic_key: &secret,
        anthropic_key_file: "/k",
        agy_models: &[],
        agy: &agy,
        bwrap: None,
        root: &root,
        rustup_home: None,
        agy_log_dir: "",
        real_agy_log_dir: "",
    };
    let cfg = job_cfg(&serde_json::json!({}));
    for mode in ["evren", "anthropic", "claude"] {
        let t = ReviewTarget::new(mode, "m", "m");
        let j = plan_job_argv(
            &JobInput {
                cfg: &cfg,
                cwd: "/c",
                target: &t,
                prompt: "p",
                rpath: &format!("{root}/r/x.md"),
                lang: "tr",
                slot: 0,
            },
            &host,
        )
        .unwrap();
        assert!(j.argv.iter().all(|a| !a.contains("SECRET-VALUE")));
        assert!(
            !format!("{j:?}").contains("SECRET-VALUE"),
            "Debug anahtarı bastı"
        );
        assert!(j
            .env_extra
            .iter()
            .any(|(_, v)| v.expose() == secret.expose()));
        assert_eq!(format!("{secret:?}"), "Secret(***)");
    }
}

#[test]
fn hosts_are_sync() {
    fn assert_sync<T: Sync>() {}
    assert_sync::<JobHost<'static>>();
    assert_sync::<JobCfg>();
    assert_sync::<VerifyCfg>();
    assert_sync::<Secret>();
    assert_sync::<BudgetCfg>();
}

#[test]
fn crc32_and_realpath() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
    let tmp = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir_all(base.join("real/sub")).unwrap();
    std::os::unix::fs::symlink(base.join("real"), base.join("lnk")).unwrap();
    let p = |x: &str| base.join(x).to_string_lossy().into_owned();
    assert_eq!(realpath(&p("lnk/sub")), p("real/sub"));
    assert_eq!(realpath(&p("lnk/nope/x")), p("real/nope/x"));
    assert_eq!(realpath(&p("lnk/../real/./sub")), p("real/sub"));
    assert_eq!(realpath(&p("nope/../x")), p("x"));
    assert_eq!(realpath("/"), "/");
    // symlink'li cwd aynı yuva numarasını verir
    assert_eq!(
        verify_agy_slot(&p("lnk/sub")),
        verify_agy_slot(&p("real/sub"))
    );
}
