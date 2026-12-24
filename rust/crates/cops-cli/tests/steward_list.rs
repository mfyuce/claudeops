//! CLI-2 dilim B `steward list|projects|cards|quota status`: Rust <-> Python PARİTE (stdout, stderr, çıkış kodu).
//! Sahte belgeler geçici CLAUDEOPS_DIR altında (dosya ve db kipi); gerçek `~/.claude`, panel, ağ yok. Rust hiçbir şey
//! yazmaz. Zamana bağlı çıktılar "şimdi - sabit" ile, birim sınırlarından uzak değerlerle yazılır.
mod common;
use common::{bin, py_cops, repo, same, Sandbox};
use std::fs;
use std::path::Path;
use std::process::Command;

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn ago(secs: f64) -> String {
    format!("{:.1}", now() - secs)
}

fn sdir(sb: &Sandbox) -> std::path::PathBuf {
    let d = sb.state().join("steward");
    fs::create_dir_all(&d).unwrap();
    d
}

fn put(sb: &Sandbox, name: &str, body: &[u8]) {
    let p = sdir(sb).join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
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

/// `quota status` çıktısındaki `(N dk önce)` ŞİMDİKİ ZAMANA bağlıdır: Python ve Rust koşuları arasında saniyeler geçer,
/// dakika sınırı aşılınca N 1 artar (`at` yok/0 ise N = epoch/60: sınıra düşme olasılığı koşu aralığı/60 sn, yük altında
/// yüksek; kök neden dalgalanması 14 Ara). Bu yüzden sayı |fark| <= 1 ile eşlenir, geri kalan metin bayt eşit karşılaştırılır.
fn same_time_tolerant(a: &std::process::Output, b: &std::process::Output, what: &str) {
    fn split(o: &std::process::Output) -> (Option<i32>, String, Option<i64>, String) {
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        let mut n = None;
        let mut norm = String::new();
        let mut rest = out.as_str();
        while let Some(i) = rest.find(" dk önce)") {
            let head = &rest[..i];
            let digits: String = head
                .chars()
                .rev()
                .take_while(char::is_ascii_digit)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if digits.is_empty() || !head.ends_with(digits.as_str()) {
                norm.push_str(&rest[..i + " dk önce)".len()]);
            } else {
                n = digits.parse().ok();
                norm.push_str(&head[..head.len() - digits.len()]);
                norm.push('#');
                norm.push_str(" dk önce)");
            }
            rest = &rest[i + " dk önce)".len()..];
        }
        norm.push_str(rest);
        (o.status.code(), norm, n, err)
    }
    let (ca, ta, na, ea) = split(a);
    let (cb, tb, nb, eb) = split(b);
    assert_eq!((ca, &ta, &ea), (cb, &tb, &eb), "{what}");
    match (na, nb) {
        (Some(x), Some(y)) => assert!((x - y).abs() <= 1, "{what}: dk {x} <> {y}"),
        (None, None) => {}
        _ => panic!("{what}: dk önce yalnız birinde"),
    }
}

fn same_for(args: &[&str], a: &std::process::Output, b: &std::process::Output, what: &str) {
    if args == QUOTA {
        same_time_tolerant(a, b, what);
    } else {
        same(a, b, what);
    }
}

fn check(sb: &Sandbox, args: &[&str], expect_rust: bool, what: &str) {
    let py = sb.run(&py_cops(), args);
    let after_py = snapshot(&sb.state());
    let rs = sb.run(&bin(), args);
    same_for(args, &py, &rs, &format!("{what}: {args:?}"));
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(args);
    let alone = c.output().unwrap();
    if expect_rust {
        same_for(args, &py, &alone, &format!("{what}: Python'suz {args:?}"));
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

const LIST: &[&str] = &["steward", "list"];
const PROJ: &[&str] = &["steward", "projects"];
const CARDS: &[&str] = &["steward", "cards"];
const QUOTA: &[&str] = &["steward", "quota", "status"];

fn all(sb: &Sandbox, what: &str, expect_rust: bool) {
    for a in [LIST, PROJ, CARDS, QUOTA] {
        check(sb, a, expect_rust, what);
    }
}

fn project_set() -> String {
    format!(
        r#"{{
 "cops": {{"phase":"planned","goal":"Değnekçi ve çğıöşü hedefi","priority":1,"cadence_minutes":60,"last_visit":{a},"only_task":false}},
 "kitap-bir": {{"phase":"planning","goal":"{long}","priority":2,"last_visit":{b},"only_task":true}},
 "makale": {{"phase":"paused","priority":2,"cadence_minutes":0,"only_task":"on"}},
 "bitti": {{"phase":"done","goal":"tamam","last_visit":{c}}},
 "garip_faz": {{"phase":"yok","goal":"faz geçersiz: planned olur"}},
 "faz_dizi": {{"phase":["x"]}},
 "fikir": {{"phase":"idea","goal":"fikir","only_task":1}},
 "bool_str": {{"phase":"planned","only_task":"Yes"}},
 "Gecersiz Ad": {{"phase":"planned"}},
 "nesne_degil": 5,
 "bos": {{}}
}}"#,
        a = ago(90.0),
        b = ago(7500.0),
        c = ago(3.0 * 86400.0 + 5000.0),
        long = "ş".repeat(120)
    )
}

fn card(next: &str, extra: &str) -> String {
    format!(
        r#"{{"goal":"Kart amacı çğ","next_step":"{next}","phase_guess":"planned","open_tbds":["a","b","c","d","e","f","g"],"blockers":[],"recent_done":["x ş"],"updated_at":{},"summarized":true{extra}}}"#,
        ago(3.0 * 3600.0 + 600.0)
    )
}

#[test]
fn empty_and_missing() {
    let sb = Sandbox::new();
    all(&sb, "belge yok", true);
    put(&sb, "projects.json", b"{}");
    all(&sb, "boş sözlük", true);
    put(&sb, "projects.json", b"[1,2]");
    all(&sb, "kök liste", true);
    put(&sb, "projects.json", b"");
    check(&sb, PROJ, false, "boş dosya (bozuk)");
}

#[test]
fn projects_variants() {
    let sb = Sandbox::new();
    put(&sb, "projects.json", project_set().as_bytes());
    all(&sb, "çok proje", true);
    for ph in ["idea", "planning", "planned", "paused", "done"] {
        check(&sb, &["steward", "projects", "--phase", ph], true, ph);
    }
    // kartlı: next_step goal'ı ezer; kartı olmayan aktif projeler listelenir
    put(
        &sb,
        "cards/cops.json",
        card("Kart sıradaki adım ş", "").as_bytes(),
    );
    put(&sb, "cards/kitap-bir.json", card("", "").as_bytes());
    put(
        &sb,
        "cards/makale.json",
        card("m", ",\"stale\":true").as_bytes(),
    );
    all(&sb, "kartlı", true);
    check(
        &sb,
        &["steward", "projects", "--phase", "planned"],
        true,
        "faz+kart",
    );
    // uzak host
    put(
        &sb,
        "projects.json",
        format!(
            r#"{{"a1":{{"phase":"planned","host":"node_b","goal":"uzak","last_visit":{}}},"b1":{{"phase":"planned","host":"local","goal":"yerel"}},"c1":{{"host":"  node_a "}},"d1":{{"host":""}}}}"#,
            ago(90.0)
        )
        .as_bytes(),
    );
    all(&sb, "uzak host", true);
    // yalnız yerel
    put(
        &sb,
        "projects.json",
        br#"{"z":{"host":"local"},"y":{"host":null}}"#,
    );
    check(&sb, PROJ, true, "yerel host");
}

#[test]
fn projects_odd_types_are_delegated() {
    for body in [
        r#"{"a":{"priority":"2"}}"#,
        r#"{"a":{"priority":2.0}}"#,
        r#"{"a":{"priority":true}}"#,
        r#"{"a":{"cadence_minutes":"x"}}"#,
        r#"{"a":{"last_visit":"x"}}"#,
        r#"{"a":{"last_visit":1e15}}"#,
        r#"{"a":{"goal":["x"]}}"#,
        r#"{"a":{"goal":null}}"#,
        r#"{"a":{"host":["x"]}}"#,
        r#"{"a":{"priority":99999999999999999999}}"#,
        r#"{"a":{"priority":NaN}}"#,
        "{bozuk",
        "\u{feff}{}",
    ] {
        let sb = Sandbox::new();
        put(&sb, "projects.json", body.as_bytes());
        check(&sb, PROJ, false, body);
    }
    let sb = Sandbox::new();
    put(&sb, "projects.json", br#"{"a":{"goal":"g"}}"#);
    put(&sb, "cards/a.json", br#"{"next_step":["liste"]}"#);
    check(&sb, PROJ, false, "next_step liste");
    put(&sb, "cards/a.json", b"{bozuk");
    check(&sb, PROJ, false, "bozuk kart");
    check(&sb, CARDS, false, "bozuk kart liste");
}

#[test]
fn cards_list_and_name() {
    let sb = Sandbox::new();
    put(&sb, "projects.json", project_set().as_bytes());
    let names = [
        "cops",
        "kitap-bir",
        "makale",
        "a_b",
        "a-b",
        "zeta",
        "bitti",
        "garip_faz",
    ];
    for (i, n) in names.iter().enumerate() {
        let extra = match i % 3 {
            0 => ",\"stale\":true",
            1 => ",\"summarized\":false",
            _ => "",
        };
        put(
            &sb,
            &format!("cards/{n}.json"),
            card(&format!("Adım {n} {}", "ğ".repeat(90)), extra).as_bytes(),
        );
    }
    // geçersiz ad, uzantı, nesne olmayan, boş içerik, null alanlar
    put(&sb, "cards/Gecersiz.json", card("x", "").as_bytes());
    put(&sb, "cards/notjson.txt", b"x");
    put(&sb, "cards/liste.json", b"[1]");
    put(
        &sb,
        "cards/nul.json",
        br#"{"next_step":null,"updated_at":0}"#,
    );
    put(&sb, "cards/bos.json", b"{}");
    put(
        &sb,
        "cards/yarim.json",
        br#"{"next_step":"","updated_at":"","stale":0}"#,
    );
    all(&sb, "kart dizini", true);
    for n in [
        "cops",
        "kitap-bir",
        "makale",
        "nul",
        "bos",
        "yarim",
        "liste",
        "yok_kart",
        "a-b",
    ] {
        check(&sb, &["steward", "cards", n], true, n);
    }
    // ham JSON'da kaçışlar ve iç içe değerler
    put(
        &sb,
        "cards/detay.json",
        format!(
            r#"{{"goal":"satır\nsonu \"tırnak\" \\ ş 😀","next_step":"n","open_tbds":["x","y"],"blockers":"tek metin","recent_done":[],"meta":{{"a":[],"b":{{}},"c":[1,{{"d":"e"}}],"f":1.0,"g":1e22,"h":-0.0}},"updated_at":{},"ctrl":"\u0001\u007f"}}"#,
            ago(100000.0)
        )
        .as_bytes(),
    );
    check(&sb, &["steward", "cards", "detay"], true, "detay");
    // liste öğeleri dize değil: Python'un kendisi düşer, Rust devreder
    put(
        &sb,
        "cards/sayi.json",
        br#"{"open_tbds":["x",1,2.5,null,true],"updated_at":5}"#,
    );
    check(&sb, &["steward", "cards", "sayi"], false, "sayı öğeli");
    // tuhaf alan türleri Python'a
    for (i, body) in [
        r#"{"next_step":5}"#,
        r#"{"next_step":["a"]}"#,
        r#"{"updated_at":"x"}"#,
        r#"{"updated_at":1e300}"#,
        r#"{"updated_at":99999999999999999999}"#,
        r#"{"open_tbds":5,"updated_at":1}"#,
        r#"{"goal":["x"]}"#,
        "{bozuk",
    ]
    .iter()
    .enumerate()
    {
        let sb = Sandbox::new();
        put(&sb, "cards/odd.json", body.as_bytes());
        let rust_handles = body.contains("open_tbds") || body.contains("goal");
        check(&sb, CARDS, rust_handles, &format!("liste {i} {body}"));
        // ad kipi: Rust işleyebilir ya da devreder; her durumda Python ile eşit
        let a = ["steward", "cards", "odd"];
        same(
            &sb.run(&py_cops(), a),
            &sb.run(&bin(), a),
            &format!("ad {i} {body}"),
        );
    }
}

#[test]
fn cards_name_forms_and_directory_entry() {
    let sb = Sandbox::new();
    put(&sb, "cards/a.json", card("x", "").as_bytes());
    // dizin olan `.json` girdisi
    fs::create_dir_all(sdir(&sb).join("cards/dizin.json")).unwrap();
    check(&sb, CARDS, false, "dizin girdisi");
    check(&sb, &["steward", "cards", "dizin"], false, "dizin adı");
    // yazan/devredilen biçimler
    for a in [
        &["steward", "cards", "../a"][..],
        &["steward", "cards", "A"],
        &["steward", "cards", "a", "b"],
        &["steward", "cards", "--port", "1"],
    ] {
        check(&sb, a, false, "devir");
    }
}

#[test]
fn list_with_many_stewards_and_conflicts() {
    let sb = Sandbox::new();
    settings(
        &sb,
        r#"{"steward":{"enabled":"on","mode":"act","label":"Ana değnekçi ş","brain_name":"degnekci"},
            "stewards":{"iso":{"enabled":"on","mode":"observe","label":"İso"},
                        "rev":{"role":"reviewer","label":"gözden"},
                        "gen":{"role":"generic","mode":"act","enabled":"yes"},
                        "kotu":5,"Bad":{"label":"x"},"degnekci2":{"label":"x"},
                        "uzunuzunuzunuzunuzun":{"label":"x"}}}"#,
    );
    put(&sb, "projects.json", project_set().as_bytes());
    put(
        &sb,
        "stewards/iso/projects.json",
        br#"{"cops":{},"yalniz-iso":{"phase":"done"},"makale":{}}"#,
    );
    put(
        &sb,
        "stewards/gen/projects.json",
        br#"{"cops":{},"genproj":{}}"#,
    );
    // reviewer'ın projects.json'u sahiplik sayılmaz ama sayısı listelenir
    put(&sb, "stewards/rev/projects.json", br#"{"cops":{},"rv":{}}"#);
    // ayarda olmayan ama diskte dizini olan kimlik çakışma sayılır
    put(&sb, "stewards/eski/projects.json", br#"{"yalniz-iso":{}}"#);
    put(&sb, "stewards/Buyuk/projects.json", br#"{"cops":{}}"#);
    put(&sb, "services.json", br#"{"varaka":{"match":"exact"}}"#);
    check(&sb, LIST, true, "çok kimlik");
    // çakışmasız
    fs::remove_file(sdir(&sb).join("stewards/gen/projects.json")).unwrap();
    fs::remove_file(sdir(&sb).join("stewards/iso/projects.json")).unwrap();
    fs::remove_file(sdir(&sb).join("stewards/eski/projects.json")).unwrap();
    put(&sb, "projects.json", br#"{"a":{}}"#);
    check(&sb, LIST, true, "çakışmasız");
    // bozuk/odd
    put(&sb, "services.json", b"{bozuk");
    check(&sb, LIST, false, "bozuk services");
    put(&sb, "services.json", b"[1]");
    check(&sb, LIST, true, "liste services");
    put(&sb, "stewards/iso/projects.json", b"{bozuk");
    check(&sb, LIST, false, "bozuk kimlik projects");
}

#[test]
fn list_odd_settings() {
    for body in [
        r#"{"stewards":{"iso":{"enabled":true,"mode":"bogus","label":123}}}"#,
        r#"{"stewards":{"iso":{"enabled":1,"role":" reviewer "}}}"#,
        r#"{"steward":{"enabled":"off","mode":"act"},"stewards":{"ab":{"mode":"act"}}}"#,
        r#"{"steward":{"label":["x"],"brain_name":"yeni_ad"},"stewards":{}}"#,
        r#"{"stewards":[]}"#,
    ] {
        let sb = Sandbox::new();
        settings(&sb, body);
        check(&sb, LIST, true, body);
    }
}

#[test]
fn quota_status() {
    let sb = Sandbox::new();
    check(&sb, QUOTA, true, "ayar yok");
    settings(&sb, r#"{"steward_quota":{}}"#);
    check(&sb, QUOTA, true, "boş ayar");
    settings(
        &sb,
        r#"{"steward_quota":{"mode":"auto","manual_limit":"90","day_tue":"80","final_limit":99.5,"ş":"ğ"}}"#,
    );
    check(&sb, QUOTA, true, "ayar var, belge yok");
    let at = now() - 5000.0 + 30.0;
    put(
        &sb,
        "quota.json",
        format!(
            r#"{{"at":{at},"usage":{{"week_pct":42.5,"fable_pct":3}},"decision":{{"action":"drain","cap":55,"reason":"tavan aşıldı ş"}},"stopped":false}}"#
        )
        .as_bytes(),
    );
    check(&sb, QUOTA, true, "belge var");
    for body in [
        format!(
            r#"{{"at":{},"usage":{{"week_pct":7}},"decision":{{"action":"none","cap":null}},"stopped":["x"]}}"#,
            at as i64
        ),
        format!(r#"{{"at":{at},"usage":null,"decision":null,"stopped":true}}"#),
        format!(r#"{{"at":{at}}}"#),
        r#"{}"#.to_string(),
        r#"null"#.to_string(),
        format!(
            r#"{{"at":{at},"usage":{{"week_pct":"12"}},"decision":{{"reason":null,"action":"a","cap":2.0}}}}"#
        ),
        r#"{"at":0,"usage":{"week_pct":1}}"#.to_string(),
        format!(
            r#"{{"at":{},"usage":{{}},"decision":{{"reason":""}}}}"#,
            now() + 99999.0
        ),
    ] {
        put(&sb, "quota.json", body.as_bytes());
        // `stopped` liste olan gövde Python'da yazdırılır, Rust devreder
        let expect = !body.contains("[\"x\"]");
        check(&sb, QUOTA, expect, &body);
    }
    for body in [
        "[]",
        r#"{"at":"x"}"#,
        r#"{"at":[1]}"#,
        r#"{"at":1e300}"#,
        r#"{"usage":5}"#,
        r#"{"decision":"d"}"#,
        r#"{"usage":{"week_pct":[1]}}"#,
        r#"{"at":NaN}"#,
        "{bozuk",
    ] {
        put(&sb, "quota.json", body.as_bytes());
        check(&sb, QUOTA, false, body);
    }
    // ayar türü
    put(&sb, "quota.json", b"null");
    for body in [
        r#"{"steward_quota":"x"}"#,
        r#"{"steward_quota":[1]}"#,
        r#"{"steward_quota":{"a":NaN}}"#,
        r#"{"steward_quota":{"a":99999999999999999999}}"#,
    ] {
        settings(&sb, body);
        check(&sb, QUOTA, false, body);
    }
}

#[test]
fn quota_timezone() {
    let sb = Sandbox::new();
    put(
        &sb,
        "quota.json",
        format!(
            r#"{{"at":{},"usage":{{"week_pct":1}},"decision":{{"action":"x","cap":1,"reason":""}}}}"#,
            now() - 100_000.0 + 30.0
        )
        .as_bytes(),
    );
    for tz in ["Europe/Istanbul", "UTC", "America/New_York", "Asia/Kolkata"] {
        let py = sb
            .cmd(&py_cops())
            .env("TZ", tz)
            .args(QUOTA)
            .output()
            .unwrap();
        let rs = sb.cmd(&bin()).env("TZ", tz).args(QUOTA).output().unwrap();
        same(&py, &rs, tz);
        let alone = sb
            .cmd(&bin())
            .env("TZ", tz)
            .env("COPS_PY", "/yok/cops")
            .args(QUOTA)
            .output()
            .unwrap();
        same(&py, &alone, tz);
    }
}

#[test]
fn identity_env_and_other_forms_are_delegated() {
    let sb = Sandbox::new();
    put(&sb, "projects.json", project_set().as_bytes());
    for a in [
        // `-s default`/`-s iso` (tanımlı kimlik) F1'den beri Rust'ta; ayarda olmayan kimlik Python'a (tests/steward_sid.rs)
        &["steward", "-s", "nope", "cards"][..],
        &["steward", "list", "x"],
        &["steward", "li"],
        &["steward", "proj"],
        &["steward", "projects", "--phase"],
        &["steward", "projects", "--phase", "bogus"],
        &["steward", "projects", "--phase=done"],
        &["steward", "projects", "--ph", "done"],
        &["steward", "projects", "-h"],
        &["steward", "list", "-h"],
        &["steward", "cards", "-h"],
        &["steward", "quota"],
        &["steward", "quota", "status", "x"],
        &["steward", "quota", "status", "--confirm"],
        &["steward", "quota", "check"],
        &["steward", "quota", "mode", "zzz"],
        &["steward", "quota", "bogus"],
        &["steward", "quota", "-h"],
    ] {
        check(&sb, a, false, "devir");
    }
    // ortam
    for (k, v) in [
        ("COPS_STEWARD", "default"),
        ("COPS_STEWARD", "nope"),
        ("CLAUDEOPS_DB_URL", "postgres://x"),
    ] {
        for a in [LIST, PROJ, CARDS, QUOTA] {
            let mut c = sb.cmd(&bin());
            c.env("COPS_PY", "/yok/cops").env(k, v).args(a);
            assert_eq!(c.output().unwrap().status.code(), Some(125), "{k} {a:?}");
        }
    }
    // COPS_STEWARD boş = tanımsız
    for a in [LIST, PROJ] {
        let py = sb
            .cmd(&py_cops())
            .env("COPS_STEWARD", "")
            .args(a)
            .output()
            .unwrap();
        let rs = sb
            .cmd(&bin())
            .env("COPS_STEWARD", "")
            .env("COPS_PY", "/yok/cops")
            .args(a)
            .output()
            .unwrap();
        same(&py, &rs, "COPS_STEWARD boş");
    }
}

#[test]
fn corrupt_or_odd_settings_are_delegated() {
    for (name, body) in [
        ("bozuk", &b"{\"x\":"[..]),
        ("nesne olmayan", b"[1,2]"),
        ("UTF-8 değil", b"{\"x\":\"\xff\"}"),
        ("BOM", b"\xef\xbb\xbf{}"),
        ("vekil", br#"{"x":"\ud800"}"#),
    ] {
        let sb = Sandbox::new();
        fs::write(sb.state().join("settings.json"), body).unwrap();
        put(&sb, "projects.json", project_set().as_bytes());
        for a in [LIST, PROJ, CARDS, QUOTA] {
            let mut c = sb.cmd(&bin());
            c.env("COPS_PY", "/yok/cops").args(a);
            assert_eq!(c.output().unwrap().status.code(), Some(125), "{name} {a:?}");
        }
    }
}

fn db_write(sb: &Sandbox, expr: &str, json: &str) {
    let code = format!(
        "import json,sys\nfrom claudeops import steward as sw\nsw._save_json({expr}, json.loads(sys.argv[1]))\n"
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
fn db_and_dual_modes() {
    let sb = Sandbox::new();
    settings(
        &sb,
        r#"{"store_backend":"db","stewards":{"iso":{"enabled":"on"}}}"#,
    );
    db_write(&sb, "sw.PROJECTS_JSON", &project_set());
    db_write(&sb, "sw.card_path('cops')", &card("DB kartı ş", ""));
    db_write(
        &sb,
        "sw.card_path('makale')",
        &card("DB makale", ",\"stale\":true"),
    );
    all(&sb, "db (dosya=ayna)", true);
    check(&sb, &["steward", "cards", "cops"], true, "db kart adı");
    // dosya aynası farklı: doğruluk kaynağı DB
    put(
        &sb,
        "projects.json",
        br#"{"yalniz-dosya":{"goal":"dosya"}}"#,
    );
    put(&sb, "cards/cops.json", card("DOSYA", "").as_bytes());
    all(&sb, "db (dosya farklı)", true);
    check(
        &sb,
        &["steward", "cards", "cops"],
        true,
        "db kart adı farklı dosya",
    );
    // dosya bozuk
    put(&sb, "projects.json", b"{bozuk");
    all(&sb, "db (dosya bozuk)", true);
    // dosya yok: kart listesi dosya listesinden gelir
    fs::remove_file(sdir(&sb).join("projects.json")).unwrap();
    all(&sb, "db (dosya yok)", true);
    // kimlik projesi (db_ready dışı: dosyadan)
    put(&sb, "stewards/iso/projects.json", br#"{"a":{}}"#);
    check(&sb, LIST, true, "db + kimlik dosyası");
    for mode in ["dual", "files", "bogus"] {
        let sb = Sandbox::new();
        settings(&sb, &format!(r#"{{"store_backend":"{mode}"}}"#));
        put(&sb, "projects.json", project_set().as_bytes());
        put(&sb, "cards/cops.json", card("x", "").as_bytes());
        all(&sb, mode, true);
    }
    // dual + bozuk ayna: Python kanıt yedeği alır, Rust devreder
    let sb = Sandbox::new();
    settings(&sb, r#"{"store_backend":"dual"}"#);
    put(&sb, "projects.json", b"{bozuk");
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(PROJ);
    assert_eq!(c.output().unwrap().status.code(), Some(125));
}

#[test]
fn read_modes_run_without_python_and_write_nothing() {
    let sb = Sandbox::new();
    settings(&sb, r#"{"stewards":{"iso":{"label":"i"}}}"#);
    put(
        &sb,
        "projects.json",
        br#"{"a":{"phase":"planned","goal":"g","priority":2,"cadence_minutes":30,"only_task":true}}"#,
    );
    put(
        &sb,
        "cards/b.json",
        br#"{"next_step":"sonra","updated_at":0}"#,
    );
    let before = snapshot(&sb.state());
    let run = |args: &[&str]| {
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(args);
        let o = c.output().unwrap();
        (
            o.status.code(),
            String::from_utf8(o.stdout).unwrap(),
            o.stderr.is_empty(),
        )
    };
    assert_eq!(
        run(PROJ).1,
        "NAME                    PHASE      P   CAD  VISIT  NEXT / GOAL\na                       planned    2    30      -  [yalnız görev] g\n"
    );
    assert_eq!(
        run(CARDS).1,
        "NAME                      AGE        NEXT STEP\nb                           -        sonra\n\nkartı olmayan aktif proje: 1 (a)\n"
    );
    assert_eq!(run(&["steward", "cards", "yok"]).0, Some(1));
    assert_eq!(
        run(QUOTA).1,
        "kota bekçisi: ayar yok (mode=off)\nson okuma yok (servis henüz okumadı)\n"
    );
    assert_eq!(before, snapshot(&sb.state()));
}
