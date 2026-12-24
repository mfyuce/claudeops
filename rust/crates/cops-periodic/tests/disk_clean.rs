//! C7 dilim 10: `disk_clean` ↔ Python `disk_clean.run` / `periodic.run_disk_clean`. BU TEST SİLER: bütün kökler (`home`, `tmp`, `proc`, günlük) bir
//! `tempfile` dizininin altındadır; gerçek `~`, `/tmp`, `~/.cargo-target`, scratchpad ya da `/proc` HİÇBİR yerde kök olarak verilmez.
//! Parite: aynı fixture iki AYRI dünyada kurulur; Python (`python3 -I`, `env_clear`, geçici HOME/CLAUDEOPS_DIR, kökler yamayla enjekte) ve Rust
//! aynı işi koşar; iş sözlüğü, durum, günlük, kalan dosya ağacı karşılaştırılır. Python'un bilmediği Rust korumaları (ulaksec/huggingface/
//! `..`) Python ile karşılaştırılmaz, Rust-only testlerdedir. Docker yalnız sahte `Sys`; gerçek docker/git çalışmaz.
use cops_periodic::disk_clean::*;
use cops_periodic::schedule::Unsupported;
use cops_state::json::Json;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const NOW: f64 = 1_700_000_000.5;
const DAY: f64 = 86_400.0;

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

struct World {
    _td: tempfile::TempDir,
    root: PathBuf,
}

impl World {
    fn new() -> World {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().canonicalize().unwrap();
        for d in ["home", "tmp", "proc", "out"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        World { _td: td, root }
    }
    fn home(&self) -> PathBuf {
        self.root.join("home")
    }
    fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }
    fn proc_(&self) -> PathBuf {
        self.root.join("proc")
    }
    fn log(&self) -> PathBuf {
        self.root.join("out/disk_cleanup.jsonl")
    }
    fn scratch(&self) -> PathBuf {
        self.tmp().join(format!("claude-{}", real_uid()))
    }
    /// `age` gün önce değişmiş `bytes` baytlık dosya.
    fn file(&self, p: &Path, age_days: f64, bytes: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(p).unwrap();
        f.write_all(&vec![b'x'; bytes]).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs_f64(NOW - age_days * DAY))
            .unwrap();
    }
}

