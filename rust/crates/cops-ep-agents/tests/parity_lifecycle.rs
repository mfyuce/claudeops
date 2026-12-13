//! A3 yaşam döngüsü paritesi (V17-V20 + V22 kolları): her vektör aynı dosyalarla GERÇEK `web_agents.parent_closed` /
//! `reap` (kehanet `probe_lifecycle.py`; yalnız saat, `_cost_usd`, `diag_log` ve `ops` sahte) ve Rust `lifecycle`i koşar.
//! Adım dönüşleri, `ops` çağrı günlüğü, olay adları, `ucli_agents.json` BAYTLARI, token dosyası adları ve `_MISSES` eşit
//! olmalı. Gerçek oturum/tmux/canlı dizin YOK.
use cops_ep_agents::lifecycle::{parent_closed, reap, Misses, ReapMode};
use cops_ep_agents::{AgentOps, LifecycleEnv, StopErr};
use cops_providers::real::agents::{AgentRegistry, Sources};
use cops_providers::Paths;
use cops_state::TestEnv;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROBE: &str = include_str!("probe_lifecycle.py");
const NOW: f64 = 1000.0;

fn fixed_now() -> f64 {
    NOW
}

struct Env {
    _tmp: TestEnv,
    root: PathBuf,
    state: PathBuf,
}

impl Env {
    fn new() -> Env {
        let tmp = TestEnv::new().unwrap();
        let root = tmp.root().to_path_buf();
        let state = tmp.dir().root().to_path_buf();
        std::fs::create_dir_all(root.join("home")).unwrap();
        Env {
            _tmp: tmp,
            root,
            state,
        }
    }
    fn paths(&self) -> Paths {
        Paths {
            claudeops_dir: self.state.to_string_lossy().into_owned(),
            home: self.root.join("home").to_string_lossy().into_owned(),
            repo_dir: self.root.to_string_lossy().into_owned(),
        }
    }
    fn fill(&self, text: &str) -> String {
        text.replace("@ROOT@", &self.root.to_string_lossy())
            .replace("@STATE@", &self.state.to_string_lossy())
    }
    fn ledger(&self) -> PathBuf {
        self.state.join("ucli_agents.json")
    }
    fn tokens(&self) -> PathBuf {
        self.state.join("ucli_agent_tokens")
    }
    fn materialize(&self, spec: &Value) {
        if let Some(r) = spec.get("registry").filter(|r| !r.is_null()) {
            std::fs::write(self.ledger(), r.to_string()).unwrap();
        }
        if let Some(files) = spec.get("files").and_then(Value::as_object) {
            for (rel, content) in files {
                let path = Path::new(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content.as_str().unwrap()).unwrap();
            }
        }
    }
    fn token_names(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.tokens())
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

struct FakeOps {
    calls: RefCell<Vec<Value>>,
    raises: Vec<String>,
    not_running: Vec<String>,
}

impl AgentOps for FakeOps {
    fn send(&self, _: &str, _: &str) -> Result<(), String> {
        panic!("yaşam döngüsü send çağırmaz")
    }
    fn stop(&self, name: &str) -> Result<(), StopErr> {
        self.calls.borrow_mut().push(json!(["stop", name]));
        if self.raises.iter().any(|n| n == name) {
            return Err(StopErr::Failed("kill failed".into()));
        }
        if self.not_running.iter().any(|n| n == name) {
            return Err(StopErr::NotRunning);
        }
        Ok(())
    }
    fn notify_status_changed(&self) {}
}

struct FakeEnv {
    reg: AgentRegistry,
    running: RefCell<Option<HashSet<String>>>,
    cost: Value,
    calls: RefCell<Vec<Value>>,
    events: RefCell<Vec<String>>,
}

impl LifecycleEnv for FakeEnv {
    fn registry(&self) -> &AgentRegistry {
        &self.reg
    }
    fn sessions(&self) -> Result<HashSet<String>, String> {
        self.calls.borrow_mut().push(json!(["sessions"]));
        self.running
            .borrow()
            .clone()
            .ok_or_else(|| "OSError".into())
    }
    fn now(&self) -> f64 {
        NOW
    }
    fn cost_usd(&self, name: &str) -> f64 {
        self.cost.get(name).and_then(Value::as_f64).unwrap_or(0.0)
    }
    fn diag(&self, event: &str, _: &[(&str, String)]) {
        self.events.borrow_mut().push(event.to_string());
    }
}

type Outcome = Value;

fn rust_side(spec_text: &str) -> Outcome {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(spec_text)).unwrap();
    e.materialize(&spec);
    let reg = AgentRegistry::new(&e.paths()).with_sources(Sources {
        now: fixed_now,
        ..Sources::default()
    });
    let env = FakeEnv {
        reg,
        running: RefCell::new(None),
        cost: spec.get("cost").cloned().unwrap_or(json!({})),
        calls: RefCell::new(vec![]),
        events: RefCell::new(vec![]),
    };
    let ops = FakeOps {
        calls: RefCell::new(vec![]),
        raises: strings(spec.get("stop_raises"))
            .into_iter()
            .chain(strings(spec.get("stop_fail_dict")))
            .collect(),
        not_running: strings(spec.get("stop_not_running")),
    };
    let misses = Misses::new();
    for (k, v) in spec
        .get("misses")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        misses.set(k, v.as_u64().unwrap() as u32);
    }
    let mut results = Vec::new();
    for step in spec["steps"].as_array().unwrap() {
        env.calls.borrow_mut().clear();
        env.events.borrow_mut().clear();
        ops.calls.borrow_mut().clear();
        *env.running.borrow_mut() = if step.get("sessions_error").is_some() {
            None
        } else {
            Some(strings(step.get("running")).into_iter().collect())
        };
        let ret = if step["op"] == "parent_closed" {
            parent_closed(&env, &ops, &misses, step["name"].as_str().unwrap())
        } else {
            reap(&env, &ops, &misses, ReapMode::Active).closed
        };
        // Önce `sessions`, sonra `stop`lar (oracle aynı düzene sıralanır).
        let mut merged: Vec<Value> = Vec::new();
        merged.extend(env.calls.borrow().iter().cloned());
        merged.extend(ops.calls.borrow().iter().cloned());
        results.push(json!({"ret": ret, "calls": merged, "events": env.events.borrow().clone()}));
    }
    let snapshot: Vec<Value> = misses
        .snapshot()
        .into_iter()
        .map(|(k, n)| json!([k, n]))
        .collect();
    json!({
        "results": results,
        "ledger": std::fs::read_to_string(e.ledger()).ok().map(|l| l.replace(e.root.to_str().unwrap(), "@ROOT@")),
        "tokens": e.token_names(),
        "misses": snapshot,
    })
}

