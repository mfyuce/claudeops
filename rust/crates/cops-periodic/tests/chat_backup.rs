//! C7 dilim 9a: `chat_backup` saf çekirdeği ↔ Python `periodic.py` (`redact`, `_local_sources`, `plan_chat_backup`, `_write_changed` bayt kararları).
//! Python tek `python3` alt süreci (`env_clear`, geçici HOME/CLAUDEOPS_DIR); gerçek `~/.claude`, ağ, git'e dokunulmaz. Sahte sır örnekleri
//! yalnız bu dosyadaki sabit dizelerdir; beklenen çıktı Python'dan gelir.
use cops_periodic::chat_backup::*;
use cops_state::json::Json;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

/// `script` stdin'den JSON alır, stdout'a JSON yazar.
fn python(script: &str, input: &serde_json::Value, home: &Path, cdir: &Path) -> serde_json::Value {
    let mut ch = Command::new("python3")
        .args(["-c", script])
        .arg(py_dir())
        .env_clear()
        .env("HOME", home)
        .env("CLAUDEOPS_DIR", cdir)
        .env(
            "TZ",
            std::env::var("TZ").unwrap_or_else(|_| "Europe/Istanbul".into()),
        )
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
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

const PY_REDACT: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops import periodic
cases = json.load(sys.stdin)
out = []
for hx in cases:
    t, n = periodic.redact(bytes.fromhex(hx).decode("utf-8", errors="replace"))
    out.append([t, n])
json.dump({"res": out, "ver": periodic.MASK_VER, "redact": periodic._REDACT}, sys.stdout)
"#;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

const PEM_BEGIN: &str = "-----BEGIN RSA PRIVATE KEY-----";
const PEM_END: &str = "-----END RSA PRIVATE KEY-----";

/// 64 karakterlik sahte gövde satırları.
fn pem_body() -> Vec<String> {
    ["Q", "R", "S", "T"]
        .iter()
        .map(|c| format!("MIIEowIBAAKCAQEA{}", c.repeat(48)))
        .collect()
}

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// Python `RedactPrivateKeyTest` girdileri: kesik anahtar, yalnız başlığın adı, satır önekleri, iç içe JSON kaçışı.
fn pem_corpus() -> Vec<String> {
    let b = pem_body();
    let mut lines = vec![PEM_BEGIN.to_string()];
    lines.extend(b.iter().cloned());
    let num = |sep: &str| {
        let v: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(i, x)| format!("{:6}{sep}{x}", i + 1))
            .collect();
        v.join("\n")
    };
    let wrap = |pre: &str, post: &str| {
        let v: Vec<String> = lines.iter().map(|x| format!("{pre}{x}{post}")).collect();
        v.join("\n")
    };
    let mut v = vec![
        format!("grep '{PEM_BEGIN}' bulursa dur\nkural: anahtar yazma\n{{\"n\": 1}}\n"),
        format!("{PEM_BEGIN}\n{}\nMIIkisa9\nsonraki paragraf duruyor\n", b.join("\n")),
        format!("{PEM_BEGIN}\r\n{}\r\n\r\nsonraki paragraf", b.join("\r\n")),
        format!("{PEM_BEGIN}\n{}\n{}", b[0], &b[1][..30]),
        format!("{PEM_BEGIN}\n{}...", b[0]),
        format!(
            "{PEM_BEGIN}\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,ABCDEF0123456789\n\n{}\nson not",
            b.join("\n")
        ),
        format!("{{\"t\": \"{PEM_BEGIN}\"}}\n{{\"text\": \"arada\"}}\n{{\"t\": \"{PEM_END}\"}}\n"),
        format!("{PEM_BEGIN}\u{1c}{}\u{1f}{}\u{85}{} x", b[0], b[1], b[2]),
        format!("{}{PEM_END}", format!("{PEM_BEGIN} y\n").repeat(300)),
        format!("{PEM_BEGIN}\n{}{PEM_END}", "uzun ".repeat(10_000)), // END 32 KiB'den uzak
    ];
    for sep in ["\n", "\\n", "\\\\n"] {
        v.push(format!(
            "a {PEM_BEGIN}{sep}{}{sep}garip satir!{sep}{PEM_END} z",
            b.join(sep)
        ));
    }
    for t in [
        lines.join("\n"),
        num("\t"),
        num("→"),
        wrap("> ", ""),
        wrap("-", ""),
        wrap("    ", ""),
        wrap("\u{1b}[0m# ", ""),
        wrap("\"", "\\n\""),
        wrap("    \"", "\","),
        lines.join(" "),
    ] {
        let one = format!("{{\"c\": {}}}", js(&t));
        let two = format!("{{\"c\": {}}}", js(&one));
        for x in [t, one, two] {
            v.push(format!("{x}\nnormal metin"));
        }
    }
    let slashed: Vec<String> = b
        .iter()
        .map(|x| format!("{}\\/ab\\u003d{}", &x[..20], &x[20..]))
        .collect();
    v.push(format!(
        "{PEM_BEGIN}\\n{}\", \"k\": 1}}",
        slashed.join("\\n")
    ));
    // her satırı ayrı JSONL kaydında olan anahtar (uzun önek, Türkçe metin, kısa artık satır): `_pem_scan`
    for pre in ["2026-12-22 sunucu-çıktısı şöyle | ", "x: ", ""] {
        let rec = |x: &str| format!("{{\"ş\": {}}}\n", js(&format!("{pre}{x}")));
        let mut t = rec(PEM_BEGIN);
        for x in &b {
            t.push_str(&rec(x));
        }
        t.push_str(&rec("MIIkisa9="));
        t.push_str(&rec(
            "/home/kullanıcı/proje/dosya_adı.rs 0123456789abcdef0123456789abcdef01234567",
        ));
        v.push(t.clone());
        t.push_str(&rec(PEM_END));
        v.push(t);
    }
    // PGP bloğu: başlık satırları (Version/Comment), END'li ve END'siz
    let (pb, pe) = (
        "-----BEGIN PGP PRIVATE KEY BLOCK-----",
        "-----END PGP PRIVATE KEY BLOCK-----",
    );
    let head = "\nVersion: GnuPG v2\nComment: https://ornek.invalid/anahtar (test)\n\n";
    for t in [
        format!("{pb}{head}{}\n=aB3d\n{pe}", b.join("\n")),
        format!("{pb}{head}{}\n", b.join("\n")),
    ] {
        let one = format!("{{\"c\": {}}}", js(&t));
        v.push(format!("{t}\nnormal metin"));
        v.push(format!("{one}\nnormal metin"));
    }
    // 40 karakterden kısa parçalar (`_pem_piece`): ayrı JSONL kayıtlarında ve dar sarılmış, END yok
    let whole: Vec<String> = ["a", "b", "c", "d"]
        .iter()
        .map(|c| format!("Qz7+{c}K9mXp2/{c}Lr5tVw8{c}Ny3Bd6{c}Hf1Gj4{c}Sc0Ue7{c}Ia2Oq9{c}Zx5Mn8{c}Tk3{c}Pq4Rs6"))
        .collect();
    let recs: Vec<String> = std::iter::once(PEM_BEGIN)
        .chain(whole.iter().flat_map(|x| [&x[..32], &x[32..]]))
        .map(|x| format!("{{\"line\": {}}}", js(x)))
        .collect();
    v.push(format!(
        "{}\n{{\"text\": \"sonraki kayit\"}}\n",
        recs.join("\n")
    ));
    let wrapped: Vec<&str> = whole
        .iter()
        .flat_map(|x| [&x[..30], &x[30..60], &x[60..]])
        .collect();
    v.push(format!("{PEM_BEGIN}\n{}\nson not", wrapped.join("\n")));
    // parça sayılmayanlar: ekli kimlik, rakamsız, önünde ayraç olmayan
    v.push(format!(
        "{PEM_BEGIN}\ntoolu_01AbCdEfGhIjKlMnOp\nSadeceHarflerdenOlusanSatir\nx=Ab3dEf6hIj9lMn2p son"
    ));
    v
}