/// Sembolik bağın KENDİ mtime'ını (hedefi değil) yaşlandırır.
fn age_symlink(p: &Path, age_days: f64) {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
    let t = (NOW - age_days * DAY) as libc::time_t;
    let ts = [
        libc::timespec {
            tv_sec: t,
            tv_nsec: 0,
        },
        libc::timespec {
            tv_sec: t,
            tv_nsec: 0,
        },
    ];
    // SAFETY: geçerli NUL'lu yol ve iki zaman damgası; AT_SYMLINK_NOFOLLOW bağın kendisine uygulanır.
    let rc = unsafe {
        libc::utimensat(
            libc::AT_FDCWD,
            c.as_ptr(),
            ts.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    assert_eq!(rc, 0);
}

/// Dosya ağacı (sembolik bağ izlenmez): `göreli yol -> tür/hedef`.
fn listing(root: &Path) -> BTreeMap<String, String> {
    fn rec(base: &Path, d: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            let m = std::fs::symlink_metadata(&p).unwrap();
            if m.file_type().is_symlink() {
                let t = std::fs::read_link(&p)
                    .unwrap()
                    .to_string_lossy()
                    .replace(&*base.to_string_lossy(), "@");
                out.insert(rel, format!("L>{t}"));
            } else if m.is_dir() {
                out.insert(rel, "D".into());
                rec(base, &p, out);
            } else {
                out.insert(rel, format!("F{}", m.len()));
            }
        }
    }
    let mut out = BTreeMap::new();
    rec(root, root, &mut out);
    // günlük ve proc çıktısı karşılaştırmadan hariç
    out.retain(|k, _| !k.starts_with("out") && !k.starts_with("proc"));
    out
}

/// Ortak fixture: hem Python hem Rust'ın aynı sonucu vermesi gereken ağaç (ulaksec/huggingface/`..` YOK: onlar Rust-only).
fn build(w: &World) {
    let h = w.home();
    // 1) ~/.cargo-target*: eski silinir, yeni kalır, tam 14 gün sınırı (<= cutoff = eligible), 13 gün kalır
    w.file(&h.join(".cargo-target/release/a"), 30.0, 100);
    w.file(&h.join(".cargo-target-new/release/a"), 2.0, 100);
    w.file(&h.join(".cargo-target-edge/a"), 14.0, 100);
    w.file(&h.join(".cargo-target-13/a"), 13.0, 100);
    // 2) ~/work/projects altındaki target'lar
    let p = h.join("work/projects");
    w.file(&p.join("old/Cargo.toml"), 100.0, 10);
    w.file(&p.join("old/target/debug/a.o"), 30.0, 100);
    w.file(&p.join("new/Cargo.toml"), 100.0, 10);
    w.file(&p.join("new/target/debug/a.o"), 30.0, 100);
    w.file(&p.join("new/target/debug/b.o"), 1.0, 100);
    w.file(&p.join("web/target/a"), 100.0, 10); // Cargo.toml/CACHEDIR.TAG yok
    w.file(&p.join("tagged/target/CACHEDIR.TAG"), 90.0, 5); // CACHEDIR.TAG ile aday
    w.file(&p.join("tagged/target/x"), 90.0, 5);
    w.file(&p.join("node_modules/dep/Cargo.toml"), 100.0, 10); // SKIP_DIRS: inilmez
    w.file(&p.join("node_modules/dep/target/a"), 100.0, 10);
    w.file(&p.join("a/b/c/d/e/Cargo.toml"), 100.0, 10); // derinlik 5: bulunur
    w.file(&p.join("a/b/c/d/e/target/a"), 100.0, 10);
    w.file(&p.join("a/b/c/d/e/f/Cargo.toml"), 100.0, 10); // derinlik 6: bulunmaz
    w.file(&p.join("a/b/c/d/e/f/target/a"), 100.0, 10);
    // sembolik bağ: izlenmez
    w.file(&w.root.join("real/Cargo.toml"), 100.0, 10);
    w.file(&w.root.join("real/target/a"), 100.0, 10);
    symlink(w.root.join("real"), p.join("link")).unwrap();
    symlink(w.root.join("real/target"), p.join("old/linktarget")).unwrap();
    // 3) cargo_sweep: aktif target'ta eski birimler (yeni birim + artifact'ı eski mtime'lı)
    let dbg = p.join("live/target/debug");
    w.file(&p.join("live/Cargo.toml"), 100.0, 10);
    w.file(&p.join("live/target/debug/b.o"), 0.5, 10); // hedefin tamamı yaşlanmasın
    for (unit, files) in [
        (
            "serde-aaa",
            vec![
                "deps/libserde-aaa.rlib",
                "deps/libserde-aaa.rmeta",
                "deps/serde-aaa.d",
            ],
        ),
        (
            "foo-bar-bbb",
            vec!["deps/libfoo_bar-bbb.rlib", "build/foo-bar-bbb/out"],
        ),
    ] {
        w.file(
            &dbg.join(".fingerprint")
                .join(unit)
                .join("invoked.timestamp"),
            30.0,
            3,
        );
        for f in files {
            w.file(&dbg.join(f), 30.0, 1000);
        }
    }
    w.file(
        &dbg.join(".fingerprint/tokio-ccc/invoked.timestamp"),
        1.0,
        3,
    );
    w.file(&dbg.join("deps/libtokio-ccc.rlib"), 90.0, 5000);
    w.file(&dbg.join("deps/libother-zzz.rlib"), 90.0, 7);
    // 4) scratchpad: eski silinir, yeni kalır, tutulan kalır, 3 gün sınırı, scratchpad içi etiketli derleme dizinleri
    let s = w.scratch();
    w.file(&s.join("p/old/scratchpad/a"), 10.0, 100);
    w.file(&s.join("p/new/scratchpad/a"), 1.0, 100);
    w.file(&s.join("p/held/scratchpad/a"), 10.0, 100);
    w.file(&s.join("p/edge3/a"), 3.0, 100);
    w.file(&s.join("p/edge2/a"), 2.0, 100);
    w.file(&s.join("q/tg/scratchpad/tgt-old/CACHEDIR.TAG"), 5.0, 5);
    w.file(&s.join("q/tg/scratchpad/tgt-old/debug/x"), 5.0, 50);
    w.file(&s.join("q/tg/scratchpad/tgt-new/CACHEDIR.TAG"), 0.2, 5);
    w.file(
        &s.join("q/tg/scratchpad/deep/er/tgt-deep/CACHEDIR.TAG"),
        5.0,
        5,
    );
    w.file(&s.join("q/tg/scratchpad/CACHEDIR.TAG"), 5.0, 5); // scratchpad'in kendisi sayılmaz
    w.file(&s.join("loose-file"), 10.0, 5); // proje düzeyinde dosya: aday değil
    let out = w.root.join("outside_scratch");
    w.file(&out.join("a"), 100.0, 5);
    symlink(&out, s.join("p/linksess")).unwrap();
    symlink(&out, s.join("linkproj")).unwrap();
}

fn cfg_json(sweep: &str, extra: &[(&str, serde_json::Value)]) -> serde_json::Value {
    let mut c = serde_json::json!({
        "mode": "on", "cargo": "on", "cargo_idle_days": 14,
        "cargo_roots": ["~/.cargo-target*", "~/work/projects"],
        "cargo_sweep": sweep, "scratch_cargo_idle_days": 1, "scratch": "on", "scratch_idle_days": 3, "docker": "off",
    });
    for (k, v) in extra {
        c[*k] = v.clone();
    }
    c
}

const PY: &str = r#"
import json, os, sys
sys.path.insert(0, sys.argv[1])
from claudeops import disk_clean as dc, periodic
inp = json.load(sys.stdin)
dc.LOG = inp["log"]
dc.disk_pct = lambda *a, **k: 42
if inp.get("uid_off"):
    real = os.getuid()
    dc.uid = lambda: real + 1
held = set(inp["held"])
dc._held_by_process = lambda p, proc="/proc": os.path.basename(p) in held
dc._held_paths = lambda proc="/proc": set()
dc._stamp = lambda st: st.st_mtime          # ctime elle eskitilemez
dc.live_session_ids = lambda *a, **k: None if inp["live"] is None else set(inp["live"])
orig = dc.run
dc.run = lambda cfg, apply: orig(cfg, apply, now=inp["now"], tmp_root=inp["tmp"], compilers=lambda: inp["compilers"])
state = {}
res = periodic.run_disk_clean(inp["cfg"], inp["apply"], state)
log = [json.loads(l) for l in open(inp["log"])] if os.path.exists(inp["log"]) else []
print(json.dumps({"res": res, "state": state, "log": log}))
"#;

struct Scn {
    cfg: serde_json::Value,
    apply: bool,
    compilers: bool,
    uid_off: bool,
    live: Option<Vec<&'static str>>,
}

fn base_env(home: &Path, cdir: &Path) -> Vec<(String, String)> {
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("CLAUDEOPS_DIR".into(), cdir.to_string_lossy().into_owned()),
        ("LC_ALL".into(), "C.UTF-8".into()),
    ]
}

fn py_run(w: &World, s: &Scn) -> serde_json::Value {
    let input = serde_json::json!({
        "log": w.log().to_str().unwrap(), "tmp": w.tmp().to_str().unwrap(), "now": NOW, "cfg": s.cfg, "apply": s.apply,
        "compilers": s.compilers, "uid_off": s.uid_off, "held": ["held"], "live": s.live,
    });
    let mut ch = Command::new("python3")
        .args(["-I", "-c", PY])
        .arg(py_dir())
        .env_clear()
        .envs(base_env(&w.home(), &w.root.join("out")))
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

/// Docker'a ASLA dokunmayan sahte `Sys` (çağrılırsa test düşer).
struct NoSys;
impl Sys for NoSys {
    fn which(&self, _: &str) -> bool {
        panic!("docker kapalıyken Sys çağrıldı")
    }
    fn run(&self, _: &[String], _: u64) -> Result<Out, String> {
        panic!("docker kapalıyken Sys çağrıldı")
    }
}

/// Yaş damgası olarak mtime (ctime elle eskitilemez).
fn by_mtime(m: &std::fs::Metadata) -> f64 {
    use std::os::unix::fs::MetadataExt;
    m.mtime() as f64 + m.mtime_nsec() as f64 / 1e9
}

fn no_live() -> Option<BTreeSet<String>> {
    Some(BTreeSet::new())
}

fn ctx<'a>(
    w: &World,
    sys: &'a dyn Sys,
    disk: &'a dyn Fn() -> Option<i64>,
    comp: &'a dyn Fn() -> bool,
    held: &'a dyn Fn(&Path) -> bool,
    uid_off: bool,
) -> Ctx<'a> {
    Ctx {
        sys,
        home: w.home(),
        tmp_root: w.tmp(),
        proc_root: w.proc_(),
        uid: real_uid() + u32::from(uid_off),
        log: Some(w.log()),
        disk_pct: disk,
        compilers: Some(comp),
        held: Some(held),
        stamp: Some(&by_mtime),
        live: &no_live,
    }
}

