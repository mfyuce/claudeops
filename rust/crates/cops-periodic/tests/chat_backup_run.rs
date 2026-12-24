//! C7 dilim 9b: `chat_backup_run` (yazan kısım) ↔ Python `periodic.run_chat_backup`. Her senaryo iki AYRI dünya kurar (Python ve Rust), aynı
//! adımlarla koşar ve sonucu (iş sözlüğü, durum/manifest), repo ağaçlarını (blob sha), commit zincirini (hash dahil, gün başına ayrı commit) ve
//! uzak (yerel bare) depoları karşılaştırır. Gerçek ağa/remote'a/`~/.claude`a/gh'a dokunulmaz: ev geçici, remote'lar yerel bare depo, `gh`/`glab`
//! sahte (Python `memory_backup._run` yamalı, Rust sahte `Sys`), git ortamı yalıtık. Sahte sır örnekleri yalnız bu dosyadaki sabit dizelerdir.
use cops_periodic::chat_backup::Env;
use cops_periodic::chat_backup_run::*;
use cops_periodic::schedule::Unsupported;
use cops_state::json::Json;
use indexmap::IndexMap;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const T0: u64 = 1_700_000_000;
const DAY: u64 = 86_400;
const HOST: &str = "Maki ne.local";

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

extern "C" {
    fn tzset();
}

fn set_tz() {
    // SAFETY: testlerin hepsi aynı değeri yazar.
    unsafe {
        std::env::set_var("TZ", "Europe/Istanbul");
        tzset();
    }
}

fn base_env(home: &Path) -> Vec<(String, String)> {
    let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
    vec![
        kv("PATH", "/usr/bin:/bin"),
        kv("HOME", home.to_str().unwrap()),
        kv("TZ", "Europe/Istanbul"),
        kv("LC_ALL", "C.UTF-8"),
        kv("GIT_CONFIG_NOSYSTEM", "1"),
        kv("GIT_CONFIG_GLOBAL", "/dev/null"),
        kv("GIT_AUTHOR_NAME", "t"),
        kv("GIT_AUTHOR_EMAIL", "t@t"),
        kv("GIT_COMMITTER_NAME", "t"),
        kv("GIT_COMMITTER_EMAIL", "t@t"),
    ]
}

fn git_in(dir: &Path, home: &Path, args: &[&str]) -> String {
    let mut c = Command::new("git");
    c.args(args)
        .current_dir(dir)
        .env_clear()
        .envs(base_env(home));
    let o = c.output().unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn set_mtime(p: &Path, secs: u64) {
    let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::new(secs, 123_456_789))
        .unwrap();
}

struct World {
    root: PathBuf,
    home: PathBuf,
    cdir: PathBuf,
    remotes: PathBuf,
    claude: PathBuf,
    codex: PathBuf,
    gemini: PathBuf,
}

