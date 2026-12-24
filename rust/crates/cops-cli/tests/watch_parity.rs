//! `cops watch` dilim 1: Rust <-> Python PARİTE. Python tarafı GERÇEK `watch.SizeFollower`, `web._screen_locked`,
//! `graphical_session.status`, `mirrors.focus_window` (sahte urlopen/saat; PATH'te sahte loginctl/wmctrl). Gerçek
//! panel, ağ, ekran ve süreç öldürme yok.
use cops_cli::watch::size::{interpret, NetErr, Panel, SizeFollower};
use cops_cli::watch::sys::{focus_window, graph_status, screen_locked, Exec, Out};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn oracle(mode: &str, input: &Value, path: Option<&str>, fake_dir: Option<&Path>) -> Value {
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root()
            .join("rust/crates/cops-cli/tests/py_watch_oracle.py")
            .to_str()
            .unwrap(),
        mode,
    ])
    .env_clear()
    .env("PYTHONPATH", root().join("py"))
    .env("PYTHONHASHSEED", "0")
    .env("HOME", std::env::var("HOME").unwrap_or_default())
    .env("PATH", path.unwrap_or("/usr/bin:/bin"))
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Ok(u) = std::env::var("PYTHONUSERBASE") {
        c.env("PYTHONUSERBASE", u);
    }
    if let Some(d) = fake_dir {
        c.env("FAKE_DIR", d);
    }
    let mut ch = c.spawn().unwrap();
    use std::io::Write;
    ch.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "oracle: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

struct FakePanel {
    token: Option<String>,
    replies: Mutex<VecDeque<Value>>,
    reqs: Mutex<Vec<Value>>,
}

impl Panel for FakePanel {
    fn token(&self) -> Result<String, String> {
        self.token.clone().ok_or_else(|| "tokensiz".to_string())
    }
    fn post_resize(&self, token: &str, body: &str) -> Result<Vec<u8>, NetErr> {
        self.reqs.lock().unwrap().push(json!({
            "url": "http://127.0.0.1:8765/api/term/resize", "method": "POST",
            "auth": format!("Bearer {token}"), "ctype": "application/json", "body": body}));
        let r = self.replies.lock().unwrap().pop_front().unwrap();
        if let Some(c) = r.get("http") {
            return Err(NetErr::Http(c.as_u64().unwrap() as u16));
        }
        if let Some(u) = r.get("urlerr") {
            return Err(NetErr::Other(u.as_str().unwrap().into()));
        }
        if let Some(u) = r.get("oserr") {
            return Err(NetErr::Other(u.as_str().unwrap().into()));
        }
        Ok(r["body"].as_str().unwrap().as_bytes().to_vec())
    }
}