fn rust_run(w: &World, s: &Scn) -> (serde_json::Value, serde_json::Value, Vec<serde_json::Value>) {
    let disk = || Some(42i64);
    let comp = || s.compilers;
    let held = |p: &Path| p.file_name().is_some_and(|n| n == "held");
    let live = || -> Option<BTreeSet<String>> {
        Some(s.live.as_ref()?.iter().map(|x| x.to_string()).collect())
    };
    let mut c = ctx(w, &NoSys, &disk, &comp, &held, s.uid_off);
    c.live = &live;
    let cfg = Json::parse(&s.cfg.to_string()).unwrap();
    let mut state = Json::object();
    let res = run_disk_clean(&c, &cfg, s.apply, NOW, &mut state).unwrap();
    let log = std::fs::read_to_string(w.log())
        .map(|t| {
            t.lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        })
        .unwrap_or_default();
    (
        serde_json::from_str(&res.to_compact()).unwrap(),
        serde_json::from_str(&state.to_compact()).unwrap(),
        log,
    )
}

/// `idle_days` tamamen aynı (tam gün yaşları); dünya kök yolu `@` ile değiştirilir.
fn scrub(v: &mut serde_json::Value, root: &str) {
    match v {
        serde_json::Value::String(s) => *s = s.replace(root, "@"),
        serde_json::Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, root)),
        serde_json::Value::Object(o) => o.values_mut().for_each(|x| scrub(x, root)),
        _ => {}
    }
}

fn parity(name: &str, s: Scn) {
    let (wp, wr) = (World::new(), World::new());
    build(&wp);
    build(&wr);
    let before = listing(&wr.root);
    let mut py = py_run(&wp, &s);
    let (res, state, mut log) = rust_run(&wr, &s);
    let mut pylog = py["log"].take();
    let mut log_v = serde_json::Value::Array(std::mem::take(&mut log));
    scrub(&mut pylog, &wp.root.to_string_lossy());
    scrub(&mut log_v, &wr.root.to_string_lossy());
    if s.apply
        && s.cfg["mode"] == "on"
        && s.cfg["enabled"] != "kapat"
        && !s.compilers
        && !s.uid_off
        && s.cfg["cargo_idle_days"] == 14
    {
        assert!(
            py["state"]["disk_clean"]["detail"]["removed"]
                .as_i64()
                .unwrap()
                >= 5,
            "{name}: fixture gerçekten silmeli"
        );
    }
    assert_eq!(py["res"], res, "{name}: iş sözlüğü");
    assert_eq!(py["state"], state, "{name}: durum");
    assert_eq!(
        listing(&wp.root),
        listing(&wr.root),
        "{name}: kalan dosya ağacı"
    );
    assert_eq!(pylog, log_v, "{name}: günlük");
    if !s.apply || s.cfg["mode"] == "dry" {
        assert_eq!(
            listing(&wr.root),
            before,
            "{name}: kuru koşu HİÇBİR şeyi silmemeli"
        );
    }
}

fn scn(cfg: serde_json::Value, apply: bool) -> Scn {
    Scn {
        cfg,
        apply,
        compilers: false,
        uid_off: false,
        live: Some(vec![]),
    }
}

#[test]
fn parity_apply_sweep_dry() {
    parity("apply/sweep=dry", scn(cfg_json("dry", &[]), true));
}

#[test]
fn parity_apply_sweep_on() {
    parity("apply/sweep=on", scn(cfg_json("on", &[]), true));
}

#[test]
fn parity_apply_sweep_off_cargo_off() {
    parity("sweep off", scn(cfg_json("off", &[]), true));
    parity(
        "cargo off",
        scn(cfg_json("on", &[("cargo", "off".into())]), true),
    );
    parity(
        "scratch off",
        scn(cfg_json("on", &[("scratch", "false".into())]), true),
    );
}

#[test]
fn parity_plan_deletes_nothing() {
    parity("plan apply=false", scn(cfg_json("on", &[]), false));
    parity(
        "mode=dry",
        scn(cfg_json("on", &[("mode", "dry".into())]), true),
    );
}

#[test]
fn parity_compilers_running_skips_cargo() {
    let mut s = scn(cfg_json("on", &[]), true);
    s.compilers = true;
    parity("derleyici çalışıyor", s);
}

#[test]
fn parity_foreign_uid_blocks_everything() {
    let mut s = scn(cfg_json("on", &[]), true);
    s.uid_off = true;
    parity("yabancı uid", s);
}

#[test]
fn parity_custom_thresholds() {
    parity(
        "eşikler",
        scn(
            cfg_json(
                "on",
                &[
                    ("cargo_idle_days", 40.into()),
                    ("scratch_idle_days", 9.5.into()),
                    ("scratch_cargo_idle_days", 6.into()),
                ],
            ),
            true,
        ),
    );
}

/// B9: kapalı/tanınmayan anahtar değeri silmez, "dry" yalnız ölçer; notlar dahil Python ile aynı.
#[test]
fn parity_switch_words() {
    let v = |s: &str| serde_json::Value::from(s);
    for (k, val) in [
        ("cargo", v("hayir")),
        ("cargo", v(" Dry")),
        ("cargo_sweep", v("no")),
        ("cargo_sweep", v("yok")),
        ("cargo_sweep", v("evet")),
        ("scratch", v("HAYIR")),
        ("scratch", v("dry")),
        ("scratch", serde_json::Value::Null),
        ("scratch", serde_json::json!(["on"])),
        ("mode", v("dry ")),
        ("mode", v("kuru")),
        ("mode", v(" ON ")),
        ("mode", serde_json::json!(false)),
        ("mode", serde_json::json!(1)),
        ("enabled", v("kapat")),
        ("enabled", v("off")), // elle koşu: kapalı iş de çalıştırılabilir
        ("docker", v("belki")),
    ] {
        parity(
            &format!("{k}={val}"),
            scn(cfg_json("on", &[(k, val.clone())]), true),
        );
    }
}