fn oracle(spec_text: &str) -> Outcome {
    let e = Env::new();
    let mut spec: Value = serde_json::from_str(&e.fill(spec_text)).unwrap();
    spec["ledger_path"] = json!(e.ledger().to_string_lossy());
    e.materialize(&spec);
    let py = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let mut child = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(py)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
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
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python hata:\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let mut out: Value = serde_json::from_slice(o.stdout.trim_ascii_end()).unwrap();
    // Python günlüğü sıra: önce `sessions`, sonra `stop`lar iç içe olabilir; Rust yan yana kaydeder. İkisini de
    // "sessions önce, sonra stop'lar" biçimine getir (sessions her adımda en çok bir kez, ilk çağrıdır).
    for r in out["results"].as_array_mut().unwrap() {
        let calls = r["calls"].as_array().unwrap().clone();
        let mut sorted: Vec<Value> = calls
            .iter()
            .filter(|c| c[0] == "sessions")
            .cloned()
            .collect();
        sorted.extend(calls.iter().filter(|c| c[0] != "sessions").cloned());
        r["calls"] = Value::Array(sorted);
    }
    if let Some(l) = out["ledger"].as_str() {
        out["ledger"] = json!(l.replace(e.root.to_str().unwrap(), "@ROOT@"));
    }
    out
}

// -- vektörler ----------------------------------------------------------------------------------------------------