fn run_size(spec: &Value) -> Value {
    let panel = FakePanel {
        token: match spec.get("token") {
            Some(Value::Null) => None,
            Some(t) => t.as_str().map(String::from),
            None => Some("tok".into()),
        },
        replies: Mutex::new(
            spec["replies"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into(),
        ),
        reqs: Mutex::new(vec![]),
    };
    let now = Mutex::new(0.0f64);
    let clock = || *now.lock().unwrap();
    let f = SizeFollower::new(
        spec["host"].as_str().unwrap_or("local"),
        spec["session"].as_str().unwrap_or("s1"),
        spec["delay"].as_f64().unwrap_or(0.8),
        &panel,
        &clock,
    );
    let pair = |v: &Value| (v[0].as_i64().unwrap(), v[1].as_i64().unwrap());
    let mut states = vec![];
    for op in spec["ops"].as_array().unwrap() {
        if let Some(t) = op.get("t") {
            *now.lock().unwrap() = t.as_f64().unwrap();
        }
        if op["op"] == "observe" {
            let exp = (!op["expected"].is_null()).then(|| pair(&op["expected"]));
            if let Some(w) = f.observe(pair(&op["window"]), exp) {
                f.send(w);
            }
        } else {
            f.release();
        }
        let v = f.view();
        let p = |o: Option<(i64, i64)>| o.map_or(Value::Null, |(a, b)| json!([a, b]));
        states.push(json!([
            v.disabled,
            v.sent_any,
            v.last_error,
            p(v.candidate),
            p(v.last_sent),
            v.inflight
        ]));
    }
    json!({"states": states, "reqs": panel.reqs.into_inner().unwrap()})
}

#[test]
fn size_follower_matches_python() {
    let ok = json!({"body": "{\"ok\": true}"});
    let cases = vec![
        // karar verme: kararlı kalma + gönderme + döngü yok + release
        json!({"ops": [
            {"op":"observe","t":0.0,"window":[100,30],"expected":[80,25]},
            {"op":"observe","t":0.3,"window":[100,30],"expected":[80,25]},
            {"op":"observe","t":0.9,"window":[100,30],"expected":[80,25]},
            {"op":"observe","t":1.0,"window":[100,30],"expected":[100,30]},
            {"op":"observe","t":2.0,"window":[100,30],"expected":[80,25]},
            {"op":"release","t":2.5}], "replies": [ok.clone(), ok.clone()]}),
        // geçici arıza: 5 sn beklenir, başarı sayacı sıfırlar; art arda 5 arızada kapanır
        json!({"ops": (0..40).map(|i| json!({"op":"observe","t": i as f64 * 3.0,"window":[100,30],"expected":[80,25]}))
            .collect::<Vec<_>>(), "replies": [{"http": 500}, {"urlerr": "down"}, {"body": "bozuk"}, {"http": 503}, {"oserr": "zaman"},
            ok.clone(), ok.clone()]}),
        json!({"ops": (0..40).map(|i| json!({"op":"observe","t": i as f64 * 3.0,"window":[100,30],"expected":[80,25]}))
            .collect::<Vec<_>>(), "replies": [{"http": 500}, {"http": 500}, ok.clone(), {"http": 404}, ok.clone()]}),
        // aday değişince sayaç sıfırlanır; expected None
        json!({"ops": [
            {"op":"observe","t":0.0,"window":[90,20],"expected":null},
            {"op":"observe","t":0.1,"window":[90,20],"expected":[80,25]},
            {"op":"observe","t":0.5,"window":[91,20],"expected":[80,25]},
            {"op":"observe","t":1.2,"window":[91,20],"expected":[80,25]},
            {"op":"observe","t":1.4,"window":[91,20],"expected":[80,25]},
            {"op":"observe","t":2.4,"window":[91,20],"expected":[80,25]}], "replies": [ok.clone()]}),
        // hata sınıfları: hepsi pencereyi kapatır; release hiç gitmez
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]},
                       {"op":"release","t":2}], "replies": [{"http": 403}]}),
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": [{"urlerr": "Connection refused"}]}),
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": [{"oserr": "timed out"}]}),
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": [{"body": "<html>"}]}),
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": [{"body": "{\"ok\": false, \"error\": \"terminal istemcisi bagli\"}"}]}),
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": [{"body": "{\"ok\": 0, \"error\": \"\"}"}]}),
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": [{"body": "[1]"}]}),
        json!({"ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": [{"body": "{\"ok\": 1}"}]}),
        // token okunamaz
        json!({"token": null, "ops": [{"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]}],
               "replies": []}),
        // ad/host kaçışı (ensure_ascii)
        json!({"host": "node_b", "session": "ş\"x\\y\u{7f}\u{1f600}", "ops": [
            {"op":"observe","t":0,"window":[50,10],"expected":[1,1]},{"op":"observe","t":1,"window":[50,10],"expected":[1,1]},
            {"op":"release","t":2}], "replies": [ok.clone(), ok.clone()]}),
    ];
    for (i, c) in cases.iter().enumerate() {
        assert_eq!(run_size(c), oracle("size", c, None, None), "vaka {i}: {c}");
    }
    // `interpret` doğrudan: sayı olmayan error Python str() farkı bilerek sınır dışı
    assert_eq!(
        interpret(Ok(b"{\"ok\":true}".to_vec())),
        (true, String::new())
    );
}

// ---- loginctl / wmctrl: PATH'teki sahte betikler, iki taraf da aynısını koşar ----

struct Shell {
    fake: PathBuf,
    log: RefCell<Vec<String>>,
}

impl Exec for Shell {
    fn run(&self, argv: &[&str], display: Option<&str>) -> Option<Out> {
        self.log.borrow_mut().push(argv.join(" "));
        let mut c = Command::new(argv[0]);
        c.args(&argv[1..])
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.fake.join("bin").display()),
            )
            .env("FAKE_DIR", &self.fake);
        if let Some(d) = display {
            c.env("DISPLAY", d);
        }
        let o = c.output().ok()?;
        Some(Out {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        })
    }
}

