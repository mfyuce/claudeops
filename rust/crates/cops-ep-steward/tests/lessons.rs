//! G7 dilim 48: `GET /api/steward/review/lessons` ile GERÇEK `web_steward.http_get` -> `http_review_lessons` paritesi
//! (files/dual/db; saat sabit: senaryo `now`). Python kehanetinde `ucli-lessons.md` dosyaları, `state.json`lar ve ayar gerçek;
//! Rust aynı dizini salt okur. Kehanet: `ORACLE_PY` (main'in `py/`si) ya da bu ağaçın `py/`si.
mod common;
use common::plus::{assert_defers, assert_plus};
use common::*;
use cops_ep_steward::getplus::PlusEndpoint::{self, Lessons};
use cops_ep_steward::Endpoint;
use cops_state::{Backend, Json};

const SETTINGS: &str = r#"{
 "steward": {"lessons_project": "cli"},
 "stewards": {
  "iso": {"label": "Isolasyon", "enabled": "on", "lessons_project": "Zeta"},
  "rev": {"role": "reviewer"},
  "revb": {"role": " reviewer "},
  "revc": {"role": "reviewer"},
  "revd": {"role": "reviewer"},
  "num": {"role": 5, "lessons_project": "off"},
  "Bad": {"role": "reviewer"},
  "degnekcix": {"role": "reviewer"}
 }}"#;