// Sahte (gerçek olmayan) sır örnekleri; bazıları bilerek kenar durumunda.
fn secret_corpus() -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = [
        "düz metin, sır yok",
        "{\"k\":\"sk-ant-api03-ABCDEFGH12345678\"} ve sk-or-v1-abcdefghijkl",
        "ghp_0123456789abcdefghij0123 ghs_0123456789abcdefghijABCD ghx_0123456789abcdefghijABCD",
        "github_pat_11ABCDEFG0123456789abcd_xyz sk-proj-0123456789abcdefghijKLM sk-svcacct-0123456789abcdefghijKLM",
        "AIzaSyA-1234567890abcdefghijklmnopqrstu xoxb-1234567890-abc hf_0123456789abcdefghij0123456789ab",
        "npm_0123456789abcdefghijklmnopqrstuvwxyz ya29.a0AfH6SMBabcdefghij0123456789 glpat-abcdef0123456789 AKIAABCDEFGHIJKLMNOP",
        "Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123 ve bearer\u{1c}abcdefghijklmnopqrstuvwxyz0123",
        "BEARER   abcdefghijklmnopqrstuvwx kısa bearer abc",
        "password=hunter2xyz passwd: \"abc def ghi\" pwd = 'x y z w' parola=gizli123 Şifre: abcd1234 şifre=çokgizli",
        "{\"password\":\"abcd efgh\",\"pwd\":\"1234\"}",
        "{\\\"password\\\":\\\"abcd efgh\\\",\\\"x\\\":1}",
        "password=[GİZLİ-MASKELENDİ] password=abc password=abcd",
        "PASSWORD = abcdef<tag> password:\u{1f}abcdef$ pwd=ab\"cd",
        "password\"=abcdef ve password'  :  'abcdef' ve password=\\\"abcdef\\\" ve password=\"ab\nxyz\"",
        "-----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY----- sonrası",
        "-----BEGIN PRIVATE KEY-----\nMIIabc\nkesik anahtar\n",
        "-----BEGIN PRIVATE KEY-----\nMIIabc kesik anahtar",
        "-----BEGIN PRIVATE KEY-----\nA\n\n",
        "-----BEGIN PRIVATE KEY-----",
        "iki\n-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----\n-----BEGIN PRIVATE KEY-----\ny\n-----END PRIVATE KEY-----\n",
        "bearerſabcdefghijklmnopqrstuvwxyz0123 PASSWORDK=abcdefgh pwd\u{a0}=\u{a0}abcdef",
        "{\"a\":\"password=abcdef\"}\n{\"b\":\"sk-ant-abcdefgh12\"}\n",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    v.extend(pem_corpus().into_iter().map(String::into_bytes));
    // bozuk UTF-8
    let mut bad = b"password=abc\xff\xfedef ".to_vec();
    bad.extend_from_slice(b"sk-ant-abcdefgh\xc3 \xed\xa0\x80 \xf0\x9f\x98 tail");
    v.push(bad);
    v.push(b"\xe2\x82".to_vec());
    // çok satırlı + çok uzun satır
    let mut long = String::new();
    for i in 0..2000 {
        long.push_str(&format!(
            "satır {i} password=abcd{i} bearer {} \n",
            "x".repeat(30)
        ));
    }
    v.push(long.into_bytes());
    let huge = format!(
        "{{\"text\":\"{}\"}} AKIAABCDEFGHIJKLMNOP",
        "a".repeat(2_000_000)
    );
    v.push(huge.into_bytes());
    v.push(format!("password={}", "z".repeat(500_000)).into_bytes());
    v.push(format!("password: \"{}\"", "q w ".repeat(100_000)).into_bytes());
    v.push(Vec::new());
    v
}

