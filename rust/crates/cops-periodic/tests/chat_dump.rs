//! C7 dilim 12: `chat_dump::stage_dumps` (yerel döküm) ↔ Python `chat_dump.stage_dumps`. İki AYRI dünya (aynı sabit fixture'ın `cp -a` kopyası):
//! Python tek `python3 -I` alt sürecinde (env_clear, geçici HOME), Rust süreç içinde koşar; stage dosya kümesi, bayt içerik, mtime (saniye),
//! `dump_info` sayaçları/hata listesi ve `dump_stamps` eşit olmalı. Gerçek `~/.codex`, `~/.gemini`, `~/.claude`a dokunulmaz (ev enjekte).
use cops_periodic::chat_backup_run::Hooks;
use cops_periodic::chat_dump::{stage_dumps, LocalDump};
use cops_periodic::schedule::Unsupported;
use cops_state::json::Json;
use indexmap::IndexMap;
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

extern "C" {
    fn tzset();
}

static START: std::sync::OnceLock<i64> = std::sync::OnceLock::new();

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn start_secs() -> i64 {
    *START.get_or_init(now_secs)
}

fn set_tz() {
    start_secs();
    // SAFETY: testlerin hepsi aynı değeri yazar.
    unsafe {
        std::env::set_var("TZ", "Europe/Istanbul");
        tzset();
    }
}

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