impl World {
    fn put(&self, rel: &str, data: &[u8], mt: u64) {
        let p = self.home.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data).unwrap();
        set_mtime(&p, mt);
    }

    fn new(root: &Path) -> World {
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let w = World {
            root: root.to_path_buf(),
            cdir: home.join(".claude/claudeops"),
            remotes: root.join("remotes"),
            claude: root.join("repos/copschats-prv"),
            codex: root.join("repos/copschats-codex-prv"),
            gemini: root.join("repos/copschats-gemini-prv"),
            home,
        };
        std::fs::create_dir_all(&w.remotes).unwrap();
        for (g, d) in [("claude", &w.claude), ("codex", &w.codex)] {
            std::fs::create_dir_all(d).unwrap();
            git_in(d, &w.home, &["init", "-q", "-b", "main"]);
            for (n, k) in [("origin", "gh"), ("gitlab", "gl")] {
                let b = w.remotes.join(format!("{k}-{g}.git"));
                git_in(
                    &w.remotes,
                    &w.home,
                    &["init", "-q", "--bare", "-b", "main", b.to_str().unwrap()],
                );
                git_in(d, &w.home, &["remote", "add", n, b.to_str().unwrap()]);
            }
        }
        // kaynaklar
        let u = "{\"type\":\"user\",\"timestamp\":\"2026-12-01T10:00:00Z\",\"cwd\":\"/w/p1\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Merhaba dünya password=hunter2xyz\"}]}}\n{\"type\":\"assistant\",\"timestamp\":1700000100000,\"message\":\"x\"}\n{\"k\":\"sk-ant-api03-ABCDEFGH12345678\"}\n";
        w.put(".claude/projects/-p1/s1.jsonl", u.as_bytes(), T0);
        w.put(
            ".claude/projects/-p1/s2.jsonl",
            b"{\"title\":\"Ikinci\",\"ts\":1700100000}\n",
            T0 + 2 * DAY,
        );
        w.put(
            ".claude/projects/-p1/s3.jsonl",
            "{\"summary\":\"üçüncü özet\"}\n".as_bytes(),
            T0 + 5 * DAY,
        );
        w.put(
            ".claude/projects/-p1/memory/MEMORY.md",
            b"hafiza password=abcdefgh\n",
            T0 + 5,
        );
        w.put(".claude/projects/-p1/memory/bin.dat", b"a\0b\0c", T0);
        w.put(".claude/projects/-p2/x.jsonl", b"{}\n", T0 + DAY);
        w.put(".claude/history.jsonl", b"{\"h\":1}\n", T0 + 1);
        w.put(
            ".codex/sessions/2026/12/r.jsonl",
            b"{\"payload\":{\"cwd\":\"/c\",\"title\":\"kodeks\"}}\n",
            T0 + DAY,
        );
        w.put(
            ".codex/sessions/2026/12/r2.jsonl.zst",
            b"\x28\xb5\x2f\xfd zstd",
            T0 + 3 * DAY,
        );
        w.put(".codex/memories/m.md", b"codex hafiza", T0);
        w.put(".codex/memories_1.sqlite", b"SQLite format 3\0xxxx", T0);
        w.put(".gemini/GEMINI.md", b"# gemini", T0);
        w.put(
            ".gemini/antigravity/brain/conv/plan.md",
            b"plan password=abcdefgh",
            T0,
        );
        w.put(".copilot/data.db", b"SQLite format 3\0cop", T0);
        w.put(
            ".copilot/session-state/s/events.jsonl",
            b"{}\n",
            T0 + 4 * DAY,
        );
        w.put("work/a/b/.ucli/chat/c1.jsonl", b"{}\n", T0);
        w.put(
            ".claude/claudeops/backups/chat-dump/codex/d.jsonl",
            b"{}\n",
            T0 + 3 * DAY,
        );
        w.put("repo/reviews/pr/mode/model/r.io.jsonl", b"{}\n", T0);
        // yazma çatışması: repoda `local/claude-projects/-p2` DOSYA, kaynak `-p2/x.jsonl` altında
        std::fs::create_dir_all(w.claude.join("local/claude-projects")).unwrap();
        std::fs::write(w.claude.join("local/claude-projects/-p2"), b"dosya").unwrap();
        w
    }

    fn env(&self) -> Env {
        Env {
            home: self.home.to_str().unwrap().into(),
            claudeops_dir: self.cdir.to_str().unwrap().into(),
            repo_dir: self.home.join("repo").to_str().unwrap().into(),
            hostname: HOST.into(),
            steward_reviews: vec![
                self.home.join("stw/reviewer").to_str().unwrap().into(),
                self.home.join("stw/default").to_str().unwrap().into(),
            ],
        }
    }

    fn cfg(&self, extra: serde_json::Value) -> serde_json::Value {
        let mut c = serde_json::json!({
            "repo_dir": self.claude.to_str().unwrap(),
            "repo_name": "copschats-prv",
            "repos": {"claude": "", "codex": self.codex.to_str().unwrap(), "gemini": self.gemini.to_str().unwrap()},
            "raw_remote": "", "dump_db": true, "sources": ["local"], "remote_pull": {}, "remote_tgz_keep": 3,
            "remote_tgz_prune": "dry", "max_file_mb": 1, "max_repo_mb": 8000,
        });
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    }

    fn norm(&self, s: &str) -> String {
        s.replace(self.root.to_str().unwrap(), "@R@")
    }

    /// Repo ağacı + commit zinciri + uzak uçlar.
    fn snapshot(&self) -> String {
        let mut out = String::new();
        for (g, d) in [("claude", &self.claude), ("codex", &self.codex)] {
            out.push_str(&format!("== {g}\n"));
            let has = Command::new("git")
                .args(["rev-parse", "-q", "--verify", "HEAD"])
                .current_dir(d)
                .env_clear()
                .envs(base_env(&self.home))
                .output()
                .unwrap()
                .status
                .success();
            if has {
                out.push_str(&git_in(
                    d,
                    &self.home,
                    &["log", "--format=%H|%an|%aI|%cI|%s"],
                ));
                out.push_str(&git_in(d, &self.home, &["ls-files", "-s"]));
            }
            out.push_str(&git_in(
                d,
                &self.home,
                &["status", "--porcelain", "--ignored"],
            ));
            for k in ["gh", "gl"] {
                let b = self.remotes.join(format!("{k}-{g}.git"));
                out.push_str(&format!(
                    "-- {k}\n{}",
                    git_in(&b, &self.home, &["for-each-ref"])
                ));
            }
        }
        self.norm(&out)
    }

    fn secrets_absent(&self) {
        for d in [&self.claude, &self.codex] {
            let o = Command::new("git")
                .args([
                    "grep",
                    "-q",
                    "-e",
                    "hunter2xyz",
                    "-e",
                    "ABCDEFGH1234",
                    "-e",
                    "abcdefgh",
                    "HEAD",
                ])
                .current_dir(d)
                .env_clear()
                .envs(base_env(&self.home))
                .output()
                .unwrap();
            // HEAD yoksa (hiç commit) rc 128, bulunamadı rc 1; bulundu rc 0
            assert_ne!(o.status.code(), Some(0), "commit edilen içerikte sır kaldı");
        }
    }
}