#[test]
fn redact_matches_python() {
    let corpus = secret_corpus();
    let tmp = tempfile::tempdir().unwrap();
    let input =
        serde_json::Value::Array(corpus.iter().map(|b| serde_json::json!(hex(b))).collect());
    let py = python(PY_REDACT, &input, tmp.path(), tmp.path());
    assert_eq!(py["ver"], MASK_VER);
    assert_eq!(py["redact"], REDACT);
    let mut total = 0;
    for (i, (b, p)) in corpus.iter().zip(py["res"].as_array().unwrap()).enumerate() {
        let (t, n) = redact(&String::from_utf8_lossy(b)).unwrap();
        total += n;
        // büyük çıktıda ilk fark yerine tek karşılaştırma; sır değeri iletiye girmesin diye yalnız sıra no yazılır
        assert!(p[0].as_str().unwrap() == t, "vaka {i}: metin farkli");
        assert_eq!(p[1].as_u64().unwrap() as usize, n, "vaka {i}: sayi");
    }
    assert!(total > 40, "korpus kalıpları vurmuyor: {total}");
}

#[test]
fn redact_is_idempotent_and_hides_values() {
    let (t, n) = redact("password=hunter2xyz sk-ant-api03-ABCDEFGH12345678").unwrap();
    assert_eq!(n, 2);
    assert!(!t.contains("hunter2xyz") && !t.contains("ABCDEFGH"));
    let (t2, n2) = redact(&t).unwrap();
    assert_eq!(n2, 0);
    assert_eq!(t, t2);
}

