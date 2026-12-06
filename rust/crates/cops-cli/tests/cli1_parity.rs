//! CLI-1 (docs/rust-cli-inventory.md): salt okur komutlar Python ile PARİTE (stdout, stderr, çıkış kodu). Yalıtık HOME/CLAUDEOPS_DIR.
mod common;
use common::*;

fn both(sb: &Sandbox, args: &[&str]) -> (std::process::Output, std::process::Output) {
    (sb.run(&py_cops(), args), sb.run(&bin(), args))
}

#[test]
fn parity_config() {
    let sb = Sandbox::new();
    let (p, r) = both(&sb, &["config"]);
    same(&p, &r, "dosya yok");
    assert_eq!(r.status.code(), Some(1));
    let f = sb.home().join(".claude.json");
    std::fs::write(&f, "{\"a\": 1}").unwrap();
    let (p, r) = both(&sb, &["config"]);
    same(&p, &r, "geçerli");
    assert_eq!(r.status.code(), Some(0));
    for bad in [&b"{"[..], b"", b"NaN", b"\xef\xbb\xbf{}", b"[1,]"] {
        std::fs::write(&f, bad).unwrap();
        let (p, r) = both(&sb, &["config"]);
        same(&p, &r, &format!("bozuk {bad:?}"));
    }
    let (p, r) = both(&sb, &["config", "-h"]);
    same(&p, &r, "yardım");
}

fn arow(ts: &str, model: &str, rid: &str, w: u64, r: u64, extra: &str) -> String {
    format!(
        "{{\"type\":\"assistant\",{extra}\"requestId\":\"{rid}\",\"timestamp\":\"{ts}\",\"message\":{{\"model\":\"{model}\",\"usage\":{{\"input_tokens\":3,\"cache_creation_input_tokens\":{w},\"cache_read_input_tokens\":{r}}}}}}}\n"
    )
}

#[test]
fn parity_cache() {
    let sb = Sandbox::new();
    let proj = sb.home().join(".claude/projects");
    let d1 = proj.join("-home-u-alpha");
    let d2 = proj.join("-home-u-remote-beta");
    std::fs::create_dir_all(&d1).unwrap();
    std::fs::create_dir_all(&d2).unwrap();
    let t = |s: &str| format!("2026-12-06T{s}Z");
    let mut a = String::new();
    a += &arow(&t("08:00:00.100"), "opus", "r1", 1000, 0, "");
    a += &arow(&t("08:00:00.100"), "opus", "r1", 1000, 0, ""); // aynı yanıt: tek istek
    a += &arow(&t("08:02:00.000"), "opus", "r2", 50, 9000, "");
    a += &arow(&t("08:03:00.000"), "sonnet", "r3", 700, 100, ""); // geçiş
    a += &arow(&t("09:30:00.000"), "sonnet", "r4", 250000, 0, ""); // soğuk
    a += &arow(
        &t("09:31:00.000"),
        "sonnet",
        "r5",
        10,
        1,
        "\"isSidechain\":true,",
    ); // alt ajan
    a += &arow(&t("09:31:30.000"), "<synthetic>", "r6", 5, 5, "");
    a += "{\"type\":\"custom-title\",\"customTitle\":\"Benim oturum\"}\n";
    a += "bozuk {\"type\":\"assistant\"\n";
    a += &arow(&t("23:59:00.000"), "opus", "r7", 120000, 5, ""); // soğuk
    std::fs::write(d1.join("11111111-aaaa.jsonl"), a).unwrap();
    let mut b = String::new();
    b += &arow(&t("10:00:00.000"), "haiku", "x1", 10, 0, "");
    b += &arow(&t("10:00:20.000"), "haiku", "x2", 20, 500, "");
    std::fs::write(d2.join("22222222-bbbb.jsonl"), b).unwrap();
    std::fs::write(
        d2.join("tek.jsonl"),
        arow(&t("10:00:00.000"), "haiku", "y", 1, 1, ""),
    )
    .unwrap();
    for args in [
        &["cache"][..],
        &["cache", "--days", "30", "--top", "1"],
        &["cache", "--top", "0"],
        &["cache", "--top", "-1"],
        &["cache", "--ttl", "60"],
        &["cache", "--project", "alpha"],
        &["cache", "--exclude-remote"],
        &["cache", "--project", "yok"],
        &["cache", "--days", "0.5"],
        &["cache", "--days", "1.25", "--ttl", "100000"],
    ] {
        let (p, r) = both(&sb, args);
        same(&p, &r, &format!("{args:?}"));
        assert_eq!(r.status.code(), Some(0), "{args:?}");
    }
    let r = sb.run(&bin(), ["cache"]);
    let o = String::from_utf8_lossy(&r.stdout);
    assert!(o.contains("SOĞUK") && o.contains("Benim oturum"), "{o}");
    // Rust'ın taklit edemediği içerik: Python'a gider, çıktı yine aynı
    std::fs::write(
        d1.join("33333333-c.jsonl"),
        "{\"type\":\"assistant\",\"x\":NaN}\n",
    )
    .unwrap();
    let (p, r) = both(&sb, &["cache"]);
    same(&p, &r, "NaN satırı (devir)");
    let (p, r) = both(&sb, &["cache", "--days", "1e1"]);
    same(&p, &r, "tanınmayan argüman (devir)");
    // boş dizin
    let sb2 = Sandbox::new();
    let (p, r) = both(&sb2, &["cache"]);
    same(&p, &r, "projects yok");
}

