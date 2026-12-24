//! C7 dilim 15: `chat_pull::pull` ↔ Python `chat_remote.pull`. Aynı betikli sahte aktarım ve sahte saat iki tarafta: gönderilen komutlar
//! (sırasıyla), uyku süreleri, sonuç ve `dest`te bırakılan dosyalar eşit olmalı. Ağ/SSH YOK.
use cops_periodic::chat_pull::{cleanup_command, pack_command, pull, Transport};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::Path;
use std::process::Command;

const PY: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops import chat_remote as c
sc = json.loads(sys.argv[2]); dest = sys.argv[3]
class T:
    def __init__(s): s.sent=[]; s.li=0
    def send(s, cmd): s.sent.append(cmd)
    def idle(s):
        if sc.get("idle_err"): raise RuntimeError("idle boom")
        return sc.get("idle", True)
    def root(s): return sc.get("root", "/home/u/e3")
    def listing(s, root):
        i = s.li; s.li += 1
        if sc.get("list_err_at") == i: raise RuntimeError("list boom")
        L = sc["listings"]
        return L[min(i, len(L)-1)]
    def download(s, root, name, d):
        sz = sc.get("sizes", {}).get(name, 5)
        if sz < 0: raise RuntimeError("dl boom")
        os.makedirs(os.path.dirname(d), exist_ok=True)
        open(d, "wb").write((name[-3:] * 3).encode()[:max(sz,0)] if sz else b"")
        return sz
t = T(); clk = [0.0]; sl = []
def sleep(x): sl.append(x); clk[0] += x
r = c.pull(t, sc.get("tag","node_b"), sc.get("day","20261212"), dest, paths=sc.get("paths"), wait_s=sc.get("wait", 60), poll_s=sc.get("poll", 15), sleep=sleep, clock=lambda: clk[0])
files = sorted(os.listdir(os.path.dirname(dest))) if os.path.isdir(os.path.dirname(dest)) else []
data = open(dest,"rb").read().decode() if os.path.exists(dest) else None
print(json.dumps({"r": {k: r[k] for k in ("ok","msg")} | ({"skipped": True} if r.get("skipped") else {}), "sent": t.sent, "sleeps": sl, "files": files, "data": data}))
"#;

struct T<'a> {
    sc: &'a Value,
    sent: RefCell<Vec<String>>,
    li: RefCell<usize>,
}
impl Transport for T<'_> {
    fn send(&self, cmd: &str) -> Result<(), String> {
        self.sent.borrow_mut().push(cmd.into());
        Ok(())
    }
    fn idle(&self) -> Result<bool, String> {
        if self.sc.get("idle_err").is_some() {
            return Err("RuntimeError: idle boom".into());
        }
        Ok(self.sc.get("idle").and_then(Value::as_bool).unwrap_or(true))
    }
    fn root(&self) -> Result<String, String> {
        Ok(self
            .sc
            .get("root")
            .and_then(Value::as_str)
            .unwrap_or("/home/u/e3")
            .into())
    }
    fn listing(&self, _root: &str) -> Result<Vec<String>, String> {
        let i = *self.li.borrow();
        *self.li.borrow_mut() += 1;
        if self.sc.get("list_err_at").and_then(Value::as_u64) == Some(i as u64) {
            return Err("RuntimeError: list boom".into());
        }
        let l = self.sc["listings"].as_array().unwrap();
        Ok(l[i.min(l.len() - 1)]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().into())
            .collect())
    }
    fn download(&self, _root: &str, name: &str, d: &str) -> Result<u64, String> {
        let sz = self
            .sc
            .get("sizes")
            .and_then(|s| s.get(name))
            .and_then(Value::as_i64)
            .unwrap_or(5);
        if sz < 0 {
            return Err("RuntimeError: dl boom".into());
        }
        std::fs::create_dir_all(Path::new(d).parent().unwrap()).unwrap();
        let body: String = format!(
            "{}{}{}",
            &name[name.len() - 3..],
            &name[name.len() - 3..],
            &name[name.len() - 3..]
        );
        std::fs::write(
            d,
            if sz == 0 {
                Vec::new()
            } else {
                body.as_bytes()[..(sz as usize).min(body.len())].to_vec()
            },
        )
        .unwrap();
        Ok(sz as u64)
    }
}