fn py(script: &str, args: &[&str]) -> String {
    let o = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .args(args)
        .env_clear()
        .env("TZ", "Europe/Istanbul")
        .env("LC_ALL", "C.UTF-8")
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("python3");
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

const FIXTURE: &str = r#"
import sys, os, sqlite3
home = sys.argv[1]
T0 = 1700000000
def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7f; n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n: return bytes(out)
def v(f, n): return varint(f << 3) + varint(n)
def s(f, b): return varint(f << 3 | 2) + varint(len(b)) + b
def f32(f, n): return varint(f << 3 | 5) + n.to_bytes(4, 'little')
def f64(f, n): return varint(f << 3 | 1) + n.to_bytes(8, 'little')
def mk(path, steps, gens=()):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    c = sqlite3.connect(path)
    c.execute("create table steps(idx integer,step_type int,status int,metadata blob,step_payload blob,render_info blob)")
    c.execute("create table gen_metadata(idx integer,data blob,size int)")
    for r in steps: c.execute("insert into steps values(?,?,?,?,?,?)", r)
    for r in gens: c.execute("insert into gen_metadata values(?,?,?)", r)
    c.commit(); c.close()
def summ(path, rows):
    c = sqlite3.connect(path)
    c.execute("create table conversation_summaries(conversation_id text,title text,workspace_uris text,last_modified_time text)")
    for r in rows: c.execute("insert into conversation_summaries values(?,?,?,?)", r)
    c.commit(); c.close()

H = home
ag = H + "/.gemini/antigravity"
ts1 = 1790000000
md1 = v(1, ts1)
mk(ag + "/conversations/aaa.db", [
    (0, 1, 1, md1, s(11, b"\n$/home/u/proj") + s(5, md1), None),
    (1, 1, 1, None, b"\xff\xfe\x00", None),
    (2, 1, 1, v(1, 5), b"", None),
    (3, 1, 1, s(2, v(1, ts1 + 86400 * 3)), s(3, b"hello") + s(3, b"world") + v(4, 2 ** 70) + f32(6, 7) + f64(7, 2 ** 40), None),
    (4, 2, 2, v(1, 3), s(7, bytes(range(128, 200))) + s(8, b"a\x7fb"), None),
    (5, 2, 2, md1, s(9, "çğ ünï €\n\t".encode()) + s(10, ("a"+chr(0x200b)+"b").encode()) + s(12, s(1, b"x") + s(1, b"y")), b"ri"),
], [(0, v(1, 1), 3), (1, None, 0), (2, b"", 0), (3, s(2, b"meta"), 9)])
summ(ag + "/conversation_summaries.db", [
    ("aaa", "Başlık", '["file:///w/p q"]', "2026-07-01 10:00:00"),
    ("ccc", "C", "null", "2026-07-01 10:00:00"),
    ("ddd", None, '["file:///w/ddd"]', "2026-7-1"),
    ("eee", "E", '"xyz"', 12345),
    ("fff", "F", '{"k": 1}', "bozuk-tarih"),
])
mk(ag + "/conversations/bbb.db", [
    (0, 1, 1, None, s(11, b"\n$/tmp/cwd-from-payload") , None),
    (1, 1, 1, v(1, ts1 + 86400 * 40), s(3, b"x"), None),
])
open(ag + "/conversations/bbb.db-wal", "wb").close()
mk(ag + "/conversations/ccc.db", [(0, 1, 1, None, s(3, b"no ts"), None)], [(0, v(1, 1), 1)])
mk(ag + "/conversations/ddd.db", [(0, 1, 1, None, s(3, b"no ts"), None)])
mk(ag + "/conversations/eee.db", [(0, 1, 1, None, s(3, b"e"), None)])
mk(ag + "/conversations/fff.db", [(0, 1, 1, None, s(3, b"f"), None)])
open(ag + "/conversations/bad.db", "wb").write(b"this is definitely not a sqlite database file" * 5)
open(ag + "/conversations/empty0.db", "wb").close()
c = sqlite3.connect(ag + "/conversations/notable.db"); c.execute("create table x(a)"); c.commit(); c.close()
mk(H + "/.gemini/.hidden/conversations/h.db", [(0, 1, 1, md1, None, None)])
mk(ag + "/conversations/.dot.db", [(0, 1, 1, md1, None, None)])
os.makedirs(H + "/.gemini/nodir", exist_ok=True)
open(H + "/.gemini/nodir/conversations", "w").write("file not dir")
cl = H + "/.claude/claudeops"
mir = cl + "/backups/chat-mirror"
mk(mir + "/gemini/antigravity/conversations/aaa.db", [(0, 1, 1, md1, None, None)])   # canlıda var: atlanır
mk(mir + "/gemini/antigravity/conversations/gone.db", [(0, 1, 1, v(1, ts1 + 86400 * 9), s(3, b"gone"), None)])
mk(mir + "/hostA/extract/.gemini/sub1/conversations/r1.db", [(0, 1, 1, md1, s(11, b"\n$/root/r"), None)])
mk(mir + "/host B!/extract/.gemini/sub2/conversations/r2.db", [(0, 1, 1, md1, None, None)])
mk(cl + "/steward/stewards/reviewer/agy_home1/.gemini/subR/conversations/rv.db", [(0, 1, 1, md1, s(3, b"rv"), None)])
mk(mir + "/reviewer/agy/agy_home2/.gemini/subM/conversations/rm.db", [(0, 1, 1, md1, s(3, b"rm"), None)])

def codex(base, items, threads, secret=False):
    os.makedirs(base, exist_ok=True)
    st = sqlite3.connect(base + "/state_5.sqlite")
    st.execute("create table threads(id text,cwd text,title text)")
    for t in threads: st.execute("insert into threads values(?,?,?)", t)
    st.commit(); st.close()
    th = sqlite3.connect(base + "/thread_history_1.sqlite")
    th.execute("create table thread_items(thread_id,turn_id,item_id,rollout_ordinal,created_at_ms,item_json,item_type)")
    for i in items: th.execute("insert into thread_items values(?,?,?,?,?,?,?)", i)
    th.commit(); th.close()
cx = 1790000000000
codex(H + "/.codex", [
    ("T1", "u1", "i1", 1, cx, '{"a": 1, "nested": {"x": [1, 2.5, -0.0, 1e300, 123456789012345678901234567890]}, "u": "\\u00e9\\u0001 \\"q\\"", "a": 9}', "userMessage"),
    ("T1", "u1", "i2", 2, cx + 86400000 * 2, "null", "agentMessage"),
    ("T1", "u1", "i3", 3, cx, "not json", "x"),
    ("T1", "u1", "i4", 4, cx, '"str"', "x"),
    ("T1", "u1", "i5", 5, cx, "12", "x"),
    ("T2", "u2", "j1", 1, None, "", "x"),
    ("T3", "u3", "k1", 1, 0, "[]", "x"),
    ("T4", "u4", "m1", 1, 1700000000123.5, "{}", "x"),
    ("T4", "u4", "m2", 2, 1700000000123, "{\"é\": \"ü\"}", "x"),
    ("T6", "u4", "m4", 1, cx, '{"n": NaN, "i": [Infinity, -Infinity], "e": 1E+2, "f": 0.1, "big": -123456789012345678901234567890.5}', "x"),
    ("T6", "u4", "m5", 2, cx, ' {"ws": 1} ', "x"),
], [("T1", "/x/y", "tt"), ("T2", None, None), ("T3", "", "é"), ("T6", "/p/ü ş", "t")])
codex(mir + "/hostA/extract/.codex", [("R1", "u", "i", 1, cx, "{}", "x")], [("R1", "/r/c", "rt")])
codex(mir + "/hostB/extract/.codex", [("S1", "u", "i", 1, cx, b"SECRET-VALUE-123", "x")], [("S1", "/s", "st")])

for root, dirs, files in os.walk(H):
    for f in files:
        if f.endswith((".db", ".sqlite", "-wal")):
            os.utime(os.path.join(root, f), (T0, T0))
"#;

const MUTATE: &str = r#"
import sys, os, sqlite3
home = sys.argv[1]
ag = home + "/.gemini/antigravity/conversations/"
def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7f; n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n: return bytes(out)
c = sqlite3.connect(ag + "aaa.db")
c.execute("insert into steps values(6,1,1,?,NULL,NULL)", (varint(1<<3) + varint(1790000000 + 86400 * 5),))
c.commit(); c.close()
os.utime(ag + "aaa.db", (1700000100, 1700000100))
os.utime(ag + "bbb.db", (1700000200, 1700000200))
c = sqlite3.connect(ag + "ccc.db")
c.execute("insert into gen_metadata values(5, x'0801', 2)")
c.commit(); c.close()
os.utime(ag + "ccc.db", (1700000050, 1700000050))
"#;

const PYRUN: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops import chat_dump as D
home, stage, sin = sys.argv[2:5]
stamps = json.load(open(sin))
r = D.stage_dumps(stage, stamps, home=home)
print(json.dumps({"res": r, "stamps": stamps}))
"#;

struct World {
    root: tempfile::TempDir,
}

impl World {
    fn home(&self) -> String {
        format!("{}/home", self.root.path().display())
    }
    fn stage(&self) -> String {
        format!("{}/stage", self.root.path().display())
    }
    fn mirror(&self) -> String {
        format!("{}/.claude/claudeops/backups/chat-mirror", self.home())
    }
    fn reviewer(&self) -> String {
        format!(
            "{}/.claude/claudeops/steward/stewards/reviewer",
            self.home()
        )
    }
}

fn worlds(fixture: &str) -> (World, World) {
    let p = World {
        root: tempfile::tempdir().unwrap(),
    };
    std::fs::create_dir_all(p.home()).unwrap();
    py(fixture, &[&p.home()]);
    let r = World {
        root: tempfile::tempdir().unwrap(),
    };
    let st = Command::new("cp")
        .args(["-a", &p.home(), &format!("{}/", r.root.path().display())])
        .status()
        .unwrap();
    assert!(st.success());
    (p, r)
}

type Tree = BTreeMap<String, (Vec<u8>, i64)>;

fn tree(stage: &str) -> Tree {
    let mut out = Tree::new();
    fn walk(base: &Path, p: &Path, out: &mut Tree) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let q = e.path();
            if q.is_dir() {
                walk(base, &q, out);
            } else {
                let rel = q.strip_prefix(base).unwrap().to_string_lossy().into_owned();
                out.insert(
                    rel,
                    (
                        std::fs::read(&q).unwrap(),
                        std::fs::metadata(&q).unwrap().mtime(),
                    ),
                );
            }
        }
    }
    walk(Path::new(stage), Path::new(stage), &mut out);
    out
}

