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
