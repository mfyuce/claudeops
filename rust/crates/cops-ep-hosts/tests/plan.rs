//! `Endpoint::plan` (docs/rs-ep-hosts.md §3): her uçta Python'un uzağa gönderdiği AÇIK sorgu, dedup, sonradan işlem ve yerel
//! 400'ler. Beklenenler web.py `do_GET` uzak dallarından elle; uç listesi ve `path_required` metni Python kaynağından okunur.
use cops_ep_hosts::plan::{path_required_text, tag_instances};
use cops_ep_hosts::{Endpoint, Plan, Post};
use cops_state::Json;

fn kv(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn ok(ep: Endpoint, q: &str) -> Plan {
    ep.plan(q).unwrap_or_else(|e| panic!("{ep:?} {q}: {e:?}"))
}

fn err_code(ep: Endpoint, q: &str) -> (String, String) {
    let e = ep.plan(q).expect_err(q);
    let Json::Object(m) = e else { panic!() };
    let s = |k: &str| match m.get(k) {
        Some(Json::Str(s)) => s.clone(),
        o => panic!("{k}: {o:?}"),
    };
    assert_eq!(m.get("ok"), Some(&Json::Bool(false)));
    (s("code"), s("error"))
}

#[test]
fn simple_reads() {
    use Endpoint::*;
    let p = ok(CliStatus, "host=y&lang=en&x=1");
    assert_eq!(
        (p.query, p.dedup, p.post),
        (kv(&[("lang", "en")]), true, Post::None)
    );
    // lang yalnız tam "en"
    assert_eq!(ok(CliStatus, "host=y&lang=EN").query, kv(&[("lang", "tr")]));
    let p = ok(Instances, "host=y");
    assert_eq!(
        (p.query, p.dedup, p.post),
        (kv(&[("lang", "tr")]), true, Post::TagInstances)
    );
    for ep in [UcliChecks, SessionGraphical] {
        let p = ok(ep, "host=y&name=a&lang=en");
        assert_eq!((p.query, p.dedup), (vec![], false), "{ep:?}");
    }
    // checks-mode: ad KIRPILMAZ, boş da gider
    assert_eq!(
        ok(UcliChecksMode, "host=y&name=+a+").query,
        kv(&[("name", " a ")])
    );
    assert_eq!(ok(UcliChecksMode, "host=y").query, kv(&[("name", "")]));
    assert!(!ok(UcliChecksMode, "host=y").dedup);
    // metrics: yalnız dolu olanlar, sabit sırayla; boş değer yok sayılır (parse_qs)
    for ep in [UcliMetrics, UcliMetricsSessions] {
        assert_eq!(
            ok(ep, "limit=5&host=y&since=&name=n&junk=1").query,
            kv(&[("name", "n"), ("limit", "5")])
        );
    }
    assert_eq!(
        ok(UcliCompare, "host=y&since=9&name=n").query,
        kv(&[("since", "9")])
    );
    assert_eq!(ok(UcliCompare, "host=y").query, vec![]);
    // facts: virgülle böl, kırp, boşları at
    assert_eq!(
        ok(SessionFacts, "host=y&names=+a+,,b,%20").query,
        kv(&[("names", "a,b")])
    );
    assert_eq!(ok(SessionFacts, "host=y").query, kv(&[("names", "")]));
}

#[test]
fn term_output_query_and_lite() {
    use Endpoint::TermOutput;
    let p = ok(TermOutput, "host=y&name=+s+&lite=1&viewport=1&lang=en");
    assert_eq!(
        (p.query, p.dedup, p.post),
        (
            kv(&[
                ("name", "s"),
                ("lang", "en"),
                ("lite", "1"),
                ("viewport", "1")
            ]),
            true,
            Post::Lite
        )
    );
    let p = ok(TermOutput, "host=y&name=s&lite=true");
    assert_eq!(
        (p.query, p.post),
        (kv(&[("name", "s"), ("lang", "tr")]), Post::None)
    );
    assert_eq!(
        err_code(TermOutput, "host=y&name=%20&lang=en"),
        ("name_required".into(), "name is required".into())
    );
}

#[test]
fn history_and_chat_numbers_like_python_int() {
    use Endpoint::*;
    assert_eq!(
        ok(TermHistory, "host=y&name=s&start=+-0010&end=1_000").query,
        kv(&[
            ("name", "s"),
            ("lang", "tr"),
            ("start", "-10"),
            ("end", "1000")
        ])
    );
    assert_eq!(
        err_code(TermHistory, "host=y&name=s&start=x&end=1"),
        ("invalid_range".into(), "geçersiz satır aralığı".into())
    );
    assert_eq!(
        err_code(TermHistory, "host=y&start=1&end=1").0,
        "name_required"
    );
    let p = ok(TermChat, "host=y&name=s&mode=full&since=7");
    assert_eq!(
        (p.query, p.dedup),
        (
            kv(&[
                ("name", "s"),
                ("lang", "tr"),
                ("mode", "full"),
                ("since", "7")
            ]),
            false
        )
    );
    // since hatalı/yok = 0; mode yalnız tam "full"
    assert_eq!(
        ok(TermChat, "host=y&name=s&mode=FULL&since=abc").query,
        kv(&[
            ("name", "s"),
            ("lang", "tr"),
            ("mode", "last"),
            ("since", "0")
        ])
    );
    assert_eq!(
        ok(TermChat, "host=y&name=s").query[3],
        ("since".into(), "0".into())
    );
    assert_eq!(err_code(TermChat, "host=y&since=1").0, "name_required");
}

#[test]
fn files() {
    use Endpoint::*;
    assert_eq!(
        ok(FilesList, "host=y&name=s&path=+d+").query,
        kv(&[("name", "s"), ("lang", "tr"), ("path", "d")])
    );
    assert_eq!(
        ok(FilesList, "host=y&name=s&path=%20").query,
        kv(&[("name", "s"), ("lang", "tr")])
    );
    for ep in [FilesRead, FilesDownload] {
        let p = ok(ep, "host=y&name=s&path=a/b&lang=en");
        assert_eq!(
            p.query,
            kv(&[("name", "s"), ("lang", "en"), ("path", "a/b")])
        );
        assert_eq!(err_code(ep, "host=y&path=x").0, "name_required");
        assert_eq!(
            err_code(ep, "host=y&name=s&lang=en"),
            ("path_required".into(), "path is required".into())
        );
    }
    assert!(!ok(FilesRead, "name=s&path=p").dedup);
    assert!(Endpoint::FilesDownload.raw());
}

#[test]
fn instances_are_tagged_with_the_request_host() {
    let mut v = Json::parse(
        r#"{"ok": true, "instances": [{"name": "a", "host": "local"}, {"name": "b"}, 3]}"#,
    )
    .unwrap();
    tag_instances(&mut v, "node_b");
    assert_eq!(
        cops_ep_state::pyjson::dumps(&v),
        r#"{"ok": true, "instances": [{"name": "a", "host": "node_b"}, {"name": "b", "host": "node_b"}, 3]}"#
    );
    for s in [r#"{"instances": {"a": 1}}"#, r#"{"ok": false}"#, "[1]"] {
        let mut v = Json::parse(s).unwrap();
        let before = v.clone();
        tag_instances(&mut v, "y");
        assert_eq!(v, before, "{s}");
    }
}

fn py(rel: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py/claudeops")
        .join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Python `GET_HOST_ROUTED_PATHS` + `FILE_DOWNLOAD_PATH` = `Endpoint::ALL` (Python'a uç eklenirse burası kırmızı).
#[test]
fn endpoint_list_matches_python_source() {
    let src = py("commands/web_hosts.py");
    let start = src
        .find("GET_HOST_ROUTED_PATHS = {")
        .expect("GET_HOST_ROUTED_PATHS");
    let end = start + src[start..].find('}').unwrap();
    let mut py_paths: Vec<String> = src[start..end]
        .split('"')
        .filter(|s| s.starts_with("/api/"))
        .map(str::to_string)
        .collect();
    assert!(src.contains("FILE_DOWNLOAD_PATH = \"/api/files/download\""));
    py_paths.push("/api/files/download".into());
    py_paths.sort();
    let mut rs: Vec<String> = Endpoint::ALL.iter().map(|e| e.path().to_string()).collect();
    rs.sort();
    assert_eq!(rs, py_paths);
    // cops-hosts listesiyle de aynı
    let mut hosts: Vec<String> = cops_hosts::consts::GET_HOST_ROUTED_PATHS
        .iter()
        .map(|s| s.to_string())
        .chain([cops_hosts::consts::FILE_DOWNLOAD_PATH.to_string()])
        .collect();
    hosts.sort();
    assert_eq!(rs, hosts);
}

#[test]
fn path_required_text_matches_python() {
    let src = py("commands/web.py");
    for (en, lang) in [(false, "tr"), (true, "en")] {
        let needle = format!("\"{lang}\": \"{}\"", path_required_text(en));
        let line = src
            .lines()
            .find(|l| l.contains("\"path_required\": {"))
            .expect("path_required");
        assert!(line.contains(&needle), "{line} / {needle}");
    }
}

/// Python'un yerelde KONTROL ETTİĞİ uçlar dışında hiçbir uç 400 üretmez (uzak hep sorulur).
#[test]
fn no_local_validation_elsewhere() {
    use Endpoint::*;
    for ep in [
        CliStatus,
        UcliChecksMode,
        UcliChecks,
        UcliMetrics,
        UcliMetricsSessions,
        UcliCompare,
        Instances,
        SessionGraphical,
        SessionFacts,
    ] {
        assert!(ep.plan("").is_ok(), "{ep:?}");
    }
}