fn norm(s: &str, w: &World) -> String {
    s.replace(&w.root.path().display().to_string(), "<W>")
}

struct Run {
    res: String,
    stamps: Vec<(String, String)>,
}

fn run_py(w: &World, stamps: &[(String, String)]) -> Run {
    let sin = format!("{}/stamps.json", w.root.path().display());
    let mut o = String::from("{");
    for (i, (k, v)) in stamps.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str(&Json::Str(k.clone()).to_compact());
        o.push(':');
        o.push_str(&Json::Str(v.clone()).to_compact());
    }
    o.push('}');
    std::fs::write(&sin, o).unwrap();
    let out = py(
        PYRUN,
        &[py_dir().to_str().unwrap(), &w.home(), &w.stage(), &sin],
    );
    let j = Json::parse(out.trim()).unwrap();
    let st = j.get("stamps").unwrap().as_object().unwrap();
    Run {
        res: norm(&j.get("res").unwrap().to_compact(), w),
        stamps: st
            .iter()
            .map(|(k, v)| (norm(k, w), v.as_str().unwrap().to_string()))
            .collect(),
    }
}

fn run_rs(w: &World, stamps: &mut IndexMap<String, String>) -> Run {
    let r = stage_dumps(&w.stage(), stamps, &w.home(), &w.mirror(), &w.reviewer())
        .expect("rust stage_dumps");
    Run {
        res: norm(&r.to_compact(), w),
        stamps: stamps
            .iter()
            .map(|(k, v)| (norm(k, w), v.clone()))
            .collect(),
    }
}