const PY_RUN: &str = r#"
import sys, json, os, re, socket
sys.path.insert(0, sys.argv[1])
inp = json.load(sys.stdin)
from claudeops import periodic, chat_dump
from claudeops.commands import memory_backup as mb
periodic.REPO_DIR = inp["repo_dir"]
socket.gethostname = lambda: inp["host"]
periodic._steward_review_sources = lambda: [(p, os.path.join("local", "claude-reviews"), "text") for p in inp["reviews"]]
periodic.diag_log = lambda *a, **k: None
orig = mb._run
rem = inp["remotes"]
def rewrite(out):
    for k, host in (("gh", "github.com"), ("gl", "gitlab.com")):
        for g in ("claude", "codex"):
            out = out.replace(f"{rem}/{k}-{g}.git", f"https://{host}/test/{g}")
    return out
def fake(argv, cwd=None, timeout=60):
    if argv[0] in ("gh", "glab"):
        v = inp["vis"].get(argv[0] + ":" + argv[3], "private")
        if v == "fail":
            return 1, ""
        return 0, json.dumps({"visibility": v})
    rc, out = orig(argv, cwd=cwd, timeout=timeout)
    if argv[:3] == ["git", "remote", "-v"]:
        out = rewrite(out)
    return rc, out
mb._run = fake
if inp["dump"] is not None:
    chat_dump.stage_dumps = lambda stage, stamps, home=None: dict(inp["dump"])
if inp["upload"]:
    chat_dump.raw_to_remote = lambda remote, home=None, timeout=0: ""
    chat_dump.upload_files = lambda remote, files, timeout=0: {s: "rc=1 boom" for s, d in files if "copilot" in s}
state = inp["state"]
res = periodic.run_chat_backup(inp["cfg"], inp["apply"], state)
json.dump({"res": res, "state": state}, sys.stdout)
"#;

#[derive(Default, Clone)]
struct Scn {
    apply: bool,
    dump: Option<serde_json::Value>,
    upload: bool,
    vis: HashMap<String, String>,
}