fn urow(t_ms: u64, model_ev: &str, usage: &str) -> String {
    format!("{{\"t\":{t_ms}{model_ev},\"usage\":{{{usage}}}}}\n")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn parity_ucli_cost() {
    let sb = Sandbox::new();
    let shared = sb.home().join(".claude/claudeops/ucli_usage");
    let own = sb.state().join("ucli_usage");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::create_dir_all(&own).unwrap();
    let n = now_ms();
    let m = |min: u64| n - min * 60_000;
    let task = |model: &str| {
        format!(
            "{{\"t\":{},\"event\":\"task_start\",\"model\":\"{model}\"}}\n",
            m(30)
        )
    };
    let mut a = task("claude-sonnet-5-5");
    a += &urow(m(5), "", "\"input_tokens\":1000,\"output_tokens\":500,\"cache_read_input_tokens\":20000,\"cache_creation_input_tokens\":3000");
    a += &urow(
        m(20),
        "",
        "\"prompt_tokens\":9000,\"completion_tokens\":700,\"cached_tokens\":4000",
    );
    a += &urow(1, "", "\"input_tokens\":999999"); // eski: pencereye girmez
    a += "\n";
    a += &urow(m(2), ",\"event\":\"task_end\"", "\"input_tokens\":5"); // task_end sayılmaz
    std::fs::write(shared.join("kodcu-a.jsonl"), a).unwrap();
    let mut b = task("claude-haiku-5-5");
    b += &urow(m(3), "", "\"input_tokens\":150000,\"output_tokens\":10");
    b += &urow(m(1), "", "\"input_tokens\":7,\"output_tokens\":3");
    std::fs::write(own.join("kodcu-b.jsonl"), b).unwrap();
    // aynı ad iki dizinde: toplanır
    std::fs::write(
        own.join("kodcu-a.jsonl"),
        urow(m(4), "", "\"input_tokens\":2000,\"output_tokens\":100"),
    )
    .unwrap();
    std::fs::write(
        shared.join("ünlü-ad.jsonl"),
        urow(m(6), "", "\"output_tokens\":1234"),
    )
    .unwrap();
    std::fs::write(shared.join("sifir.jsonl"), "").unwrap();
    std::fs::write(shared.join("notjsonl.txt"), "x").unwrap();
    // eski dosya: mtime eşiği altında
    let old = std::fs::File::options()
        .write(true)
        .open({
            let p = shared.join("eski.jsonl");
            std::fs::write(&p, urow(m(1), "", "\"input_tokens\":5")).unwrap();
            p
        })
        .unwrap();
    old.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86400))
        .unwrap();
    for args in [
        &["ucli-cost"][..],
        &["ucli-cost", "--json"],
        &["ucli-cost", "--by-session"],
        &["ucli-cost", "--window", "10"],
        &["ucli-cost", "--window", "10", "--json", "--by-session"],
        &["ucli-cost", "--window", "0"],
        &["ucli-cost", "--window", "0", "--json"],
        &["ucli-cost", "--window", "1.5", "--by-session"],
        &["ucli-cost", "--window", "-5"],
        &["ucli-cost", "--window=10"],
        &["ucli-cost", "--wind", "10"],
        &["ucli-cost", "-h"],
    ] {
        let (p, r) = both(&sb, args);
        same(&p, &r, &format!("{args:?}"));
    }
    let r = sb.run(&bin(), ["ucli-cost", "--by-session"]);
    let o = String::from_utf8_lossy(&r.stdout);
    assert!(o.contains("kodcu-a") && o.contains("ünlü-ad"), "{o}");
    // bozuk kayıt / NaN: Rust devreder, çıktı aynı
    std::fs::write(
        shared.join("bozuk.jsonl"),
        "{\"t\":NaN,\"usage\":{}}\nbozuk\n",
    )
    .unwrap();
    let (p, r) = both(&sb, &["ucli-cost", "--json"]);
    same(&p, &r, "bozuk satır");
    // durum dizini = ortak dizin
    let sb2 = Sandbox::new();
    let shared2 = sb2.home().join(".claude/claudeops/ucli_usage");
    std::fs::create_dir_all(&shared2).unwrap();
    std::fs::write(
        shared2.join("x.jsonl"),
        urow(m(1), "", "\"output_tokens\":4000"),
    )
    .unwrap();
    let c = |args: &[&str]| {
        let run = |prog: &std::path::Path| {
            let mut cmd = sb2.cmd(prog);
            cmd.env("CLAUDEOPS_DIR", sb2.home().join(".claude/claudeops"))
                .args(args);
            cmd.output().unwrap()
        };
        same(&run(&py_cops()), &run(&bin()), &format!("{args:?}"));
    };
    c(&["ucli-cost", "--json"]);
    c(&["ucli-cost", "--by-session"]);
    // dizin yok
    let sb3 = Sandbox::new();
    let (p, r) = both(&sb3, &["ucli-cost", "--json"]);
    same(&p, &r, "dizin yok");
}