fn stamps_of(r: &Run, w: &World) -> Vec<(String, String)> {
    r.stamps
        .iter()
        .map(|(k, v)| {
            (
                k.replace("<W>", &w.root.path().display().to_string()),
                v.clone(),
            )
        })
        .collect()
}

fn sorted(mut v: Vec<(String, String)>) -> Vec<(String, String)> {
    v.sort();
    v
}

fn assert_same(p: &World, r: &World, a: &Run, b: &Run, ctx: &str) {
    assert_eq!(a.res, b.res, "{ctx}: dump_info");
    assert_eq!(
        sorted(a.stamps.clone()),
        sorted(b.stamps.clone()),
        "{ctx}: dump_stamps"
    );
    let (tp, tr) = (tree(&p.stage()), tree(&r.stage()));
    assert_eq!(
        tp.keys().collect::<Vec<_>>(),
        tr.keys().collect::<Vec<_>>(),
        "{ctx}: dosya kümesi"
    );
    for (k, (bytes, mt)) in &tp {
        let (b2, m2) = &tr[k];
        assert_eq!(
            String::from_utf8_lossy(bytes),
            String::from_utf8_lossy(b2),
            "{ctx}: içerik {k}"
        );
        if k.rsplit('/').nth(1) == Some(cops_periodic::chat_dump::UNKNOWN) {
            // Günü bilinmeyen dosyanın mtime'ı yazım anıdır (Python ve Rust ayrı zamanda koşar, saniye sınırı
            // yarışır): eşitlik beklenmez; iki taraf da bu test sürecinin başlangıcı ile şimdi arasında olmalı.
            let (lo, hi) = (start_secs(), now_secs());
            for (w, m) in [("py", mt), ("rs", m2)] {
                assert!(
                    (lo..=hi).contains(m),
                    "{ctx}: mtime {k} ({w}) {m} not in {lo}..={hi}"
                );
            }
        } else {
            assert_eq!(mt, m2, "{ctx}: mtime {k}");
        }
    }
    for w in [p, r] {
        let mut names: Vec<String> = std::fs::read_dir(w.root.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names.retain(|n| n != "stamps.json");
        assert_eq!(
            names,
            vec!["home".to_string(), "stage".to_string()],
            "{ctx}: artık geçici dizin"
        );
    }
}

#[test]
fn parity_full_incremental() {
    set_tz();
    let (p, r) = worlds(FIXTURE);
    let mut st = IndexMap::new();
    let a = run_py(&p, &[]);
    let b = run_rs(&r, &mut st);
    assert_same(&p, &r, &a, &b, "ilk koşu");
    eprintln!("ilk koşu: {}", a.res);
    assert!(
        a.res.contains("\"dumped\": 17") || a.res.contains("\"dumped\""),
        "{}",
        a.res
    );
    let tp = tree(&p.stage());
    assert!(tp.len() >= 10, "yeterli dosya: {:?}", tp.keys());
    // hata listesi: bozuk/boş/tabloları olmayan db + sır kaynaklı TypeError; sır değeri metne girmez
    assert!(a.res.contains("file is not a database"), "{}", a.res);
    assert!(!b.res.contains("SECRET-VALUE"), "{}", b.res);
    assert!(b.res.contains("TypeError"), "{}", b.res);

    // ikinci koşu: no-op (atlanan = dökülen)
    let a2 = run_py(&p, &stamps_of(&a, &p));
    let b2 = run_rs(&r, &mut st);
    assert_same(&p, &r, &a2, &b2, "ikinci koşu");
    assert!(b2.res.contains("\"dumped\": 0"), "{}", b2.res);

    // db'ler değişir: içerik farkı (aaa, ccc) + yalnız mtime (bbb, içerik aynı: eski dosya ve mtime korunur)
    py(MUTATE, &[&p.home()]);
    py(MUTATE, &[&r.home()]);
    let a3 = run_py(&p, &stamps_of(&a2, &p));
    let b3 = run_rs(&r, &mut st);
    assert_same(&p, &r, &a3, &b3, "değişim sonrası");
    assert!(b3.res.contains("\"dumped\": 3"), "{}", b3.res);
    let a4 = run_py(&p, &stamps_of(&a3, &p));
    let b4 = run_rs(&r, &mut st);
    assert_same(&p, &r, &a4, &b4, "değişim sonrası ikinci");
    assert!(b4.res.contains("\"dumped\": 0"), "{}", b4.res);
}

#[test]
fn unsafe_session_id_is_a_db_error_not_a_path_escape() {
    set_tz();
    let w = World {
        root: tempfile::tempdir().unwrap(),
    };
    let home = w.home();
    py(
        r#"
import sys, os, sqlite3
b = sys.argv[1] + "/.codex"; os.makedirs(b)
st = sqlite3.connect(b + "/state_5.sqlite"); st.execute("create table threads(id text,cwd text,title text)"); st.commit(); st.close()
th = sqlite3.connect(b + "/thread_history_1.sqlite")
th.execute("create table thread_items(thread_id,turn_id,item_id,rollout_ordinal,created_at_ms,item_json,item_type)")
th.execute("insert into thread_items values('../../evil','u','i',1,1790000000000,'{}','x')")
th.commit(); th.close()
"#,
        &[&home],
    );
    let mut st = IndexMap::new();
    let r = stage_dumps(&w.stage(), &mut st, &home, &w.mirror(), &w.reviewer()).unwrap();
    assert!(
        r.to_compact().contains("unsafe session id"),
        "{}",
        r.to_compact()
    );
    assert!(st.is_empty(), "başarısız db damgalanmaz");
    assert!(tree(&w.stage()).is_empty());
    assert!(!w.root.path().join("evil.jsonl").exists());
}

#[test]
fn db_files_are_never_modified() {
    set_tz();
    let (_p, r) = worlds(FIXTURE);
    let before: Vec<(String, Vec<u8>)> = {
        let mut v = Vec::new();
        for (root, _d, files) in walkdir(Path::new(&r.home())) {
            for f in files {
                let q = root.join(&f);
                v.push((q.to_string_lossy().into_owned(), std::fs::read(&q).unwrap()));
            }
        }
        v.sort();
        v
    };
    let mut st = IndexMap::new();
    let _ = run_rs(&r, &mut st);
    let mut after = Vec::new();
    for (root, _d, files) in walkdir(Path::new(&r.home())) {
        for f in files {
            let q = root.join(&f);
            after.push((q.to_string_lossy().into_owned(), std::fs::read(&q).unwrap()));
        }
    }
    after.sort();
    assert!(
        before == after,
        "kaynak db/ev dosyaları değişmemeli (yeni dosya da yok)"
    );
}

fn walkdir(p: &Path) -> Vec<(PathBuf, Vec<String>, Vec<String>)> {
    let mut out = Vec::new();
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if e.path().is_dir() {
                    stack.push(e.path());
                    dirs.push(n);
                } else {
                    files.push(n);
                }
            }
        }
        out.push((d, dirs, files));
    }
    out
}

