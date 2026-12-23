//! `realports_wire` kararları GERÇEK Python işlevlerine karşı (`tests/py/wire_oracle.py`: `_resume_lacks_ho`, `_resume_ho_done`,
//! `_oversized_resume` + `_ensure_running` dalı, `_live_sessions`, `_main_model_effort`, `_launch_kwargs`; yalnız dış durum okumaları
//! yamalı). Python çıktısı vaka sırasıyla karşılaştırılır; fark = bu testin kırmızısı (düzeltme Rust tarafında).
use cops_steward_core::types::{Config, Project};
use cops_steward_engine::realports_wire::*;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn repo() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

#[derive(Clone, Default)]
struct W {
    cwd: String,
    cli: String,
    last: Option<Map<String, Value>>,
    rid: Option<String>,
    path: Option<PathBuf>,
    ho_on_open: String,
    limit: i64,
    now: f64,
    project: Option<Project>,
    cfg: Option<Config>,
    default_model: String,
    blueprints: HashMap<String, String>,
}

impl WireData for W {
    fn project_of(&self, n: &str) -> Option<String> {
        ["alfa", "beta"]
            .iter()
            .find(|p| {
                n.strip_prefix(**p).is_some_and(|r| {
                    r.is_empty() || r.starts_with(|c: char| c.is_ascii_digit() || c == '_')
                })
            })
            .map(|p| p.to_string())
    }
    fn blueprint_of(&self, n: &str) -> Option<String> {
        self.blueprints.get(n).cloned()
    }
    fn cwd_of(&self, _: &str) -> String {
        self.cwd.clone()
    }
    fn project_cli(&self, _: &str) -> String {
        self.cli.clone()
    }
    fn last_launch(&self, _: &str) -> Option<Map<String, Value>> {
        self.last.clone()
    }
    fn resume_id(&self, _: &str, _: &str) -> Option<String> {
        self.rid.clone()
    }
    fn jsonl_path(&self, _: &str, sid: Option<&str>) -> Option<PathBuf> {
        sid.and_then(|_| self.path.clone())
    }
    fn project(&self, _: &str) -> Option<Project> {
        self.project.clone()
    }
    fn config(&self) -> Config {
        self.cfg.clone().unwrap_or_else(|| Config {
            ho_on_open: self.ho_on_open.clone(),
            resume_max_context_tokens: self.limit,
            ..Config::default()
        })
    }
    fn default_model(&self) -> String {
        self.default_model.clone()
    }
    fn log(&self, _: &str, _: Value) {}
    fn now(&self) -> f64 {
        self.now
    }
}

fn user(t: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":t}})
}
fn asst(t: &str, tokens: i64) -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":t}],
      "usage":{"input_tokens":tokens,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":1}}})
}

fn rows(kind: &str) -> Vec<Value> {
    match kind {
        "work" => vec![user("is"), asst("yaptim", 10)],
        "rfh" => vec![user("is"), asst("READY FOR HANDOVER ozet", 10)],
        "rfh_user_after" => vec![
            user("is"),
            asst("READY FOR HANDOVER ozet", 10),
            user("devam"),
        ],
        "no_user" => vec![json!({"type":"summary"}), asst("x", 10)],
        "big_work" => vec![user("is"), asst("yaptim", 900_000)],
        "big_rfh" => vec![user("is"), asst("READY FOR HANDOVER ozet", 900_000)],
        "big_no_user" => vec![json!({"type":"summary"}), asst("x", 900_000)],
        _ => vec![],
    }
}

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn write_jsonl(dir: &std::path::Path, tag: &str, kind: &str, age: f64) -> PathBuf {
    let p = dir.join(format!("{tag}.jsonl"));
    let body: String = rows(kind).iter().map(|r| r.to_string() + "\n").collect();
    std::fs::write(&p, body).unwrap();
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs_f64(age);
    std::fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(t)
        .unwrap();
    p
}