#[test]
fn parity_routing_show() {
    let sb = Sandbox::new();
    let (p, r) = both(&sb, &["routing", "show"]);
    same(&p, &r, "ayar dosyası yok");
    assert_eq!(r.status.code(), Some(0));
    let o = String::from_utf8_lossy(&r.stdout);
    assert!(o.starts_with("yönerge: AÇIK  kaynak: /"), "{o}");
    let f = sb.state().join("settings.json");
    let bytes: &[&[u8]] = &[
        b"{}",
        b"{\"routing_guidance\": \"off\"}",
        b"{\"routing_guidance\": \" KAPALI \"}",
        b"{\"routing_guidance\": \"Hay\xc4\xb1r\"}",
        b"{\"routing_guidance\": \"on\", \"routing_guidance_text\": \"  \\u00a0 \"}",
        b"{\"routing_guidance_text\": \"\\u001c  Kendi metnim\\r\\nikinci satir\\u2003 \\n\"}",
        b"{\"routing_guidance_text\": \"T\xc3\xbcrk\xc3\xa7e \\u00e7\\u015f\"}",
        b"{\"routing_guidance_text\": null, \"routing_guidance\": null}",
        b"{\"routing_guidance_text\": 0, \"routing_guidance\": \"yes\"}",
        b"{\"routing_guidance_text\": [], \"x\": 1}",
        b"{\"routing_guidance\": true}",
        b"{\"routing_guidance_text\": 5}",
        b"{\"routing_guidance\": 0}",
        b"{\"routing_guidance_text\": \"a\", \"routing_guidance_text\": \"b\"}",
        b"[1]",
        b"",
        b"{",
        b"{\"a\": NaN}",
        b"\xef\xbb\xbf{}",
        b"\xff",
        b"{\"routing_guidance_text\": \"\\ud800\"}",
    ];
    for b in bytes {
        std::fs::write(&f, b).unwrap();
        let (p, r) = both(&sb, &["routing", "show"]);
        same(&p, &r, &format!("{:?}", String::from_utf8_lossy(b)));
    }
    std::fs::remove_file(&f).unwrap();
    // settings dizin: okunamaz
    std::fs::create_dir(&f).unwrap();
    let (p, r) = both(&sb, &["routing", "show"]);
    same(&p, &r, "settings.json dizin");
    for args in [
        &["routing"][..],
        &["routing", "show", "x"],
        &["routing", "sh"],
        &["routing", "-h"],
    ] {
        let (p, r) = both(&sb, args);
        same(&p, &r, &format!("{args:?}"));
    }
}

