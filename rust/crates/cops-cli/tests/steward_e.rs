//! CLI-2 dilim E1 `steward brain [status]` ve `steward summary [--date D] [--lang L]`: Rust <-> Python PARİTE (stdout,
//! stderr, çıkış kodu). Sahte belgeler geçici CLAUDEOPS_DIR altında (dosya ve db kipi); gerçek `~/.claude`, panel, ağ yok.
//! `brain` süreç taraması iki biçimde sınanır: (1) SAHTE `/proc` ağacı (Python `psutil.PROCFS_PATH` ile) üzerinde kütüphane
//! çağrısı, (2) ikili, gerçek `/proc` üzerinde ama yalnız gerçekte olmayan bir beyin adıyla ("çalışmıyor"). Rust hiçbir şey
//! yazmaz (durum dizini önce/sonra eşit).
mod common;
use common::{bin, py_cops, repo, same, Sandbox};
use cops_cli::steward_cmd::{self, StewardArgs};
use cops_cli::steward_cmd_e::running_in;
use cops_procscan::Config;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------- ortak yardımcılar

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn sdir(sb: &Sandbox) -> PathBuf {
    let d = sb.state().join("steward");
    fs::create_dir_all(&d).unwrap();
    d
}

fn put(sb: &Sandbox, name: &str, body: &[u8]) {
    fs::write(sdir(sb).join(name), body).unwrap();
}