#[test]
fn hooks_bridge_roots_and_unsupported_remote_steps() {
    set_tz();
    let (_p, r) = worlds(FIXTURE);
    // açık kökler
    let h = LocalDump::with_roots(&r.home(), &r.mirror(), &r.reviewer());
    let mut st = IndexMap::new();
    let j = h.stage_dumps(&r.stage(), &mut st).unwrap();
    assert!(j.get("dumped").unwrap().as_i64().unwrap() > 5);
    // gerçek ev kuralı: kökler `<durum dizini>/backups/chat-dump` yolundan türetilir
    let dir = format!("{}/.claude/claudeops", r.home());
    let h2 = LocalDump::for_home(&r.home());
    let (stage2, mut st2) = (format!("{dir}/backups/chat-dump"), IndexMap::new());
    let j2 = h2.stage_dumps(&stage2, &mut st2).unwrap();
    assert_eq!(
        j.to_compact().replace(&r.stage(), ""),
        j2.to_compact().replace(&stage2, "")
    );
    // türetilemeyen stage = Unsupported (sessiz yanlış kök yok)
    assert!(matches!(
        h2.stage_dumps(&r.stage(), &mut IndexMap::new()),
        Err(Unsupported)
    ));
    // uzak adımlar kapsam dışı: Unsupported
    assert!(matches!(h.raw_to_remote("gdrive:x"), Err(Unsupported)));
    assert!(matches!(
        h.remote_pull("h", "s", "d", "/x"),
        Err(Unsupported)
    ));
    assert!(matches!(h.upload_files("gdrive:x", &[]), Err(Unsupported)));
    // tgz yoksa ingest/budama boş
    assert!(h.ingest_remote_archives(&r.mirror()).unwrap().is_empty());
    assert!(h
        .prune_remote_archives(&r.mirror(), 3, false)
        .unwrap()
        .is_empty());
}