fn fake_env(tag: &str, list: &str, shows: &[(&str, &str)], wmctrl_rc: i32) -> (PathBuf, String) {
    let d = std::env::temp_dir().join(format!("watchpar-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("bin")).unwrap();
    let w = |p: PathBuf, s: &str| {
        std::fs::write(&p, s).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    w(
        d.join("bin/loginctl"),
        "#!/bin/sh\ncase \"$1\" in\n --no-legend) cat \"$FAKE_DIR/list\"; exit 0;;\n show-session) f=\"$FAKE_DIR/show_$2\"; [ -f \"$f\" ] && { cat \"$f\"; exit 0; }; exit 1;;\nesac\nexit 2\n",
    );
    w(
        d.join("bin/wmctrl"),
        &format!("#!/bin/sh\necho \"$DISPLAY|$*\" >> \"$FAKE_DIR/wmctrl.log\"\nexit {wmctrl_rc}\n"),
    );
    std::fs::write(d.join("list"), list).unwrap();
    for (id, body) in shows {
        std::fs::write(d.join(format!("show_{id}")), body).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin", d.join("bin").display());
    (d, path)
}

fn whoami() -> String {
    String::from_utf8(Command::new("whoami").output().unwrap().stdout)
        .unwrap()
        .trim()
        .to_string()
}

#[test]
#[allow(clippy::type_complexity)]
fn lock_gate_matches_python() {
    let me = whoami();
    let gfx = |a: &str, l: &str| format!("Active={a}\nLockedHint={l}\nType=x11\nState=active\n");
    let scenes: Vec<(&str, String, Vec<(&str, String)>)> = vec![
        // çok-kullanıcılı: ahmet kilitli ve önce listeli; bizim oturum açık
        (
            "multi",
            format!("1445 1001 ahmet seat0 tty3\n4 1000 {me} seat0 tty2\n"),
            vec![("1445", gfx("no", "yes")), ("4", gfx("yes", "no"))],
        ),
        (
            "locked",
            format!("7 1000 {me} seat0 tty2\n"),
            vec![("7", gfx("yes", "yes"))],
        ),
        // ssh oturumu önce, seat'siz; grafik oturum sonra
        (
            "ssh-first",
            format!("2 1000 {me}\n9 1000 {me} seat0 tty2\n"),
            vec![
                (
                    "2",
                    "Active=yes\nLockedHint=no\nType=tty\nState=active\n".into(),
                ),
                ("9", gfx("no", "no")),
            ],
        ),
        (
            "none",
            "1445 1001 ahmet seat0 tty3\n".to_string(),
            vec![("1445", gfx("yes", "no"))],
        ),
        (
            "empty-hint",
            format!("7 1000 {me} seat0 tty2\n"),
            vec![("7", "Active=yes\nType=x11\n".into())],
        ),
        ("nolist", String::new(), vec![]),
        ("junk", format!("x 1000 {me} seat0\n 7 1000\n"), vec![]),
    ];
    for (tag, list, shows) in scenes {
        let sh: Vec<(&str, &str)> = shows.iter().map(|(a, b)| (*a, b.as_str())).collect();
        let (d, path) = fake_env(tag, &list, &sh, 0);
        let py = oracle("lock", &json!({"user": me}), Some(&path), Some(&d));
        let ex = Shell {
            fake: d.clone(),
            log: RefCell::new(vec![]),
        };
        let st = graph_status(&ex, &me);
        let rs = json!({
            "locked": screen_locked(&ex, &me), "ok": st.ok,
            "own": st.own.as_ref().map(|o| json!({"id": o.id, "active": o.active, "type": o.typ, "locked": o.locked})),
            "active_user": st.active_user, "other_active": st.other_active, "error": st.error});
        assert_eq!(rs, py, "{tag}");
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[test]
fn focus_matches_python() {
    for (tag, rc) in [("ok", 0), ("fail", 1)] {
        let (d, path) = fake_env(&format!("f{tag}"), "", &[], rc);
        let input = json!({"spec": "node_b:hc54", "display": ":1"});
        let py = oracle("focus", &input, Some(&path), Some(&d));
        let py_log = std::fs::read_to_string(d.join("wmctrl.log")).unwrap();
        std::fs::remove_file(d.join("wmctrl.log")).unwrap();
        let ex = Shell {
            fake: d.clone(),
            log: RefCell::new(vec![]),
        };
        let ok = focus_window(&ex, "node_b:hc54", ":1");
        assert_eq!(json!({"ok": ok}), py, "{tag}");
        assert_eq!(
            std::fs::read_to_string(d.join("wmctrl.log")).unwrap(),
            py_log,
            "{tag} argv/DISPLAY"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