fn lines(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// `rev` dosyası: yinelenen imza, Unicode rakam/boşluk, `\x1c`, geçersiz UTF-8, CR/CRLF/U+2028/U+0085 satır sonları.
fn rev_file() -> Vec<u8> {
    lines(&[
        "# Dersler\n".as_bytes(),
        "- [otomatik] 2026-11-08 10:00 proje=ncs model=glm-5.3 durum=error hata=zaman aşımı 305 s\n".as_bytes(),
        "- [otomatik] 2026-11-09T11:30:59  proje=vrk model=glm-5.3 durum=error hata=zaman aşımı 9 s\r\n".as_bytes(),
        "- [otomatik] 2026-11-10 09:00 proje=ncs model=glm-5.4 durum=error hata=bütçe 50\r".as_bytes(),
        "   - [otomatik] 2026-11-10 09:01 proje=ncs model=x durum=ok\n".as_bytes(),
        "- elle not\n- [otomatik]\n- [otomatik] x\n".as_bytes(),
        "- [otomatik] 2026-11-11 10:00:30\u{1c}proje=foo model=q hata=a 1\n".as_bytes(),
        "- [otomatik] 2026-11-11 10:00:31\u{1f}proje=foo\u{1f}model=q\u{1f}hata=a 1\n".as_bytes(),
        "- [otomatik] 2026-11-18 10:00 proje=ar model=m hata=34 s\n- [otomatik] 2026-11-18 10:01 proje=u hata=12 x\n".as_bytes(),
        "- [otomatik] 2026-11-17 10:00:31\u{1f}proje=zed\u{1f}model=w\n- [otomatik] 2026-11-17 10:00:32 proje=zed model=w\n".as_bytes(),
        "- [otomatik] 2026-11-16 10:00 alpha model=x hata=1\n- [otomatik] 2026-11-16 10:01 beta model=x hata=1\n- [otomatik] 2026-11-16 10:02 gamma\u{1f}model=x hata=1\n".as_bytes(),
        "- [otomatik] \u{662}\u{660}\u{662}\u{666}-11-12 10:00 proje=ar model=m hata=\u{663}\u{664} s\n".as_bytes(),
        "- [otomatik] 2026-11-12 10:00 proje= model=n\n".as_bytes(),
        "- [otomatik] 2026-11-12 10:00:00:ab x\n".as_bytes(),
        "- [otomatik] 2026-11-13 10:00:12x z\n".as_bytes(),
        "- [otomatik] proje=zz model=a hata=12 34ab56\n".as_bytes(),
        "- [otomatik] önce\u{2028}- [otomatik] sepsplit\u{85}- [otomatik] nel\u{b}- [otomatik] vt\n".as_bytes(),
        "- [otomatik] çğış İI hata=\u{663} 7\n".as_bytes(),
        "- [otomatik] 2026-11-14 10:00 proje=a\u{a0}b model=nb hata=5\n".as_bytes(),
        "- [otomatik] 2026-11-14  10:00 proje=a  b  c  model=sp   hata=5\n".as_bytes(),
        b"- [otomatik] bozuk \xff\xfe bayt \xe2\x82 \xed\xa0\x80 \xc0\xaf son\n",
        "- [otomatik] 2026-11-15 10:00 proje=u hata=\u{ff11}\u{ff12} x\n".as_bytes(),
    ])
}

fn revb_file() -> Vec<u8> {
    lines(&[
        // `rev` dosyasındaki satırın aynısı (özet tekrarı tek) ve boşluk farklı olanı (özet aynı)
        "- [otomatik] 2026-11-10 09:00 proje=ncs model=glm-5.4 durum=error hata=bütçe 50\n".as_bytes(),
        "- [otomatik]   2026-11-08   10:00 proje=ncs model=glm-5.3 durum=error hata=zaman  aşımı  305  s\n".as_bytes(),
        "- [otomatik] 2026-12-01 08:00 proje=qq model=kimi durum=timeout hata=yok\n".as_bytes(),
        "- [otomatik] 2026-12-02 08:00 proje=qq model=kimi durum=timeout hata=yok 99\n".as_bytes(),
    ])
}

fn world(e: &Env, settings: &str) {
    e.write("settings.json", settings);
    e.write("steward/stewards/rev/ucli-lessons.md", rev_file());
    e.write("steward/stewards/revb/ucli-lessons.md", revb_file());
    // dosya yerine dizin: OSError, atlanır
    std::fs::create_dir_all(e.state.join("steward/stewards/revc/ucli-lessons.md")).unwrap();
    std::fs::create_dir_all(e.state.join("steward/stewards/revd")).unwrap();
    // reviewer olmayan kimlikteki dosya okunmaz
    e.write(
        "steward/stewards/iso/ucli-lessons.md",
        "- [otomatik] 2026-01-01 10:00 proje=iso model=iso hata=1\n",
    );
    e.write(
        "steward/ucli-lessons.md",
        "- [otomatik] 2026-01-01 10:00 proje=def model=def hata=1\n",
    );
}

fn query(e: &Env, b: Backend, q: &str, now: f64) -> Json {
    let scn = Json::parse(&format!("{{\"now\": {now}}}")).unwrap();
    let out = assert_plus(e, b, &[(Lessons, q, &scn)]);
    Json::parse(&out[0]).unwrap()
}

fn ids_of(j: &Json) -> Vec<String> {
    j.get("lessons")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .map(|l| l.get("id").and_then(Json::as_str).unwrap().to_string())
        .collect()
}

const NOW: f64 = 1_700_100_000.5;

/// Her durum: pending, failed, sent, stale, done (onaylı / yinelenen imza), eksik alanlı onay, sayaç türleri.
fn write_states(e: &Env, ids: &[String]) {
    let i = |n: usize| ids[n].as_str();
    e.write(
        "steward/state.json",
        format!(
            r#"{{"lessons_sent": ["{a}", "{c}", "{h}", "{j}", 5, null, "yabanci"],
 "lessons_sent_at": {{"{a}": 1699900000.0, "{c}": {recent}, "{h}": "1699000000", "{j}": 0, "{k}": 7}},
 "lessons_fail": {{"{d}": "5", "{e}": 4, "{k}": 0}},
 "lessons_done": {{"{f}": {{"at": 1700000100.5, "status": "fixed", "note": "tamam", "session": "s1"}}}}}}"#,
            a = i(0),
            c = i(2),
            h = i(7),
            j = i(8),
            d = i(3),
            e = i(4),
            f = i(5),
            k = i(9),
            recent = NOW - 60.0
        ),
    );
    e.write(
        "steward/stewards/iso/state.json",
        format!(
            r#"{{"lessons_sent": {{"{c}": 1, "{b}": 2}},
 "lessons_fail": {{"{d}": 2.9, "{e}": true, "{l}": " 3 "}},
 "lessons_done": {{"{g}": {{"status": "todo"}}, "{m}": {{"at": null, "status": "no-action", "note": "n", "session": "x"}}, "{f}": {{"status": "tbd"}}}},
 "lessons_sent_at": {{"{b}": {recent}}}}}"#,
            b = i(1),
            c = i(2),
            d = i(3),
            e = i(4),
            f = i(5),
            g = i(6),
            l = i(10),
            m = i(11),
            recent = NOW - 87000.5
        ),
    );
    e.write(
        "steward/stewards/rev/state.json",
        r#"{"lessons_sent": [], "lessons_done": {}}"#,
    );
    e.write("steward/stewards/num/state.json", "[1, 2]");
}

