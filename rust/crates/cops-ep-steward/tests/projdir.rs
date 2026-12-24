//! `projdir::{project_cwd, project_cli}` ile `web_steward._project_cwd` / `_project_cli` paritesi. Python tarafında `fleet_status` GERÇEK
//! (`web._fleet_status`, roster+models dosyaları), `find_sessions` sahte; Rust tarafı aynı dosyalardan `live_fleet` ve aynı sahte
//! taramayı alır. Dizine YAZMAZ. Kural: Rust `Some` ise Python ile AYNI olmalı; `None` yalnız bilerek işaretli (Python'a bırakılan) durumda.
mod common;
use common::*;
use cops_ep_steward::projdir::{live_fleet, project_cli, project_cwd, LiveCwd};
use cops_state::{Backend, Json, StateDocs};
use std::cell::Cell;

/// (ad, canlı tarama (None = tarama Python'da hata verir), Rust'ın Python'a bırakması BEKLENİR mi)
struct Q {
    name: &'static str,
    live: Option<Vec<(&'static str, &'static str)>>,
    defer: bool,
}

fn q(name: &'static str, live: &[(&'static str, &'static str)]) -> Q {
    Q {
        name,
        live: Some(live.to_vec()),
        defer: false,
    }
}

fn qd(name: &'static str, live: &[(&'static str, &'static str)]) -> Q {
    Q {
        defer: true,
        ..q(name, live)
    }
}

struct World {
    name: &'static str,
    settings: &'static str,
    files: Vec<(&'static str, &'static str)>,
    /// Python `fleet_status` eylemi hata verir (Rust kapanışı `None` döner)
    fleet_fails: bool,
    /// Rust'ın her sorguda Python'a bırakabileceği dünya (okunamayan ayar)
    defer_ok: bool,
    queries: Vec<Q>,
}

const SETTINGS: &str = r#"{"stewards": {"iso": {}}}"#;
const ROSTER: &str = "name\tcwd\tmodel\tcli\nrem\t/r/rem/\tm\tagy\nloc\t/l//loc\tm\nfleetp\t/f/p\tm\tagy\nfleetempty\t\tm\tcodex\nfleetbad\t/fb\tm\tbogus\nortak\t/o\tm\nclosedp\t/c\tm\tshell\n#retiredp\t/rt\tm\tucli\nrem20261001\t/r2\tm\nvaraka\t/va\tm\ncokluad\t/c1\tm\tagy\ncokluad\t/c2\tm\tcodex\n";
const MODELS: &str = "name\tmodel\nrem\tm\nloc\tm\nfleetp\tm\nfleetempty\tm\nfleetbad\tm\nortak\tm\n#closedp\tm\n#retiredp\tm\nrem20261001\tm\nvaraka\tm\ncokluad\tm\nsadecemodel\tm\n";
const INST: &str = r#"{"version": 1, "instances": {
 "fleetp": {"cwd": "/i/fleetp", "cli": "codex"},
 "fleetempty": {"cwd": "/i/fe", "cli": "agy"},
 "instonly": {"cwd": "/i/io", "cli": "codex"},
 "instbadcli": {"cwd": "/i/b", "cli": "bogus"},
 "instintcli": {"cwd": "/i/c", "cli": 3},
 "instlistcli": {"cwd": "/i/d", "cli": ["claude"]},
 "instobjcli": {"cwd": "/i/d2", "cli": {"a": 1}},
 "instnullcwd": {"cwd": null, "cli": "shell"},
 "instzerocwd": {"cwd": 0},
 "instlistcwd": {"cwd": []},
 "instintcwd": {"cwd": 5},
 "instemptycwd": {"cwd": ""},
 "instempty": {},
 "notdict": 5,
 "projé": {"cwd": "/i/é", "cli": "ucli"},
 "проект": {"cwd": "/i/ru"},
 "rem": {"cwd": "/i/rem"},
 "ortak": {"cwd": "/i/ortak"},
 "fleetbad": {"cli": "copilot"},
 "liveonly": {"cli": "claude"}
}}"#;

