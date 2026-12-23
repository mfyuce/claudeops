//! D2a-2b kök alanları paritesi: `cli_options`, `ucli_cost`, `model_usage`, `remote_desktop`. Ağ yok (ucli anahtarsız:
//! sabit liste), `agy` sahte betik, `/proc` sahte; port için testin kendi loopback dinleyicisi.
mod common;
use common::Env;
use cops_ep_state::pyjson;
use cops_ep_status::{root_slice, ModelUsage, RootSources};
use cops_procscan::Config;
use cops_providers::cost::CostRefusal;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::ledger::CostLedger;
use cops_providers::real::modelio::RealModelIo;
use cops_providers::real::probe::{CostGate, HomeProjects, SearchUrl};
use cops_providers::real::{Env as ProviderEnv, RealDeps, RealProbe};
use cops_providers::{ModelSources, Paths, Settings};
use cops_state::{Backend, Json, Map};
use std::net::TcpListener;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

const NOW: f64 = 1_800_000_000.25;

struct OpenGate;
impl CostGate for OpenGate {
    fn check_and_reserve(&self, _: &str) -> Result<(), CostRefusal> {
        Ok(())
    }
    fn release(&self, _: &str) {}
}
struct NoSearch;
impl SearchUrl for NoSearch {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

const PY: &str = r#"
import builtins, os, time
FAKE, T = sys.argv[2], float(sys.argv[3])
from claudeops.commands import web as w
def fp(p):
    return FAKE + p[5:] if isinstance(p, str) and p.startswith('/proc/') else p
_open = builtins.open
builtins.open = lambda f, *a, **k: _open(fp(f), *a, **k)
def kill(pid, sig):
    if not os.path.isdir(f'{FAKE}/{pid}'):
        raise ProcessLookupError(pid)
os.kill = kill          # hiçbir gerçek sinyal gitmez
w.find_sessions = lambda **k: []
w._diag_status = lambda live: None
w.extensions.routes = w.build_info.info = lambda: None
w.web_orch.active_summary = lambda: None
w.web_steward.summary = w.web_steward.stewards_summary = lambda **k: None
w.web_hosts.merge_status = lambda payload, **k: payload
time.time = lambda: T
out = []
def agy_ready(p):
    return bool(p['cli_options']['agy']['default_model'])
for i in range(2):
    if i:
        time.sleep(0.7)
    p = w._status_payload()
    if i:
        # agy model çekimi arka planda: dilim 1'den önce bitmesini (kararsız 0,7 sn uykusu yerine) yoklayarak bekle
        for _ in range(100):
            if agy_ready(p):
                break
            time.sleep(0.2)
            p = w._status_payload()
    out.append({k: p[k] for k in ('cli_options', 'ucli_cost', 'model_usage', 'remote_desktop')})
sys.stdout.write(json.dumps(out))
"#;

struct World {
    e: Env,
    fake: PathBuf,
    bin: PathBuf,
}

fn uid() -> u32 {
    extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: yan etkisiz sistem sorgusu.
    unsafe { getuid() }
}

fn put(path: &Path, body: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs_f64(NOW - 10.0))
        .unwrap();
}

impl World {
    fn new() -> World {
        let e = Env::new();
        let (fake, bin) = (e.root.join("proc"), e.root.join("bin"));
        put(
            &fake.join("stat"),
            "cpu 0 0 0 0 0 0 0 0 0 0\nbtime 1700000000\n",
        );
        put(
            &bin.join("agy"),
            "#!/bin/sh\nprintf 'gemini-x-low\\tL\\ngemini-x-high\\tH\\n'\n",
        );
        std::fs::set_permissions(bin.join("agy"), std::fs::Permissions::from_mode(0o755)).unwrap();
        World { e, fake, bin }
    }

    fn proc(&self, pid: u32, argv0: &str) {
        let d = self.fake.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        let u = uid();
        std::fs::write(
            d.join("status"),
            format!("Name:\tx\nUid:\t{u}\t{u}\t{u}\t{u}\n"),
        )
        .unwrap();
        let mut f = vec!["0"; 50];
        f[0] = "S";
        std::fs::write(d.join("stat"), format!("{pid} (x) {}\n", f.join(" "))).unwrap();
        std::fs::write(d.join("cmdline"), format!("{argv0}\0{pid}\0")).unwrap();
        symlink("/", d.join("cwd")).unwrap();
    }

    fn path_env(&self) -> String {
        format!("{}:/usr/bin:/bin", self.bin.display())
    }

