//! D+ `skip` için salt okur oturum çözücüsü: `resolver::resolved_local_name` ile `web_steward._resolved_local_name` paritesi
//! (canlı oturum listesi `_scan` yerine verilir). Aynı durum dizini, birden çok `(kimlik, ad, canlı)` sorgusu; dizine YAZMAZ.
mod common;
use common::*;
use cops_ep_steward::resolver::resolved_local_name;
use cops_state::{Backend, Json, StateDocs};

struct World {
    name: &'static str,
    settings: &'static str,
    files: Vec<(&'static str, &'static str)>,
    /// (kimlik, ad, canlı oturum adları)
    queries: Vec<(&'static str, &'static str, Vec<&'static str>)>,
}

const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#;

fn worlds() -> Vec<World> {
    let projects = r#"{"oiso": {}, "cli": {"phase": "planned"}, "rem": {"host": "node_b"}, "loc": {"host": "local"}, "mtsyn": {}, "ortak": {}, "bad name": {}, "not": 3}"#;
    let iso = r#"{"isoproj": {}, "ncs": {}, "ortak": {}}"#;
    let services = r#"{"varaka": {}, "ex": {"match": "exact"}, "Bad": {}}"#;
    let inst = r#"{"version": 1, "instances": {"oiso20261017": {"blueprint": "oiso"}, "adhocinst": {"blueprint": "mecdtfl"}, "x1": {"blueprint": "isoproj"}, "k1": {"blueprint": null}, "k2": {}}}"#;
    let state = r#"{"owned": {"oiso": "oiso-elle", "cli": "cli20261021"}}"#;
    let full = || {
        vec![
            ("steward/projects.json", projects),
            ("steward/stewards/iso/projects.json", iso),
            ("steward/stewards/rev/projects.json", r#"{"revproj": {}}"#),
            ("steward/services.json", services),
            ("instances.json", inst),
            ("steward/state.json", state),
        ]
    };
    vec![
        World {
            name: "dolu",
            settings: SETTINGS,
            files: full(),
            queries: vec![
                ("default", "oiso", vec!["oiso"]),
                ("default", "oiso", vec!["oiso20261017"]),
                ("default", "oiso", vec!["oiso20261017", "oiso20261018"]),
                ("default", "cli", vec!["cli20261021"]),
                ("default", "cli", vec!["cli20261021", "cliother"]),
                ("default", "cli", vec![]),
                ("default", "rem", vec!["rem20261001"]),
                ("default", "loc", vec!["loc20261001"]),
                ("default", "mtsyn", vec!["mtsyn20260909review"]),
                ("default", "mtsyn", vec!["mtsyn20261001", "mtsyn20261001_1"]),
                ("default", "unreg", vec!["unreg20261101_1"]),
                ("default", "unreg", vec!["unreg"]),
                ("default", "mecdtfl", vec!["adhocinst"]),
                ("default", "mecdtfl", vec!["adhocinst", "mecdtfl2"]),
                ("default", "isoproj", vec!["x1"]),
                ("default", "isoproj", vec!["isoproj20261001"]),
                ("default", "ortak", vec!["ortak20261001"]),
                ("default", "varaka", vec!["varaka2"]),
                ("default", "ex", vec!["ex2", "ex"]),
                ("default", "degnekci", vec!["degnekci"]),
                ("default", "degnekci", vec!["degnekci_iso"]),
                ("default", "degnekci_iso", vec!["degnekci_iso"]),
                ("default", "", vec![]),
                ("default", "k", vec!["k1", "k2"]),
                ("default", "revproj", vec!["revproj20261001"]),
                ("iso", "isoproj", vec!["isoproj20261001"]),
                ("iso", "ncs", vec!["ncs20261019"]),
                ("iso", "ncs", vec!["ncs20261019", "ncs20261019_1"]),
                ("iso", "ncs", vec!["ncschr20261017"]),
                ("iso", "oiso", vec!["oiso20261017"]),
                ("iso", "ortak", vec!["ortak20261001"]),
                ("rev", "isoproj", vec!["isoproj20261001"]),
            ],
        },
        World {
            name: "bos",
            settings: SETTINGS,
            files: vec![],
            queries: vec![
                ("default", "oiso", vec!["oiso20261017"]),
                ("default", "oiso", vec![]),
                ("iso", "x", vec!["x2"]),
            ],
        },
        World {
            name: "kayitli baska ad",
            settings: SETTINGS,
            files: vec![
                (
                    "steward/projects.json",
                    r#"{"oiso": {}, "cli": {}, "rem": {"host": "node_b"}, "ortak": {}}"#,
                ),
                (
                    "steward/stewards/iso/projects.json",
                    r#"{"isoproj": {}, "ortak": {}}"#,
                ),
                (
                    "instances.json",
                    r#"{"version": 1, "instances": {"baska-ad": {"blueprint": "cli"}}}"#,
                ),
                (
                    "steward/state.json",
                    r#"{"owned": {"oiso": "eski-ad20261118", "cli": "oiso20261017", "rem": "uzak-ad", "ortak": "cakisan-ad", "yok": "kayitsiz-ad"}}"#,
                ),
            ],
            queries: vec![
                ("default", "oiso", vec!["eski-ad20261118"]),
                ("default", "oiso", vec!["eski-ad20261118", "baska-ad"]),
                ("default", "eski-ad20261118", vec!["oiso"]),
                ("default", "cli", vec!["oiso20261017"]),
                ("default", "cli", vec!["baska-ad"]),
                ("default", "rem", vec!["uzak-ad"]),
                ("default", "ortak", vec!["cakisan-ad"]),
                ("default", "yok", vec!["kayitsiz-ad"]),
                ("iso", "oiso", vec!["eski-ad20261118"]),
            ],
        },
        World {
            name: "beyin adi ezmesi",
            settings: r#"{"steward": {"brain_name": "ozelbeyin"}, "stewards": {"iso": {}}}"#,
            files: vec![
                (
                    "steward/projects.json",
                    r#"{"ozelbeyin": {}, "degnekci": {}}"#,
                ),
                (
                    "instances.json",
                    r#"{"version": 1, "instances": {"ozelbeyin20261001": {"blueprint": "ozelbeyin"}}}"#,
                ),
            ],
            queries: vec![
                ("default", "ozelbeyin", vec!["ozelbeyin20261001"]),
                ("default", "degnekci", vec!["degnekci20261001"]),
                ("default", "degnekci", vec!["degnekci_x"]),
                ("iso", "degnekci", vec!["degnekci20261001"]),
            ],
        },
    ]
}

const PY: &str = "import types
from claudeops.commands import web_steward as ws
out = []
for sid, name, live in json.loads(sys.stdin.read()):
    ws._scan = lambda live=live: [types.SimpleNamespace(name=n) for n in live]
    out.append(ws._resolved_local_name(name, sid))
print(json.dumps(out))";

fn fresh(b: Backend, w: &World) -> Env {
    let e = env(b);
    e.write("settings.json", w.settings);
    for (rel, data) in &w.files {
        e.write(rel, data);
    }
    e
}

fn queries_json(w: &World) -> String {
    let rows: Vec<String> = w
        .queries
        .iter()
        .map(|(sid, name, live)| {
            let l: Vec<String> = live.iter().map(|n| Json::from(*n).to_compact()).collect();
            format!(
                "[{}, {}, [{}]]",
                Json::from(*sid).to_compact(),
                Json::from(*name).to_compact(),
                l.join(", ")
            )
        })
        .collect();
    format!("[{}]", rows.join(", "))
}

#[test]
fn resolver_parity_with_python() {
    for b in BACKENDS {
        for w in worlds() {
            let e = fresh(b, &w);
            let (ok, out, err) = e.py_try(mode(b), PY, &queries_json(&w), &[]);
            assert!(ok, "python hata:\n{err}");
            let py = Json::parse(out.trim()).unwrap();
            let py = py.as_array().unwrap();
            let before = snapshot(&e.state);
            let docs = StateDocs::isolated(e.dir(), Some(b), "");
            for (i, (sid, name, live)) in w.queries.iter().enumerate() {
                let live: Vec<String> = live.iter().map(|s| s.to_string()).collect();
                let got = resolved_local_name(&docs, sid, name, &live);
                assert_eq!(
                    got.as_deref(),
                    py[i].as_str(),
                    "{b:?} {} #{i} ({sid}, {name}, {live:?})",
                    w.name
                );
            }
            // salt okur: durum dizinine yazmaz (dual/db okuma yan etkisi olan `claudeops.db` ve `diag.log` hariç)
            let strip = |mut m: std::collections::BTreeMap<String, Vec<u8>>| {
                m.retain(|k, _| !k.starts_with("claudeops.db") && k != "diag.log");
                m
            };
            assert_eq!(
                strip(snapshot(&e.state)),
                strip(before),
                "{b:?} {}: yazdı",
                w.name
            );
        }
    }
}

/// Uçtan uca: `skip` işleyicisi + `live_resolver` = gerçek `http_post` (yalnız `_scan` sahte). Python anahtar sırasını küme
/// belirler: durum belgesi sözlük anlamıyla (sıra gözetmeden) karşılaştırılır.
#[test]
fn skip_with_live_resolver_matches_python() {
    use cops_ep_steward::post::{handle_plus, Clock};
    use cops_ep_steward::resolver::live_resolver;
    const PYSKIP: &str = "import time, types
from urllib.parse import parse_qs
from claudeops.commands import web_steward as ws
time.time = lambda: 1800000000.0
_real = time.strftime
time.strftime = lambda fmt, t=None: _real(fmt, time.gmtime(1800000000))
req = json.loads(sys.stdin.read())
ws._scan = lambda: [types.SimpleNamespace(name=n) for n in req['live']]
print(json.dumps(ws.http_post('/api/steward/skip', req['body'], parse_qs(''))))";
    let w = &worlds()[0];
    for (name, live) in [
        ("cli", vec!["cli20261021"]),
        ("oiso", vec!["oiso20261017"]),
        ("oiso", vec!["oiso20261017", "x"]),
        ("unreg", vec!["unreg20261101_1"]),
        ("zzz", vec![]),
    ] {
        let body = format!(r#"{{"name": "{name}", "reason": "r"}}"#);
        let live_json: Vec<String> = live.iter().map(|n| Json::from(*n).to_compact()).collect();
        let req = format!(r#"{{"body": {body}, "live": [{}]}}"#, live_json.join(", "));
        let (pe, re) = (fresh(Backend::Files, w), fresh(Backend::Files, w));
        pe.write(
            "steward/state.json",
            r#"{"tour_sig": {"cli": "s1", "oiso": "s2"}, "skip_at": {"eski": 1799990000.0, "taze": 1799999000}}"#,
        );
        re.write(
            "steward/state.json",
            r#"{"tour_sig": {"cli": "s1", "oiso": "s2"}, "skip_at": {"eski": 1799990000.0, "taze": 1799999000}}"#,
        );
        let (ok, out, err) = pe.py_try("files", PYSKIP, &req, &[]);
        assert!(ok, "python hata:\n{err}");
        let docs = StateDocs::isolated(re.dir(), Some(Backend::Files), "");
        let live: Vec<String> = live.iter().map(|s| s.to_string()).collect();
        let clock = Clock {
            now: 1_800_000_000.0,
            stamp: "2027-01-15T08:00:00".into(),
            id_suffix: String::new(),
        };
        let r = live_resolver(&docs, &live);
        let got = handle_plus(
            &docs,
            "/api/steward/skip",
            "",
            &Json::parse(&body).unwrap(),
            &clock,
            &r,
        )
        .unwrap();
        assert_eq!(got.to_compact(), out.trim_end(), "{name}");
        let read = |e: &Env| {
            Json::parse(&std::fs::read_to_string(e.state.join("steward/state.json")).unwrap())
                .unwrap()
        };
        assert_eq!(read(&re), read(&pe), "{name} {live:?}: durum");
    }
}