fn worlds() -> Vec<World> {
    let projects = r#"{"rem": {"host": "node_b"}, "loc": {"host": "local"}, "ortak": {"host": "node_b"}, "fleetp": {}, "instonly": {}, "liveonly": {}, "uzakinst": {"host": "acme"}}"#;
    let iso = r#"{"ortak": {}, "isoproj": {}}"#;
    let full = || {
        vec![
            ("steward/projects.json", projects),
            ("steward/stewards/iso/projects.json", iso),
            ("steward/services.json", r#"{"varaka": {}}"#),
            ("roster.tsv", ROSTER),
            ("models.tsv", MODELS),
            ("instances.json", INST),
        ]
    };
    let live1: &[(&str, &str)] = &[("liveonly", "/live/lo"), ("proj\u{e9}x", "/live/x")];
    vec![
        World {
            name: "dolu",
            settings: SETTINGS,
            files: full(),
            fleet_fails: false,
            defer_ok: false,
            queries: vec![
                // uzak host: fleet/instance/canlı ne derse desin cwd ""; cli yine fleet'ten
                q("rem", &[("rem", "/live/rem")]),
                q("rem20261001", &[("rem20261001", "/live/r2")]),
                q("uzakinst", &[("uzakinst", "/live/u")]),
                q("ortak", &[("ortak", "/live/ortak")]),
                // `host: local` yerel sayılır
                q("loc", &[]),
                // fleet cwd (normpath) > instance > canlı
                q("fleetp", &[("fleetp", "/live/fp")]),
                q("fleetempty", &[("fleetempty", "/live/fe")]),
                q("fleetbad", &[("fleetbad", "/live/fb")]),
                q("closedp", &[]),
                q("retiredp", &[("retiredp", "/live/rt")]),
                q("cokluad", &[]),
                q("sadecemodel", &[("sadecemodel", "/live/sm")]),
                q("varaka", &[("varaka", "/live/va")]),
                // yalnız instance
                q("instonly", &[]),
                q("instbadcli", &[]),
                q("instintcli", &[]),
                q("instlistcli", &[("instlistcli", "/live/l")]),
                q("instobjcli", &[]),
                q("instnullcwd", &[("instnullcwd", "/live/nc")]),
                q("instzerocwd", &[("instzerocwd", "/live/zc")]),
                q("instlistcwd", &[("instlistcwd", "/live/lc")]),
                qd("instintcwd", &[("instintcwd", "/live/ic")]),
                q("instemptycwd", &[("instemptycwd", "/live/ec")]),
                q("instempty", &[("instempty", "/live/ie")]),
                q("notdict", &[("notdict", "/live/nd")]),
                // yalnız canlı oturum (ilk eşleşen DOLU cwd)
                q("liveonly", live1),
                q(
                    "liveonly",
                    &[("liveonly", ""), ("liveonly", "/live/ikinci")],
                ),
                q("liveonly", &[("baska", "/live/b")]),
                q("liveonly", &[("liveonly", "")]),
                q(
                    "liveonly",
                    &[("liveonly", "/live/1"), ("liveonly", "/live/2")],
                ),
                // hiçbiri / boş / unicode
                q("bilinmeyen", &[]),
                q("bilinmeyen", &[("baska", "/live/b")]),
                q("", &[("", "/live/bos")]),
                q("", &[]),
                q("proj\u{e9}", &[]),
                q("proj\u{e9}", &[("proj\u{e9}", "/live/e")]),
                q("\u{43f}\u{440}\u{43e}\u{435}\u{43a}\u{442}", &[]),
                q(
                    "\u{43f}\u{440}\u{43e}\u{435}\u{43a}\u{442}2",
                    &[("\u{43f}\u{440}\u{43e}\u{435}\u{43a}\u{442}2", "/live/ru2")],
                ),
                q("\u{4e2d}\u{6587}", &[("\u{4e2d}\u{6587}", "/live/zh")]),
                // `\n` içeren ad: Rust Python'a bırakır
                qd("fleetp\n", &[]),
                qd("bilinmeyen\n", &[("bilinmeyen\n", "/x")]),
                // tarama Python'da hata verir: yalnız tarama gereken adlarda Python hata; fleet/instance verenlerde HİÇ çağrılmaz
                Q {
                    name: "fleetp",
                    live: None,
                    defer: false,
                },
                Q {
                    name: "instonly",
                    live: None,
                    defer: false,
                },
                Q {
                    name: "rem",
                    live: None,
                    defer: false,
                },
                Q {
                    name: "liveonly",
                    live: None,
                    defer: true,
                },
                Q {
                    name: "bilinmeyen",
                    live: None,
                    defer: true,
                },
                // beyin / hizmet adları
                q("degnekci", &[("degnekci", "/live/dg")]),
                q("degnekci_iso", &[]),
                q("isoproj", &[("isoproj", "/live/iso")]),
            ],
        },
        World {
            name: "bozuk instances",
            settings: SETTINGS,
            files: vec![
                ("steward/projects.json", projects),
                ("roster.tsv", ROSTER),
                ("models.tsv", MODELS),
                ("instances.json", "{bozuk"),
            ],
            fleet_fails: false,
            defer_ok: false,
            queries: vec![
                q("fleetp", &[]),
                q("fleetempty", &[("fleetempty", "/live/fe")]),
                q("instonly", &[("instonly", "/live/io")]),
                q("instonly", &[]),
                q("rem", &[("rem", "/live/rem")]),
                q("liveonly", live1),
            ],
        },
        World {
            name: "instances sekli yanlis",
            settings: SETTINGS,
            files: vec![
                ("steward/projects.json", projects),
                ("roster.tsv", ROSTER),
                ("models.tsv", MODELS),
                ("instances.json", r#"{"version": 1, "instances": [1, 2]}"#),
            ],
            fleet_fails: false,
            defer_ok: false,
            queries: vec![q("fleetp", &[]), q("instonly", &[("instonly", "/live/io")])],
        },
        World {
            name: "bos durum",
            settings: SETTINGS,
            files: vec![],
            fleet_fails: false,
            defer_ok: false,
            queries: vec![
                q("rem", &[("rem", "/live/rem")]),
                q("fleetp", &[]),
                q("fleetp", &[("fleetp", "/live/fp")]),
                q("", &[]),
            ],
        },
        World {
            name: "fleet hata",
            settings: SETTINGS,
            files: full(),
            fleet_fails: true,
            defer_ok: false,
            // uzak ad fleet'e hiç bakmaz (cwd); cli her hâlde fleet ister
            queries: vec![
                q("rem", &[("rem", "/live/rem")]),
                q("fleetp", &[]),
                q("instonly", &[]),
                q("bilinmeyen", &[]),
            ],
        },
        World {
            name: "bozuk ayar",
            settings: "{bozuk",
            files: full(),
            fleet_fails: false,
            defer_ok: true,
            queries: vec![
                q("rem", &[("rem", "/live/rem")]),
                q("fleetp", &[]),
                q("liveonly", live1),
            ],
        },
        World {
            name: "bozuk projects",
            settings: SETTINGS,
            files: vec![
                ("steward/projects.json", "[1, 2"),
                ("roster.tsv", ROSTER),
                ("models.tsv", MODELS),
                ("instances.json", INST),
            ],
            fleet_fails: false,
            defer_ok: true,
            queries: vec![q("rem", &[]), q("fleetp", &[]), q("instonly", &[])],
        },
    ]
}

const PY: &str = "import types
from claudeops.commands import web_steward as ws, web
req = json.loads(sys.stdin.read())
def boom():
    raise RuntimeError('fleet yok')
ws._ACTIONS['fleet_status'] = boom if req['fleet_fails'] else web._fleet_status
def run(fn, *a):
    try:
        return fn(*a)
    except BaseException as e:
        return {'err': type(e).__name__}
out = []
for name, live in req['queries']:
    if live is None:
        def fs(measure_cpu=True, **kw):
            raise OSError('tarama yok')
    else:
        def fs(measure_cpu=True, live=live, **kw):
            return [types.SimpleNamespace(name=n, cwd=c) for n, c in live]
    ws.find_sessions = fs
    out.append([run(ws._project_cwd, name), run(ws._project_cli, name)])
print(json.dumps(out))";

fn fresh(b: Backend, w: &World) -> Env {
    let e = env(b);
    e.write("settings.json", w.settings);
    for (rel, data) in &w.files {
        e.write(rel, data);
    }
    e
}

fn request(w: &World) -> String {
    let qs: Vec<Json> = w
        .queries
        .iter()
        .map(|q| {
            let live = match &q.live {
                None => Json::Null,
                Some(l) => Json::Array(
                    l.iter()
                        .map(|(n, c)| Json::Array(vec![Json::from(*n), Json::from(*c)]))
                        .collect(),
                ),
            };
            Json::Array(vec![Json::from(q.name), live])
        })
        .collect();
    let mut m = cops_state::Map::new();
    m.insert("fleet_fails".into(), Json::Bool(w.fleet_fails));
    m.insert("queries".into(), Json::Array(qs));
    Json::Object(m).to_compact()
}

fn live_of(q: &Q) -> Option<Vec<LiveCwd>> {
    q.live.as_ref().map(|l| {
        l.iter()
            .map(|(n, c)| LiveCwd {
                name: n.to_string(),
                cwd: c.to_string(),
            })
            .collect()
    })
}

/// Python sonucu: dize ya da `{"err": ...}` (istisna).
fn py_str(v: &Json) -> Option<&str> {
    v.as_str()
}

#[test]
fn project_cwd_and_cli_parity_with_python() {
    let mut deferred = 0;
    let mut compared = 0;
    for b in BACKENDS {
        for w in worlds() {
            let e = fresh(b, &w);
            let (ok, out, err) = e.py_try(mode(b), PY, &request(&w), &[]);
            assert!(ok, "python hata ({}):\n{err}", w.name);
            let py = Json::parse(out.trim()).unwrap();
            let py = py.as_array().unwrap();
            let before = snapshot(&e.state);
            let docs = e.ro(b);
            for (i, q) in w.queries.iter().enumerate() {
                let fleet = || {
                    if w.fleet_fails {
                        None
                    } else {
                        live_fleet(&docs)()
                    }
                };
                let ctx = format!("{b:?} {} #{i} {:?} live={:?}", w.name, q.name, q.live);
                let cwd = project_cwd(&docs, q.name, fleet, || live_of(q));
                let cli = project_cli(&docs, q.name, fleet);
                let p = py[i].as_array().unwrap();
                for (what, got, want) in [("cwd", &cwd, &p[0]), ("cli", &cli, &p[1])] {
                    match (got, py_str(want)) {
                        (Some(g), Some(w)) => {
                            assert_eq!(g, w, "{ctx} {what}");
                            compared += 1;
                        }
                        (None, _) => {
                            // Python hata verdiyse ya da bilerek bırakılan durum
                            let py_err = want.as_object().is_some();
                            assert!(
                                py_err || q.defer || w.defer_ok,
                                "{ctx} {what}: beklenmedik None (python={want:?})"
                            );
                            deferred += 1;
                        }
                        (Some(g), None) => panic!("{ctx} {what}: python hata {want:?}, rust {g:?}"),
                    }
                }
            }
            // salt okur (dual/db okuma yan etkisi olan `claudeops.db` ve `diag.log` hariç)
            let strip = |mut m: std::collections::BTreeMap<String, Vec<u8>>| {
                m.retain(|k, _| !k.starts_with("claudeops.db") && k != "diag.log");
                m
            };
            assert_eq!(
                strip(snapshot(&e.state)),
                strip(before),
                "{b:?} {}: yazdi",
                w.name
            );
        }
    }
    assert!(compared > 300, "az karsilastirma: {compared}");
    eprintln!("compared={compared} deferred={deferred}");
    assert!(deferred > 0);
}

/// Tembel alım: uzak adda fleet/tarama HİÇ çağrılmaz; fleet cwd verirse tarama çağrılmaz; `project_cli` taramaya hiç bakmaz.
#[test]
fn closures_are_lazy_like_python() {
    let w = &worlds()[0];
    let e = fresh(Backend::Files, w);
    let docs = e.ro(Backend::Files);
    let calls = |name: &str| {
        let (f, l) = (Cell::new(0), Cell::new(0));
        let r = project_cwd(
            &docs,
            name,
            || {
                f.set(f.get() + 1);
                live_fleet(&docs)()
            },
            || {
                l.set(l.get() + 1);
                Some(vec![])
            },
        );
        (r, f.get(), l.get())
    };
    assert_eq!(calls("rem"), (Some(String::new()), 0, 0));
    assert_eq!(calls("fleetp"), (Some("/f/p".into()), 1, 0));
    assert_eq!(calls("instonly"), (Some("/i/io".into()), 1, 0));
    assert_eq!(calls("bilinmeyen"), (Some(String::new()), 1, 1));
    let f = Cell::new(0);
    let r = project_cli(&docs, "rem", || {
        f.set(f.get() + 1);
        live_fleet(&docs)()
    });
    assert_eq!((r.as_deref(), f.get()), (Some("agy"), 1));
}

/// Kapanış `None` (fleet/tarama alınamadı) = Python'a; sonuç uydurulmaz.
#[test]
fn unavailable_inputs_defer() {
    let e = fresh(Backend::Files, &worlds()[0]);
    let docs: StateDocs = e.ro(Backend::Files);
    assert_eq!(project_cwd(&docs, "fleetp", || None, || None), None);
    assert_eq!(
        project_cwd(&docs, "bilinmeyen", live_fleet(&docs), || None),
        None
    );
    assert_eq!(project_cli(&docs, "fleetp", || None), None);
    // uzak ad fleet'e bakmadan ""
    assert_eq!(
        project_cwd(&docs, "rem", || None, || None),
        Some(String::new())
    );
}