fn all_backends(settings: &str, f: impl Fn(&Env, Backend)) {
    for b in BACKENDS {
        let e = env(b);
        world(&e, settings);
        f(&e, b);
    }
}

#[test]
fn lessons_rows_and_statuses() {
    all_backends(SETTINGS, |e, b| {
        // durumsuz: hepsi pending (yinelenen imzalılar done/duplicate)
        let first = query(e, b, "steward=rev", NOW);
        let ids = ids_of(&first);
        assert!(ids.len() >= 14, "ders sayısı: {}", ids.len());
        assert!(first.get("target").and_then(Json::as_str) == Some("Zeta"));
        write_states(e, &ids);
        for q in [
            "steward=rev",
            "steward=revb",
            "steward=revc",
            "steward=revd",
        ] {
            let r = query(e, b, q, NOW);
            assert_eq!(r.get("ok"), Some(&Json::Bool(true)), "{q}");
        }
        // statü kümesi gerçekten çeşitli (Python çıktısından)
        let r = query(e, b, "steward=rev", NOW);
        let st: Vec<String> = r
            .get("lessons")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .map(|l| l.get("status").and_then(Json::as_str).unwrap().to_string())
            .collect();
        for want in ["pending", "failed", "sent", "stale", "done"] {
            assert!(st.iter().any(|s| s == want), "{want} yok: {st:?}");
        }
        // saat: `stale` eşiği (24 sa) iki yandan
        for now in [
            NOW,
            NOW + 1.0,
            NOW - 100000.0,
            1_699_086_399.9,
            1_699_086_400.0,
            1_699_086_400.1,
            0.0,
            1e12,
        ] {
            query(e, b, "steward=rev", now);
        }
    });
}