fn py_run(
    w: &World,
    cfg: &serde_json::Value,
    state: &serde_json::Value,
    s: &Scn,
) -> serde_json::Value {
    let input = serde_json::json!({
        "repo_dir": w.home.join("repo").to_str().unwrap(), "host": HOST,
        "reviews": [w.home.join("stw/reviewer").to_str().unwrap(), w.home.join("stw/default").to_str().unwrap()],
        "remotes": w.remotes.to_str().unwrap(), "vis": s.vis, "dump": s.dump, "upload": s.upload,
        "cfg": cfg, "state": state, "apply": s.apply,
    });
    let mut ch = Command::new("python3")
        .args(["-I", "-c", PY_RUN])
        .arg(py_dir())
        .env_clear()
        .envs(base_env(&w.home))
        .env("CLAUDEOPS_DIR", &w.cdir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

/// `gh`/`glab` sahte, `git remote -v` çıktısı sahte github/gitlab adreslerine çevrilir; gerisi gerçek git (yalıtık ortam).
struct FakeSys {
    inner: RealSys,
    remotes: PathBuf,
    vis: HashMap<String, String>,
    calls: Mutex<Vec<Vec<String>>>,
}

impl Sys for FakeSys {
    fn run(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        t: u64,
        merge: bool,
    ) -> (i32, String) {
        self.calls.lock().unwrap().push(argv.to_vec());
        if argv[0] == "gh" || argv[0] == "glab" {
            let v = self
                .vis
                .get(&format!("{}:{}", argv[0], argv[3]))
                .cloned()
                .unwrap_or_else(|| "private".into());
            if v == "fail" {
                return (1, String::new());
            }
            return (0, format!("{{\"visibility\": \"{v}\"}}"));
        }
        let (rc, mut out) = self.inner.run(argv, cwd, env, t, merge);
        if argv.len() == 3 && argv[..3] == ["git", "remote", "-v"] {
            for (k, host) in [("gh", "github.com"), ("gl", "gitlab.com")] {
                for g in ["claude", "codex"] {
                    out = out.replace(
                        &format!("{}/{k}-{g}.git", self.remotes.display()),
                        &format!("https://{host}/test/{g}"),
                    );
                }
            }
        }
        (rc, out)
    }
}

struct Stub {
    dump: Option<Json>,
    upload: bool,
}

impl Hooks for Stub {
    fn stage_dumps(
        &self,
        _s: &str,
        _st: &mut IndexMap<String, String>,
    ) -> Result<Json, Unsupported> {
        self.dump.clone().ok_or(Unsupported)
    }
    fn raw_to_remote(&self, _r: &str) -> Result<String, Unsupported> {
        Ok(String::new())
    }
    fn upload_files(
        &self,
        _r: &str,
        files: &[(String, String)],
    ) -> Result<IndexMap<String, String>, Unsupported> {
        assert!(self.upload);
        Ok(files
            .iter()
            .filter(|(s, _)| s.contains("copilot"))
            .map(|(s, _)| (s.clone(), "rc=1 boom".to_string()))
            .collect())
    }
}

fn rs_run(
    w: &World,
    cfg: &serde_json::Value,
    state: &mut Json,
    s: &Scn,
) -> Result<serde_json::Value, Unsupported> {
    let sys = FakeSys {
        inner: RealSys {
            base_env: Some(base_env(&w.home)),
        },
        remotes: w.remotes.clone(),
        vis: s.vis.clone(),
        calls: Mutex::new(vec![]),
    };
    let hooks = Stub {
        dump: s
            .dump
            .as_ref()
            .map(|d| Json::parse(&d.to_string()).unwrap()),
        upload: s.upload,
    };
    let env = w.env();
    let ctx = Ctx {
        sys: &sys,
        hooks: &hooks,
        env: &env,
    };
    let r = run_chat_backup(
        &ctx,
        &Json::parse(&cfg.to_string()).unwrap(),
        s.apply,
        state,
    )?;
    Ok(serde_json::from_str(&r.to_compact()).unwrap())
}

struct Pair {
    _t: tempfile::TempDir,
    py: World,
    rs: World,
    py_state: serde_json::Value,
    rs_state: Json,
}

impl Pair {
    fn new() -> Pair {
        set_tz();
        let t = tempfile::tempdir().unwrap();
        let py = World::new(&t.path().join("py"));
        let rs = World::new(&t.path().join("rs"));
        Pair {
            _t: t,
            py,
            rs,
            py_state: serde_json::json!({}),
            rs_state: Json::parse("{}").unwrap(),
        }
    }

    fn both(&self, f: impl Fn(&World)) {
        f(&self.py);
        f(&self.rs);
    }

    /// Bir koşu: iki dünyada da çalıştır, sonuç/durum/repo karşılaştır. Python sonucunu döner.
    fn step(&mut self, name: &str, extra_cfg: serde_json::Value, s: &Scn) -> serde_json::Value {
        let pc = self.py.cfg(extra_cfg.clone());
        let rc = self.rs.cfg(extra_cfg);
        let pr = py_run(&self.py, &pc, &self.py_state, s);
        self.py_state = pr["state"].clone();
        let rr = rs_run(&self.rs, &rc, &mut self.rs_state, s)
            .unwrap_or_else(|_| panic!("{name}: Rust Unsupported"));
        let pres = serde_json::from_str::<serde_json::Value>(&self.py.norm(&pr["res"].to_string()))
            .unwrap();
        let rres =
            serde_json::from_str::<serde_json::Value>(&self.rs.norm(&rr.to_string())).unwrap();
        assert_eq!(rres, pres, "{name}: sonuç");
        let rst: serde_json::Value =
            serde_json::from_str(&self.rs.norm(&self.rs_state.to_compact())).unwrap();
        let pst: serde_json::Value =
            serde_json::from_str(&self.py.norm(&self.py_state.to_string())).unwrap();
        assert_eq!(rst, pst, "{name}: durum");
        assert_eq!(
            self.rs.snapshot(),
            self.py.snapshot(),
            "{name}: repo anlık görüntüsü"
        );
        self.py.secrets_absent();
        self.rs.secrets_absent();
        pres
    }
}

fn apply() -> Scn {
    Scn {
        apply: true,
        dump: Some(serde_json::json!({"dumped": 2, "skipped": 1, "errors": [], "files": 3})),
        ..Default::default()
    }
}

#[test]
fn full_sequence_parity() {
    let mut p = Pair::new();
    let a = apply();
    let r1 = p.step("ilk koşu", serde_json::json!({}), &a);
    assert_eq!(r1["ok"], true, "{r1}");
    assert!(r1["written"].as_u64().unwrap() > 10);
    assert!(r1["redacted"].as_u64().unwrap() >= 3);
    let msg = r1["msg"].as_str().unwrap();
    assert!(
        msg.contains("db dökümü 2 db/3 dosya")
            && msg.contains("FileExistsError")
            && msg.contains("ATLANDI"),
        "{msg}"
    );
    // gün başına ayrı commit
    let log = git_in(&p.rs.claude, &p.rs.home, &["log", "--format=%aI|%s"]);
    assert!(log.matches("sohbet yedegi").count() >= 4, "{log}");
    assert!(log.contains("INDEX guncellendi"));
    // idempotent ikinci koşu: yeni commit yok
    let n1 = git_in(&p.rs.claude, &p.rs.home, &["rev-list", "--count", "HEAD"]);
    let r2 = p.step("ikinci koşu", serde_json::json!({}), &a);
    assert_eq!(
        git_in(&p.rs.claude, &p.rs.home, &["rev-list", "--count", "HEAD"]),
        n1
    );
    assert_eq!(r2["ok"], true);
    // dosya büyüdü: .part000'a bölünür, bütün dosya silinir
    let big = format!(
        "{{\"text\":\"{}\"}} password=hunter2xyz sk-ant-api03-ABCDEFGH12345678\n",
        "a".repeat(2 * 1024 * 1024)
    );
    p.both(|w| {
        w.put(
            ".claude/projects/-p1/s1.jsonl",
            big.as_bytes(),
            T0 + 7 * DAY,
        )
    });
    let r3 = p.step("büyüdü", serde_json::json!({}), &a);
    assert_eq!(r3["ok"], true, "{r3}");
    let ls = git_in(&p.rs.claude, &p.rs.home, &["ls-files"]);
    assert!(
        ls.contains("local/claude-projects/-p1/s1.jsonl.part000")
            && !ls
                .lines()
                .any(|l| l == "local/claude-projects/-p1/s1.jsonl"),
        "{ls}"
    );
    // küçüldü: parça silinir, bütün dosya geri gelir
    p.both(|w| {
        w.put(
            ".claude/projects/-p1/s1.jsonl",
            b"{\"k\":1}\n",
            T0 + 8 * DAY,
        )
    });
    p.step("küçüldü", serde_json::json!({}), &a);
    let ls = git_in(&p.rs.claude, &p.rs.home, &["ls-files"]);
    assert!(
        !ls.contains(".part000")
            && ls
                .lines()
                .any(|l| l == "local/claude-projects/-p1/s1.jsonl"),
        "{ls}"
    );
    // yeniden hiçbir şey yok
    p.step("son noop", serde_json::json!({}), &a);
    // maske sürümü eski: tüm kaynaklar yeniden maskelenir, repo değişmez
    if let Some(m) = p.py_state["chat_backup"]["manifest"].as_object_mut() {
        m.insert("_maskver".into(), "eski".into());
    }
    if let Json::Object(st) = &mut p.rs_state {
        if let Some(Json::Object(cb)) = st.get_mut("chat_backup") {
            if let Some(Json::Object(m)) = cb.get_mut("manifest") {
                m.insert("_maskver".into(), Json::Str("eski".into()));
            }
        }
    }
    p.step("eski maskver", serde_json::json!({}), &a);
}

/// B10: çalışma ağacından kaybolan yedek dosyası silme olarak commit/push edilmez, uyarı verilir (Python ile aynı metin).
#[test]
fn lost_backup_file_is_not_sent_as_deletion() {
    let mut p = Pair::new();
    let a = apply();
    p.step("ilk", serde_json::json!({}), &a);
    let lost = "local/claude-projects/-p1/s2.jsonl";
    p.both(|w| std::fs::remove_file(w.claude.join(lost)).unwrap());
    p.both(|w| w.put(".claude/projects/-p1/yeni.jsonl", b"{}\n", T0 + 9 * DAY));
    for name in ["kayıp", "yine kayıp"] {
        let r = p.step(name, serde_json::json!({}), &a);
        assert_eq!(r["ok"], true, "{r}");
        assert!(
            r["warnings"]
                .to_string()
                .contains("1 yedek dosyası çalışma ağacında yok"),
            "{r}"
        );
        let ls = git_in(&p.rs.claude, &p.rs.home, &["ls-files"]);
        assert!(ls.contains(lost) && ls.contains("-p1/yeni.jsonl"), "{ls}");
    }
    p.both(|w| {
        git_in(
            &w.claude,
            &w.home,
            &["checkout", "HEAD", "--", "local", "memory"],
        );
    });
    let r = p.step("geri geldi", serde_json::json!({}), &a);
    assert!(
        !r["warnings"].to_string().contains("çalışma ağacında yok"),
        "{r}"
    );
}

#[test]
fn plan_mode_parity() {
    let mut p = Pair::new();
    let r = p.step(
        "plan",
        serde_json::json!({}),
        &Scn {
            apply: false,
            ..Default::default()
        },
    );
    assert_eq!(r["applied"], false);
    assert!(r["msg"].as_str().unwrap().starts_with("plan: "), "{r}");
    assert!(r["msg"]
        .as_str()
        .unwrap()
        .contains("repo'suz atlanacak: ['gemini']"));
}

#[test]
fn private_check_failures() {
    let mut p = Pair::new();
    let mut vis = HashMap::new();
    vis.insert("gh:test/claude".to_string(), "public".to_string());
    vis.insert("gh:test/codex".to_string(), "public".to_string());
    let r = p.step(
        "claude public",
        serde_json::json!({}),
        &Scn { vis, ..apply() },
    );
    assert_eq!(r["ok"], false);
    assert!(
        r["msg"]
            .as_str()
            .unwrap()
            .contains("private doğrulanamadı: origin (görünürlük public)"),
        "{r}"
    );
    let mut vis = HashMap::new();
    vis.insert("gh:test/claude".to_string(), "fail".to_string());
    vis.insert("gh:test/codex".to_string(), "fail".to_string());
    let r = p.step(
        "sorgu başarısız",
        serde_json::json!({}),
        &Scn { vis, ..apply() },
    );
    assert!(
        r["msg"].as_str().unwrap().contains("ağı ve girişi denetle"),
        "{r}"
    );
    // yalnız codex doğrulanamaz: claude yazılır, codex ATLANDI uyarısı
    let mut vis = HashMap::new();
    vis.insert("glab:test/codex".to_string(), "fail".to_string());
    let r = p.step(
        "codex doğrulanamadı",
        serde_json::json!({}),
        &Scn { vis, ..apply() },
    );
    assert_eq!(r["ok"], true);
    assert!(
        r["msg"].as_str().unwrap().contains("codex grubu ATLANDI"),
        "{r}"
    );
}

#[test]
fn push_rejected_then_retry() {
    let mut p = Pair::new();
    let hook = |w: &World, on: bool| {
        let h = w.remotes.join("gl-claude.git/hooks/pre-receive");
        if on {
            std::fs::write(&h, "#!/bin/sh\necho reddedildi >&2\nexit 1\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&h, std::fs::Permissions::from_mode(0o755)).unwrap();
        } else {
            let _ = std::fs::remove_file(&h);
        }
    };
    p.both(|w| hook(w, true));
    let r = p.step("push reddedildi", serde_json::json!({}), &apply());
    assert_eq!(r["ok"], false);
    assert!(
        r["msg"].as_str().unwrap().contains("claude push gitlab:"),
        "{r}"
    );
    assert!(
        p.rs_state
            .get("chat_backup")
            .and_then(|c| c.get("manifest"))
            .is_none(),
        "manifest yazılmamalı"
    );
    p.both(|w| hook(w, false));
    let r = p.step("yeniden dene", serde_json::json!({}), &apply());
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn dump_error_and_raw_upload() {
    let mut p = Pair::new();
    let s = Scn {
        apply: true,
        dump: Some(
            serde_json::json!({"dumped": 0, "skipped": 0, "errors": ["x.db: OperationalError: kilitli"], "files": 0}),
        ),
        upload: true,
        ..Default::default()
    };
    let r = p.step(
        "döküm hatası + ham yükleme",
        serde_json::json!({"raw_remote": "gdrive:chat-raw"}),
        &s,
    );
    assert_eq!(r["ok"], false);
    let m = r["msg"].as_str().unwrap();
    assert!(
        m.contains("DÖKÜM HATASI x.db") && m.contains("ham yedeğe yüklenemedi"),
        "{m}"
    );
    // raw_remote boş: veritabanları uyarı verir
    let mut q = Pair::new();
    let r = q.step("ham yok", serde_json::json!({}), &apply());
    assert!(r["msg"].as_str().unwrap().contains("YEDEKLENMEDİ"), "{r}");
}

#[test]
fn repo_size_limit_and_no_local() {
    let mut p = Pair::new();
    let r = p.step(
        "boyut sınırı",
        serde_json::json!({"max_repo_mb": 0.0001}),
        &apply(),
    );
    assert_eq!(r["ok"], false);
    assert!(
        r["msg"].as_str().unwrap().contains("sınır 0.0001 MB"),
        "{r}"
    );
    let r = p.step("local yok", serde_json::json!({"sources": []}), &apply());
    assert_eq!(r["msg"], "kaynak listesinde 'local' yok");
}

#[test]
fn default_hooks_refuse_network_paths() {
    set_tz();
    let t = tempfile::tempdir().unwrap();
    let w = World::new(t.path());
    let sys = FakeSys {
        inner: RealSys {
            base_env: Some(base_env(&w.home)),
        },
        remotes: w.remotes.clone(),
        vis: HashMap::new(),
        calls: Mutex::new(vec![]),
    };
    let env = w.env();
    let ctx = Ctx {
        sys: &sys,
        hooks: &NoHooks,
        env: &env,
    };
    // varsayılan: db dökümü gerekir -> Unsupported
    let mut st = Json::parse("{}").unwrap();
    let cfg = Json::parse(&w.cfg(serde_json::json!({})).to_string()).unwrap();
    assert!(run_chat_backup(&ctx, &cfg, true, &mut st).is_err());
    // uzak çekme ayarlı -> Unsupported
    let cfg = Json::parse(
        &w.cfg(serde_json::json!({"dump_db": "off", "remote_pull": {"node_b": "shell_node_b"}}))
            .to_string(),
    )
    .unwrap();
    assert!(run_chat_backup(&ctx, &cfg, true, &mut st).is_err());
    // dump kapalı, uzak yok: koşar (bu bir ağ/repo yazan koşudur; yalnız geçici dünyada)
    let cfg = Json::parse(&w.cfg(serde_json::json!({"dump_db": "off"})).to_string()).unwrap();
    let r = run_chat_backup(&ctx, &cfg, true, &mut st).unwrap();
    assert_eq!(r.get("ok"), Some(&Json::Bool(true)));
    // sembolik gerçek gh/glab çağrısı olmadı
    assert!(sys
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|c| c[0] == "git" || c[0] == "gh" || c[0] == "glab"));
}
