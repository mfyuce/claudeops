//! C7 dilim 10: `disk_clean` ↔ Python `disk_clean.run` / `periodic.run_disk_clean`. BU TEST SİLER: bütün kökler (`home`, `tmp`, `proc`, günlük) bir
//! `tempfile` dizininin altındadır; gerçek `~`, `/tmp`, `~/.cargo-target`, scratchpad ya da `/proc` HİÇBİR yerde kök olarak verilmez.
//! Parite: aynı fixture iki AYRI dünyada kurulur; Python (`python3 -I`, `env_clear`, geçici HOME/CLAUDEOPS_DIR, kökler yamayla enjekte) ve Rust
//! aynı işi koşar; iş sözlüğü, durum, günlük, kalan dosya ağacı karşılaştırılır. Python'un bilmediği Rust korumaları (ulaksec/huggingface/
//! `..`) Python ile karşılaştırılmaz, Rust-only testlerdedir. Docker yalnız sahte `Sys`; gerçek docker/git çalışmaz.
use cops_periodic::disk_clean::*;
use cops_periodic::schedule::Unsupported;
use cops_state::json::Json;
use std::collections::BTreeMap;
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
        "compilers": s.compilers, "uid_off": s.uid_off, "held": ["held"],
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
    }
}

fn rust_run(w: &World, s: &Scn) -> (serde_json::Value, serde_json::Value, Vec<serde_json::Value>) {
    let disk = || Some(42i64);
    let comp = || s.compilers;
    let held = |p: &Path| p.file_name().is_some_and(|n| n == "held");
    let c = ctx(w, &NoSys, &disk, &comp, &held, s.uid_off);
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
    };
    let cfg = Json::parse(&cfg_json("off", &[("cargo", "off".into())]).to_string()).unwrap();
    let r = run(&c, &cfg, true, NOW).unwrap();
    assert!(sess.exists(), "süreç içindeyken silinmez");
    assert!(!other.exists());
    assert_eq!(r.removed, 1);
    assert!(r
        .items
        .iter()
        .any(|i| i.why == "bir süreç içinde çalışıyor"));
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
        serde_json::json!({"mode": [1]}),
    ] {
        let cfg = Json::parse(&cfgv.to_string()).unwrap();
        assert_eq!(run(&c, &cfg, true, NOW).err(), Some(Unsupported));
    }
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