/// B1: END'i olmayan başlık dosyanın geri kalanını silmez; uzun gövde motor sınırına takılmaz.
#[test]
fn redact_unterminated_key_keeps_the_rest() {
    let rest = "\nkural: anahtar yazma\n".to_string()
        + &"{\"n\": 1, \"text\": \"normal satir\"}\n".repeat(500);
    let (t, n) = redact(&format!("grep '{PEM_BEGIN}' bulursa dur{rest}")).unwrap();
    assert_eq!(n, 1);
    assert!(t.ends_with(&rest) && !t.contains(PEM_BEGIN));
    let b = pem_body();
    let (t, _) = redact(&format!("{PEM_BEGIN}\n{}\nsonraki satir", b.join("\n"))).unwrap();
    assert_eq!(t, format!("{REDACT}\nsonraki satir"));
    // tek satırda 3 MB ve 50 bin satırlık gövde
    for body in ["Q".repeat(3_000_000), format!("{}\n", b[0]).repeat(50_000)] {
        let (t, n) = redact(&format!("{PEM_BEGIN}\n{body} son")).unwrap();
        assert_eq!(n, 1);
        assert!(t.ends_with(" son") && t.len() < 100, "{}", t.len());
    }
}

// ------------------------------------------------------------------ plan / kaynaklar

fn set_mtime(p: &Path, secs: u64, nanos: u32) {
    let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::new(secs, nanos))
        .unwrap();
}

fn put(root: &Path, rel: &str, data: &[u8], mt: u64) -> PathBuf {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, data).unwrap();
    set_mtime(&p, mt, 123_456_789);
    p
}

