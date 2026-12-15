//! `steward [-s SID] jobs ack ID [--service S]`: Rust <-> Python PARİTE: stdout, çıkış kodu ve `jobs.json` BAYTI (`delivered_at` zaman
//! damgası maskelenir). İki ayrı yalıtık durum dizini (Python / Rust), aynı kurulum.
mod common;
use common::{bin, py_cops, Sandbox};
use std::fs;

const JOBS: &str = r#"[
 {"id":"j1","service":"varaka","state":"running","project":"cops","kind":"embed","created_at":1.5},
 {"id":2,"service":"varaka","state":"done","project":"kitap","kind":"sql_readonly","created_at":1.5,"attempts":3},
 {"id":3,"service":"varaka","state":"done","delivered":true,"delivered_at":5.0,"created_at":1.5},
 {"id":4,"service":"varaka","state":"awaiting_approval","project":"şç","created_at":1.5},
 {"id":6,"service":"baska","state":"retrying","created_at":1.5},
 {"id":7,"state":"failed","attempts":5,"project":"x","kind":"y"},
 {"id":"uzun-kimlik","service":"varaka-uzun","state":"cancelled","project":"ş"},
 "nesne degil",
 {"id":"j1","service":"baska","state":"lost","created_at":1.5},
 {"id":8,"service":"varaka","state":"done"},
 {"id":8,"service":"baska","state":"done"},
 {"id":9,"service":"varaka"}
]"#;

fn setup(sb: &Sandbox, jobs: Option<&str>) {
    let st = sb.state();
    fs::write(
        st.join("settings.json"),
        r#"{"stewards":{"iso":{"label":"İzo","mode":"observe"}}}"#,
    )
    .unwrap();
    for d in ["steward", "steward/stewards/iso"] {
        fs::create_dir_all(st.join(d)).unwrap();
        if let Some(j) = jobs {
            fs::write(st.join(d).join("jobs.json"), j).unwrap();
        }
    }
}

fn mask(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find("\"delivered_at\":") {
        let (a, b) = rest.split_at(i + "\"delivered_at\":".len());
        out.push_str(a);
        let end = b.find([',', '\n', '}']).unwrap_or(b.len());
        // eski değer 5.0 (kurulumdaki) ile yeni damga ayırt edilsin
        out.push_str(if b[..end].trim() == "5.0" {
            " OLD"
        } else {
            " NOW"
        });
        rest = &b[end..];
    }
    out.push_str(rest);
    out
}

fn go(jobs: Option<&str>, args: &[&str]) -> (Option<i32>, String, String, String) {
    let (pys, rss) = (Sandbox::new(), Sandbox::new());
    setup(&pys, jobs);
    setup(&rss, jobs);
    let mut a = vec!["steward"];
    a.extend_from_slice(args);
    let py = pys.run(&py_cops(), &a);
    let mut c = rss.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(&a);
    let rs = c.output().unwrap();
    let obs = |sb: &Sandbox, o: &std::process::Output| {
        let sub = if args.contains(&"iso") {
            "steward/stewards/iso"
        } else {
            "steward"
        };
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            mask(&fs::read_to_string(sb.state().join(sub).join("jobs.json")).unwrap_or_default()),
        )
    };
    let (p, r) = (obs(&pys, &py), obs(&rss, &rs));
    assert_eq!(p, r, "{args:?}");
    p
}

#[test]
fn ack_parity() {
    for args in [
        &["jobs", "ack", "2"][..],
        &["jobs", "ack", "2", "--service", "varaka"],
        &["jobs", "ack", "--service", "varaka", "3"],
        &["jobs", "ack", "7"],
        &["jobs", "ack", "uzun-kimlik"],
        &["jobs", "ack", "j1"],
        &["jobs", "ack", "j1", "--service", "baska"],
        &["jobs", "ack", "j1", "--service", "varaka"],
        &["jobs", "ack", "4"],
        &["jobs", "ack", "6"],
        &["jobs", "ack", "9"],
        &["jobs", "ack", "8", "--service", "baska"],
        &["jobs", "ack", "8"],
        &["jobs", "ack", "yok"],
        &["jobs", "ack", "2", "--service", "yok"],
        &["-s", "iso", "jobs", "ack", "2"],
    ] {
        go(Some(JOBS), args);
    }
    go(None, &["jobs", "ack", "1"]);
    go(Some("[]"), &["jobs", "ack", "1"]);
    // gerçekten yazdı
    let (_, out, _, file) = go(Some(JOBS), &["jobs", "ack", "2"]);
    assert_eq!(out, "✓ iş varaka#2 iletildi sayıldı (yerel işaret)\n");
    assert!(file.contains("\"delivered\": true"), "{file}");
    assert!(file.contains("NOW"), "{file}");
    assert!(!file.contains("nesne degil"), "nesne olmayan öğe düşer");
}

#[test]
fn ack_delegated() {
    for (jobs, args) in [
        (Some("{bozuk"), &["jobs", "ack", "1"][..]),
        (Some(JOBS), &["jobs", "ack"]),
        (Some(JOBS), &["jobs", "ack", "1", "--service"]),
        (Some(JOBS), &["jobs", "ack", "1", "--service=v"]),
        (Some(JOBS), &["jobs", "ack", "1", "2"]),
    ] {
        let sb = Sandbox::new();
        setup(&sb, jobs);
        let before = fs::read(sb.state().join("steward/jobs.json")).unwrap();
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").arg("steward").args(args);
        assert_eq!(c.output().unwrap().status.code(), Some(125), "{args:?}");
        assert_eq!(
            before,
            fs::read(sb.state().join("steward/jobs.json")).unwrap()
        );
    }
}