fn oracle(input: &Value) -> Value {
    let mut c = Command::new("python3")
        .args([repo().join("rust/crates/cops-steward-engine/tests/py/wire_oracle.py")])
        .current_dir(repo().join("py"))
        .env_clear()
        .env("HOME", tempfile::tempdir().unwrap().path())
        .env("TZ", "UTC")
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONPATH", repo().join("py"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env(
            "PYTHONUSERBASE",
            String::from_utf8(
                Command::new("/usr/bin/python3")
                    .args(["-c", "import site; print(site.getuserbase())"])
                    .output()
                    .unwrap()
                    .stdout,
            )
            .unwrap()
            .trim(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn blueprints() -> HashMap<String, String> {
    HashMap::from([("adhoc20261031_1".to_string(), "adhoc".to_string())])
}

#[test]
fn wire_decisions_match_python() {
    let dir = tempfile::tempdir().unwrap();
    // ---- resume ----
    struct RC {
        w: W,
        fresh: bool,
        desc: String,
    }
    let mut rcs: Vec<RC> = vec![];
    let mut push = |w: W, fresh: bool, desc: String| rcs.push(RC { w, fresh, desc });
    let mut n = 0;
    let mut mk = |kind: &str, age: f64| {
        n += 1;
        write_jsonl(dir.path(), &format!("r{n}"), kind, age)
    };
    let kinds = [
        "work",
        "rfh",
        "rfh_user_after",
        "no_user",
        "big_work",
        "big_rfh",
        "big_no_user",
        "empty",
    ];
    for kind in kinds {
        for age in [10.0, 1000.0] {
            for fresh in [false, true] {
                for ho in ["act", "off"] {
                    for limit in [0_i64, 300_000] {
                        let p = mk(kind, age);
                        push(
                            W {
                                cwd: "/w".into(),
                                cli: "claude".into(),
                                rid: Some("rid".into()),
                                path: Some(p),
                                ho_on_open: ho.into(),
                                limit,
                                now: now_secs(),
                                ..W::default()
                            },
                            fresh,
                            format!("{kind}/{age}/{fresh}/{ho}/{limit}"),
                        );
                    }
                }
            }
        }
    }
    // kapılar: cli, kayıtlı başlatma, cwd, resume id, dosya yok
    let lasts: Vec<Option<Map<String, Value>>> = vec![
        None,
        serde_json::from_value(json!({"cli":"ucli","cli_opts":{"service":"x"}})).unwrap(),
        serde_json::from_value(json!({"cli":"claude"})).unwrap(),
        serde_json::from_value(json!({"cli":"agy"})).unwrap(),
    ];
    for cli in ["claude", "agy", "ucli", "codex"] {
        for last in &lasts {
            for limit in [0_i64, 300_000] {
                for kind in ["work", "big_work", "big_rfh"] {
                    let p = mk(kind, 1000.0);
                    push(
                        W {
                            cwd: "/w".into(),
                            cli: cli.into(),
                            last: last.clone(),
                            rid: Some("rid".into()),
                            path: Some(p),
                            ho_on_open: "act".into(),
                            limit,
                            now: now_secs(),
                            ..W::default()
                        },
                        false,
                        format!("gate {cli}/{last:?}/{limit}/{kind}"),
                    );
                }
            }
        }
    }
    let p = mk("big_work", 1000.0);
    for (cwd, rid, path, d) in [
        ("", Some("rid"), Some(p.clone()), "cwd yok"),
        ("/w", None, Some(p.clone()), "rid yok"),
        (
            "/w",
            Some("rid"),
            Some(p.with_extension("yok")),
            "dosya yok",
        ),
        ("/w", Some("rid"), None, "yol yok"),
    ] {
        push(
            W {
                cwd: cwd.into(),
                cli: "claude".into(),
                rid: rid.map(Into::into),
                path,
                ho_on_open: "act".into(),
                limit: 300_000,
                now: now_secs(),
                ..W::default()
            },
            false,
            d.into(),
        );
    }
    let resume_in: Vec<Value> = rcs
        .iter()
        .map(|r| {
            json!({"cwd": r.w.cwd, "cli": r.w.cli, "last": r.w.last, "rid": r.w.rid,
                   "path": r.w.path.as_ref().map(|p| p.to_string_lossy().to_string()),
                   "ho_on_open": r.w.ho_on_open, "limit": r.w.limit, "fresh": r.fresh})
        })
        .collect();

    // ---- live ----
    let scan = [
        "alfa",
        "alfa20261215",
        "alfa20261215_2",
        "alfa2",
        "beta1",
        "adhoc20261031_1",
        "zeta20261031_2",
        "zetax",
        "other",
    ];
    let targets = [
        "alfa",
        "beta",
        "adhoc",
        "zeta",
        "nada",
        "alfa20261215",
        "alfa20261215_2",
        "zetax",
        "zeta",
    ];
    let mut live_in = vec![];
    for t in targets {
        live_in.push(json!({"target": t, "scan": scan}));
        live_in.push(
            json!({"target": t, "scan": scan.iter().filter(|s| **s != t).collect::<Vec<_>>()}),
        );
    }

    // ---- main_model_effort ----
    let mut mme_in = vec![];
    for phase in ["planning", "planned"] {
        for pm in ["", "claude-opus-5-5", "gpt-x"] {
            for pe in ["", "high"] {
                for cli in ["claude", "codex", "ucli", ""] {
                    for def in ["claude-sonnet-5-5", ""] {
                        for (cm, ce) in [("", ""), ("claude-opus-5-5", "high")] {
                            mme_in.push(json!({"phase": phase, "pmodel": pm, "peffort": pe, "cli": cli, "default": def,
                                "planned_model": cm, "planned_effort": ce, "planning_model": cm, "planning_effort": ce}));
                        }
                    }
                }
            }
        }
    }

    // ---- launch ----
    let recs = [
        json!(null),
        json!({"cli":"claude"}),
        json!({"cli":"claude","cli_opts":{}}),
        json!({"cli":"claude","cli_opts":{"a":1},"permission_mode":"allow-edit"}),
        json!({"cli":"ucli","model":"m1","effort":"hi"}),
        json!({"cli":"ucli","cli_opts":{"service":"evren"},"permission_mode":"allow-edit","model":"m1","effort":"hi"}),
        json!({"cli":"ucli","permission_mode":""}),
        json!({"cli":"agy","model":"m"}),
        json!({"cli":"codex"}),
    ];
    let mut launch_in = vec![];
    for r in &recs {
        for cli in ["claude", "ucli", "codex"] {
            launch_in.push(json!({"cli": cli, "last": r}));
        }
    }

    let py = oracle(
        &json!({"resume": resume_in, "live": live_in, "mme": mme_in, "launch": launch_in,
                            "blueprints": blueprints()}),
    );

    for (i, r) in rcs.iter().enumerate() {
        let want = &py["resume"][i];
        let got_lacks = resume_lacks_ho(&r.w, "alfa").is_some();
        let got_done = resume_ho_done(&r.w, "alfa");
        let got_over = oversized_resume(&r.w, "alfa");
        let pol = resume_policy(&r.w, "alfa", r.fresh);
        assert_eq!(json!(got_lacks), want["lacks"], "lacks: {}", r.desc);
        assert_eq!(json!(got_done), want["done"], "done: {}", r.desc);
        assert_eq!(json!(got_over), want["over"], "over: {}", r.desc);
        assert_eq!(
            json!({"fresh": pol.fresh, "ho_on_open": pol.ho_on_open, "big": pol.big_context}),
            want["policy"],
            "policy: {}",
            r.desc
        );
    }

    // live: Core.live_sessions mantığı (tam ad önce; yoksa same_project süzgeci)
    for (i, c) in live_in.iter().enumerate() {
        let target = c["target"].as_str().unwrap();
        let names: Vec<String> = c["scan"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let w = W {
            blueprints: blueprints(),
            ..W::default()
        };
        let got: Vec<String> = if names.iter().any(|n| n == target) {
            vec![target.to_string()]
        } else {
            names
                .iter()
                .filter(|s| same_project(&w, target, s))
                .cloned()
                .collect()
        };
        assert_eq!(json!(got), py["live"][i], "live {target} {names:?}");
    }

    for (i, c) in mme_in.iter().enumerate() {
        let s = |k: &str| c[k].as_str().unwrap().to_string();
        let w = W {
            cli: s("cli"),
            default_model: s("default"),
            project: Some(Project {
                name: "alfa".into(),
                phase: s("phase"),
                model: s("pmodel"),
                effort: s("peffort"),
                ..Project::default()
            }),
            cfg: Some(Config {
                planned_model: s("planned_model"),
                planned_effort: s("planned_effort"),
                planning_model: s("planning_model"),
                planning_effort: s("planning_effort"),
                ..Config::default()
            }),
            ..W::default()
        };
        let (m, e) = main_model_effort(&w, "alfa", "alfa1");
        assert_eq!(json!([m, e]), py["mme"][i], "mme {c}");
    }

    for (i, c) in launch_in.iter().enumerate() {
        let w = W {
            cli: c["cli"].as_str().unwrap().into(),
            last: c["last"].as_object().cloned(),
            ..W::default()
        };
        // py: kw = {model, effort, fresh, lang}; kw.update(_launch_kwargs(..)) (kayıtlı model/effort ezer)
        let mut want =
            json!({"name": "alfa", "model": "m", "effort": "e", "fresh": false, "lang": "tr"});
        for (k, v) in py["launch"][i].as_object().unwrap() {
            want[k] = v.clone();
        }
        assert_eq!(start_body(&w, "alfa", "m", "e", false), want, "launch {c}");
    }
}