#[test]
fn not_reviewer_and_unknown_steward() {
    all_backends(SETTINGS, |e, b| {
        let none = Json::parse(r#"{"now": 1700000000.0}"#).unwrap();
        let out = assert_plus(
            e,
            b,
            &[
                (Lessons, "", &none),
                (Lessons, "steward=default", &none),
                (Lessons, "steward=iso", &none),
                (Lessons, "steward=num", &none),
                (Lessons, "steward=%20rev%20", &none),
                (Lessons, "steward=rev&steward=iso", &none),
                (Lessons, "steward=revb", &none),
            ],
        );
        assert!(out[0].contains("steward default is not a reviewer"));
        assert!(out[2].contains("steward iso is not a reviewer"));
        // bilinmeyen/geçersiz kimlik: Python `unknown steward`
        for q in [
            "steward=yok",
            "steward=Bad",
            "steward=degnekcix",
            "steward=a-b",
            "steward=%C3%A7",
        ] {
            assert_defers(e, b, Lessons, q, &none);
        }
    });
}

#[test]
fn target_project_variants() {
    let cases: &[(&str, &str)] = &[
        // (iso.lessons_project, steward.lessons_project) -> hedef = sıralı en küçük kapalı olmayan
        (r#""Zeta""#, r#""cli""#),
        (r#""OFF""#, r#""cli""#),
        (r#""off""#, r#""off""#),
        (r#"" None ""#, r#""-""#),
        (r#""kapalı""#, r#""KAPALI""#),
        (r#""Kapalı""#, r#""aaa""#),
        (r#"5"#, r#""cli""#),
        (r#"true"#, r#""cli""#),
        (r#"null"#, r#""cli""#),
        (r#"["a"]"#, r#""cli""#),
        (r#""""#, r#""İstanbul""#),
        (r#""ı""#, r#""I""#),
        (r#"" pad ""#, r#""pad""#),
    ];
    for (iso, def) in cases {
        let settings = format!(
            r#"{{"steward": {{"lessons_project": {def}}},
 "stewards": {{"iso": {{"lessons_project": {iso}}}, "rev": {{"role": "reviewer"}}, "zz": {{"lessons_project": "off"}}}}}}"#
        );
        all_backends(&settings, |e, b| {
            query(e, b, "steward=rev", NOW);
        });
    }
    // her kimlik kapalı: hedef ""
    let off = r#"{"steward": {"lessons_project": "off"}, "stewards": {"rev": {"role": "reviewer", "lessons_project": "-"}}}"#;
    all_backends(off, |e, b| {
        let r = query(e, b, "steward=rev", NOW);
        assert_eq!(r.get("target").and_then(Json::as_str), Some(""));
    });
}

#[test]
fn reviewer_set_and_files() {
    // reviewer yok olan ayar, ayar dosyası yok, dosya izinsiz/yok
    for b in BACKENDS {
        let e = env(b);
        e.write(
            "settings.json",
            r#"{"stewards": {"rev": {"role": "reviewer"}}}"#,
        );
        query(&e, b, "steward=rev", NOW); // hiç ders dosyası yok
        e.write("steward/stewards/rev/ucli-lessons.md", "");
        query(&e, b, "steward=rev", NOW);
        e.write(
            "steward/stewards/rev/ucli-lessons.md",
            "\u{feff}- [otomatik] bom\n- [otomatik] 2026-01-01 10:00 proje=a\n",
        );
        query(&e, b, "steward=rev", NOW);
        e.write("steward/stewards/rev/ucli-lessons.md", b"\xff\xff\xff");
        query(&e, b, "steward=rev", NOW);
    }
    // aynı satır iki dosyada, çok sayıda ders
    for b in BACKENDS {
        let e = env(b);
        world(&e, SETTINGS);
        let many: String = (0..260)
            .map(|n| {
                format!(
                    "- [otomatik] 2026-11-{:02} 10:{:02} proje=p{n} model=m{} hata=x{n}\n",
                    1 + n % 28,
                    n % 60,
                    n % 7
                )
            })
            .collect();
        e.write("steward/stewards/revc/ucli-lessons.md.bak", &many);
        e.write("steward/stewards/revd/ucli-lessons.md", &many);
        query(&e, b, "steward=rev", NOW);
    }
}

#[test]
fn passes_to_python_when_unsure() {
    let none = Json::parse(&format!("{{\"now\": {NOW}}}")).unwrap();
    let cases: &[(&str, &str)] = &[
        // bozuk durum belgesi (Python kanıt yedeği yazar)
        ("steward/state.json", "{"),
        ("steward/stewards/iso/state.json", "[1"),
        // Python'un TypeError/ValueError verdiği ya da farklı yazdığı türler
        ("steward/state.json", r#"{"lessons_sent": 5}"#),
        ("steward/state.json", r#"{"lessons_sent": [[1]]}"#),
        ("steward/state.json", r#"{"lessons_sent": [{"a": 1}]}"#),
        ("steward/state.json", r#"{"lessons_sent": true}"#),
        ("steward/state.json", r#"{"lessons_sent_at": "x"}"#),
        ("steward/state.json", r#"{"lessons_sent_at": [["a", 1]]}"#),
        ("steward/state.json", r#"{"lessons_sent_at": 3}"#),
        ("steward/state.json", r#"{"lessons_fail": [1]}"#),
        ("steward/state.json", r#"{"lessons_fail": "ab"}"#),
        ("steward/state.json", r#"{"lessons_fail": {"h": "abc"}}"#),
        ("steward/state.json", r#"{"lessons_fail": {"h": [1]}}"#),
        ("steward/state.json", r#"{"lessons_fail": {"h": {"a": 1}}}"#),
        ("steward/state.json", r#"{"lessons_fail": {"h": 1e400}}"#),
        (
            "steward/state.json",
            r#"{"lessons_fail": {"h": 99999999999999999999}}"#,
        ),
        ("steward/state.json", r#"{"lessons_done": ["x"]}"#),
        ("steward/state.json", r#"{"lessons_done": 7}"#),
        ("steward/state.json", r#"{"lessons_sent_at": {"h": 1e999}}"#),
    ];
    for b in BACKENDS {
        for (file, body) in cases {
            let e = env(b);
            world(&e, SETTINGS);
            e.write(file, body);
            assert_defers(&e, b, Lessons, "steward=rev", &none);
        }
        // ders kimliğine bağlı bozuk değerler
        let e = env(b);
        world(&e, SETTINGS);
        let ids = ids_of(&query(&e, b, "steward=rev", NOW));
        let h = &ids[0];
        for (what, body) in [
            (
                "onay kaydı doğru ama sözlük değil (dize)",
                format!(r#"{{"lessons_done": {{"{h}": "x"}}}}"#),
            ),
            (
                "onay kaydı sayı",
                format!(r#"{{"lessons_done": {{"{h}": 5}}}}"#),
            ),
            (
                "onay kaydı liste",
                format!(r#"{{"lessons_done": {{"{h}": [1]}}}}"#),
            ),
            (
                "gönderilmiş + zaman dize değil sayı",
                format!(r#"{{"lessons_sent": ["{h}"], "lessons_sent_at": {{"{h}": [1]}}}}"#),
            ),
            (
                "gönderilmiş + zaman çözülemez dize",
                format!(r#"{{"lessons_sent": ["{h}"], "lessons_sent_at": {{"{h}": "abc"}}}}"#),
            ),
            (
                "gönderilmiş + zaman sözlük",
                format!(r#"{{"lessons_sent": ["{h}"], "lessons_sent_at": {{"{h}": {{"a": 1}}}}}}"#),
            ),
        ] {
            e.write("steward/state.json", body);
            let r = common::plus::rust_plus(&e, b, Lessons, "steward=rev", &none);
            assert_eq!(r, None, "{what}");
        }
        // aynı bozuk zaman ama ders gönderilmemiş: Python hesaplamaz, Rust da yanıtlar
        e.write(
            "steward/state.json",
            format!(r#"{{"lessons_sent_at": {{"{h}": "abc"}}}}"#),
        );
        query(&e, b, "steward=rev", NOW);
        // gönderilmemiş ders için sözlük olmayan zaman da dokunulmaz
        e.write(
            "steward/state.json",
            format!(r#"{{"lessons_sent_at": {{"{h}": [1]}}, "lessons_fail": {{"{h}": 0}}}}"#),
        );
        query(&e, b, "steward=rev", NOW);
        // `lessons_sent` dize/sözlük: Python çalışır, Rust aynı yanıtı verir
        e.write(
            "steward/state.json",
            format!(r#"{{"lessons_sent": "{h}"}}"#),
        );
        query(&e, b, "steward=rev", NOW);
        e.write(
            "steward/state.json",
            format!(r#"{{"lessons_sent": {{"{h}": 1}}}}"#),
        );
        query(&e, b, "steward=rev", NOW);
        // geçersiz ayar dosyası
        e.write("settings.json", "{");
        assert_defers(&e, b, Lessons, "steward=rev", &none);
    }
}

#[test]
fn endpoint_paths_are_unique_and_disjoint() {
    let plus: Vec<&str> = PlusEndpoint::ALL.iter().map(|e| e.path()).collect();
    let file: Vec<&str> = Endpoint::ALL.iter().map(|e| e.path()).collect();
    for (i, p) in plus.iter().enumerate() {
        assert!(!plus[..i].contains(p), "yinelenen yol {p}");
        assert!(!file.contains(p), "Endpoint ile çakışan yol {p}");
    }
    assert!(plus.contains(&"/api/steward/review/lessons"));
}