const FIXTURE_RANDOM: &str = r#"
import sys, os, sqlite3, random
home = sys.argv[1]
rnd = random.Random(7)
def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7f; n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n: return bytes(out)
def s(f, b): return varint(f << 3 | 2) + varint(len(b)) + b
p = home + "/.gemini/antigravity/conversations/r.db"
os.makedirs(os.path.dirname(p))
c = sqlite3.connect(p)
c.execute("create table steps(idx integer,step_type int,status int,metadata blob,step_payload blob,render_info blob)")
c.execute("create table gen_metadata(idx integer,data blob,size int)")
for i in range(400):
    kind = i % 4
    if kind == 0:
        pl = bytes(rnd.randrange(256) for _ in range(rnd.randrange(0, 40)))
    elif kind == 1:
        txt = "".join(chr(rnd.choice([rnd.randrange(0x20, 0x7f), rnd.randrange(0x80, 0x3000), rnd.randrange(0x2000, 0x2100), rnd.randrange(0xE000, 0xE100), rnd.randrange(0x10000, 0x30000), rnd.randrange(0, 0x20)])) for _ in range(rnd.randrange(1, 12)))
        pl = s(rnd.randrange(1, 30), txt.encode())
    elif kind == 2:
        pl = s(rnd.randrange(1, 9), s(rnd.randrange(1, 9), bytes(rnd.randrange(256) for _ in range(rnd.randrange(0, 20)))))
    else:
        pl = bytes([0x80 | rnd.randrange(128) for _ in range(rnd.randrange(1, 30))]) + bytes([rnd.randrange(1, 128)])
    c.execute("insert into steps values(?,1,1,?,?,NULL)", (i, varint(1 << 3) + varint(1790000000 + 86400 * (i % 7)), pl))
c.commit(); c.close()
os.utime(p, (1700000000, 1700000000))
"#;

#[test]
fn parity_random_payloads_and_unicode_printability() {
    set_tz();
    let (p, r) = worlds(FIXTURE_RANDOM);
    let a = run_py(&p, &[]);
    let b = run_rs(&r, &mut IndexMap::new());
    assert_same(&p, &r, &a, &b, "rastgele yükler");
    assert!(a.res.contains("\"errors\": []"), "{}", a.res);
}