fn seed_db(sb: &Sandbox) {
    let py = repo().join("py");
    let code = r##"
import sys
sys.path.insert(0, sys.argv[1])
from claudeops import store
s = store.Store(sys.argv[2] + "/claudeops.db")
s.set_doc("hosts", {"a": 1, "b": [1.5, None, True], "ü": "türkçe   \"q\""})
s.set_doc("steward/cfg", {"mode": "act", "n": 3, "x": 1e-7, "big": 12345678901234567890})
s.set_doc("zz", [])
s.append_log("diag", {"k": "v", "t": 0.1})
s.append_log("diag", {"k": "w", "t": 1e22})
s.append_log("steward/log", {"é": 1})
s.replace_tsv("roster.tsv", "# c\nname\tcli\nx\ty\n")
s.replace_tsv("models.tsv", "a\tb\n")
"##;
    let o = std::process::Command::new("python3")
        .args(["-c", code])
        .arg(&py)
        .arg(sb.state())
        .env("CLAUDEOPS_DIR", sb.state())
        .env("HOME", sb.home())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn parity_db_status_export() {
    let sb = Sandbox::new();
    // DB yok: Python oluşturur, Rust devreder (çıktı aynı)
    let (p, r) = both(&sb, &["db", "status"]);
    same(&p, &r, "db yok");
    seed_db(&sb);
    for args in [
        &["db"][..],
        &["db", "status"],
        &["db", "status", "--drift"],
        &["db", "-h"],
        &["db", "status", "x"],
    ] {
        let (p, r) = both(&sb, args);
        same(&p, &r, &format!("{args:?}"));
    }
    let r = sb.run(&bin(), ["db", "status"]);
    let o = String::from_utf8_lossy(&r.stdout);
    assert!(
        o.contains("belge: 3  tsv dosyası: ['models.tsv', 'roster.tsv']  günlük akışı: 2"),
        "{o}"
    );
    // dışa aktarım: aynı veri, `exported` dışında bayt eşit
    let (pf, rf) = (sb.t.path().join("p.json"), sb.t.path().join("r.json"));
    let p = sb.run(&py_cops(), ["db", "export", "--out", pf.to_str().unwrap()]);
    let r = sb.run(&bin(), ["db", "export", "--out", rf.to_str().unwrap()]);
    assert_eq!(p.status.code(), Some(0));
    assert_eq!(r.status.code(), Some(0));
    let norm = |o: &std::process::Output, f: &std::path::Path| {
        String::from_utf8_lossy(&o.stdout).replace(f.to_str().unwrap(), "<F>")
    };
    assert_eq!(norm(&p, &pf), norm(&r, &rf));
    let strip = |f: &std::path::Path| {
        std::fs::read_to_string(f)
            .unwrap()
            .lines()
            .filter(|l| !l.trim_start().starts_with("\"exported\""))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(strip(&pf), strip(&rf));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&rf).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // varsayılan yol: backups/db-export-<tarih>.json
    let r = sb.run(&bin(), ["db", "export"]);
    let o = String::from_utf8_lossy(&r.stdout);
    assert!(
        o.starts_with(&format!(
            "yazıldı: {}/backups/db-export-",
            sb.state().display()
        )),
        "{o}"
    );
    assert!(o.contains("belge=3 tsv=2 akış=2"), "{o}");
    // göreli --out Python'a gider (py/ dizinine göre)
    let rel = format!("zz-rel-{}.json", std::process::id());
    let (p, r) = both(&sb, &["db", "export", "--out", &rel]);
    same(&p, &r, "göreli out");
    let _ = std::fs::remove_file(repo().join("py").join(&rel));
    // DB URL dolu: devir
    let o = sb
        .cmd(&bin())
        .env("CLAUDEOPS_DB_URL", "sqlite:///x")
        .args(["db", "status"])
        .output()
        .unwrap();
    let q = sb
        .cmd(&py_cops())
        .env("CLAUDEOPS_DB_URL", "sqlite:///x")
        .args(["db", "status"])
        .output()
        .unwrap();
    same(&q, &o, "db url");
}