/// B8: canlı claude oturumu bilinmiyorsa ya da varsa adı oturum kimliği olmayan scratch silinmez.
#[test]
fn parity_live_sessions() {
    for live in [None, Some(vec!["0a1b2c3d-1111-2222-3333-444455556666"])] {
        let mut s = scn(cfg_json("on", &[("cargo", "dry".into())]), true);
        s.cfg["mode"] = "On".into(); // "en az 5 silindi" denetimi bu senaryoya ait değil
        s.live = live;
        parity("canlı oturum", s);
    }
}

#[test]
fn python_helper_parity_parse_size_fmt_bytes() {
    let sizes = [
        "14.8GB", "1.5 GiB", "0B", "1,5MB", "bozuk", "", "12", "3.2 kb", "7 TB", "100MiB",
        "2.5GIB", "5 xyz", "0.0B", "-3MB",
    ];
    let nums: [i64; 10] = [
        0,
        1,
        1023,
        1024,
        1536,
        1048575,
        1048576,
        123456789,
        5 * 1024 * 1024 * 1024,
        7 * 1024i64.pow(4),
    ];
    let code = format!(
        "import sys, json\nsys.path.insert(0, sys.argv[1])\nfrom claudeops import disk_clean as dc\n\
         print(json.dumps({{'sizes': [dc._parse_size(x) for x in {}], 'fmt': [dc.fmt_bytes(x) for x in {}]}}))",
        serde_json::to_string(&sizes).unwrap(),
        serde_json::to_string(&nums).unwrap()
    );
    let td = tempfile::tempdir().unwrap();
    let o = Command::new("python3")
        .args(["-I", "-c", &code])
        .arg(py_dir())
        .env_clear()
        .envs(base_env(td.path(), td.path()))
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let py: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let rs_sizes: Vec<i64> = sizes.iter().map(|s| parse_size(s)).collect();
    let rs_fmt: Vec<String> = nums.iter().map(|n| fmt_bytes(*n)).collect();
    assert_eq!(py["sizes"], serde_json::json!(rs_sizes));
    assert_eq!(py["fmt"], serde_json::json!(rs_fmt));
}

// ------------------------------------------------------------------ Rust-only: korumalar

fn run_plain(w: &World, cfg: &serde_json::Value, apply: bool) -> RunResult {
    let disk = || Some(1i64);
    let comp = || false;
    let held = |_: &Path| false;
    let c = ctx(w, &NoSys, &disk, &comp, &held, false);
    run(&c, &Json::parse(&cfg.to_string()).unwrap(), apply, NOW).unwrap()
}