    fn rust(&self) -> Vec<Map> {
        let text = |p: &Path| p.to_str().unwrap().to_string();
        let paths = Paths {
            claudeops_dir: text(&self.e.state),
            home: text(&self.e.home),
            repo_dir: text(&self.e.root.join("repo")),
        };
        let settings = Settings::from_json(
            &std::fs::read_to_string(self.e.state.join("settings.json")).unwrap_or_default(),
        );
        let env = ProviderEnv::fixed([("HOME", paths.home.clone()), ("PATH", self.path_env())]);
        let docs = Arc::new(StateDocStore::new(Arc::new(self.e.ro(Backend::Files))));
        let probe = RealProbe::new(
            paths.clone(),
            env.clone(),
            RealDeps {
                docs: docs.clone(),
                projects: Arc::new(HomeProjects::new(&paths.home)),
                cost: Arc::new(OpenGate),
                search: Arc::new(NoSearch),
                help: Arc::new(HelpCache::with_timeout(Duration::from_secs(1))),
                panel_port: None,
            },
        )
        .with_cwd(text(&self.e.root));
        let models = ModelSources::new(Arc::new(RealModelIo::new(&paths, env, docs)));
        let cost_settings = settings.clone();
        let cost = CostLedger::new(
            paths.ucli_usage_dir(),
            Arc::new(move || Ok(cost_settings.ucli_cost_config())),
        );
        let usage = ModelUsage::new(self.e.home.join(".claude/projects"));
        let procs = Config {
            proc_root: self.fake.clone(),
            claude_dir: self.e.home.join(".claude"),
            agy_cache: self.e.home.join("agy"),
            agy_sids: self.e.state.join("agy_sids.json"),
            agy_conversations: self.e.state.join("agy_conversations"),
            uid: uid(),
            clk_tck: 100,
        };
        let src = RootSources {
            settings: &settings,
            paths: &paths,
            probe: &probe,
            models: &models,
            cost: &cost,
            usage: &usage,
            procs: &procs,
            state_dir: &self.e.state,
        };
        let first = root_slice(&src, NOW).unwrap();
        // agy model çekimi arka planda: sabit uyku yerine hazır olana dek yokla (Python tarafıyla aynı)
        let agy_ready = |s: &Map| {
            matches!(
                s.get("cli_options")
                    .and_then(|o| o.get("agy"))
                    .and_then(|a| a.get("default_model")),
                Some(Json::Str(m)) if !m.is_empty()
            )
        };
        std::thread::sleep(Duration::from_millis(700));
        let mut second = root_slice(&src, NOW).unwrap();
        for _ in 0..100 {
            if agy_ready(&second) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
            second = root_slice(&src, NOW).unwrap();
        }
        vec![first, second]
    }

    fn assert_same(&self) -> String {
        let rust = self.rust();
        let args = [self.fake.to_str().unwrap(), &NOW.to_string()]
            .map(|a| format!("{a:?}"))
            .join(", ");
        let path = PathBuf::from(self.path_env());
        let (ok, out, errs) = self.e.py_try(
            "files",
            &format!("sys.argv += [{args}]\n{PY}"),
            "",
            &[("PATH", &path)],
        );
        assert!(ok, "python hata:\n{errs}");
        let Json::Array(py) = Json::parse(&out).unwrap() else {
            panic!("dizi değil: {out}")
        };
        let mut all = String::new();
        for (i, (mine, theirs)) in rust.iter().zip(&py).enumerate() {
            for (k, v) in theirs.as_object().unwrap() {
                // dilim 0'da agy modeli arka plan çekimine yarışır (kararsız): yalnız hazır dilim 1'de karşılaştırılır
                if i == 0 && k == "cli_options" {
                    continue;
                }
                assert_eq!(
                    mine.get(k).map(pyjson::dumps),
                    Some(pyjson::dumps(v)),
                    "{k}"
                );
            }
            all.push_str(&pyjson::dumps(&Json::Object(mine.clone())));
        }
        assert_eq!(py.len(), 2);
        all
    }
}

fn turn(ts: &str, id: &str, model: &str, n: u64) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","requestId":"r","message":{{"id":"{id}","model":"{model}","usage":{{"input_tokens":{n},"output_tokens":2,"cache_read_input_tokens":100,"cache_creation_input_tokens":1}}}}}}"#
    ) + "\n"
}

