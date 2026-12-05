//! D2a-2 paritesi: sahte `/proc`, sahte tmux ve geçici durum/HOME ile web.py `_status_payload()` alt süreçte koşar.
//! Python'un `/proc` erişimleri (psutil `PROCFS_PATH`; `open`/`os.readlink`/`os.kill`) sahte köke çevrilir: gerçek sürece
//! sinyal (0 dahil) gitmez. `find_sessions`, `duplicates`, `validate_config`, satır eşlemesi, `_diag_status` GERÇEK koddur;
//! bu dilimde olmayan satır zenginleştirmeleri sahtedir. Canlı tmux soketine ve `~/.claude`a dokunulmaz.
mod common;
use common::{py_db, Env};
use cops_ep_state::pyjson;
use cops_ep_status::{
    local_slice, LocalSources, LocalState, StatusError, MISSING_DIAG_KEYS, MISSING_ROW_KEYS,
};
use cops_procscan::{find_sessions, Config, CpuMode};
use cops_state::settings::SettingsReader;
use cops_state::{Backend, Json, Map};
use cops_tmux::Tmux;
use std::ffi::OsString;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;

const NOW: f64 = 1_800_000_000.25;

const TMUX: &str = r#"#!/bin/sh
d=$(dirname "$0")
[ "$1" = "-u" ] && shift
[ "$1" = "-L" ] && shift 2
sub=$1
shift
[ "$1" = "-t" ] || exit 1
n=${2#=}
n=${n%:}
echo "$sub $n" >>"$d/calls"
[ -f "$d/$sub-$n" ] || exit 1
cat "$d/$sub-$n"
"#;

const PY: &str = r#"
import builtins, os, time, psutil
FAKE, DIST, CPU, TIMES = sys.argv[2], sys.argv[3], json.loads(sys.argv[4]), json.loads(sys.argv[5])
from claudeops.commands import web as w
from claudeops import discovery
def fp(p):
    return FAKE + p[5:] if isinstance(p, str) and p.startswith('/proc/') else p
_open, _readlink = builtins.open, os.readlink
builtins.open = lambda f, *a, **k: _open(fp(f), *a, **k)
os.readlink = lambda p, *a, **k: _readlink(fp(p), *a, **k)
def kill(pid, sig):
    assert sig == 0
    if not os.path.isdir(f'{FAKE}/{pid}'):
        raise ProcessLookupError(pid)
os.kill = kill
psutil.PROCFS_PATH = FAKE
psutil.Process.cpu_percent = lambda self, interval=None: CPU.get(str(self.pid), 0.0)
discovery.time.sleep = lambda s: None
w._dist_check.DEFAULT_DIST = DIST
class P:
    def __getattr__(self, name):
        return lambda *a, **k: []
w.PROVIDERS = {k: P() for k in w.PROVIDERS}
for name in ('_needs_ho_cached', '_is_busy_cached', '_live_usage', '_live_phase', '_live_failed_turns',
             '_cache_info_cached', '_context_info_cached', '_usage_total', '_ucli_flags', 'default_model_for',
             'default_effort_for'):
    setattr(w, name, lambda *a, **k: None)
w._live_model_effort = lambda s: (None, None)
w.web_steward.waiting_row_fields = lambda s: {}
w.remote_desktop.status = w.extensions.routes = w.ucli_cost.state = lambda: None
w.build_info.info = w.model_usage.summary = lambda: None
w.web_orch.active_summary = lambda: None
w.web_steward.summary = w.web_steward.stewards_summary = lambda **k: None
w.web_hosts.merge_status = lambda payload, **k: payload
out = []
for t in TIMES:
    time.time = lambda: t
    p = w._status_payload()
    out.append({k: p[k] for k in ('config_ok', 'config_code', 'config_detail', 'dups', 'sessions',
                                  'layout_missing_deps', 'diag')})
sys.stdout.write(json.dumps(out))
"#;

struct World {
    e: Env,
    fake: PathBuf,
    bin: PathBuf,
    dist: PathBuf,
    cpu: Vec<(u32, f64)>,
}

impl World {
    fn new() -> World {
        let e = Env::new();
        let (fake, bin, dist) = (e.root.join("proc"), e.root.join("bin"), e.root.join("dist"));
        for d in [
            &fake,
            &bin,
            &dist.join("assets"),
            &e.home.join(".claude/sessions"),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(
            fake.join("stat"),
            "cpu 0 0 0 0 0 0 0 0 0 0\nbtime 1700000000\n",
        )
        .unwrap();
        std::fs::write(bin.join("tmux"), TMUX).unwrap();
        std::fs::set_permissions(bin.join("tmux"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = World {
            e,
            fake,
            bin,
            dist,
            cpu: Vec::new(),
        };
        // psutil boş süreç listesinde düşer: init her dünyada var
        w.proc(1, 0, &["init"], "/", "/dev/null");
        w
    }

    fn proc(&self, pid: u32, ppid: u32, argv: &[&str], cwd: &str, tty: &str) {
        let d = self.fake.join(pid.to_string());
        std::fs::create_dir_all(d.join("fd")).unwrap();
        // SAFETY: yan etkisiz sistem sorgusu.
        let u = unsafe { libc_uid() };
        std::fs::write(
            d.join("status"),
            format!("Name:\tx\nState:\tS (sleeping)\nUid:\t{u}\t{u}\t{u}\t{u}\nGid:\t1\t1\t1\t1\nThreads:\t1\n"),
        )
        .unwrap();
        let mut fields = vec!["0".to_string(); 50];
        fields[0] = "S".into();
        fields[1] = ppid.to_string();
        fields[19] = (u64::from(pid) * 10).to_string();
        std::fs::write(d.join("stat"), format!("{pid} (x) {}\n", fields.join(" "))).unwrap();
        let cmd: String = argv.iter().map(|a| format!("{a}\0")).collect();
        std::fs::write(d.join("cmdline"), cmd).unwrap();
        std::fs::write(d.join("environ"), "").unwrap();
        symlink(cwd, d.join("cwd")).unwrap();
        symlink(tty, d.join("fd/0")).unwrap();
    }

    fn path_env(&self) -> OsString {
        format!("{}:/usr/bin:/bin", self.bin.display()).into()
    }

    fn rust(&self, b: Backend, times: &[f64]) -> Result<Vec<Map>, StatusError> {
        let cfg = Config {
            proc_root: self.fake.clone(),
            claude_dir: self.e.home.join(".claude"),
            agy_cache: self
                .e
                .home
                .join(".gemini/antigravity-cli/cache/last_conversations.json"),
            agy_sids: self.e.state.join("agy_sids.json"),
            // SAFETY: yan etkisiz sistem sorgusu.
            uid: unsafe { libc_uid() },
            clk_tck: 100,
        };
        let docs = self.e.ro(b);
        let settings = SettingsReader::new(self.e.dir()).load();
        let tmux = Tmux::cops().program(self.bin.join("tmux"));
        let path_env = self.path_env();
        let src = LocalSources {
            docs: &docs,
            settings: &settings,
            procs: &cfg,
            tmux: &tmux,
            claude_config: &self.e.home.join(".claude.json"),
            path_env: Some(&path_env),
            dist: &self.dist,
            diag_log: &self.e.state.join("diag.log"),
        };
        let mut scan = find_sessions(&cfg, CpuMode::Skip);
        for s in &mut scan.sessions {
            if let Some((_, c)) = self.cpu.iter().find(|(p, _)| *p == s.pid) {
                s.cpu = *c;
            }
        }
        let mut state = LocalState::default();
        times
            .iter()
            .map(|t| local_slice(&src, &scan, &mut state, *t, *t))
            .collect()
    }

    /// Python gövdesi; bu dilimde olmayan anahtarlar (gerçekten var oldukları denetlenerek) atılır.
    fn python(&self, mode: &str, times: &[f64]) -> (bool, Vec<Json>, String) {
        let cpu = Json::Object(
            self.cpu
                .iter()
                .map(|(p, c)| (p.to_string(), Json::Float(*c)))
                .collect(),
        );
        let args = [
            self.fake.to_str().unwrap(),
            self.dist.to_str().unwrap(),
            &pyjson::dumps(&cpu),
            &format!("{times:?}"),
        ]
        .map(|a| format!("{a:?}"))
        .join(", ");
        let code = format!("sys.argv += [{args}]\n{PY}");
        let path = PathBuf::from(self.path_env());
        let (ok, out, errs) = self.e.py_try(mode, &code, "", &[("PATH", &path)]);
        if !ok {
            return (false, Vec::new(), errs);
        }
        let Json::Array(mut all) = Json::parse(&out).unwrap() else {
            panic!("dizi değil: {out}")
        };
        for p in &mut all {
            let m = p.as_object_mut().unwrap();
            let diag = m.get_mut("diag").unwrap().as_object_mut().unwrap();
            for k in MISSING_DIAG_KEYS {
                diag.shift_remove(k);
            }
            // sahte `waiting_row_fields` iki bekleme alanını hiç koymaz
            let Some(Json::Array(rows)) = m.get_mut("sessions") else {
                panic!("sessions")
            };
            for row in rows {
                let row = row.as_object_mut().unwrap();
                for k in MISSING_ROW_KEYS {
                    let had = row.shift_remove(k).is_some();
                    assert!(
                        had || k.starts_with("waiting_"),
                        "Python satırında yok: {k}"
                    );
                }
            }
        }
        (true, all, errs)
    }

    fn assert_same(&self, b: Backend, times: &[f64]) -> String {
        let rust = self
            .rust(b, times)
            .unwrap_or_else(|e| panic!("rust hata ({b:?}): {e}"));
        let mode = match b {
            Backend::Files => "files",
            Backend::Dual => "dual",
            Backend::Db => "db",
        };
        let (ok, py, errs) = self.python(mode, times);
        assert!(ok, "python hata:\n{errs}");
        let mut all = String::new();
        for (mine, theirs) in rust.iter().zip(&py) {
            for (k, v) in theirs.as_object().unwrap() {
                assert_eq!(
                    mine.get(k).map(pyjson::dumps),
                    Some(pyjson::dumps(v)),
                    "{k} ({b:?})"
                );
            }
            let text = pyjson::dumps(&Json::Object(mine.clone()));
            assert_eq!(text, pyjson::dumps(theirs), "{b:?}");
            all.push_str(&text);
        }
        assert_eq!(py.len(), times.len());
        all
    }
}

extern "C" {
    #[link_name = "getuid"]
    fn libc_uid() -> u32;
}

const INSTANCES: &str = r#"{"version": 1, "instances": {
 "ek20261101": {"blueprint": "alfa", "model": "kayit-modeli", "cwd": "/w/a"},
 "bos20261101": {}, "nul20261101": null, "sifir20261101": {"blueprint": "", "model": ""}}}"#;

fn claude(name: &str) -> [&str; 5] {
    ["/bin/claude", "--remote-control", name, "--model", "m-cmd"]
}

fn rich(w: &mut World) {
    let e = &w.e;
    e.write(
        "models.tsv",
        "name\tmodel\nZeta\topus\nalfa\tsonnet\nbeta\th\ngamma\tg\n#kapali\tk\nsase\ts\n",
    );
    e.write(
        "roster.tsv",
        "name\tcwd\tmodel\tcli\nZeta\t/w/z/\to\tclaude\nalfa\t/w/a\ts\tclaude\nbeta\t/w/B\th\tcodex\ngamma\t/w/g\tg\n\
         #kapali\t/w/k\tk\nsase\t/w/s\ts\n",
    );
    e.write(
        "labels.json",
        r##"{"defs": {}, "assign": {"alfa": ["stuck"], "bos": ["periodic"], "kayitsiz": ["stuck"]}}"##,
    );
    std::fs::write(e.home.join(".claude.json"), r#"{"x": NaN}"#).unwrap();
    // tmux sunucusu ve altındaki kabuk
    w.proc(
        10,
        1,
        &["tmux", "-L", "cops", "new-session"],
        "/",
        "/dev/null",
    );
    w.proc(11, 10, &["bash"], "/", "/dev/pts/1");
    // roster tam ad (tmux içinde), taban ada düşen eski ad, aynı addan iki süreç
    w.proc(100, 11, &claude("alfa"), "/w/a", "/dev/pts/2");
    w.proc(101, 1, &claude("Zeta"), "/w/z", "/dev/pts/3");
    w.proc(102, 1, &claude("sase20261101"), "/w/s", "/dev/pts/4");
    w.proc(103, 1, &claude("sase20261102"), "/w/s2", "/dev/pts/4");
    w.proc(104, 1, &["codex", "resume", "abc"], "/w/B", "/dev/pts/5");
    w.proc(110, 1, &claude("gamma"), "/w/g", "/dev/pts/6");
    w.proc(111, 11, &claude("gamma"), "/w/g", "/dev/pts/6 (deleted)");
    // instance kayıtları, kayıtsız ve terminalsiz süreçler
    w.proc(120, 11, &claude("ek20261101"), "/w/a", "/dev/pts/7");
    w.proc(121, 1, &claude("bos20261101"), "/W/b", "/dev/null");
    w.proc(122, 1, &claude("nul20261101"), "/w/n", "/dev/pts/8");
    w.proc(
        123,
        1,
        &["/bin/claude", "--remote-control", "sifir20261101"],
        "/w/0",
        "/dev/pts/9",
    );
    w.proc(124, 11, &claude("kayitsiz"), "/w/y", "/dev/pts/9");
    w.proc(125, 1, &claude("donen"), "/w/d", "/dev/pts/9 (deleted)");
    w.proc(
        130,
        1,
        &["/usr/libexec/gnome-terminal-server"],
        "/",
        "/dev/null",
    );
    w.proc(
        131,
        1,
        &["/usr/libexec/gnome-terminal-server"],
        "/",
        "/dev/null",
    );
    w.cpu = vec![(100, 12.5), (121, 49.9), (125, 97.0)];
    // yalnız sessions json'dan görünen oturum
    w.proc(140, 1, &["node"], "/w/j", "/dev/pts/9");
    std::fs::write(
        w.e.home.join(".claude/sessions/140.json"),
        r#"{"pid": 140, "name": "jsonadi", "sessionId": "S1", "procStart": "1400"}"#,
    )
    .unwrap();
    for (name, clients, panes) in [
        ("alfa", "/dev/pts/20\n", "200 50 1234 0\n"),
        ("gamma", "", "80 24 0 1\n"),
        ("ek20261101", "\n", "bozuk\n"),
    ] {
        std::fs::write(w.bin.join(format!("list-clients-{name}")), clients).unwrap();
        std::fs::write(w.bin.join(format!("list-panes-{name}")), panes).unwrap();
    }
    // `kayitsiz`: tmux "oturum yok" der -> sayı bilinmiyor
    std::fs::write(
        w.dist.join("index.html"),
        r#"<script src="/assets/var.js"></script><link href="/assets/yok.css"><a href="/assets/"><img src="/x/y">"#,
    )
    .unwrap();
    std::fs::write(w.dist.join("assets/var.js"), "x").unwrap();
    // Python penceresi GERÇEK saate, Rust `NOW`a (2027) göre: `NOW` damgası ikisinde de içeride, 2020 dışarıda.
    let ts = std::process::Command::new("date")
        .args(["-d", "@1800000000", "+%Y-%m-%dT%H:%M:%S"])
        .output()
        .unwrap();
    let ts = String::from_utf8(ts.stdout).unwrap();
    let ts = ts.trim();
    w.e.write(
        "diag.log",
        format!(
            "{{\"ts\": \"{ts}\", \"event\": \"spawn_fallback_used\"}}\r\n\n[1]\nbozuk\n\
             {{\"ts\": \"2020-01-01T00:00:00\", \"event\": \"spawn_fallback_used\"}}\n\
             {{\"ts\": \"{ts}.500000\", \"event\": \"spawn_fallback_used\"}}\n\
             {{\"ts\": \"yazi\", \"event\": \"spawn_fallback_used\"}}\n\
             {{\"ts\": \"2027-02-30T00:00:00\", \"event\": \"spawn_fallback_used\"}}\n\
             {{\"event\": \"spawn_fallback_used\"}}\n{{\"ts\": \"{ts}\", \"event\": \"baska\"}}\n"
        ),
    );
}

#[test]
fn rich_world_files_and_db() {
    for b in [Backend::Files, Backend::Db] {
        let mut w = World::new();
        if b == Backend::Db {
            py_db(
                &w.e,
                &format!("st.set_doc('instances', json.loads({INSTANCES:?}))"),
            );
        }
        rich(&mut w);
        w.e.write("instances.json", INSTANCES);
        // ikinci tur 600 sn sonra: boşa dönen süreç `spinning`
        let out = w.assert_same(b, &[NOW, NOW + 600.0]);
        for want in [
            r#""spinning": true"#,
            r#""idle_spin": true"#,
            r#""history_size": 1234"#,
            r#""windowless": ["gamma", "ek20261101"]"#,
            r#""recent_fallback_count": 2, "fallback_alert": true"#,
            r#""dups": ["gamma"]"#,
            r#""missing": ["assets/yok.css"]"#,
            r#""model": "kayit-modeli""#,
            r#""label_key": "alfa""#,
        ] {
            assert!(out.contains(want), "{want} yok: {out}");
        }
    }
}

#[test]
fn fleet_sort_cwd_and_empty_world() {
    let w = World::new();
    let out = w.assert_same(Backend::Files, &[NOW]);
    assert!(out.contains(r#""config_code": "not_found""#), "{out}");
    assert!(out.contains(r#""gt": null"#), "{out}");
    let mut w = World::new();
    rich(&mut w);
    w.e.write("instances.json", INSTANCES);
    w.e.write("settings.json", r#"{"fleet_sort": "cwd"}"#);
    w.assert_same(Backend::Files, &[NOW]);
}

/// `history_size` 30 sn önbellekli.
#[test]
fn history_cache_ttl() {
    let w = World::new();
    w.proc(10, 1, &["tmux", "-L", "cops"], "/", "/dev/null");
    w.proc(100, 10, &claude("a"), "/w", "/dev/pts/1");
    std::fs::write(w.bin.join("list-panes-a"), "80 24 7 0\n").unwrap();
    w.rust(Backend::Files, &[NOW, NOW + 29.0, NOW + 31.0])
        .unwrap();
    let calls = std::fs::read_to_string(w.bin.join("calls")).unwrap();
    assert_eq!(calls.matches("list-panes a").count(), 2, "{calls}");
}

/// Python'un istisna metni ya da hatası gereken yerde Rust uydurmaz.
#[test]
fn unknowable_inputs_are_errors() {
    for body in [&b"{yarim"[..], b"\xff", "\u{feff}{}".as_bytes()] {
        let w = World::new();
        std::fs::write(w.e.home.join(".claude.json"), body).unwrap();
        assert_eq!(w.rust(Backend::Files, &[NOW]).unwrap_err().field, "config");
        let (ok, py, errs) = w.python("files", &[NOW]);
        assert!(ok, "{errs}");
        assert_eq!(
            py[0].get("config_ok").map(Json::truthy),
            Some(false),
            "{body:?}"
        );
    }
    for (file, body, field) in [
        ("dist", &b"\xff"[..], "diag"),
        ("instances", br#"{"instances": {"x": 5}}"#, "sessions"),
    ] {
        let w = World::new();
        w.proc(100, 1, &claude("x"), "/w", "/dev/pts/1");
        match file {
            "dist" => std::fs::write(w.dist.join("index.html"), body).unwrap(),
            _ => w.e.write("instances.json", body),
        }
        assert_eq!(w.rust(Backend::Files, &[NOW]).unwrap_err().field, field);
        assert!(!w.python("files", &[NOW]).0, "Python hata vermedi: {file}");
    }
}