fn scenario(sc: Value) {
    let td = tempfile::tempdir().unwrap();
    let py_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let (pd, rd) = (td.path().join("p/out.tgz"), td.path().join("r/out.tgz"));
    let o = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(PY)
        .arg(&py_dir)
        .arg(sc.to_string())
        .arg(&pd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mut want: Value = serde_json::from_slice(&o.stdout).unwrap();
    // Python `15` (int) ↔ Rust `15.0`: uyku süreleri f64 olarak karşılaştırılır
    want["sleeps"] = want["sleeps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| json!(x.as_f64().unwrap()))
        .collect();
    let t = T {
        sc: &sc,
        sent: RefCell::new(vec![]),
        li: RefCell::new(0),
    };
    let clk = RefCell::new(0.0f64);
    let sl = RefCell::new(Vec::<f64>::new());
    let paths: Option<Vec<String>> = sc.get("paths").map(|p| {
        p.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().into())
            .collect()
    });
    let r = pull(
        &t,
        sc.get("tag").and_then(Value::as_str).unwrap_or("node_b"),
        sc.get("day").and_then(Value::as_str).unwrap_or("20261212"),
        rd.to_str().unwrap(),
        paths.as_deref(),
        sc.get("wait").and_then(Value::as_f64).unwrap_or(60.0),
        sc.get("poll").and_then(Value::as_f64).unwrap_or(15.0),
        &|x| {
            sl.borrow_mut().push(x);
            *clk.borrow_mut() += x;
        },
        &|| *clk.borrow(),
    );
    let mut rj = json!({"ok": r.ok, "msg": r.msg});
    if r.skipped {
        rj["skipped"] = json!(true);
    }
    let dir = rd.parent().unwrap();
    let files: Vec<String> = if dir.is_dir() {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    } else {
        vec![]
    };
    let data = std::fs::read(&rd)
        .ok()
        .map(|b| String::from_utf8(b).unwrap());
    let got = json!({"r": rj, "sent": t.sent.borrow().clone(), "sleeps": sl.borrow().clone(), "files": files, "data": data});
    assert_eq!(got, want, "senaryo {sc}");
}

#[test]
fn pull_matches_python_scripted_scenarios() {
    let p = ".chatpull-node_b-20261212.tgz.p";
    scenario(json!({"idle": false, "listings": [[]]}));
    scenario(json!({"listings": [[], [], [format!("{p}000"), ".chatpull-node_b-20261212.done"]]}));
    scenario(
        json!({"listings": [[".chatpull-node_b-20261212.done"], [".chatpull-node_b-20261212.done"], [], [format!("{p}001"), format!("{p}000"), ".chatpull-node_b-20261212.done"]]}),
    );
    scenario(json!({"listings": [[], [".chatpull-node_b-20261212.fail"]]}));
    scenario(json!({"listings": [[]], "wait": 40}));
    scenario(json!({"listings": [[".chatpull-node_b-20261212.done"]], "wait": 300}));
    scenario(json!({"listings": [[], [".chatpull-node_b-20261212.done"]]}));
    scenario(
        json!({"listings": [[], [format!("{p}000"), ".chatpull-node_b-20261212.done"]], "sizes": {format!("{p}000"): 0}}),
    );
    scenario(
        json!({"listings": [[], [format!("{p}000"), format!("{p}001"), ".chatpull-node_b-20261212.done"]], "sizes": {format!("{p}001"): 0}}),
    );
    scenario(
        json!({"listings": [[], [format!("{p}000"), ".chatpull-node_b-20261212.done"]], "sizes": {format!("{p}000"): -1}}),
    );
    scenario(json!({"listings": [[]], "list_err_at": 0}));
    scenario(json!({"listings": [[]], "idle_err": true}));
    scenario(json!({"listings": [[]], "tag": "Bad Tag"}));
    scenario(
        json!({"listings": [[], [format!("{p}000"), ".chatpull-a_b-20261212.done"]], "tag": "a_b", "paths": ["x y", ".codex"], "root": "/home/u/my dir/"}),
    );
}

#[test]
fn commands_match_python() {
    let py_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let s = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops import chat_remote as c
print(json.dumps([c.pack_command("node_b","20261212"), c.pack_command("a_b","20261212",["x y","z'q"],"/h/my dir/"), c.cleanup_command("node_b","20261212"), c.cleanup_command("a_b","20261212","/h/my dir/")]))
"#;
    let o = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(s)
        .arg(&py_dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    let want: Vec<String> = serde_json::from_slice(&o.stdout).unwrap();
    let got = vec![
        pack_command("node_b", "20261212", None, "").unwrap(),
        pack_command(
            "a_b",
            "20261212",
            Some(&["x y".to_string(), "z'q".to_string()]),
            "/h/my dir/",
        )
        .unwrap(),
        cleanup_command("node_b", "20261212", "").unwrap(),
        cleanup_command("a_b", "20261212", "/h/my dir/").unwrap(),
    ];
    assert_eq!(got, want);
}

struct Busy;
impl Transport for Busy {
    fn send(&self, _: &str) -> Result<(), String> {
        panic!("meşgul shell'e hiçbir şey gönderilmez")
    }
    fn idle(&self) -> Result<bool, String> {
        Ok(false)
    }
    fn root(&self) -> Result<String, String> {
        unreachable!()
    }
    fn listing(&self, _: &str) -> Result<Vec<String>, String> {
        unreachable!()
    }
    fn download(&self, _: &str, _: &str, _: &str) -> Result<u64, String> {
        unreachable!()
    }
}

#[test]
fn local_dump_remote_pull_needs_an_injected_transport() {
    use cops_periodic::chat_backup_run::Hooks;
    use cops_periodic::chat_dump::LocalDump;
    let h = LocalDump::for_home("/nonexistent");
    assert!(h
        .remote_pull("node_b", "shell_node_b", "20261212", "/x/y.tgz")
        .is_err());
    let h = h.with_transport(Box::new(|_h, _s| Box::new(Busy)));
    let r = h
        .remote_pull("node_b", "shell_node_b", "20261212", "/x/y.tgz")
        .unwrap();
    assert!(!r.ok && r.skipped);
}