#[test]
fn empty_world() {
    let w = World::new();
    let out = w.assert_same();
    assert!(
        out.contains(r#""remote_desktop": {"running": false, "port": null}"#),
        "{out}"
    );
}

#[test]
fn rich_world() {
    let w = World::new();
    w.e.write(
        "settings.json",
        r#"{"ucli_cost": {"daily_cap_usd": "10", "cache_ttl": "5m", "credit_total_usd": 100, "credit_since": "2027-01-01", "credit_until": "2027-02-01"},
            "default_model": {"claude": "claude-opus-5-5", "codex": "yok"}, "default_effort": {"agy": "low", "claude": "yok"}}"#,
    );
    w.e.write(
        "claude_models.json",
        r#"{"models": {"claude-sonnet-5-5": "enabled", "claude-opus-5-5": "enabled", "claude-sonnet-5": "enabled", "claude-x": "disabled"}}"#,
    );
    put(
        &w.e.home.join(".codex/models_cache.json"),
        r#"{"models": [{"slug": "gpt-z", "visibility": "list", "supported_reasoning_levels": [{"effort": "low"}]}]}"#,
    );
    let usage = w.e.home.join(".claude/claudeops/ucli_usage");
    for (name, tokens) in [("a", 1_000_000u64), ("b", 3_000_000)] {
        put(
            &usage.join(format!("{name}.jsonl")),
            format!(
                "{{\"t\": {}, \"model\": \"claude-sonnet-5-5\", \"usage\": {{\"prompt_tokens\": {tokens}, \"completion_tokens\": 10}}}}\n",
                (NOW - 60.0) * 1000.0
            ),
        );
    }
    let projects = w.e.home.join(".claude/projects");
    let old = turn("2027-01-15T06:00:00Z", "old", "claude-opus-5-5", 9);
    put(
        &projects.join("-p-one/s1.jsonl"),
        old + "bozuk \"usage\"\n[\"usage\"]\n"
            + &turn("2027-01-15T07:30:00Z", "a", "claude-opus-5-5", 5)
            + &turn("2027-01-15T07:30:01Z", "a", "claude-opus-5-5", 8)
            + &turn("2027-01-15T07:31:00Z", "b", "claude-fable-5-1", 4)
            + &turn("2027-01-15T07:32:00Z", "c", "baska-model", 1),
    );
    let sub = projects.join("-p-one/s1/subagents");
    put(
        &sub.join("agent-1.jsonl"),
        turn("2027-01-15T07:40:00Z", "d", "claude-fable-5-1", 50),
    );
    put(&sub.join("agent-1.meta.json"), r#"{"effort": "HIGH"}"#);
    put(
        &projects.join(".gizli/s.jsonl"),
        turn("2027-01-15T07:40:00Z", "e", "claude-haiku", 1),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    w.proc(500, "/opt/bin/uzakgoz");
    w.e.write("remote_desktop.pid", format!("500 {port}\n"));
    w.e.write("remote_desktop.token", "gizli-jeton\n");
    let out = w.assert_same();
    for want in [
        r#""default_model": "claude-opus-5-5""#,
        r#""gemini-x-low""#,
        r#""gpt-z""#,
        r#""credit_left_usd": "#,
        r#""by_session": [{"session": "b", "usd": "#,
        r#""model_usage": null"#,
        r#""efforts": {"fable/high": "#,
        r#""fable_agents": 1"#,
        r#""label": "-p-one (alt ajan)""#,
        &format!(r#""remote_desktop": {{"running": true, "port": {port}}}"#),
    ] {
        assert!(out.contains(want), "{want} yok: {out}");
    }
    assert!(!out.contains("gizli-jeton"));
}

/// Yabancı ikili, token yok, kapalı port: çalışmıyor; dosyalar SİLİNMEZ.
#[test]
fn remote_desktop_is_read_only() {
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let live = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = live.local_addr().unwrap().port();
    for (argv0, port, token) in [
        ("/bin/baska", open, true),
        ("/opt/uzakgoz", open, false),
        ("/opt/screenshare", closed, true),
    ] {
        let w = World::new();
        w.proc(500, argv0);
        w.e.write("remote_desktop.pid", format!("500 {port}\n"));
        if token {
            w.e.write("remote_desktop.token", "t");
        }
        let got = w.rust();
        assert_eq!(
            got[0].get("remote_desktop").map(pyjson::dumps).unwrap(),
            r#"{"running": false, "port": null}"#
        );
        assert!(w.e.state.join("remote_desktop.pid").exists());
        assert_eq!(w.e.state.join("remote_desktop.token").exists(), token);
    }
}