fn child(parent: &str, status: &str, extra: Value) -> Value {
    let mut c = json!({"parent": parent, "status": status, "created": 900.0, "cwd": "@ROOT@/work", "model": "m"});
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn registry() -> Value {
    json!({
        "parents": {
            "p": {"seq": 3, "issued": 1.0, "sha256": "aa"},
            "q": {"seq": 1, "issued": 2.0, "sha256": "bb"},
            "pp": {"seq": 1, "sha256": "cc"},
        },
        "children": {
            "p_aj1": child("p", "running", json!({})),
            "p_aj2": child("p", "stopped", json!({"stopped_at": 950.0, "reason": "stopped_by_request"})),
            "p_aj3": child("p", "running", json!({})),
            "q_aj1": child("q", "running", json!({})),
            "pp_aj1": child("pp", "running", json!({})),
        }
    })
}

struct V {
    tag: String,
    spec: Value,
}

fn base(tag: &str, steps: Value) -> V {
    let tok = |n: &str| (format!("@STATE@/ucli_agent_tokens/{n}"), json!("tok"));
    let files: serde_json::Map<String, Value> = ["p", "q", "pp"].iter().map(|n| tok(n)).collect();
    V {
        tag: tag.into(),
        spec: json!({"registry": registry(), "now": NOW, "steps": steps, "files": files}),
    }
}

fn pc(name: &str, running: &[&str]) -> Value {
    json!({"op": "parent_closed", "name": name, "running": running})
}

fn rp(running: &[&str]) -> Value {
    json!({"op": "reap", "running": running})
}

fn rp_err() -> Value {
    json!({"op": "reap", "sessions_error": true})
}

impl V {
    fn set(mut self, key: &str, v: Value) -> V {
        self.spec[key] = v;
        self
    }
    fn rec(mut self, name: &str, c: Value) -> V {
        self.spec["registry"]["children"][name] = c;
        self
    }
}

fn vectors() -> Vec<V> {
    let mut v: Vec<V> = Vec::new();
    let all = ["p", "p_aj1", "p_aj3", "q", "q_aj1", "pp", "pp_aj1"];
    // V17: üst kapandı
    v.push(base("v17-ust", json!([pc("p", &all)])));
    v.push(base(
        "v17-ust-cocuk-oturumsuz-yine-isaretlenir",
        json!([pc("p", &["p", "q", "q_aj1"])]),
    ));
    v.push(base(
        "v17-ust-calismiyor",
        json!([pc("p", &["p_aj1", "p_aj3"])]),
    ));
    v.push(base(
        "v17-kesif-hatasi-hicbir-sey-isaretlenmez",
        json!([{"op": "parent_closed", "name": "p", "sessions_error": true}]),
    ));
    v.push(base(
        "v17-yalniz-bir-cocuk-canli",
        json!([pc("p", &["p_aj3"])]),
    ));
    v.push(base(
        "v17-baska-ustun-cocugu-dokunulmaz",
        json!([pc("q", &all)]),
    ));
    v.push(base("v17-on-ek-eslesmez", json!([pc("pp", &all)])));
    v.push(base("v17-defterde-olmayan-ust", json!([pc("zzz", &all)])));
    v.push(base("v17-guvensiz-ad", json!([pc("../x", &all)])));
    v.push(base("v17-bos-ad", json!([pc("", &all)])));
    v.push(
        base("v17-misses-temizlenir", json!([pc("p", &all)]))
            .set("misses", json!({"p": 1, "q": 1})),
    );
    v.push(base(
        "v17-iki-kez-ust",
        json!([pc("p", &all), pc("p", &all)]),
    ));
    v.push(
        base("v17-starting-cocuk", json!([pc("p", &["p"])]))
            .rec("p_aj1", child("p", "starting", json!({"created": 990.0}))),
    );
    v.push(
        base("v17-bozuk-kayit-yok-sayilir", json!([pc("p", &all)])).rec("p_aj3", json!("bozuk")),
    );
    v.push(base("v17-defter-yok", json!([pc("p", &all)])).set("registry", json!(null)));
    v.push(
        base("v17-ust-kaydi-yok-token-var", json!([pc("p", &all)])).set(
            "registry",
            json!({"children": {"p_aj1": child("p", "running", json!({}))}}),
        ),
    );
    // V18: çocuk adı; ops.stop fırlatır
    v.push(base("v18-cocuk-adi", json!([pc("p_aj1", &all)])));
    v.push(base(
        "v18-cocuk-adi-defterde-yok",
        json!([pc("p_aj9", &all)]),
    ));
    v.push(base(
        "v18-cocuk-adi-zaten-durmus",
        json!([pc("p_aj2", &all)]),
    ));
    v.push(
        base("v18-cocuk-adi-ustu-etkilemez", json!([pc("p_aj1", &all)]))
            .set("misses", json!({"p": 1})),
    );
    v.push(base("v18-stop-firlatir", json!([pc("p", &all)])).set("stop_raises", json!(["p_aj1"])));
    v.push(
        base("v18-hepsi-firlatir", json!([pc("p", &all)]))
            .set("stop_raises", json!(["p_aj1", "p_aj3"])),
    );
    // TBD#528 (a)(1): `{ok:false}` sözlüğü de başarısızlık: çocuk işaretlenmez (iki tarafta aynı)
    v.push(
        base(
            "v18-stop-ok-false-sozlugu-isaretlenmez",
            json!([pc("p", &all)]),
        )
        .set("stop_fail_dict", json!(["p_aj1"])),
    );
    v.push(
        base(
            "v18-ok-false-sonra-yeniden-dener",
            json!([pc("p", &all), pc("p", &all)]),
        )
        .set("stop_fail_dict", json!(["p_aj1"])),
    );
    v.push(
        base("v18-stop-not-running-isaretlenir", json!([pc("p", &all)]))
            .set("stop_not_running", json!(["p_aj1"])),
    );
    v.push(
        base(
            "v18-firlatir-sonra-yeniden-dener",
            json!([pc("p", &all), pc("p", &all)]),
        )
        .set("stop_raises", json!(["p_aj1"])),
    );
    // V19: reap, üst kaybı
    v.push(base(
        "v19-ilk-gozlem-kapatmaz",
        json!([rp(&["q", "q_aj1", "pp", "pp_aj1"])]),
    ));
    v.push(base(
        "v19-ikinci-gozlem-kapatir",
        json!([
            rp(&["q", "q_aj1", "pp", "pp_aj1"]),
            rp(&["q", "q_aj1", "pp", "pp_aj1"])
        ]),
    ));
    v.push(base(
        "v19-uc-gozlem",
        json!([rp(&["q_aj1"]), rp(&["q_aj1"]), rp(&["q_aj1"])]),
    ));
    v.push(base(
        "v19-kayip-sonra-geri-gelir",
        json!([rp(&["q_aj1"]), rp(&all), rp(&["q_aj1"])]),
    ));
    v.push(
        base(
            "v19-onceden-bir-kayip",
            json!([rp(&["q", "q_aj1", "pp", "pp_aj1"])]),
        )
        .set("misses", json!({"p": 1})),
    );
    v.push(
        base(
            "v19-kesif-hatasi-hic-kapatmaz",
            json!([rp_err(), rp_err(), rp_err()]),
        )
        .set("misses", json!({"p": 1})),
    );
    v.push(
        base(
            "v19-hata-sonra-normal",
            json!([rp_err(), rp(&["q", "q_aj1"])]),
        )
        .set("misses", json!({"p": 1})),
    );
    v.push(
        base("v19-hepsi-bos-defter-bos", json!([rp(&[])])).set("registry", json!({"children": {}})),
    );
    v.push(base("v19-oturum-yok-defter-var", json!([rp(&[]), rp(&[])])));
    v.push(base("v19-defter-yok-oturum-var", json!([rp(&["x"])])).set("registry", json!(null)));
    v.push(
        base(
            "v19-stop-firlatir-ikinci-gozlemde",
            json!([rp(&["p_aj1"]), rp(&["p_aj1"])]),
        )
        .set("stop_raises", json!(["p_aj1"])),
    );
    v.push(base(
        "v19-ust-kapanir-diger-ust-saglam",
        json!([rp(&["q", "q_aj1"]), rp(&["q"])]),
    ));
    v.push(
        base("v19-parent-null", json!([rp(&["x"]), rp(&["x"])]))
            .rec("p_aj3", child("p", "running", json!({})))
            .rec(
                "n_aj1",
                json!({"parent": null, "status": "running", "created": 1.0}),
            ),
    );
    v.push(
        base("v19-parent-sayi", json!([rp(&["x"]), rp(&["x"])])).rec(
            "n_aj1",
            json!({"parent": 5, "status": "running", "created": 1.0}),
        ),
    );
    // V20: reap, çocuk
    v.push(base(
        "v20-calismayan-exited",
        json!([rp(&["p", "q", "q_aj1", "pp", "pp_aj1"])]),
    ));
    v.push(base("v20-hepsi-saglam", json!([rp(&all)])));
    v.push(
        base(
            "v20-starting-taze-canli",
            json!([rp(&["p", "q", "q_aj1", "pp", "pp_aj1"])]),
        )
        .rec("p_aj1", child("p", "starting", json!({"created": 950.0})))
        .rec("p_aj3", child("p", "starting", json!({"created": 880.5}))),
    );
    v.push(
        base(
            "v20-starting-sinirda",
            json!([rp(&["p", "q", "q_aj1", "pp", "pp_aj1"])]),
        )
        .rec("p_aj1", child("p", "starting", json!({"created": 880.0})))
        .rec("p_aj3", child("p", "starting", json!({"created": 879.9}))),
    );
    v.push(
        base(
            "v20-starting-bayat-exited",
            json!([rp(&["p", "q", "q_aj1", "pp", "pp_aj1"])]),
        )
        .rec("p_aj1", child("p", "starting", json!({"created": 100.0}))),
    );
    let capv = |tag: &str, cap: Value, cost: f64| {
        base(tag, json!([rp(&all)]))
            .rec("p_aj1", child("p", "running", json!({"max_cost_usd": cap})))
            .set("cost", json!({"p_aj1": cost}))
    };
    v.push(capv("v20-cap-asildi", json!(1.0), 1.5));
    v.push(capv("v20-cap-esit", json!(1.0), 1.0));
    v.push(capv("v20-cap-altinda", json!(1.0), 0.99));
    v.push(capv("v20-cap-sifir", json!(0), 9.0));
    v.push(capv("v20-cap-yok", json!(null), 9.0));
    v.push(capv("v20-cap-negatif", json!(-1.0), 9.0));
    v.push(capv("v20-cap-metin", json!("2"), 2.5));
    v.push(capv("v20-cap-metin-bozuk-iptal", json!("abc"), 2.5));
    v.push(capv("v20-cap-liste-iptal", json!([1]), 2.5));
    v.push(capv("v20-cap-bool", json!(true), 1.0));
    v.push(
        capv("v20-cap-asildi-stop-firlatir", json!(1.0), 1.5).set("stop_raises", json!(["p_aj1"])),
    );
    v.push(
        capv("v20-cap-asildi-not-running", json!(1.0), 1.5)
            .set("stop_not_running", json!(["p_aj1"])),
    );
    v.push(
        capv("v20-cap-iki-cocuk-biri-firlatir", json!(1.0), 1.5)
            .rec("p_aj3", child("p", "running", json!({"max_cost_usd": 1.0})))
            .set("cost", json!({"p_aj1": 1.5, "p_aj3": 2.0}))
            .set("stop_raises", json!(["p_aj1"])),
    );
    v.push(
        capv("v20-cap-iptal-oncesi-kapanan-korunur", json!(1.0), 1.5).rec(
            "p_aj3",
            child("p", "running", json!({"max_cost_usd": "abc"})),
        ),
    );
    v.push(
        base("v20-is-live-hatasi-iptal", json!([rp(&["p"])]))
            .rec("p_aj1", child("p", "starting", json!({"created": "abc"}))),
    );
    v.push(
        base(
            "v20-is-live-hatasi-iptal-sonrasi-cocuklar-islenmez",
            json!([rp(&["p", "q"])]),
        )
        .rec("p_aj1", child("p", "starting", json!({"created": [1]}))),
    );
    v.push(
        base("v20-cap-durmus-cocuga-bakilmaz", json!([rp(&all)]))
            .rec("p_aj2", child("p", "stopped", json!({"max_cost_usd": 1.0})))
            .set("cost", json!({"p_aj2": 5.0})),
    );
    v.push(
        base(
            "v20-cap-ust-kayip-ikinci-gozlem-kapatir-cap-atlanir",
            json!([rp(&["p_aj1"]), rp(&["p_aj1"])]),
        )
        .rec("p_aj1", child("p", "running", json!({"max_cost_usd": 1.0})))
        .set("cost", json!({"p_aj1": 5.0})),
    );
    v.push(
        capv("v20-cap-ust-kayip-ilk-gozlem-cap-isler", json!(1.0), 1.5).set(
            "steps",
            json!([rp(&["p_aj1", "q", "q_aj1", "pp", "pp_aj1"])]),
        ),
    );
    // V22 kolları: bozuk defter
    v.push(
        base("v22-kayit-nesne-degil-reap", json!([rp(&all)]))
            .rec("p_aj3", json!(7))
            .rec("x_aj1", json!([1])),
    );
    v.push(
        base("v22-children-nesne-degil", json!([rp(&all), pc("p", &all)]))
            .set("registry", json!({"children": [1, 2], "parents": {}})),
    );
    v.push(base("v22-bozuk-json-defter", json!([rp(&all)])).set("registry", json!(null)));
    v.push(
        base("v22-durum-alani-yok", json!([rp(&["p"])]))
            .rec("p_aj1", json!({"parent": "p", "created": 1.0})),
    );
    v.push(
        base("v22-status-sayi", json!([rp(&["p"])]))
            .rec("p_aj1", json!({"parent": "p", "status": 3, "created": 1.0})),
    );
    v
}

#[test]
fn lifecycle_parity_vectors() {
    let mut failures: Vec<String> = Vec::new();
    let all = vectors();
    assert!(all.len() >= 60, "vektör sayısı düştü: {}", all.len());
    for v in &all {
        let spec = v.spec.to_string();
        let (py, rs) = (oracle(&spec), rust_side(&spec));
        if py != rs {
            failures.push(format!("{}\n  python: {py}\n  rust:   {rs}", v.tag));
        }
    }
    assert!(
        failures.is_empty(),
        "{} / {} vektör farklı:\n{}",
        failures.len(),
        all.len(),
        failures.join("\n")
    );
    eprintln!("{} vektör eşit", all.len());
}