fn cfg_abs(w: &World, roots: &[PathBuf]) -> serde_json::Value {
    let _ = w;
    cfg_json(
        "on",
        &[(
            "cargo_roots",
            roots
                .iter()
                .map(|r| r.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .into(),
        )],
    )
}

#[test]
fn protected_ulaksec_and_huggingface_survive() {
    let w = World::new();
    let h = w.home();
    // ulaksec projesi: eski, Cargo.toml'lu target (Python silerdi); huggingface önbelleği ve ~/.cache altındaki her şey
    w.file(&h.join("work/projects/ulaksec/Cargo.toml"), 200.0, 10);
    w.file(
        &h.join("work/projects/ulaksec/target/debug/a.o"),
        200.0,
        100,
    );
    w.file(&h.join("work/projects/x/huggingface/Cargo.toml"), 200.0, 10);
    w.file(&h.join("work/projects/x/huggingface/target/a"), 200.0, 10);
    w.file(&h.join(".cache/huggingface/hub/models/blob"), 400.0, 1000);
    w.file(&h.join(".cache/.cargo-target-x/a"), 400.0, 100);
    w.file(&h.join(".cache/proj/Cargo.toml"), 400.0, 10);
    w.file(&h.join(".cache/proj/target/a"), 400.0, 10);
    // sıradan eski target silinir (koruma yalnız korunanları tutar)
    w.file(&h.join("work/projects/ok/Cargo.toml"), 200.0, 10);
    w.file(&h.join("work/projects/ok/target/a"), 200.0, 10);
    let before = listing(&w.root);
    let cfg = cfg_abs(
        &w,
        &[
            h.join("work/projects"),
            h.join(".cache"),
            h.join(".cache/proj"),
            h.join(".cache/huggingface"),
            h.join(".cache/.cargo-target-x"),
        ],
    );
    let r = run_plain(&w, &cfg, true);
    let after = listing(&w.root);
    assert!(!after.contains_key("home/work/projects/ok/target"));
    for k in before.keys().filter(|k| {
        k.contains("ulaksec") || k.contains("huggingface") || k.starts_with("home/.cache")
    }) {
        assert!(after.contains_key(k), "korunan silindi: {k}");
    }
    assert_eq!(r.removed, 1, "yalnız ok/target");
    // scratch: proje adı tam `ulaksec` olan oturum da silinmez
    w.file(&w.scratch().join("ulaksec/sess/a"), 50.0, 10);
    w.file(&w.scratch().join("-home-u-ulaksec/sess/a"), 50.0, 10);
    run_plain(&w, &cfg, true);
    assert!(w.scratch().join("ulaksec/sess/a").exists());
    assert!(
        !w.scratch().join("-home-u-ulaksec/sess").exists(),
        "kodlanmış ad korunan DEĞİL (Python ile aynı)"
    );
}

#[test]
fn protected_hf_via_default_glob_root_and_scratch_cache() {
    let w = World::new();
    let h = w.home();
    // `~/.cargo-target*` globu `.cargo-target-huggingface` ya da altında huggingface bileşeni olan kökü yakalasa da silmez
    w.file(&h.join(".cargo-target-ok/a"), 100.0, 10);
    w.file(&h.join(".cargo-target-ok/huggingface/b"), 100.0, 10);
    let cfg = cfg_json("off", &[]);
    run_plain(&w, &cfg, true);
    assert!(
        !h.join(".cargo-target-ok").exists(),
        "bileşenleri korunan olmayan kök silinir (kök adı hf değil)"
    );
    w.file(&h.join(".cargo-target-hf/huggingface/b"), 100.0, 10);
    // kök adı doğrudan korunan bileşen taşırsa (örn. glob `.cargo-target-*` kökü `.../huggingface` altında) silinmez
    let root = h.join(".cache/huggingface/.cargo-target-z");
    w.file(&root.join("a"), 100.0, 10);
    run_plain(&w, &cfg_abs(&w, std::slice::from_ref(&root)), true);
    assert!(root.join("a").exists());
}

#[test]
fn symlinks_never_followed_or_deleted() {
    let w = World::new();
    let h = w.home();
    let outside = w.root.join("outside");
    w.file(&outside.join("Cargo.toml"), 300.0, 10);
    w.file(&outside.join("target/a"), 300.0, 10);
    w.file(&outside.join("data/precious"), 300.0, 10);
    // 1) cargo kökü sembolik bağ (.cargo-target-link -> outside/target)
    symlink(outside.join("target"), h.join(".cargo-target-link")).unwrap();
    // 2) proje içinde sembolik bağlı dizin
    w.file(&h.join("work/projects/real/Cargo.toml"), 300.0, 10);
    symlink(&outside, h.join("work/projects/lnk")).unwrap();
    // 3) target'ın kendisi sembolik bağ
    w.file(&h.join("work/projects/t2/Cargo.toml"), 300.0, 10);
    symlink(outside.join("target"), h.join("work/projects/t2/target")).unwrap();
    // 4) silinecek target'ın İÇİNDE dışarıya sembolik bağ (bağın kendisi gider, hedef kalır)
    w.file(&h.join("work/projects/t3/Cargo.toml"), 300.0, 10);
    w.file(&h.join("work/projects/t3/target/a"), 300.0, 10);
    symlink(outside.join("data"), h.join("work/projects/t3/target/ext")).unwrap();
    age_symlink(&h.join("work/projects/t3/target/ext"), 300.0);
    // 5) scratch: kök, proje ve oturum sembolik bağ
    w.file(&w.scratch().join("p/real/a"), 50.0, 10);
    symlink(&outside, w.scratch().join("p/lnksess")).unwrap();
    symlink(&outside, w.scratch().join("lnkproj")).unwrap();
    run_plain(&w, &cfg_json("on", &[]), true);
    assert!(
        outside.join("target/a").exists()
            && outside.join("data/precious").exists()
            && outside.join("Cargo.toml").exists()
    );
    assert!(
        std::fs::symlink_metadata(h.join(".cargo-target-link")).is_ok(),
        "kök bağı silinmedi"
    );
    assert!(std::fs::symlink_metadata(h.join("work/projects/lnk")).is_ok());
    assert!(std::fs::symlink_metadata(h.join("work/projects/t2/target")).is_ok());
    assert!(
        !h.join("work/projects/t3/target").exists(),
        "bağın bulunduğu eski target silinir"
    );
    assert!(
        outside.join("data/precious").exists(),
        "içerideki bağın HEDEFİ silinmez"
    );
    assert!(std::fs::symlink_metadata(w.scratch().join("p/lnksess")).is_ok());
    assert!(std::fs::symlink_metadata(w.scratch().join("lnkproj")).is_ok());
    assert!(!w.scratch().join("p/real").exists());
    // scratch kökünün kendisi sembolik bağsa hiçbir şey silinmez
    let w2 = World::new();
    w2.file(&w2.root.join("realscratch/p/s/a"), 50.0, 10);
    symlink(w2.root.join("realscratch"), w2.scratch()).unwrap();
    run_plain(&w2, &cfg_json("on", &[("cargo", "off".into())]), true);
    assert!(w2.root.join("realscratch/p/s/a").exists());
}

#[test]
fn roots_with_dotdot_relative_or_outside_are_refused() {
    let w = World::new();
    let h = w.home();
    w.file(&w.root.join("outside/Cargo.toml"), 300.0, 10);
    w.file(&w.root.join("outside/target/a"), 300.0, 10);
    w.file(&h.join("proj/Cargo.toml"), 300.0, 10);
    // `home/proj/../../outside` = outside; yol `..` içerir
    let sneaky = h.join("proj/../../outside");
    let r = run_plain(&w, &cfg_abs(&w, &[sneaky]), true);
    assert!(
        w.root.join("outside/target/a").exists(),
        "`..` ile köke girilen dizin silinmedi"
    );
    assert_eq!(r.removed, 0);
    assert!(
        r.items.iter().any(|i| i.why.contains("güvensiz")),
        "{:?}",
        r.items.iter().map(|i| &i.why).collect::<Vec<_>>()
    );
    // göreli kök
    let r = run_plain(
        &w,
        &cfg_json(
            "on",
            &[("cargo_roots", serde_json::json!(["relative/dir"]))],
        ),
        true,
    );
    assert_eq!(r.removed, 0);
    // kökün kendisi (target olmayan ad) silinmez: kök bir `target` adlı dizin olsa bile aday olmaz
    w.file(&h.join("lone/target/a"), 300.0, 10);
    let r = run_plain(&w, &cfg_abs(&w, &[h.join("lone/target")]), true);
    assert!(
        h.join("lone/target/a").exists(),
        "kök olarak verilen dizin kendisi silinmez"
    );
    assert_eq!(r.removed, 0);
}

#[test]
fn plan_never_deletes_even_with_sweep_on_and_docker_on() {
    let w = World::new();
    build(&w);
    let before = listing(&w.root);
    struct Fake(Mutex<Vec<Vec<String>>>);
    impl Sys for Fake {
        fn which(&self, _: &str) -> bool {
            true
        }
        fn run(&self, a: &[String], _: u64) -> Result<Out, String> {
            self.0.lock().unwrap().push(a.to_vec());
            Ok(Out {
                rc: 0,
                stdout: "Total reclaimed space: 1GB\n".into(),
                stderr: String::new(),
            })
        }
    }
    let fake = Fake(Mutex::new(vec![]));
    let disk = || Some(1i64);
    let comp = || false;
    let held = |_: &Path| false;
    let c = ctx(&w, &fake, &disk, &comp, &held, false);
    let cfg = Json::parse(&cfg_json("on", &[("docker", "on".into())]).to_string()).unwrap();
    let r = run(&c, &cfg, false, NOW).unwrap();
    assert_eq!((r.removed, r.freed_bytes), (0, 0));
    assert_eq!(listing(&w.root), before);
    assert!(
        fake.0.lock().unwrap().is_empty(),
        "plan docker prune ÇALIŞTIRMAZ"
    );
    let d = r.items.iter().find(|i| i.kind == "docker").unwrap();
    assert_eq!(
        (d.docker_ran, d.why.as_str()),
        (Some(false), "kuru çalıştırma")
    );
}

#[test]
fn docker_only_through_sys() {
    let w = World::new();
    struct Fake {
        calls: Mutex<Vec<Vec<String>>>,
        out: Result<(i32, &'static str, &'static str), &'static str>,
        has: bool,
    }
    impl Sys for Fake {
        fn which(&self, _: &str) -> bool {
            self.has
        }
        fn run(&self, a: &[String], t: u64) -> Result<Out, String> {
            assert_eq!(t, 300);
            self.calls.lock().unwrap().push(a.to_vec());
            match self.out {
                Ok((rc, o, e)) => Ok(Out {
                    rc,
                    stdout: o.into(),
                    stderr: e.into(),
                }),
                Err(c) => Err(c.into()),
            }
        }
    }
    let go = |f: &Fake, docker: &str| {
        let disk = || Some(1i64);
        let comp = || false;
        let held = |_: &Path| false;
        let c = ctx(&w, f, &disk, &comp, &held, false);
        let cfg = Json::parse(
            &cfg_json(
                "off",
                &[
                    ("docker", docker.into()),
                    ("cargo", "off".into()),
                    ("scratch", "off".into()),
                ],
            )
            .to_string(),
        )
        .unwrap();
        run(&c, &cfg, true, NOW).unwrap()
    };
    let ok = Fake {
        calls: Mutex::new(vec![]),
        out: Ok((0, "x\nTotal reclaimed space: 14.8GB\n", "")),
        has: true,
    };
    let r = go(&ok, "on");
    assert_eq!(r.freed_bytes, 14_800_000_000);
    assert_eq!(
        ok.calls.lock().unwrap()[0],
        ["docker", "builder", "prune", "-f", "--filter", "until=72h"]
    );
    let off = Fake {
        calls: Mutex::new(vec![]),
        out: Ok((0, "", "")),
        has: true,
    };
    go(&off, "off");
    assert!(off.calls.lock().unwrap().is_empty());
    let none = Fake {
        calls: Mutex::new(vec![]),
        out: Ok((0, "", "")),
        has: false,
    };
    assert_eq!(go(&none, "on").items[0].why, "docker yok");
    assert!(none.calls.lock().unwrap().is_empty());
    let bad = Fake {
        calls: Mutex::new(vec![]),
        out: Ok((1, "", "  boom\n")),
        has: true,
    };
    let it = go(&bad, "1").items.remove(0);
    assert_eq!(
        (it.docker_ran, it.why.as_str(), it.bytes),
        (Some(false), "boom", 0)
    );
    let to = Fake {
        calls: Mutex::new(vec![]),
        out: Err("TimeoutExpired"),
        has: true,
    };
    assert_eq!(go(&to, "true").items[0].why, "TimeoutExpired");
}

#[test]
fn age_thresholds_with_injected_now() {
    let w = World::new();
    let h = w.home();
    w.file(&h.join(".cargo-target-a/x"), 14.0, 10);
    w.file(&h.join(".cargo-target-b/x"), 13.99, 10);
    w.file(&w.scratch().join("p/s3/x"), 3.0, 10);
    w.file(&w.scratch().join("p/s299/x"), 2.99, 10);
    let cfg = cfg_json(
        "off",
        &[(
            "cargo_roots",
            serde_json::json!([format!("{}/.cargo-target*", h.display())]),
        )],
    );
    let r = run_plain(&w, &cfg, true);
    assert!(!h.join(".cargo-target-a").exists() && h.join(".cargo-target-b").exists());
    assert!(!w.scratch().join("p/s3").exists() && w.scratch().join("p/s299").exists());
    assert_eq!(r.removed, 2);
    // `now` ileri alınınca aynı ağaç artık yaşlı: sahte saat gerçekten kullanılıyor
    let disk = || Some(1i64);
    let comp = || false;
    let held = |_: &Path| false;
    let c = ctx(&w, &NoSys, &disk, &comp, &held, false);
    let r2 = run(
        &c,
        &Json::parse(&cfg.to_string()).unwrap(),
        true,
        NOW + 30.0 * DAY,
    )
    .unwrap();
    assert_eq!(r2.removed, 2);
    assert!(!h.join(".cargo-target-b").exists() && !w.scratch().join("p/s299").exists());
}

#[test]
fn held_and_compiler_scans_use_injected_proc() {
    let w = World::new();
    let sess = w.scratch().join("p/s");
    w.file(&sess.join("scratchpad/a"), 50.0, 10);
    let other = w.scratch().join("p/other");
    w.file(&other.join("a"), 50.0, 10);
    // sahte /proc: pid 77 cwd = oturum içi; pid 78 fd -> başka oturumun dosyası değil
    std::fs::create_dir_all(w.proc_().join("77/fd")).unwrap();
    symlink(sess.join("scratchpad"), w.proc_().join("77/cwd")).unwrap();
    std::fs::create_dir_all(w.proc_().join("78/fd")).unwrap();
    symlink(sess.join("scratchpad/a"), w.proc_().join("78/fd/3")).unwrap();
    assert!(held_by_process(&sess, &w.proc_(), real_uid()));
    assert!(!held_by_process(&other, &w.proc_(), real_uid()));
    assert!(
        !held_by_process(&sess, &w.proc_(), real_uid() + 1),
        "yabancı uid'li süreç sayılmaz"
    );
    assert!(
        held_by_process(&sess, &w.root.join("yok-proc"), real_uid()),
        "proc okunamazsa güvenli taraf = tutuluyor"
    );
    // Ctx varsayılanı (held=None) proc_root taramasını kullanır: tutulan oturum silinmez, diğeri silinir
    let disk = || Some(1i64);
    let comp = || false;
    let c = Ctx {
        sys: &NoSys,
        home: w.home(),
        tmp_root: w.tmp(),
        proc_root: w.proc_(),
        uid: real_uid(),
        log: None,
        disk_pct: &disk,
        compilers: Some(&comp),
        held: None,
        stamp: Some(&by_mtime),
        live: &no_live,
    };
    let cfg = Json::parse(&cfg_json("off", &[("cargo", "off".into())]).to_string()).unwrap();
    let r = run(&c, &cfg, true, NOW).unwrap();
    assert!(sess.exists(), "süreç içindeyken silinmez");
    assert!(!other.exists());
    assert_eq!(r.removed, 1);
    assert!(r.items.iter().any(|i| i.why == "bir süreç kullanıyor"));
    // derleyici taraması
    assert!(!compilers_running(&w.proc_()));
    std::fs::create_dir_all(w.proc_().join("9")).unwrap();
    std::fs::write(w.proc_().join("9/comm"), "rustc\n").unwrap();
    assert!(compilers_running(&w.proc_()));
    assert!(
        compilers_running(&w.root.join("yok-proc")),
        "okunamayan proc = çalışıyor say"
    );
    // log=None: günlük yazılmaz
    assert!(!w.log().exists());
}

#[test]
fn unsupported_edges_and_job_message() {
    let w = World::new();
    let disk = || Some(7i64);
    let comp = || false;
    let held = |_: &Path| false;
    let c = ctx(&w, &NoSys, &disk, &comp, &held, false);
    // cargo_roots dize (Python karakterlerine ayırırdı), liste ögesi dize değil, state nesne değil
    for cfgv in [
        serde_json::json!({"cargo_roots": "~/x"}),
        serde_json::json!({"cargo_roots": [1]}),
    ] {
        let cfg = Json::parse(&cfgv.to_string()).unwrap();
        assert_eq!(run(&c, &cfg, true, NOW).err(), Some(Unsupported));
    }
    // Python `str([1])` tanınmayan değerdir: silinmez, not düşer
    let r = run(&c, &Json::parse(r#"{"mode": [1]}"#).unwrap(), true, NOW).unwrap();
    assert!(!r.applied && r.notes == ["mode değeri tanınmadı ([1]): silinmedi"]);
    let cfg = Json::parse("{}").unwrap();
    assert!(run_disk_clean(&c, &cfg, true, NOW, &mut Json::Array(vec![])).is_err());
    // disk yüzdesi okunamazsa Unsupported
    let nodisk = || None;
    let c2 = ctx(&w, &NoSys, &nodisk, &comp, &held, false);
    assert!(run(&c2, &cfg, true, NOW).is_err());
    // ileti biçimi: kuru ve uygulanan + not
    let mut st = Json::object();
    let comp_on = || true;
    let c3 = ctx(&w, &NoSys, &disk, &comp_on, &held, false);
    let o = run_disk_clean(
        &c3,
        &Json::parse(r#"{"scratch":"off"}"#).unwrap(),
        false,
        NOW,
        &mut st,
    )
    .unwrap();
    assert_eq!(
        o.get("msg").unwrap().as_str().unwrap(),
        "disk %7, kuru: 0 aday, 0 B | cargo/rustc çalışıyor: cargo target atlandı"
    );
    let o = run_disk_clean(
        &c3,
        &Json::parse(r#"{"scratch":"off"}"#).unwrap(),
        true,
        NOW,
        &mut st,
    )
    .unwrap();
    assert_eq!(
        o.get("msg").unwrap().as_str().unwrap(),
        "disk %7, 0 silindi, 0 B boşaldı | cargo/rustc çalışıyor: cargo target atlandı"
    );
}

// ------------------------------------------------------------------ silme güvenliği (`test_disk_clean_safety.py` eşleri)

/// `/proc` taraması gerçek yoldan (sahte kök), yaş mtime'dan.
fn proc_ctx<'a>(
    w: &World,
    disk: &'a dyn Fn() -> Option<i64>,
    comp: &'a dyn Fn() -> bool,
) -> Ctx<'a> {
    Ctx {
        sys: &NoSys,
        home: w.home(),
        tmp_root: w.tmp(),
        proc_root: w.proc_(),
        uid: real_uid(),
        log: Some(w.log()),
        disk_pct: disk,
        compilers: Some(comp),
        held: None,
        stamp: Some(&by_mtime),
        live: &no_live,
    }
}

fn process(w: &World, pid: u32, link: &str, target: &Path) {
    let d = w.proc_().join(pid.to_string());
    std::fs::create_dir_all(d.join("fd")).unwrap();
    symlink(target, d.join(link)).unwrap();
}

fn sweepable(w: &World) -> (PathBuf, PathBuf) {
    let rel = w.home().join(".cargo-target/release");
    w.file(&rel.join("taze"), 0.0, 10);
    for u in ["app-111", "lib-222"] {
        w.file(
            &rel.join(".fingerprint").join(u).join("invoked.timestamp"),
            100.0,
            1,
        );
        w.file(&rel.join("deps").join(u), 100.0, 100);
    }
    (rel.join("deps/app-111"), rel.join("deps/lib-222"))
}

/// B7: `cp -p`, `tar x`, `rsync -a` eski mtime'ı korur; dosya bugün geldi. (damga = max(mtime, ctime))
#[test]
fn preserved_timestamp_is_not_old() {
    let w = World::new();
    let a = w.scratch().join("p/s/scratchpad/arsivden.txt");
    w.file(&a, 100.0, 10);
    w.file(&w.home().join("work/projects/a/Cargo.toml"), 100.0, 10);
    let b = w.home().join("work/projects/a/target/x");
    w.file(&b, 100.0, 10);
    let (disk, comp) = (|| Some(1i64), || false);
    let mut c = proc_ctx(&w, &disk, &comp);
    c.stamp = None;
    let cfg = Json::parse(&cfg_json("off", &[]).to_string()).unwrap();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let r = run(&c, &cfg, true, now).unwrap();
    assert!(a.exists() && b.exists());
    assert_eq!((r.candidates, r.removed), (0, 0));
    // gerçekten eskiyse (saat ileri) yine silinir
    assert_eq!(run(&c, &cfg, true, now + 20.0 * DAY).unwrap().removed, 2);
}

#[test]
fn running_binary_keeps_target_and_sweep_unit() {
    let w = World::new();
    let p = w.home().join("work/projects");
    let bin = |n: &str| p.join(n).join("target/release/app");
    for n in ["exe", "rebuilt", "mapped", "idle"] {
        w.file(&p.join(n).join("Cargo.toml"), 100.0, 10);
        w.file(&bin(n), 100.0, 10);
    }
    let (used, idle) = sweepable(&w);
    process(&w, 11, "exe", &bin("exe"));
    process(
        &w,
        12,
        "exe",
        Path::new(&format!("{} (deleted)", bin("rebuilt").display())),
    );
    process(&w, 13, "exe", &used);
    std::fs::write(
        w.proc_().join("13/maps"),
        format!(
            "7f00-7f01 rw-p 00000000 00:00 0 \n7f01-7f02 r-xp 00000000 08:01 42     {}\n",
            bin("mapped").display()
        ),
    )
    .unwrap();
    let (disk, comp) = (|| Some(1i64), || false);
    let c = proc_ctx(&w, &disk, &comp);
    let cfg = Json::parse(&cfg_json("on", &[]).to_string()).unwrap();
    let r = run(&c, &cfg, true, NOW).unwrap();
    assert!(bin("exe").exists() && bin("rebuilt").exists() && bin("mapped").exists());
    assert!(!bin("idle").exists());
    assert!(used.exists());
    assert!(w
        .home()
        .join(".cargo-target/release/.fingerprint/app-111")
        .exists());
    assert!(!idle.exists());
    assert_eq!(r.removed, 2);
}

#[test]
fn uncertain_process_or_proc_keeps_everything() {
    let w = World::new();
    w.file(&w.home().join("work/projects/a/Cargo.toml"), 100.0, 10);
    let t = w.home().join("work/projects/a/target/x");
    w.file(&t, 100.0, 10);
    let (u, i) = sweepable(&w);
    let s = w.scratch().join("p/s/a");
    w.file(&s, 100.0, 10);
    // cwd bağ değil: readlink EINVAL = okunamadı
    std::fs::create_dir_all(w.proc_().join("11/cwd")).unwrap();
    std::fs::write(w.proc_().join("11/comm"), "x\n").unwrap();
    let (disk, comp) = (|| Some(1i64), || false);
    let cfg = Json::parse(&cfg_json("on", &[]).to_string()).unwrap();
    let mut c = proc_ctx(&w, &disk, &comp);
    assert_eq!(run(&c, &cfg, true, NOW).unwrap().removed, 0);
    c.proc_root = w.root.join("yok");
    assert_eq!(run(&c, &cfg, true, NOW).unwrap().removed, 0);
    assert!([&t, &u, &i, &s].iter().all(|p| p.exists()));
    // bilinen kapalı sistem süreci engel değil
    std::fs::write(w.proc_().join("11/comm"), "ssh-agent\n").unwrap();
    assert_eq!(held_paths(&w.proc_(), real_uid()), Some(Refs::new()));
}

#[test]
fn late_checks_repeat_before_delete() {
    use std::cell::Cell;
    let sid = "0a1b2c3d-1111-2222-3333-444455556666";
    let w = World::new();
    w.file(&w.home().join("work/projects/a/Cargo.toml"), 100.0, 10);
    let t = w.home().join("work/projects/a/target/x");
    w.file(&t, 100.0, 10);
    let s = w.scratch().join("p").join(sid).join("a");
    w.file(&s, 100.0, 10);
    let disk = || Some(1i64);
    // derleyici ve oturum taramadan SONRA başlıyor
    let (nc, nl) = (Cell::new(0), Cell::new(0));
    let comp = || nc.replace(nc.get() + 1) > 0;
    let live = || {
        Some(if nl.replace(nl.get() + 1) == 0 {
            BTreeSet::new()
        } else {
            BTreeSet::from([sid.to_string()])
        })
    };
    let mut c = proc_ctx(&w, &disk, &comp);
    c.live = &live;
    let cfg = Json::parse(&cfg_json("off", &[]).to_string()).unwrap();
    let r = run(&c, &cfg, true, NOW).unwrap();
    assert_eq!((r.removed, r.candidates), (0, 0));
    assert!(t.exists() && s.exists());
    assert_eq!(
        r.notes,
        [
            "cargo silinmedi: cargo/rustc tarama sırasında başladı",
            "scratch silinmedi: canlı claude oturumunun dizini"
        ]
    );
    // süreç taramadan sonra dizine giriyor
    let nh = Cell::new(0);
    let held = |_: &Path| nh.replace(nh.get() + 1) >= 2;
    let comp = || false;
    let mut c = proc_ctx(&w, &disk, &comp);
    c.held = Some(&held);
    let r = run(&c, &cfg, true, NOW).unwrap();
    assert_eq!((r.removed, r.candidates), (0, 0));
    assert_eq!(r.notes.len(), 2, "{:?}", r.notes);
}

#[test]
fn live_session_ids_from_records() {
    let w = World::new();
    let mut cfg = cops_procscan::Config::for_dirs(&w.home(), &w.root.join("out"));
    cfg.proc_root = w.proc_();
    assert_eq!(
        live_session_ids(&cfg),
        Some(BTreeSet::new()),
        "kayıt dizini yok"
    );
    let d = w.home().join(".claude/sessions");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::create_dir_all(w.proc_().join("7")).unwrap();
    // adsız kayıt: tarama atlar, pid kaydı yine sayılır; ölü pid sayılmaz
    std::fs::write(d.join("7.json"), r#"{"pid": 7, "sessionId": "BB"}"#).unwrap();
    std::fs::write(d.join("8.json"), r#"{"pid": 8, "sessionId": "olu"}"#).unwrap();
    assert_eq!(
        live_session_ids(&cfg),
        Some(BTreeSet::from(["bb".to_string()]))
    );
    for bad in [
        r#"{"pid": 7}"#,
        r#"{"pid": 7"#,
        r#"[]"#,
        r#"{"sessionId": "x"}"#,
    ] {
        std::fs::write(d.join("7.json"), bad).unwrap();
        assert_eq!(live_session_ids(&cfg), None, "{bad}");
    }
    std::fs::remove_file(d.join("7.json")).unwrap();
    cfg.proc_root = w.root.join("yok");
    assert_eq!(live_session_ids(&cfg), None, "/proc okunamadı");
}

#[test]
fn real_sys_which_and_run() {
    assert!(RealSys.which("sh"));
    assert!(!RealSys.which("bu-program-yok-zzz"));
    let o = RealSys
        .run(
            &[
                "sh".into(),
                "-c".into(),
                "echo hi; echo err >&2; exit 3".into(),
            ],
            10,
        )
        .unwrap();
    assert_eq!(
        (o.rc, o.stdout.as_str(), o.stderr.as_str()),
        (3, "hi\n", "err\n")
    );
    assert_eq!(
        RealSys
            .run(&["bu-program-yok-zzz".into()], 10)
            .err()
            .as_deref(),
        Some("OSError")
    );
}