/// Gerçek bir ev ağacı kurar (canlı, ayna, uzak host arşivi, hafıza, brain, ucli).
fn fixture(home: &Path, cdir: &Path) {
    let mir = cdir.join("backups/chat-mirror");
    let t0 = 1_700_000_000u64;
    let secret = b"{\"m\":\"password=hunter2xyz\"}\n{\"k\":\"sk-ant-api03-ABCDEFGH12345678\"}\n";
    put(home, ".claude/projects/-p1/s1.jsonl", secret, t0);
    put(home, ".claude/projects/-p1/s2.jsonl", b"{}\n", t0 + 10);
    put(home, ".claude/projects/-p1/notes.txt", b"x", t0);
    put(
        home,
        ".claude/projects/-p1/memory/MEMORY.md",
        b"hafiza password=abcdefgh\n",
        t0 + 5,
    );
    put(home, ".claude/projects/-p1/memory/x.md.tmp", b"t", t0);
    put(home, ".claude/projects/-p1/memory/y.md.bak-1", b"t", t0);
    put(
        home,
        ".claude/projects/-p1/memory/z.pre-update-backup.md",
        b"t",
        t0,
    );
    put(home, ".claude/projects/-p1/memory/bin.dat", b"a\0b\0c", t0);
    put(home, ".claude/projects/.hidden/memory/h.md", b"gizli", t0);
    put(home, ".claude/history.jsonl", b"{\"h\":1}\n", t0 + 1);
    put(home, ".codex/sessions/2026/12/r.jsonl", b"{}\n", t0);
    put(
        home,
        ".codex/sessions/2026/12/r2.jsonl.zst",
        b"\x28\xb5\x2f\xfd zstd",
        t0,
    );
    put(home, ".codex/memories/m.md", b"codex hafiza", t0);
    put(
        home,
        ".codex/memories_1.sqlite",
        b"SQLite format 3\0xxxx",
        t0,
    );
    put(home, ".gemini/GEMINI.md", b"# gemini", t0);
    put(home, ".gemini/antigravity/knowledge/k.md", b"bilgi", t0);
    put(
        home,
        ".gemini/antigravity/brain/conv/.git/config",
        b"[core]",
        t0,
    );
    put(
        home,
        ".gemini/antigravity/brain/conv/.gitmodules/a.txt",
        b"a",
        t0,
    );
    put(
        home,
        ".gemini/antigravity/brain/conv/plan.md",
        b"plan password=abcdefgh",
        t0,
    );
    put(
        home,
        ".gemini/antigravity/brain/conv/Tmp.DB",
        b"SQLite format 3\0",
        t0,
    );
    std::os::unix::fs::symlink(
        home.join(".gemini/antigravity/brain/conv/plan.md"),
        home.join(".gemini/antigravity/brain/conv/link.md"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        home.join(".codex"),
        home.join(".gemini/antigravity/brain/dirlink"),
    )
    .unwrap();
    put(home, ".copilot/data.db", b"SQLite format 3\0cop", t0);
    // B6: canlı veritabanı; yeni yazım yalnız -wal'de (imza ve mtime -wal'i içerir, -wal ayrı yedeklenmez)
    put(home, ".copilot/data.db-wal", b"wal", t0 + 50);
    put(
        home,
        ".gemini/antigravity/brain/conv/Tmp.DB-wal",
        b"wal",
        t0 + 60,
    );
    put(
        home,
        ".gemini/antigravity/brain/conv/bos.sqlite3",
        b"SQLite format 3\0",
        t0,
    );
    put(
        home,
        ".gemini/antigravity/brain/conv/bos.sqlite3-WAL",
        b"",
        t0 + 70,
    );
    put(
        home,
        ".gemini/antigravity/brain/conv/tek.sqlite-wal",
        b"\0w",
        t0,
    );
    put(home, ".copilot/command-history-state.json", b"{}", t0);
    put(home, ".copilot/session-state/s/events.jsonl", b"{}\n", t0);
    // ucli sohbetleri: derinlik sınırı (work/a/b/c/.ucli/chat 4 bileşen: tamam; 5 bileşen altı: budanır)
    put(home, "work/a/b/.ucli/chat/c1.jsonl", b"{}\n", t0);
    put(home, "work/a/b/c/d/.ucli/chat/c2.jsonl", b"{}\n", t0);
    put(home, "work/a/b/c/d/e/.ucli/chat/c3.jsonl", b"{}\n", t0);
    put(home, "work/x/.ucli/chat/c4.jsonl", b"{}\n", t0);
    put(cdir, "ucli_usage/u.jsonl", b"{}\n", t0);
    put(cdir, "ucli-state/sess1/chat/a.jsonl", b"{}\n", t0);
    put(cdir, "ucli-state/.gizli/a.jsonl", b"{}\n", t0);
    put(home, ".claude/claudeops/ucli_usage/u1.jsonl", b"{}\n", t0);
    put(
        home,
        ".claude/claudeops/ucli-state/shared1/a.jsonl",
        b"{}\n",
        t0,
    );
    put(cdir, "backups/chat-dump/codex/d.jsonl", b"{}\n", t0);
    put(cdir, "backups/chat-dump/gemini/g.jsonl", b"{}\n", t0);
    // ayna: aynı hedefte daha eski dosya (canlı kazanır), farklı hedefte yalnız aynada
    put(&mir, "claude-projects/-p1/s1.jsonl", b"eski ayna", t0 - 100);
    put(&mir, "claude-projects/-p1/silinmis.jsonl", b"{}\n", t0);
    put(
        &mir,
        "claude-projects/-p1/s2.jsonl",
        b"daha yeni ayna",
        t0 + 500,
    );
    put(
        &mir,
        "claude-projects/-p1/memory/MEMORY.md",
        b"ayna hafiza",
        t0 + 7,
    );
    put(&mir, "ucli/u.jsonl", b"{}\n", t0);
    put(&mir, "reviewer/reviews/r.io.jsonl", b"{}\n", t0);
    put(&mir, "reviewer/claude_cfg-projects/c/s.jsonl", b"{}\n", t0);
    put(&mir, "codex/sessions/s.jsonl", b"{}\n", t0);
    put(&mir, "codex/memories/m2.md", b"x", t0);
    put(&mir, "gemini/GEMINI.md", b"x", t0);
    put(&mir, "gemini/antigravity/brain/b.txt", b"x", t0);
    put(&mir, "copilot/data.db", b"x", t0);
    put(&mir, ".nokta/extract/x.jsonl", b"x", t0);
    // uzak host arşivleri
    put(
        &mir,
        "ulak 31!/extract/.claude/projects/-r/s.jsonl",
        b"{}\n",
        t0,
    );
    put(
        &mir,
        "ulak 31!/extract/.claude/projects/-r/memory/m.md",
        b"x",
        t0,
    );
    put(&mir, "ulak 31!/extract/.claude/history.jsonl", b"{}\n", t0);
    put(
        &mir,
        "ulak 31!/extract/.codex/sessions/c.jsonl",
        b"{}\n",
        t0,
    );
    put(&mir, "ulak 31!/extract/.codex/memories/m.md", b"x", t0);
    put(&mir, "ulak 31!/extract/.gemini/GEMINI.md", b"x", t0);
    put(
        &mir,
        "ulak 31!/extract/.gemini/antigravity-ide/knowledge/k.md",
        b"x",
        t0,
    );
    put(
        &mir,
        "ulak 31!/extract/.gemini/antigravity-ide/brain/a/.git/HEAD",
        b"x",
        t0,
    );
    put(&mir, "yuhem/extract/projects/-q/s.jsonl", b"{}\n", t0);
    put(&mir, "yuhem/extract/projects/-q/memory/m.md", b"x", t0);
    // reviews kökleri
    put(
        &home.join("repo"),
        "reviews/pr/mode/model/r.io.jsonl",
        b"{}\n",
        t0,
    );
    put(&home.join("stw"), "reviewer/rev.io.jsonl", b"{}\n", t0);
    put(&home.join("stw"), "default/rev.io.jsonl", b"{}\n", t0 + 3);
    // 46 MB ikili hafıza dosyası: iki parça
    let big = vec![0u8; 46 * 1024 * 1024];
    put(home, ".claude/projects/-p1/memory/big.bin", &big, t0);
}

const PY_PLAN: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops import periodic
inp = json.load(sys.stdin)
periodic.REPO_DIR = inp["repo_dir"]
import socket
socket.gethostname = lambda: inp["host"]
periodic._steward_review_sources = lambda: [(p, os.path.join("local", "claude-reviews"), "text") for p in inp["reviews"]]
cfg = inp["cfg"]
src = [list(x) for x in periodic._local_sources()]
plan = periodic.plan_chat_backup(cfg, inp["manifest"])
out = {"sources": src, "repo": plan["repo"], "seen": plan["seen"], "marks": plan["marks"],
       "changed": [{k: e[k] for k in ("src","sig","dest","mt","size","kind","group","day")} for e in plan["changed"]]}
# _write_changed parite: her grup için ayrı repo, geçici dizine yaz
written, sigs, stats = periodic._write_changed(plan, cfg)
import hashlib
files = {}
for g, d in inp["repos"].items():
    for root, _ds, fs in os.walk(d):
        if ".git" in root.split(os.sep):
            continue
        for f in fs:
            p = os.path.join(root, f)
            files[g + ":" + os.path.relpath(p, d)] = hashlib.sha256(open(p, "rb").read()).hexdigest()
out["files"] = files
out["written"] = sorted(written)
out["sigs"] = sigs
out["redacted"] = stats["redacted"]
out["db"] = sorted(e["src"] for e in stats["db"])
out["skipped_group"] = stats["skipped_group"]
json.dump(out, sys.stdout)
"#;

fn sha256_hex(data: &[u8]) -> String {
    // sha256 için ek bağımlılık yok: python alt süreci
    let mut ch = Command::new("python3")
        .args([
            "-I",
            "-c",
            "import sys,hashlib;print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin.take().unwrap().write_all(data).unwrap();
    String::from_utf8(ch.wait_with_output().unwrap().stdout)
        .unwrap()
        .trim()
        .to_string()
}

struct Run {
    env: Env,
    cfg: Cfg,
    cfg_json: serde_json::Value,
    repos: Vec<(String, PathBuf)>,
}

fn make_repos(base: &Path) -> (serde_json::Value, Vec<(String, PathBuf)>) {
    let mut repos = Vec::new();
    let mut m = serde_json::Map::new();
    for g in ["claude", "codex", "gemini"] {
        let d = base.join(format!("repo-{g}"));
        std::fs::create_dir_all(d.join(".git")).unwrap();
        repos.push((g.to_string(), d.clone()));
        m.insert(g.into(), serde_json::json!(d.to_str().unwrap()));
    }
    // "claude" depo yoksa repo_dir'e düşer: ayrıca repo_dir ver, repos'tan claude'u çıkar
    m.remove("claude");
    (
        serde_json::json!({"repo_dir": repos[0].1.to_str().unwrap(), "repos": m, "max_file_mb": 0.0005}),
        repos,
    )
}

fn run_case(name: &str, other_cdir: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let cdir = if other_cdir {
        tmp.path().join("baska-cdir")
    } else {
        home.join(".claude/claudeops")
    };
    fixture(&home, &cdir);
    let (cfg_json, repos) = make_repos(tmp.path());
    let run = Run {
        env: Env {
            home: home.to_str().unwrap().into(),
            claudeops_dir: cdir.to_str().unwrap().into(),
            repo_dir: home.join("repo").to_str().unwrap().into(),
            hostname: "Maki ne.local".into(),
            steward_reviews: vec![
                home.join("stw/reviewer").to_str().unwrap().into(),
                home.join("stw/default").to_str().unwrap().into(),
            ],
        },
        cfg: Cfg::from_json(&Json::parse(&cfg_json.to_string()).unwrap()),
        cfg_json,
        repos,
    };
    // Rust planı (manifestsiz), sonra elle manifest: biri imzalı (değişmedi), biri geriye gitmiş, biri bozuk işaret
    let plan0 = plan_chat_backup(&run.cfg, &HashMap::new(), &run.env).unwrap();
    assert!(
        plan0.changed.len() > 30,
        "{name}: fixture az: {}",
        plan0.changed.len()
    );
    let n = plan0.changed.len();
    let mut manifest: HashMap<String, String> = HashMap::new();
    manifest.insert(
        plan0.changed[n - 1].src.clone(),
        plan0.changed[n - 1].sig.clone(),
    );
    manifest.insert(plan0.changed[n - 3].src.clone(), "yanlis:imza".into());
    manifest.insert(
        format!("{DEST_PFX}{}", plan0.changed[n - 2].dest),
        (plan0.changed[n - 2].mt as i64 + 1000).to_string(),
    );
    manifest.insert(
        format!("{DEST_PFX}{}", plan0.changed[n - 4].dest),
        "bozuk".into(),
    );
    manifest.insert(
        format!("{DEST_PFX}{}", plan0.changed[n - 5].dest),
        " +1_0 ".into(),
    );
    let plan = plan_chat_backup(&run.cfg, &manifest, &run.env).unwrap();
    assert!(
        plan.changed.len() + 2 == plan0.changed.len(),
        "{name}: manifest etkisiz"
    );
    assert!(!plan.marks.is_empty());

    let repos_json: serde_json::Map<String, serde_json::Value> = run
        .repos
        .iter()
        .map(|(g, d)| (g.clone(), serde_json::json!(d.to_str().unwrap())))
        .collect();
    let input = serde_json::json!({
        "repo_dir": run.env.repo_dir, "host": run.env.hostname, "reviews": run.env.steward_reviews,
        "cfg": run.cfg_json, "manifest": manifest, "repos": repos_json,
    });
    let py = python(PY_PLAN, &input, &home, &cdir);

    // kaynak listesi (sıra dahil)
    let rs_src: Vec<Vec<String>> = local_sources(&run.env)
        .into_iter()
        .map(|s| vec![s.src, s.prefix, s.kind])
        .collect();
    let py_src: Vec<Vec<String>> = py["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            r.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect()
        })
        .collect();
    assert_eq!(rs_src, py_src, "{name}: kaynaklar");
    // plan
    assert_eq!(plan.repo, py["repo"].as_str().unwrap());
    assert_eq!(
        plan.seen as u64,
        py["seen"].as_u64().unwrap(),
        "{name}: seen"
    );
    let py_marks: std::collections::BTreeMap<String, String> = py["marks"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect();
    assert_eq!(plan.marks, py_marks, "{name}: marks");
    let pc = py["changed"].as_array().unwrap();
    assert_eq!(plan.changed.len(), pc.len(), "{name}: changed sayisi");
    for (r, p) in plan.changed.iter().zip(pc) {
        assert_eq!(r.src, p["src"].as_str().unwrap());
        assert_eq!(r.sig, p["sig"].as_str().unwrap(), "{}", r.src);
        assert_eq!(r.dest, p["dest"].as_str().unwrap());
        assert_eq!(r.mt, p["mt"].as_f64().unwrap(), "{}", r.src);
        assert_eq!(r.size, p["size"].as_u64().unwrap());
        assert_eq!(r.kind, p["kind"].as_str().unwrap());
        assert_eq!(r.group, p["group"].as_str().unwrap());
        assert_eq!(r.day, p["day"].as_str().unwrap(), "{}", r.src);
    }
    // bayt hazırlığı ↔ `_write_changed`
    let mut files: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut redacted = 0usize;
    let mut db: Vec<String> = Vec::new();
    for e in &plan.changed {
        let raw = std::fs::read(&e.src).unwrap();
        match prepare(e, &raw, &run.cfg).unwrap() {
            Prepared::Db => db.push(e.src.clone()),
            Prepared::Blobs { blobs, redacted: n } => {
                redacted += n;
                for (rel, data) in blobs {
                    files.insert(format!("{}:{}", e.group, rel), sha256_hex(&data));
                }
            }
        }
    }
    db.sort();
    let py_files: std::collections::BTreeMap<String, String> = py["files"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect();
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        py_files.keys().collect::<Vec<_>>(),
        "{name}: dosya kumesi"
    );
    assert_eq!(files, py_files, "{name}: dosya icerigi");
    assert_eq!(
        redacted as u64,
        py["redacted"].as_u64().unwrap(),
        "{name}: maskelenen"
    );
    let py_db: Vec<String> = py["db"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    assert_eq!(db, py_db, "{name}: db");
    assert!(
        files.keys().any(|k| k.contains(".part000"))
            && files.keys().any(|k| k.contains(".part001")),
        "{name}: parcalama denenmedi"
    );
    assert!(redacted >= 1);
    assert!(!db.is_empty());
}

#[test]
fn plan_and_prepare_match_python_shared_dir() {
    run_case("ortak", false);
}

#[test]
fn plan_and_prepare_match_python_second_instance() {
    run_case("ikinci-ornek", true);
}

#[test]
fn day_of_matches_python() {
    let cases = [
        0.0,
        1.5,
        1_700_000_000.0,
        1_700_000_000.9999996,
        1_700_000_000.0000004,
        86399.9999995,
        -5.5,
        253402300799.0,
        1e18,
        -1e18,
        f64::INFINITY,
        f64::NAN,
    ];
    let tmp = tempfile::tempdir().unwrap();
    let script = r#"
import sys, json, datetime
sys.path.insert(0, sys.argv[1])
from claudeops import periodic
cs = [None if c is None else c for c in json.load(sys.stdin)]
out = []
for c in cs:
    out.append(periodic._day_of(c if c != "nan" else float("nan")) if c not in ("inf",) else periodic._day_of(float("inf")))
json.dump(out, sys.stdout)
"#;
    let input: Vec<serde_json::Value> = cases
        .iter()
        .map(|c| {
            if c.is_nan() {
                "nan".into()
            } else if c.is_infinite() {
                "inf".into()
            } else {
                serde_json::json!(c)
            }
        })
        .collect();
    let py = python(
        script,
        &serde_json::Value::Array(input),
        tmp.path(),
        tmp.path(),
    );
    let today = day_of(f64::NAN);
    for (c, p) in cases.iter().zip(py.as_array().unwrap()) {
        let r = day_of(*c);
        assert_eq!(r, p.as_str().unwrap(), "mt={c}");
    }
    assert_eq!(today.len(), 10);
}

#[test]
fn cfg_group_repo_rules() {
    let home = "/h";
    let c = |s: &str| Cfg::from_json(&Json::parse(s).unwrap());
    assert_eq!(
        c(r#"{"repo_dir":"~/r"}"#)
            .group_repo("claude", home)
            .unwrap(),
        "/h/r"
    );
    assert_eq!(
        c(r#"{"repo_dir":"~/r"}"#)
            .group_repo("codex", home)
            .unwrap(),
        ""
    );
    assert_eq!(
        c(r#"{"repo_dir":"/a","repos":{"claude":"/b","codex":""}}"#)
            .group_repo("claude", home)
            .unwrap(),
        "/b"
    );
    assert_eq!(
        c(r#"{"repo_dir":"/a","repos":{"claude":""}}"#)
            .group_repo("claude", home)
            .unwrap(),
        "/a"
    );
    assert_eq!(
        c(r#"{"repos":[1]}"#).group_repo("claude", home).unwrap(),
        ""
    );
    assert!(c(r#"{"repo_dir":"~kim/x"}"#)
        .group_repo("claude", home)
        .is_err());
    assert!(c(r#"{"repo_dir":5}"#).group_repo("claude", home).is_err());
    assert_eq!(
        c(r#"{"max_file_mb":0}"#).limit_bytes().unwrap(),
        50 * 1024 * 1024
    );
    assert_eq!(
        c(r#"{"max_file_mb":500}"#).limit_bytes().unwrap(),
        95 * 1024 * 1024
    );
}

#[test]
fn manifest_from_json_rules() {
    let m = manifest_from_json(&Json::parse(r#"{"a":"1:2","b":5}"#).unwrap()).unwrap();
    assert_eq!(m["b"], "5");
    assert!(manifest_from_json(&Json::parse(r#"{"a":[1]}"#).unwrap()).is_err());
    assert!(manifest_from_json(&Json::Null).unwrap().is_empty());
}

#[test]
fn missing_sources_yield_empty_plan_and_no_secret_in_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let env = Env {
        home: tmp.path().join("yok").to_str().unwrap().into(),
        claudeops_dir: tmp
            .path()
            .join("yok/.claude/claudeops")
            .to_str()
            .unwrap()
            .into(),
        repo_dir: tmp.path().join("yok/repo").to_str().unwrap().into(),
        hostname: String::new(),
        steward_reviews: vec![],
    };
    let p = plan_chat_backup(&Cfg::default(), &HashMap::new(), &env).unwrap();
    assert_eq!((p.seen, p.changed.len(), p.repo.as_str()), (0, 0, ""));
}

#[test]
fn non_utf8_name_is_left_to_python() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().join("kaynak");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(std::ffi::OsStr::from_bytes(b"b\xff.jsonl")), b"{}").unwrap();
    assert!(walk_files(d.to_str().unwrap(), "text").is_err());
}