fn settings(sb: &Sandbox, body: &str) {
    fs::write(sb.state().join("settings.json"), body).unwrap();
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(b) = fs::read(&p) {
                out.push((p.strip_prefix(root).unwrap().display().to_string(), b));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn check(sb: &Sandbox, args: &[&str], expect_rust: bool, what: &str) {
    let py = sb.run(&py_cops(), args);
    let after_py = snapshot(&sb.state());
    let rs = sb.run(&bin(), args);
    same(&py, &rs, &format!("{what}: {args:?}"));
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(args);
    let alone = c.output().unwrap();
    if expect_rust {
        same(&py, &alone, &format!("{what}: Python'suz {args:?}"));
    } else {
        assert_eq!(
            alone.status.code(),
            Some(125),
            "{what}: {args:?} devredilmeliydi: {}",
            String::from_utf8_lossy(&alone.stderr)
        );
    }
    assert_eq!(
        after_py,
        snapshot(&sb.state()),
        "{what}: Rust durum dizinini değiştirdi {args:?}"
    );
}

const D: &str = "2026-12-10";

fn sum(sb: &Sandbox, extra: &[&str], expect_rust: bool, what: &str) {
    let mut a = vec!["steward", "summary"];
    a.extend_from_slice(extra);
    check(sb, &a, expect_rust, what);
}

/// Her iki dilde sabit tarihle.
fn sum_both(sb: &Sandbox, expect_rust: bool, what: &str) {
    sum(sb, &["--date", D], expect_rust, what);
    sum(sb, &["--date", D, "--lang", "en"], expect_rust, what);
    sum(sb, &["--lang", "tr", "--date", D], expect_rust, what);
}

fn line(ts: &str, rest: &str) -> String {
    let tail = if rest.is_empty() {
        String::new()
    } else {
        format!(", {rest}")
    };
    format!("{{\"ts\": \"{ts}\"{tail}}}\n")
}

fn rich_log() -> String {
    let t = |h: &str| format!("{D}T{h}");
    let mut s = String::new();
    // başka günler (sayılmaz)
    s += &line(
        "2026-12-09T23:59:59",
        "\"event\": \"tick\", \"mode\": \"act\", \"trigger\": \"timer\"",
    );
    s += &line(
        "2026-12-11T00:00:01",
        "\"event\": \"tick\", \"mode\": \"act\"",
    );
    for i in 0..4 {
        s += &line(
            &t(&format!("0{i}:00:00")),
            "\"event\": \"tick\", \"mode\": \"observe\", \"trigger\": \"timer\"",
        );
    }
    s += &line(
        &t("04:00:00"),
        "\"event\": \"tick\", \"mode\": \"observe\", \"trigger\": \"api\"",
    );
    s += &line(
        &t("05:00:00"),
        "\"event\": \"tick\", \"mode\": \"observe\", \"trigger\": \"timer\", \"error\": \"patladı ş\"",
    );
    s += &line(
        &t("06:00:00"),
        "\"event\": \"ticks\", \"n\": 7, \"manual\": 2, \"errors\": 1, \"mode\": \"act\"",
    );
    s += &line(
        &t("07:00:00"),
        "\"event\": \"action\", \"kind\": \"start\", \"name\": \"cops\", \"ok\": true",
    );
    s += &line(
        &t("07:01:00"),
        "\"event\": \"action\", \"kind\": \"start\", \"name\": \"kitap-bir\", \"ok\": false",
    );
    s += &line(
        &t("07:02:00"),
        "\"event\": \"action\", \"kind\": \"nudge\", \"name\": \"çğıöşü\", \"ok\": true",
    );
    s += &line(
        &t("07:03:00"),
        "\"event\": \"action\", \"kind\": \"ask_user\", \"name\": \"a\", \"ok\": true",
    );
    s += &line(
        &t("07:04:00"),
        "\"event\": \"action\", \"kind\": \"idea\", \"name\": \"a\", \"ok\": true",
    );
    s += &line(
        &t("07:05:00"),
        "\"event\": \"action\", \"kind\": \"set_phase\", \"name\": \"cops\", \"reason\": \"iş bitti\", \"ok\": true",
    );
    s += &line(
        &t("07:06:00"),
        "\"event\": \"action\", \"kind\": \"handover\", \"name\": \"cops\", \"ok\": true",
    );
    for (i, n) in ["a", "b", "c", "d", "e", "f", "g"].iter().enumerate() {
        s += &line(
            &t(&format!("08:0{i}:00")),
            &format!("\"event\": \"would:start\", \"name\": \"{n}\""),
        );
    }
    s += &line(
        &t("08:30:00"),
        "\"event\": \"would:nudge\", \"name\": \"x\"",
    );
    s += &line(&t("09:00:00"), "\"event\": \"ask\", \"id\": \"q1\"");
    s += &line(&t("09:01:00"), "\"event\": \"answer\", \"id\": \"q1\"");
    s += &line(&t("09:02:00"), "\"event\": \"idea\", \"id\": \"i1\"");
    s += &line(
        &t("09:03:00"),
        "\"event\": \"card\", \"name\": \"cops\", \"ok\": true",
    );
    s += &line(
        &t("09:04:00"),
        "\"event\": \"card\", \"name\": \"kitap\", \"ok\": false",
    );
    s += &line(
        &t("09:05:00"),
        "\"event\": \"handover\", \"name\": \"kitap\"",
    );
    s += &line(
        &t("09:06:00"),
        "\"event\": \"directive\", \"name\": \"cops\"",
    );
    s += &line(&t("09:07:00"), "\"event\": \"tour\"");
    s += &line(&t("09:08:00"), "\"event\": \"tour\"");
    s += &line(&t("09:09:00"), "\"event\": \"tour\"");
    s += &line(&t("09:10:00"), "\"event\": \"skip\"");
    s += &line(
        &t("09:11:00"),
        "\"event\": \"review_store_held\", \"n\": 2, \"files\": [\"a.env\", \"b ş.key\"]",
    );
    s += &line(
        &t("10:00:00"),
        "\"event\": \"ask_gate\", \"mode\": \"on\", \"applied\": true, \"id\": \"q2\", \"project\": \"cops\", \"question\": \"soru ş?\", \"answer\": \"evet\"",
    );
    s += &line(
        &t("10:01:00"),
        "\"event\": \"ask_gate\", \"mode\": \"on\", \"applied\": true, \"id\": \"q3\", \"project\": \"kitap\", \"question\": \"x\", \"answer\": \"y\"",
    );
    s += &line(
        &t("10:02:00"),
        "\"event\": \"ask_gate\", \"mode\": \"shadow\", \"allow\": true, \"id\": \"q4\"",
    );
    s += &line(
        &t("10:03:00"),
        "\"event\": \"ask_gate\", \"mode\": \"on\", \"applied\": false, \"id\": \"q5\"",
    );
    // bozuk satırlar (gün eşleşmez ya da atlanır)
    s += "not json at all\n\n   \n[1,2]\n";
    s += &line(&t("11:00:00"), "\"event\": \"tick\", \"mode\": \"observe\"");
    s
}

fn rich_questions() -> String {
    format!(
        r#"[
 {{"id":"q1","project":"cops","text":"açık soru","created_at":{a},"status":"open"}},
 {{"id":"q2","project":"cops","text":"beyin cevapladı","created_at":{a},"status":"answered","answer":"evet","delivered_at":0,"answered_by":"brain"}},
 {{"id":"q3","project":"kitap","text":"sahip ezdi","created_at":{a},"status":"answered","answer":"y","delivered_at":5,"answered_by":"owner_cli"}},
 {{"id":"q4","project":"x","text":"teslim bekliyor","created_at":{a},"status":"answered","answer":"z","delivered_at":0,"answered_by":"motor"}},
 {{"id":"q5","project":"x","text":"ikinci açık","created_at":{a},"status":"open","options":["a","b"]}},
 {{"id":"","project":"x","text":"kimliksiz","created_at":1}},
 5, null, "x"
]"#,
        a = now() - 3600.0
    )
}

fn rich(sb: &Sandbox) {
    put(sb, "log.jsonl", rich_log().as_bytes());
    put(sb, "questions.json", rich_questions().as_bytes());
    put(
        sb,
        "ideas.json",
        br#"[{"id":"i1","text":"yeni fikir","created_at":1,"status":"new"},{"id":"i2","text":"eski","created_at":2,"status":"exported"},{"id":"i3","text":"b","created_at":3}]"#,
    );
    put(
        sb,
        "state.json",
        br#"{"pending_items": 3, "other": {"x": 1}}"#,
    );
}

// ---------------------------------------------------------------- summary

#[test]
fn summary_empty_and_missing() {
    let sb = Sandbox::new();
    sum_both(&sb, true, "hiç belge yok");
    put(&sb, "log.jsonl", b"");
    put(&sb, "questions.json", b"[]");
    put(&sb, "ideas.json", b"[]");
    put(&sb, "state.json", b"{}");
    sum_both(&sb, true, "boş belgeler");
    // kök türü yanlış: Python boş sayar
    put(&sb, "questions.json", b"{}");
    put(&sb, "ideas.json", b"null");
    put(&sb, "state.json", b"[1]");
    sum_both(&sb, true, "yanlış kök türleri");
}

#[test]
fn summary_rich_day() {
    let sb = Sandbox::new();
    rich(&sb);
    sum_both(&sb, true, "zengin gün");
    // mod act (son tick act olan gün)
    sum(&sb, &["--date", "2026-12-09"], true, "başka gün");
    sum(
        &sb,
        &["--date", "2026-12-11", "--lang", "en"],
        true,
        "başka gün en",
    );
    sum(&sb, &["--date", "2020-01-01"], true, "kayıtsız gün");
    // ayar lang=en
    settings(&sb, r#"{"steward":{"lang":"en"}}"#);
    sum(&sb, &["--date", D], true, "ayar lang en");
    sum(
        &sb,
        &["--date", D, "--lang", "tr"],
        true,
        "ayar en, bayrak tr",
    );
    settings(&sb, r#"{"steward":{"lang":"fr"}}"#);
    sum(&sb, &["--date", D], true, "bilinmeyen lang tr olur");
}

#[test]
fn summary_folded_and_odd_counts() {
    let sb = Sandbox::new();
    let t = |h: &str| format!("{D}T{h}");
    let mut s = String::new();
    s += &line(&t("01:00:00"), "\"event\": \"ticks\", \"n\": 5");
    s += &line(
        &t("02:00:00"),
        "\"event\": \"ticks\", \"n\": null, \"manual\": null, \"errors\": null",
    );
    s += &line(&t("03:00:00"), "\"event\": \"tick\", \"mode\": \"\"");
    s += &line(&t("04:00:00"), "\"event\": \"directive\", \"name\": 5");
    s += &line(&t("04:01:00"), "\"event\": \"directive\", \"name\": true");
    s += &line(&t("04:02:00"), "\"event\": \"directive\"");
    s += &line(&t("05:00:00"), "\"event\": 7");
    put(&sb, "log.jsonl", s.as_bytes());
    sum_both(&sb, true, "katlanmış ve garip sayılar");
}

#[test]
fn summary_orphans() {
    let sb = Sandbox::new();
    rich(&sb);
    let ps = |body: &str| fs::write(sb.state().join("periodic_state.json"), body).unwrap();
    sum_both(&sb, true, "periodic_state yok");
    ps(r#"{"orphan_watch":{"detail":{"sockets":{"orphans":[1,2,3]},"procs":[1,2]}}}"#);
    sum_both(&sb, true, "sahipsiz 3+2");
    ps(r#"{"orphan_watch":{"detail":{"sockets":{"orphans":[]},"procs":[7]}}}"#);
    sum_both(&sb, true, "yalnız süreç");
    ps(r#"{"orphan_watch":{"detail":{"sockets":{"orphans":[]},"procs":[]}}}"#);
    sum_both(&sb, true, "sıfır");
    ps(r#"{"orphan_watch":{"detail":{"sockets":5,"procs":"x"}},"disk_clean":{}}"#);
    sum_both(&sb, true, "yanlış türler");
    ps(r#"{"orphan_watch":[1],"x":1}"#);
    sum_both(&sb, true, "orphan_watch liste");
    ps(r#"[1,2]"#);
    sum_both(&sb, true, "kök liste");
    ps(
        r#"{"orphan_watch":{"detail":{"procs":[1]}},"orphan_watch":{"detail":{"procs":[1,2,3,4]}}}"#,
    );
    sum_both(&sb, true, "yinelenen anahtar");
    // bozuk/boş/BOM: Python {} sayar; Rust devreder
    for (what, body) in [
        ("boş dosya", &b""[..]),
        ("bozuk", b"{bozuk"),
        ("BOM", b"\xef\xbb\xbf{}"),
    ] {
        fs::write(sb.state().join("periodic_state.json"), body).unwrap();
        sum(&sb, &["--date", D], false, what);
    }
    // NaN: Python kabul eder, Rust ayrıştırıcısı da (parite)
    fs::write(
        sb.state().join("periodic_state.json"),
        b"{\"orphan_watch\":{\"detail\":{\"procs\":[NaN,2]}}}",
    )
    .unwrap();
    sum_both(&sb, true, "NaN");
    // UTF-8 olmayan: Python {} sayar, Rust da
    fs::write(sb.state().join("periodic_state.json"), b"\xff\xfe\x00").unwrap();
    sum_both(&sb, true, "UTF-8 değil");
    // dizin: OSError -> {}
    fs::remove_file(sb.state().join("periodic_state.json")).unwrap();
    fs::create_dir(sb.state().join("periodic_state.json")).unwrap();
    sum_both(&sb, true, "dizin");
}

#[test]
fn summary_log_variants() {
    let sb = Sandbox::new();
    let t = |h: &str| format!("{D}T{h}");
    // geçersiz UTF-8 satır (atlanır), \r ile bölünen satır, CRLF
    let mut b: Vec<u8> = Vec::new();
    b.extend_from_slice(line(&t("01:00:00"), "\"event\": \"tick\", \"mode\": \"act\"").as_bytes());
    b.extend_from_slice(b"{\"ts\": \"2026-12-10T02\", \"event\": \"tick\", \"x\": \"\xff\"}\n");
    b.extend_from_slice(
        line(&t("03:00:00"), "\"event\": \"tick\", \"mode\": \"observe\"")
            .replace('\n', "\r\n")
            .as_bytes(),
    );
    b.extend_from_slice(
        format!(
            "{}\r{}",
            line(&t("04:00:00"), "\"event\": \"tick\""),
            line(&t("05:00:00"), "\"event\": \"tick\"")
        )
        .as_bytes(),
    );
    // ts ilk 40 karakterden sonra (sayılmaz)
    b.extend_from_slice(
        format!(
            "{{\"event\": \"tick\", \"padding\": \"{}\", \"ts\": \"{}\"}}\n",
            "x".repeat(60),
            t("06:00:00")
        )
        .as_bytes(),
    );
    put(&sb, "log.jsonl", &b);
    sum_both(&sb, true, "geçersiz UTF-8 / CR / uzun öncül");
    // günlük dizin: OSError -> boş
    fs::remove_file(sdir(&sb).join("log.jsonl")).unwrap();
    fs::create_dir(sdir(&sb).join("log.jsonl")).unwrap();
    sum_both(&sb, true, "günlük dizin");
}

#[test]
fn summary_delegated_inputs() {
    let sb = Sandbox::new();
    rich(&sb);
    // Python'un yazan/hata kolları ve bilinmeyen argümanlar
    sum(
        &sb,
        &["--date", "2026-13-40"],
        false,
        "geçersiz tarih (çıkış 1)",
    );
    sum(&sb, &["--date", "yok"], false, "tarih metin");
    sum(&sb, &["--date", "2026-02-30"], false, "takvimde yok");
    sum(&sb, &["--date", ""], false, "boş tarih (bugün)");
    sum(&sb, &["--date", " 2026-12-10"], false, "boşluklu tarih");
    sum(&sb, &["--date=2026-12-10"], false, "= biçimi");
    sum(&sb, &["--lang", "fr"], false, "geçersiz dil");
    sum(&sb, &["--dat", D], false, "kısaltma");
    sum(
        &sb,
        &["--date", D, "--date", "2026-12-09"],
        false,
        "yinelenen",
    );
    sum(&sb, &["-h"], false, "yardım");
    sum(&sb, &["--date"], false, "değersiz");
    // geçersiz tarihte Python çıkış 1 + stdout metni
    let py = sb.run(&py_cops(), ["steward", "summary", "--date", "2026-13-40"]);
    assert_eq!(py.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&py.stdout),
        "hata: --date YYYY-MM-DD olmalı\n"
    );
    // -s ve COPS_STEWARD
    for args in [
        &["steward", "-s", "iso", "summary", "--date", D][..],
        &["steward", "--steward", "iso", "summary", "--date", D],
    ] {
        check(&sb, args, false, "-s");
    }
    for v in ["", "iso", "yok"] {
        let args = ["steward", "summary", "--date", D];
        let mut p = sb.cmd(&py_cops());
        p.env("COPS_STEWARD", v).args(args);
        let mut r = sb.cmd(&bin());
        r.env("COPS_STEWARD", v).args(args);
        same(
            &p.output().unwrap(),
            &r.output().unwrap(),
            &format!("COPS_STEWARD={v:?}"),
        );
    }
    let mut p = sb.cmd(&py_cops());
    p.env("CLAUDEOPS_DB_URL", "postgres://yok")
        .args(["steward", "summary", "--date", D]);
    let mut r = sb.cmd(&bin());
    r.env("CLAUDEOPS_DB_URL", "postgres://yok")
        .args(["steward", "summary", "--date", D]);
    same(
        &p.output().unwrap(),
        &r.output().unwrap(),
        "CLAUDEOPS_DB_URL",
    );
}

#[test]
fn summary_unsafe_documents_delegate() {
    let sb = Sandbox::new();
    let t = |h: &str| format!("{D}T{h}");
    let base = |extra: &str| {
        let mut s = line(&t("01:00:00"), "\"event\": \"tick\", \"mode\": \"act\"");
        s += &line(&t("02:00:00"), extra);
        s
    };
    for (what, extra) in [
        ("NaN değeri", "\"event\": \"action\", \"kind\": \"x\", \"ok\": true, \"v\": NaN"),
        ("17 haneli sayı", "\"event\": \"action\", \"kind\": \"x\", \"ok\": true, \"v\": 12345678901234567"),
        ("kesirli ad", "\"event\": \"directive\", \"name\": 1.5"),
        ("dizi neden", "\"event\": \"action\", \"kind\": \"set_phase\", \"ok\": true, \"name\": \"a\", \"reason\": [1]"),
        ("kesirli n", "\"event\": \"ticks\", \"n\": 2.5"),
        ("nesne ad", "\"event\": \"directive\", \"name\": {\"a\": 1}"),
        ("files sayı öğeli", "\"event\": \"review_store_held\", \"n\": 1, \"files\": [1]"),
        ("yalnız vekil kaçışı", "\"event\": \"directive\", \"name\": \"\\ud800\""),
    ] {
        put(&sb, "log.jsonl", base(extra).as_bytes());
        sum(&sb, &["--date", D], false, what);
    }
    // gün dışındaki satırda NaN: sayılmaz, Rust işler
    let mut s = base("\"event\": \"tick\"");
    s += &line("2026-12-01T00:00:00", "\"event\": \"tick\", \"v\": NaN");
    put(&sb, "log.jsonl", s.as_bytes());
    sum(&sb, &["--date", D], true, "başka günün NaN satırı");

    put(&sb, "log.jsonl", b"");
    for (what, file, body) in [
        ("soru kayıt eksik alan", "questions.json", &br#"[{"id":"a","project":"p","text":"t"}]"#[..]),
        ("soru id sayı", "questions.json", br#"[{"id":5,"project":"p","text":"t","created_at":1}]"#),
        ("soru status sayı", "questions.json", br#"[{"id":"a","project":"p","text":"t","created_at":1,"status":5}]"#),
        ("soru answered_by null", "questions.json", br#"[{"id":"a","project":"p","text":"t","created_at":1,"answered_by":null}]"#),
        ("soru bozuk", "questions.json", b"{bozuk"),
        ("soru NaN", "questions.json", br#"[{"id":"a","project":"p","text":"t","created_at":NaN}]"#),
        ("soru dev sayı", "questions.json", br#"[{"id":"a","project":"p","text":"t","created_at":1,"repeats":99999999999999999999999}]"#),
        ("soru UTF-8 değil", "questions.json", b"[{\"id\":\"a\xff\"}]"),
        ("fikir eksik alan", "ideas.json", br#"[{"id":"a","text":"t"}]"#),
        ("fikir tür", "ideas.json", br#"[{"id":"a","text":5,"created_at":1}]"#),
        ("state bozuk", "state.json", b"{bozuk"),
        ("state dev sayı", "state.json", br#"{"pending_items": 99999999999999999999999}"#),
    ] {
        let _ = fs::remove_file(sdir(&sb).join("questions.json"));
        let _ = fs::remove_file(sdir(&sb).join("ideas.json"));
        let _ = fs::remove_file(sdir(&sb).join("state.json"));
        put(&sb, file, body);
        sum(&sb, &["--date", D], false, what);
    }
}

#[test]
fn summary_odd_state_values() {
    let sb = Sandbox::new();
    put(
        &sb,
        "log.jsonl",
        line(&format!("{D}T01:00:00"), "\"event\": \"tick\"").as_bytes(),
    );
    for st in [
        r#"{"pending_items": "7"}"#,
        r#"{"pending_items": null}"#,
        r#"{"pending_items": 2.9}"#,
        r#"{"pending_items": true}"#,
        r#"{"pending_items": [1]}"#,
        r#"{"pending_items": -4}"#,
        r#"{"pending_items": 12}"#,
    ] {
        put(&sb, "state.json", st.as_bytes());
        sum(&sb, &["--date", D], true, st);
    }
}

fn today_is_safe() -> bool {
    // yerel gece yarısına 3 dk kala/sonra "bugün" iki sürece farklı görünebilir
    let t = now() as libc::time_t;
    // SAFETY: sıfırlanmış `tm`, `localtime_r` yalnız ona yazar.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    let s = tm.tm_hour * 3600 + tm.tm_min * 60 + tm.tm_sec;
    (180..86400 - 180).contains(&s)
}

#[test]
fn summary_today_default() {
    if !today_is_safe() {
        return;
    }
    let sb = Sandbox::new();
    sum(&sb, &[], true, "bugün, belge yok");
    sum(&sb, &["--lang", "en"], true, "bugün en");
    let today = {
        let o = Command::new("/usr/bin/python3")
            .args(["-c", "import time;print(time.strftime('%Y-%m-%d'))"])
            .output()
            .unwrap();
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    };
    put(
        &sb,
        "log.jsonl",
        line(
            &format!("{today}T00:00:01"),
            "\"event\": \"tick\", \"mode\": \"act\"",
        )
        .as_bytes(),
    );
    sum(&sb, &[], true, "bugünün kaydı");
    // TZ farkı
    for tz in ["Asia/Kolkata", "UTC", "America/New_York"] {
        let mut p = sb.cmd(&py_cops());
        p.env("TZ", tz).args(["steward", "summary"]);
        let mut r = sb.cmd(&bin());
        r.env("TZ", tz).args(["steward", "summary"]);
        let (p, r) = (p.output().unwrap(), r.output().unwrap());
        if today_is_safe() {
            same(&p, &r, tz);
        }
    }
}

fn db_write(sb: &Sandbox, name: &str, json: &str) {
    let code = format!(
        "import json,sys\nfrom claudeops import steward as sw\nsw._save_json(sw.{name}, json.loads(sys.argv[1]))\n"
    );
    let o = Command::new("/usr/bin/python3")
        .current_dir(repo().join("py"))
        .env_clear()
        .env("HOME", sb.home())
        .env("CLAUDEOPS_DIR", sb.state())
        .env("CLAUDEOPS_EXTENSIONS", "off")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .args(["-c", &code, json])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn summary_backends() {
    let sb = Sandbox::new();
    settings(&sb, r#"{"store_backend":"db"}"#);
    db_write(&sb, "QUESTIONS_JSON", &rich_questions());
    db_write(
        &sb,
        "IDEAS_JSON",
        r#"[{"id":"di1","text":"DB fikri","created_at":1,"status":"new"}]"#,
    );
    db_write(&sb, "STATE_JSON", r#"{"pending_items": 9}"#);
    put(&sb, "log.jsonl", rich_log().as_bytes());
    sum_both(&sb, true, "db (dosya yok)");
    // dosya aynası farklı: doğruluk kaynağı DB
    put(&sb, "questions.json", b"[]");
    put(&sb, "ideas.json", b"[]");
    put(&sb, "state.json", br#"{"pending_items": 1}"#);
    sum_both(&sb, true, "db (dosya farklı)");
    put(&sb, "questions.json", b"{bozuk");
    sum_both(&sb, true, "db (dosya bozuk)");
    // dual kip, ayna bozuk: Python kanıt yedeği yazar -> devir
    settings(&sb, r#"{"store_backend":"dual"}"#);
    put(&sb, "questions.json", b"{bozuk");
    sum(&sb, &["--date", D], false, "dual + bozuk ayna");
    put(&sb, "questions.json", rich_questions().as_bytes());
    put(&sb, "ideas.json", b"[]");
    put(&sb, "state.json", b"{}");
    sum_both(&sb, true, "dual");
}

#[test]
fn settings_unreadable_delegates() {
    let sb = Sandbox::new();
    rich(&sb);
    for (what, body) in [
        ("bozuk", &b"{bozuk"[..]),
        ("UTF-8 değil", b"\xff"),
        ("BOM", b"\xef\xbb\xbf{}"),
        ("liste", b"[]"),
    ] {
        fs::write(sb.state().join("settings.json"), body).unwrap();
        sum(&sb, &["--date", D], false, what);
        check(&sb, &["steward", "brain"], false, what);
    }
}

// ---------------------------------------------------------------- brain: gerçek /proc, yalnız olmayan ad

const NOBODY: &str = "zzbrainprobe";

fn brain_all(sb: &Sandbox, expect_rust: bool, what: &str) {
    check(sb, &["steward", "brain"], expect_rust, what);
    check(sb, &["steward", "brain", "status"], expect_rust, what);
}

#[test]
fn brain_binary_variants() {
    let sb = Sandbox::new();
    // varsayılan ad ("degnekci") canlı filoda çalışıyor olabilir: yalnız olmayan adlarla sınanır
    for st in [
        format!(r#"{{"steward":{{"brain_name":"{NOBODY}"}}}}"#),
        format!(r#"{{"steward":{{"brain_name":"{NOBODY}","enabled":"on","mode":"act"}}}}"#),
        format!(
            r#"{{"steward":{{"brain_name":"{NOBODY}","brain_cli":"codex","brain_model":"gpt-x ş","brain_effort":"max"}}}}"#
        ),
        format!(
            r#"{{"steward":{{"brain_name":" {NOBODY} ","brain_cli":" agy ","brain_model":"  ","brain_effort":""}}}}"#
        ),
        format!(
            r#"{{"steward":{{"brain_name":"{NOBODY}","brain_cli":"","brain_model":"m","brain_effort":"low"}}}}"#
        ),
    ] {
        settings(&sb, &st);
        brain_all(&sb, true, &st);
    }
    // geçersiz ad (alfasayısal değil) "degnekci"ye düşer: canlıda olabilir; yalnız Python ile aynılığı sına
    settings(&sb, r#"{"steward":{"brain_name":"a b"}}"#);
    let (py, rs) = (
        sb.run(&py_cops(), ["steward", "brain"]),
        sb.run(&bin(), ["steward", "brain"]),
    );
    same(&py, &rs, "geçersiz ad");
    // dize olmayan brain_* alanı: devir
    for st in [
        r#"{"steward":{"brain_name":"zzbrainprobe","brain_effort":5}}"#,
        r#"{"steward":{"brain_name":"zzbrainprobe","brain_model":["x"]}}"#,
        r#"{"steward":{"brain_name":5}}"#,
        r#"{"steward":{"brain_cli":null,"brain_name":"zzbrainprobe"}}"#,
        r#"{"steward":{"brain_name":"zzbrainprobe","brain_cli":true}}"#,
    ] {
        settings(&sb, st);
        brain_all(&sb, false, st);
    }
    // steward bloğu nesne değil
    for st in [
        r#"{"steward":5}"#,
        r#"{"steward":[]}"#,
        r#"{"steward":null}"#,
    ] {
        settings(&sb, st);
        let (py, rs) = (
            sb.run(&py_cops(), ["steward", "brain"]),
            sb.run(&bin(), ["steward", "brain"]),
        );
        same(&py, &rs, st);
    }
}

#[test]
fn brain_start_stop_and_forms_delegate() {
    let sb = Sandbox::new();
    settings(
        &sb,
        &format!(r#"{{"steward":{{"brain_name":"{NOBODY}"}}}}"#),
    );
    let before = snapshot(&sb.state());
    for args in [
        // `brain start|stop` 76caf5de'den beri Rust'ta (panel istemcisi, tests/steward_panelcli.rs); burada yalniz devir bicimleri
        &["steward", "brain", "--port", "1"][..],
        &["steward", "brain", "status", "--port", "1"],
        &["steward", "brain", "st"],
        &["steward", "brain", "x"],
        &["steward", "brain", "-h"],
        &["steward", "-s", "iso", "brain"],
        &["steward", "--steward", "iso", "brain", "status"],
    ] {
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(args);
        assert_eq!(c.output().unwrap().status.code(), Some(125), "{args:?}");
    }
    assert_eq!(before, snapshot(&sb.state()), "Rust yazdı");
    // -h / hata biçimleri Python ile aynı (devir)
    for args in [
        &["steward", "brain", "-h"][..],
        &["steward", "brain", "x"],
        &["steward", "brain", "st"],
    ] {
        let (py, rs) = (sb.run(&py_cops(), args), sb.run(&bin(), args));
        same(&py, &rs, &format!("{args:?}"));
    }
    for v in ["", "iso", "yok"] {
        let args = ["steward", "brain"];
        let mut p = sb.cmd(&py_cops());
        p.env("COPS_STEWARD", v).args(args);
        let mut r = sb.cmd(&bin());
        r.env("COPS_STEWARD", v).args(args);
        same(
            &p.output().unwrap(),
            &r.output().unwrap(),
            &format!("COPS_STEWARD={v:?}"),
        );
    }
    let mut p = sb.cmd(&py_cops());
    p.env("CLAUDEOPS_DB_URL", "postgres://yok")
        .args(["steward", "brain"]);
    let mut r = sb.cmd(&bin());
    r.env("CLAUDEOPS_DB_URL", "postgres://yok")
        .args(["steward", "brain"]);
    same(
        &p.output().unwrap(),
        &r.output().unwrap(),
        "CLAUDEOPS_DB_URL",
    );
}

// ---------------------------------------------------------------- brain: SAHTE /proc ağacı (Python PROCFS_PATH)

struct World {
    t: tempfile::TempDir,
}

fn uid() -> u32 {
    // SAFETY: argümansız libc çağrısı.
    unsafe { libc::getuid() }
}

fn wput(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

impl World {
    fn new() -> World {
        let w = World {
            t: tempfile::tempdir().unwrap(),
        };
        for d in ["proc", "home/.claude", "state", "work"] {
            fs::create_dir_all(w.path(d)).unwrap();
        }
        wput(
            &w.path("proc/stat"),
            "cpu  0 0 0 0 0 0 0 0 0 0\nbtime 1000000\n",
        );
        // psutil boş süreç listesinde düşer: oturum olmayan tek süreç
        w.add(1, 0, &["init"]);
        w
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.t.path().join(rel)
    }

    fn cwd(&self) -> String {
        self.path("work")
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    fn add(&self, pid: u32, ppid: u32, cmd: &[&str]) {
        let d = self.path(&format!("proc/{pid}"));
        fs::create_dir_all(d.join("fd")).unwrap();
        fs::create_dir_all(d.join("fdinfo")).unwrap();
        let u = uid();
        wput(
            &d.join("status"),
            &format!("Name:\tx\nUid:\t{u}\t{u}\t{u}\t{u}\nGid:\t{u}\t{u}\t{u}\t{u}\n"),
        );
        let mut stat = format!("{pid} (x) S {ppid} ");
        stat += &"0 ".repeat(17);
        stat += &format!("{} ", u64::from(pid) * 10);
        stat += &"0 ".repeat(30);
        wput(&d.join("stat"), &stat);
        let nul = |v: &[&str]| v.iter().map(|s| format!("{s}\0")).collect::<String>();
        wput(&d.join("cmdline"), &nul(cmd));
        wput(&d.join("environ"), "");
        symlink(self.cwd(), d.join("cwd")).unwrap();
        symlink("/dev/pts/cops-test-yok", d.join("fd/0")).unwrap();
    }

    /// claude süreci + `sessions/<pid>.json` kaydı.
    fn claude(&self, pid: u32, name: &str) {
        self.add(pid, 1, &["claude", "--remote-control", name]);
        wput(
            &self.path(&format!("home/.claude/sessions/{pid}.json")),
            &format!(
                "{{\"pid\":{pid},\"sessionId\":\"sid-{pid}\",\"procStart\":\"{}\",\"cwd\":\"{}\"}}",
                u64::from(pid) * 10,
                self.cwd()
            ),
        );
    }

    fn settings(&self, body: &str) {
        fs::write(self.path("state/settings.json"), body).unwrap();
    }

    fn config(&self) -> Config {
        Config {
            proc_root: self.path("proc"),
            claude_dir: self.path("home/.claude"),
            agy_cache: self.path("agy_cache.json"),
            agy_sids: self.path("state/agy_sids.json"),
            agy_conversations: self.path("state/agy_conversations"),
            uid: uid(),
            clk_tck: 100,
        }
    }

    fn rust(&self, args: &StewardArgs) -> Option<(String, i32)> {
        let cfg = self.config();
        let st = self.path("state");
        steward_cmd::run(
            args,
            st.to_str().unwrap(),
            &|| None,
            &|n| running_in(&cfg, n),
            now(),
        )
        .ok()
    }

    fn python(&self, args: &[&str]) -> (String, i32) {
        let out = Command::new("/usr/bin/python3")
            .env_clear()
            .env("HOME", self.path("home"))
            .env("CLAUDEOPS_DIR", self.path("state"))
            .env("CLAUDEOPS_EXTENSIONS", "off")
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C.UTF-8")
            .env("PYTHONPATH", repo().join("py"))
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("PYTHONUSERBASE", common::user_base())
            .arg(repo().join("rust/crates/cops-cli/tests/py_brain_oracle.py"))
            .arg(self.path("proc"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            String::from_utf8(out.stdout).unwrap(),
            out.status.code().unwrap(),
        )
    }

    fn check(&self, what: &str) -> String {
        let py = self.python(&["steward", "brain"]);
        let py2 = self.python(&["steward", "brain", "status"]);
        assert_eq!(py, py2, "{what}: argümansız = status");
        let rs = self
            .rust(&StewardArgs::Brain)
            .unwrap_or_else(|| panic!("{what}: Rust devretti"));
        assert_eq!(rs, py, "{what}");
        rs.0
    }
}

#[test]
fn brain_fake_proc_running_or_not() {
    let w = World::new();
    let out = w.check("hiç oturum yok");
    assert_eq!(
        out,
        "beyin degnekci: çalışmıyor  (claude varsayılan high); başlatmak için: py/cops steward brain start\n"
    );
    w.claude(100, "baska");
    assert!(w.check("başka oturum").contains("çalışmıyor"));
    w.claude(101, "degnekci");
    assert!(w.check("beyin çalışıyor").contains("çalışıyor  ("));
    w.claude(102, "degnekci");
    assert!(w.check("aynı adda iki beyin").contains("çalışıyor  ("));
    // ön ek eşleşmesi çalışıyor sayılmaz
    let w = World::new();
    w.claude(200, "degnekci2");
    w.claude(201, "degnek");
    assert!(w.check("ön ek").contains("çalışmıyor"));
}

#[test]
fn brain_fake_proc_settings() {
    let w = World::new();
    w.claude(300, "ozelbeyin");
    w.claude(301, "degnekci");
    for (st, running) in [
        (r#"{"steward":{"brain_name":"ozelbeyin"}}"#, true),
        (
            r#"{"steward":{"brain_name":"ozelbeyin","enabled":"on"}}"#,
            true,
        ),
        (
            r#"{"steward":{"brain_name":"yokbeyin","brain_cli":"codex","brain_model":"m ş","brain_effort":"max"}}"#,
            false,
        ),
        (
            r#"{"steward":{"brain_name":"ozelbeyin","brain_model":"claude-opus","brain_effort":"medium"}}"#,
            true,
        ),
        // geçersiz ad (556fa0ce): canlı `degnekci`ye DÜŞMEZ, ham adla aranır (çalışmıyor); boş ad = varsayılan
        (r#"{"steward":{"brain_name":"a b"}}"#, false),
        (r#"{"steward":{"brain_name":""}}"#, true),
        (r#"{"steward":{"brain_name":"  ozelbeyin  "}}"#, true),
        (r#"{"steward":{}}"#, true),
        (r#"{}"#, true),
    ] {
        w.settings(st);
        let out = w.check(st);
        assert_eq!(out.contains("çalışıyor  ("), running, "{st}: {out}");
    }
    // dize olmayan brain_* alanı ve okunamayan ayar: Rust devreder
    for st in [
        r#"{"steward":{"brain_effort":5}}"#,
        r#"{"steward":{"brain_name":["x"]}}"#,
        "{bozuk",
    ] {
        w.settings(st);
        assert!(w.rust(&StewardArgs::Brain).is_none(), "{st}");
    }
}

#[test]
fn brain_fake_proc_doubt_delegates() {
    let w = World::new();
    w.settings(r#"{"steward":{"brain_name":"ozelbeyin"}}"#);
    // oturum kaydı ayrıştırılamıyor (NaN): tarama kuşkulu
    wput(&w.path("home/.claude/sessions/9.json"), r#"{"pid":NaN}"#);
    assert!(w.rust(&StewardArgs::Brain).is_none());
    // proc kökü okunamıyor
    let w = World::new();
    w.settings(r#"{"steward":{"brain_name":"ozelbeyin"}}"#);
    fs::remove_dir_all(w.path("proc")).unwrap();
    assert!(w.rust(&StewardArgs::Brain).is_none());
}

// ---------------------------------------------------------------- summary --save (yazar)

fn daily_files(sb: &Sandbox) -> Vec<(String, Vec<u8>)> {
    snapshot(&sb.state())
        .into_iter()
        .filter(|(n, _)| n.contains("daily/"))
        .collect()
}

/// Python'u koştur, yazılan günlük dosyayı al ve sil; Rust'u koştur: stdout/çıkış kodu/dosya baytı/izin eşit.
fn save_check(sb: &Sandbox, args: &[&str], what: &str) {
    let py = sb.run(&py_cops(), args);
    let py_files = daily_files(sb);
    let _ = fs::remove_dir_all(sdir(sb).join("daily"));
    let _ = fs::remove_dir_all(sdir(sb).join("stewards"));
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(args);
    let rs = c.output().unwrap();
    same(&py, &rs, &format!("{what}: {args:?}"));
    assert_eq!(py_files, daily_files(sb), "{what}: dosya {args:?}");
    assert!(!py_files.is_empty(), "{what}: dosya yazılmadı {args:?}");
    let _ = fs::remove_dir_all(sdir(sb).join("daily"));
    let _ = fs::remove_dir_all(sdir(sb).join("stewards"));
}

#[test]
fn summary_save_parity() {
    let sb = Sandbox::new();
    rich(&sb);
    for extra in [
        &["--date", D, "--save"][..],
        &["--save", "--date", D, "--lang", "en"],
        &["--lang", "tr", "--save", "--date", "2026-12-09"],
        &["--save", "--date", "2020-01-01"],
    ] {
        let mut a = vec!["steward", "summary"];
        a.extend_from_slice(extra);
        save_check(&sb, &a, "save");
    }
    // üstüne yazma: var olan dosya 0640 ise izin korunur
    let f = sdir(&sb).join("daily").join(format!("{D}.md"));
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(&f, "eski").unwrap();
    let py = sb.run(&py_cops(), ["steward", "summary", "--date", D, "--save"]);
    let want = fs::read(&f).unwrap();
    fs::write(&f, "eski").unwrap();
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops")
        .args(["steward", "summary", "--date", D, "--save"]);
    let rs = c.output().unwrap();
    same(&py, &rs, "üstüne yazma");
    assert_eq!(want, fs::read(&f).unwrap());
    // -s iso
    settings(&sb, r#"{"steward_ids":["iso"]}"#);
    let args = ["steward", "-s", "iso", "summary", "--date", D, "--save"];
    let py = sb.run(&py_cops(), args);
    let rs = sb.run(&bin(), args);
    same(&py, &rs, "-s iso --save");
}

#[test]
fn summary_save_unwritable_delegates() {
    let sb = Sandbox::new();
    rich(&sb);
    // daily düz dosya: yazım düşer; Rust devreder (COPS_PY yok -> 125), Python kendi hatasını verir
    fs::write(sdir(&sb).join("daily"), "x").unwrap();
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops")
        .args(["steward", "summary", "--date", D, "--save"]);
    assert_eq!(c.output().unwrap().status.code(), Some(125));
}
