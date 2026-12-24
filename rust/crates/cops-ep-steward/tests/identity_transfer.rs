//! D+ `/api/steward/identity/transfer` (`docs/rs-ep-steward.md` §30): gerçek `web_steward.http_post` ile 3 kipte (files, dual, db)
//! BAYT BAYT parite: yanıt + etkilenen TÜM belgeler (iki `projects.json`, `questions.json`, `jobs.json`, iki `log.jsonl`) + dual/db
//! `docs` satırları + `.lock` varlığı. Python ve Rust AYNI başlangıç belgeleriyle iki ayrı yalıtılmış dizinde koşar; saat/kimlik sabit.
//! Canlı oturum reddi için testin KENDİ başlattığı `claude --remote-control <ad>` argv'li uyku süreçleri (`common::Sleeper`) hem Python
//! `find_sessions` hem Rust `live_scan` tarafından GERÇEK `/proc`ta görülür; makinedeki gerçek oturumlar proje adlarıyla eşleşmez
//! (`zqx` önekli adlar). Canlı süreç gerektirmeyen senaryolarda Python `find_sessions` boş döner (Rust gerçek taramayı yapar, sonuç aynı).
mod common;
use common::*;
use cops_ep_state::pyjson;
use cops_ep_steward::post::{handle_plus_scan, Clock, D_PLUS_PATHS};
use cops_procscan::Config;
use cops_state::{Backend, Json, StateDocs};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;

const TRANSFER: &str = "/api/steward/identity/transfer";
const SETTINGS: &str = r#"{"stewards": {"iso": {}, "oth": {}, "rev": {"role": "reviewer"}}}"#;

fn clock() -> Clock {
    Clock {
        now: 1_800_000_000.0,
        stamp: "2027-01-15T08:00:00".into(),
        id_suffix: "20270115_080000_abcd".into(),
    }
}

const PY: &str = "import time
from urllib.parse import parse_qs
from claudeops import steward as sw
from claudeops.commands import web_steward as ws
time.time = lambda: 1800000000.0
_real = time.strftime
time.strftime = lambda fmt, t=None: _real(fmt, time.gmtime(1800000000))
sw._new_id = lambda p: p + '20270115_080000_abcd'
if not os.environ.get('XFER_LIVE'):
    ws.find_sessions = lambda measure_cpu=True, **kw: []
for r in json.loads(sys.stdin.read()):
    try:
        print(json.dumps({'resp': ws.http_post(r['path'], r['body'], parse_qs(r['query']))}))
    except BaseException as e:
        print(json.dumps({'exc': type(e).__name__}))";

enum Expect {
    /// Rust cevap verir, Python ile birebir.
    Same,
    /// Rust `None`, hiçbir belge değişmez.
    Defer,
    /// Yazım ara adımda düşer: Rust `None`, yazılanlar geri alınmış (yalnız `files`, Python koşulmaz).
    Rollback { unwritable: &'static str },
}

struct Sc {
    name: &'static str,
    /// `(sorgu, gövde)` istekleri sırayla.
    reqs: Vec<(&'static str, String)>,
    files: Vec<(String, String)>,
    /// Canlı uyku süreçleri (oturum adları).
    live: Vec<&'static str>,
    /// Rust'a süreç taraması verilir mi.
    scan: bool,
    expect: Expect,
}

const DEF_PROJECTS: &str = r#"{"zqxa": {"phase": "paused", "goal": "g", "notes": "n", "host": "local", "only_task": "on", "extra": [1], "priority": "2", "updated_at": 5},
 "zqxb": {"host": " node_b ", "visits": 3}, "zqxdup": {}, "junk": 5, "Bad Name": {}, "zqxc": {"phase": "bogus"}, "zqxd": {"phase": "done", "goal": "ğüşiöç"}}"#;
const ISO_PROJECTS: &str = r#"{"isop": {"goal": "g"}, "zqxdup": {"phase": "done"}}"#;
const OTH_PROJECTS: &str = r#"{"othp": {"notes": "o"}}"#;
const REV_PROJECTS: &str = r#"{"revp": {"host": "node_b"}}"#;
const DEF_Q: &str = r#"[
 {"id": "q1", "project": "zqxa", "text": "açık soru ğü", "created_at": 1.5, "status": "open", "delivered_at": 0, "extra_field": 1},
 {"id": "q2", "project": "zqxa", "text": "cevaplı iletilmiş", "created_at": 2, "status": "answered", "answer": "ok", "answered_at": 3, "delivered_at": 4},
 {"id": "q3", "project": "zqxa", "text": "cevaplı iletilmemiş", "created_at": 2, "status": "answered", "answer": "ok", "delivered_at": 0},
 {"id": "q4", "project": "zqxb", "text": "başka proje", "created_at": 2, "options": ["a", "b"]},
 {"id": "q5", "project": "", "text": "genel", "created_at": 3, "status": "open"},
 {"text": "idsiz", "project": "zqxa", "created_at": 1},
 "çöp",
 {"id": "q6", "project": "zqxa", "text": "t", "created_at": 5, "status": "answered", "delivered_at": 9, "routine": true, "repeats": 2},
 {"id": "q7", "project": "zqxd", "text": "d", "created_at": 5, "status": "answered", "delivered_at": 9}]"#;
const ISO_Q: &str = r#"[{"id": "iq", "project": "isop", "text": "x", "created_at": 1}, {"id": "iq2", "project": "zqxdup", "text": "y", "created_at": 1, "status": "answered", "delivered_at": 3}]"#;
const DEF_JOBS: &str = r#"[{"id": "j1", "service": "svc", "state": "done", "project": "zqxa"}, {"id": "j2", "project": "zqxb"}, "atla", {"id": "j3"},
 {"id": "j4", "project": "zqxa", "extra": {"a": [1, 2]}}]"#;
const ISO_JOBS: &str = r#"[{"id": "x1", "project": "isop"}]"#;

/// Varsayılan dünya; `over` aynı yolu değiştirir, değeri `<yok>` ise dosya hiç yazılmaz.
fn files(over: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut v: Vec<(&str, &str)> = vec![
        ("steward/projects.json", DEF_PROJECTS),
        ("steward/stewards/iso/projects.json", ISO_PROJECTS),
        ("steward/stewards/oth/projects.json", OTH_PROJECTS),
        ("steward/stewards/rev/projects.json", REV_PROJECTS),
        ("steward/questions.json", DEF_Q),
        ("steward/jobs.json", DEF_JOBS),
        ("steward/stewards/iso/questions.json", ISO_Q),
        ("steward/stewards/iso/jobs.json", ISO_JOBS),
    ];
    for (k, d) in over {
        if let Some(e) = v.iter_mut().find(|(p, _)| p == k) {
            e.1 = d;
        } else {
            v.push((k, d));
        }
    }
    v.into_iter()
        .filter(|(_, d)| *d != "<yok>")
        .map(|(k, d)| (k.to_string(), d.to_string()))
        .collect()
}

fn sc(name: &'static str, body: &str) -> Sc {
    Sc {
        name,
        reqs: vec![("", body.to_string())],
        files: files(&[]),
        live: vec![],
        scan: true,
        expect: Expect::Same,
    }
}

impl Sc {
    fn with(mut self, over: &[(&str, &str)]) -> Sc {
        self.files = files(over);
        self
    }
    fn query(mut self, q: &'static str) -> Sc {
        self.reqs[0].0 = q;
        self
    }
    fn then(mut self, q: &'static str, body: &str) -> Sc {
        self.reqs.push((q, body.to_string()));
        self
    }
    fn live(mut self, names: &[&'static str]) -> Sc {
        self.live = names.to_vec();
        self
    }
    fn no_scan(mut self) -> Sc {
        self.scan = false;
        self
    }
    fn defer(mut self) -> Sc {
        self.expect = Expect::Defer;
        self
    }
}

fn scenarios() -> Vec<Sc> {
    let a = r#"{"project": "zqxa", "to": "iso"}"#;
    let inst = |rec: &str| format!(r#"{{"version": 1, "instances": {{{rec}}}}}"#);
    let inst_ok: &'static str =
        Box::leak(inst(r#""zqxi": {"blueprint": "zqxa"}"#).into_boxed_str());
    let inst_other: &'static str =
        Box::leak(inst(r#""zqxi": {"blueprint": "zqxc"}"#).into_boxed_str());
    let inst_list: &'static str = Box::leak(inst(r#""zqxi": {"blueprint": [1]}"#).into_boxed_str());
    let inst_num: &'static str = Box::leak(inst(r#""zqxi": {"blueprint": 5}"#).into_boxed_str());
    vec![
        // ── başarılı / temel yollar
        sc("başarılı default->iso", a),
        sc(
            "force true",
            r#"{"project": "zqxa", "to": "iso", "force": true}"#,
        ),
        sc("force 0", r#"{"project": "zqxa", "to": "iso", "force": 0}"#),
        sc(
            "force metin",
            r#"{"project": "zqxa", "to": "iso", "force": "x"}"#,
        ),
        sc(
            "boşluklu ad ve hedef",
            r#"{"project": "  zqxa ", "to": " iso\n"}"#,
        ),
        sc("iso->default", r#"{"project": "isop", "to": "default"}"#),
        sc("iso->oth", r#"{"project": "isop", "to": "oth"}"#),
        sc("oth->iso", r#"{"project": "othp", "to": "iso"}"#),
        sc("oth->default", r#"{"project": "othp", "to": "default"}"#),
        sc("default->oth", r#"{"project": "zqxd", "to": "oth"}"#),
        // uzak oturumun durumu bu uçta bilinmez: Python karar verir; `force` ile taşınır (P3-12)
        sc("uzak proje", r#"{"project": "zqxb", "to": "iso"}"#).defer(),
        sc(
            "uzak proje force taşınır",
            r#"{"project": "zqxb", "to": "iso", "force": true}"#,
        ),
        sc("bekleyen izler taşınır", a).with(&[
            (
                "steward/state.json",
                r#"{"z": 1, "persist_retry": {"q3": {"first": 1.0, "next": 2.0, "tries": 1}, "q4": {"tries": 0}},
 "held_directives": {"zqxa": [{"text": "yap", "at": 1.0}], "zqxb": [{"text": "k", "at": 1.0}]},
 "owned": {"zqxa": "", "zqxb": "zqxb1"}, "ho_pending": {"zqxa20261201": 5.0, "zqxc": 6.0}, "ho_close": {"zqxa20261201": "zqxa"},
 "ho_pause": 5, "ho_unsure": {}}"#,
            ),
            (
                "steward/stewards/iso/state.json",
                r#"{"held_directives": {"isop": []}, "y": 2, "ho_close": null}"#,
            ),
        ]),
        sc("bekleyen izler başka projenin", a).with(&[(
            "steward/state.json",
            r#"{"held_directives": {"zqxb": [1]}, "ho_pending": {"zqxaother": 1.0}}"#,
        )]),
        sc("faz düzelir", r#"{"project": "zqxc", "to": "iso"}"#),
        sc(
            "sorular ve işler olmayan proje",
            r#"{"project": "zqxc", "to": "oth"}"#,
        ),
        sc("hedef dizin yok", a).with(&[
            ("steward/stewards/iso/projects.json", "<yok>"),
            ("steward/stewards/iso/questions.json", "<yok>"),
            ("steward/stewards/iso/jobs.json", "<yok>"),
        ]),
        sc("sorular dosyası yok", a).with(&[
            ("steward/questions.json", "<yok>"),
            ("steward/stewards/iso/questions.json", "<yok>"),
        ]),
        sc("işler dosyası yok", a).with(&[
            ("steward/jobs.json", "<yok>"),
            ("steward/stewards/iso/jobs.json", "<yok>"),
        ]),
        sc("işi olmayan proje", r#"{"project": "zqxd", "to": "iso"}"#),
        sc("iş dosyası sözlük (kaynak)", a).with(&[("steward/jobs.json", r#"{"a": 1}"#)]),
        sc("iş dosyası sözlük (hedef)", a).with(&[("steward/stewards/iso/jobs.json", "{}")]),
        sc("iş dosyası null", a).with(&[("steward/jobs.json", "null")]),
        sc("sorular dosyası sözlük", a).with(&[("steward/questions.json", r#"{"q": 1}"#)]),
        sc("sonra geri taşı", a).then("", r#"{"project": "zqxa", "to": "default"}"#),
        sc("iki kez aynı", a).then("", a),
        sc("sorgudan kimlik", a).query("steward=iso"),
        sc(
            "gövdeden kimlik",
            r#"{"project": "zqxa", "to": "iso", "steward": "oth"}"#,
        ),
        // ── reddedilenler (yanıt hatası)
        sc("aynı kimliğe", r#"{"project": "zqxa", "to": "default"}"#),
        sc("bilinmeyen proje", r#"{"project": "zqxnone", "to": "iso"}"#),
        sc("bilinmeyen kimlik", r#"{"project": "zqxa", "to": "nope"}"#),
        sc("hedef boş", r#"{"project": "zqxa", "to": ""}"#),
        sc("proje boş", r#"{"project": "", "to": "iso"}"#),
        sc("boş gövde", "{}"),
        sc("sayı ad", r#"{"project": 5, "to": 7}"#),
        sc(
            "geçersiz ad (kayıt var)",
            r#"{"project": "Bad Name", "to": "iso"}"#,
        ),
        sc("çöp kayıt", r#"{"project": "junk", "to": "iso"}"#),
        sc("hedef reviewer", r#"{"project": "zqxa", "to": "rev"}"#),
        sc("kaynak reviewer", r#"{"project": "revp", "to": "iso"}"#),
        sc("hedefte aynı ad", r#"{"project": "zqxdup", "to": "iso"}"#),
        sc(
            "ad çakışması iso->default",
            r#"{"project": "zqxdup", "to": "default"}"#,
        ),
        sc(
            "actor brain",
            r#"{"project": "zqxa", "to": "iso", "actor": "brain"}"#,
        ),
        sc("actor brain ve eksik", r#"{"actor": "brain"}"#),
        sc(
            "actor insan",
            r#"{"project": "zqxa", "to": "iso", "actor": "cli"}"#,
        ),
        // ── Python'a bırakılanlar
        sc("bilinmeyen kimlik sorgu", a)
            .query("steward=nope")
            .defer(),
        sc("bozuk projects", a)
            .with(&[("steward/projects.json", "{bad")])
            .defer(),
        sc("bozuk hedef projects", a)
            .with(&[("steward/stewards/iso/projects.json", "{bad")])
            .defer(),
        sc("projects host sayı", a)
            .with(&[("steward/projects.json", r#"{"zqxa": {"host": 5}}"#)])
            .defer(),
        sc("bozuk sorular", a)
            .with(&[("steward/questions.json", "{bad")])
            .defer(),
        sc("soruda zorunlu alan yok", a)
            .with(&[(
                "steward/questions.json",
                r#"[{"id": "q", "project": "zqxa"}]"#,
            )])
            .defer(),
        sc("bozuk işler", a)
            .with(&[("steward/jobs.json", "{bad")])
            .defer(),
        sc(
            "ayarda olmayan kaynak dizin",
            r#"{"project": "strayp", "to": "iso"}"#,
        )
        .with(&[("steward/stewards/stray/projects.json", r#"{"strayp": {}}"#)])
        .defer(),
        sc(
            "satır sonlu ad",
            "{\"project\": \"a\\nb\", \"to\": \"iso\"}",
        )
        .defer(),
        sc("tarama yok oturum denetimi", a).no_scan().defer(),
        // tarama yok ama force: oturum denetimi hiç yok
        {
            let mut s = sc(
                "tarama yok force",
                r#"{"project": "zqxa", "to": "iso", "force": 1}"#,
            );
            s.scan = false;
            s
        },
        // tarama yok ama doğrulama hatası: oturum denetimine hiç gelinmez
        {
            let mut s = sc("tarama yok hata", r#"{"project": "zqxa", "to": "nope"}"#);
            s.scan = false;
            s
        },
        // ── canlı oturum
        sc("canlı tam ad", a).live(&["zqxa"]),
        sc("canlı türemiş ad", a).live(&["zqxa20261201"]),
        sc("canlı _N soneki", a).live(&["zqxa_2"]),
        sc(
            "canlı tam ad force",
            r#"{"project": "zqxa", "to": "iso", "force": true}"#,
        )
        .live(&["zqxa"]),
        sc("canlı başka proje", a).live(&["zqxc20261201"]),
        sc("canlı salt önek (türemiş değil)", a).live(&["zqxaother"]),
        sc("canlı blueprint", a)
            .live(&["zqxi"])
            .with(&[("instances.json", inst_ok)]),
        sc("canlı blueprint başka proje", a)
            .live(&["zqxi"])
            .with(&[("instances.json", inst_other)]),
        sc("canlı blueprint liste", a)
            .live(&["zqxi"])
            .with(&[("instances.json", inst_list)])
            .defer(),
        sc("canlı blueprint sayı", a)
            .live(&["zqxi"])
            .with(&[("instances.json", inst_num)])
            .defer(),
        sc("canlı uzak proje", r#"{"project": "zqxb", "to": "iso"}"#)
            .live(&["zqxb20261201"])
            .defer(),
        sc(
            "canlı hiçbir kimlikte olmayan ad",
            r#"{"project": "zqxnone", "to": "iso"}"#,
        )
        .live(&["zqxnone"]),
        sc(
            "canlı hedef kimlik hatası",
            r#"{"project": "zqxa", "to": "nope"}"#,
        )
        .live(&["zqxa"]),
        sc("canlı iki oturum", a).live(&["zqxc20261201", "zqxa20261201"]),
        sc("canlı bozuk instances", a)
            .live(&["zqxz"])
            .with(&[("instances.json", "{bad")])
            .defer(),
        sc(
            "canlı proje yok kaynak boş",
            r#"{"project": "zqxnone", "to": "iso"}"#,
        )
        .live(&["zqxa"]),
        // ── ara adım yazım hatası (yalnız files)
        Sc {
            expect: Expect::Rollback {
                unwritable: "steward/stewards/iso",
            },
            ..sc(
                "yazım düşer kaynak yazılamaz",
                r#"{"project": "isop", "to": "default"}"#,
            )
        },
        Sc {
            expect: Expect::Rollback {
                unwritable: "steward/stewards/iso",
            },
            ..sc("yazım düşer hedef yazılamaz", a)
        },
    ]
}

fn fresh(b: Backend, sc: &Sc) -> Env {
    let e = env(b);
    e.write("settings.json", SETTINGS);
    for (rel, data) in &sc.files {
        e.write(rel, data);
    }
    e
}

/// Dosya anlık görüntüsü (`.lock` içeriksiz, `diag.log` yalnız varlık) + dual/db için `docs` satırları.
fn state_of(e: &Env, b: Backend) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = snapshot(&e.state)
        .into_iter()
        .filter(|(k, _)| !k.starts_with("claudeops.db"))
        .map(|(k, d)| {
            if k.ends_with(".lock") || k == "diag.log" {
                (k, vec![])
            } else {
                (k, d)
            }
        })
        .collect();
    if b != Backend::Files {
        let c = rusqlite::Connection::open(e.state.join("claudeops.db")).unwrap();
        let mut st = c
            .prepare("SELECT name, body FROM docs ORDER BY name")
            .unwrap();
        let rows = st
            .query_map([], |r| {
                Ok((
                    format!("db:{}", r.get::<_, String>(0)?),
                    r.get::<_, String>(1)?.into_bytes(),
                ))
            })
            .unwrap();
        v.extend(rows.map(Result::unwrap));
    }
    v
}

/// Yazımsız denetim için: `.lock`, `diag.log`, DB yan dosyaları çıkarılmış anlık görüntü.
fn content(e: &Env) -> BTreeMap<String, Vec<u8>> {
    let mut m: BTreeMap<String, Vec<u8>> = snapshot(&e.state).into_iter().collect();
    m.retain(|k, _| !k.ends_with(".lock") && k != "diag.log" && !k.starts_with("claudeops.db"));
    m
}

fn python(e: &Env, b: Backend, sc: &Sc) -> Vec<Json> {
    let reqs = Json::Array(
        sc.reqs
            .iter()
            .map(|(q, body)| {
                let mut m = cops_state::Map::new();
                m.insert("path".into(), Json::from(TRANSFER));
                m.insert("query".into(), Json::from(*q));
                m.insert("body".into(), Json::parse(body).unwrap());
                Json::Object(m)
            })
            .collect(),
    );
    let extra: &[(&str, &std::path::Path)] = if sc.live.is_empty() {
        &[]
    } else {
        &[("XFER_LIVE", std::path::Path::new("1"))]
    };
    let (ok, out, err) = e.py_try(mode(b), PY, &reqs.to_compact(), extra);
    assert!(ok, "python süreci düştü ({}):\n{err}", sc.name);
    out.lines().map(|l| Json::parse(l).unwrap()).collect()
}

fn rust(e: &Env, b: Backend, sc: &Sc) -> Vec<Option<String>> {
    let docs = StateDocs::isolated(e.dir(), Some(b), "");
    let resolve = |_: &str, n: &str| Some(n.to_string());
    let cfg = Config::for_dirs(&e.home, &e.state);
    let scan = sc.scan.then_some(&cfg);
    sc.reqs
        .iter()
        .map(|(q, body)| {
            let body = Json::parse(body).unwrap();
            handle_plus_scan(&docs, TRANSFER, q, &body, &clock(), &resolve, scan)
                .map(|v| pyjson::dumps(&v))
        })
        .collect()
}

fn spawn_live(e: &Env, sc: &Sc) -> Vec<Sleeper> {
    sc.live
        .iter()
        .map(|n| Sleeper::spawn(n, &e.root.join("sess")))
        .collect()
}

fn set_mode(p: &std::path::Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
}

#[test]
fn identity_transfer_is_registered() {
    assert!(D_PLUS_PATHS.contains(&TRANSFER));
}

#[test]
fn identity_transfer_parity_with_python() {
    let scs = scenarios();
    assert!(scs.len() >= 30, "senaryo sayısı {}", scs.len());
    let (mut same_n, mut defer_n, mut moved_n, mut refused_n) = (0, 0, 0, 0);
    for b in BACKENDS {
        for sc in &scs {
            let ctx = format!("{b:?} {}", sc.name);
            match sc.expect {
                Expect::Rollback { unwritable } => {
                    if b != Backend::Files {
                        continue;
                    }
                    let re = fresh(b, sc);
                    // `.lock` dosyaları önceden var: salt okunur dizinde yaratılamaz ama açılabilir
                    for r in ["steward", "steward/stewards/iso"] {
                        re.write(&format!("{r}/.lock"), "");
                    }
                    re.write("steward/.ownership.lock", "");
                    let before = content(&re);
                    let dir = re.state.join(unwritable);
                    set_mode(&dir, 0o555);
                    let got = rust(&re, b, sc);
                    set_mode(&dir, 0o755);
                    assert!(
                        got.iter().all(Option::is_none),
                        "{ctx}: Python'a düşmeli: {got:?}"
                    );
                    // geri alınan belgeler anlamca eski halinde (yeniden seri hale getirilir): JSON eşitliği
                    let after = content(&re);
                    assert_eq!(
                        after.keys().collect::<Vec<_>>(),
                        before.keys().collect::<Vec<_>>(),
                        "{ctx}: dosya kümesi"
                    );
                    for (k, v) in &before {
                        let (x, y) = (
                            Json::parse(std::str::from_utf8(v).unwrap()).ok(),
                            Json::parse(std::str::from_utf8(&after[k]).unwrap()).ok(),
                        );
                        assert_eq!(x, y, "{ctx}: {k} geri alınmadı");
                    }
                    continue;
                }
                Expect::Defer => {
                    let re = fresh(b, sc);
                    let _live = spawn_live(&re, sc);
                    let before = content(&re);
                    assert!(
                        rust(&re, b, sc).iter().any(Option::is_none),
                        "{ctx}: Python'a düşmeli"
                    );
                    // ilk Python'a düşen isteğe dek hiçbir yazım olmamalı: tek istekli senaryolar
                    assert_eq!(content(&re), before, "{ctx}: yazmamalı");
                    defer_n += 1;
                }
                Expect::Same => {
                    let (pe, re) = (fresh(b, sc), fresh(b, sc));
                    let _live = spawn_live(&re, sc);
                    let py = python(&pe, b, sc);
                    let rs = rust(&re, b, sc);
                    assert_eq!(py.len(), rs.len(), "{ctx}");
                    for (i, (p, r)) in py.iter().zip(&rs).enumerate() {
                        let resp = p
                            .get("resp")
                            .unwrap_or_else(|| panic!("{ctx}: Python istisna verdi: {p:?}"));
                        let want = pyjson::dumps(resp);
                        assert_eq!(r.as_deref(), Some(want.as_str()), "{ctx}: yanıt #{i}");
                        if want.contains("\"ok\": true") {
                            moved_n += 1;
                        } else if want.contains("is running") {
                            refused_n += 1;
                        }
                    }
                    assert_eq!(state_of(&re, b), state_of(&pe, b), "{ctx}: belgeler");
                    same_n += 1;
                }
            }
        }
    }
    eprintln!("parite: {same_n} Same, {defer_n} Defer, {moved_n} taşıma, {refused_n} oturum reddi");
    assert!(moved_n >= 20 && refused_n >= 15);
}

/// R2-08: hedef kimliğin belgeleri yokken taşıma yarıda düşerse `dual`/`db` kipte de yoktan yaratılan satır ve dosya silinir;
/// proje iki kimlikte kalmaz, yeniden deneme başarılı olur.
#[test]
fn failed_transfer_removes_created_docs_in_db_modes() {
    const ISO: &str = "steward/stewards/iso/projects";
    let sc = sc("geri alma db", r#"{"project": "isop", "to": "oth"}"#)
        .with(&[("steward/stewards/oth/projects.json", "<yok>")]);
    for b in BACKENDS {
        let e = fresh(b, &sc);
        for r in ["steward", "steward/stewards/iso", "steward/stewards/oth"] {
            e.write(&format!("{r}/.lock"), "");
        }
        e.write("steward/.ownership.lock", "");
        let db = |sql: &str| {
            if b != Backend::Files {
                rusqlite::Connection::open(e.state.join("claudeops.db"))
                    .unwrap()
                    .execute_batch(sql)
                    .unwrap();
            }
        };
        if b == Backend::Db {
            // `db` kipte dosya yalnız aynadır: kaynak satırının yazımı da düşmeli
            db(&format!(
                "CREATE TRIGGER dur BEFORE UPDATE ON docs WHEN NEW.name = '{ISO}' BEGIN SELECT RAISE(ABORT, 'dur'); END;"
            ));
        }
        let before = content(&e);
        let iso = e.state.join("steward/stewards/iso");
        set_mode(&iso, 0o555);
        let got = rust(&e, b, &sc);
        set_mode(&iso, 0o755);
        assert_eq!(got, vec![None], "{b:?}: Python'a düşmeli");
        let after = content(&e);
        assert_eq!(
            after.keys().collect::<Vec<_>>(),
            before.keys().collect::<Vec<_>>(),
            "{b:?}: dosya kümesi"
        );
        if b != Backend::Files {
            let rows = state_of(&e, b);
            assert!(
                !rows
                    .iter()
                    .any(|(k, _)| k.starts_with("db:steward/stewards/oth/")),
                "{b:?}: hedefte satır kaldı"
            );
            // düşen adımın satırı da eski halinde (`dual`: satır dosyadan önce yazılır)
            let row = rows.iter().find(|(k, _)| k == &format!("db:{ISO}"));
            let row = Json::parse(std::str::from_utf8(&row.expect("kaynak satırı").1).unwrap());
            assert_eq!(row.ok(), Json::parse(ISO_PROJECTS).ok(), "{b:?}");
        }
        let diag = std::fs::read_to_string(e.state.join("diag.log")).unwrap_or_default();
        assert!(!diag.contains("rollback_failed"), "{b:?}: {diag}");
        if b == Backend::Db {
            db("DROP TRIGGER dur;");
        }
        assert_eq!(
            rust(&e, b, &sc)[0].as_deref(),
            Some(r#"{"ok": true, "project": "isop", "from": "iso", "to": "oth"}"#),
            "{b:?}: yeniden deneme"
        );
    }
}

/// Python tarafı belirlenimli: aynı senaryo iki kez aynı sonucu verir (karşılaştırmanın kendisi sağlam).
#[test]
fn python_side_is_deterministic() {
    let sc = sc("det", r#"{"project": "zqxa", "to": "iso"}"#);
    let (e1, e2) = (fresh(Backend::Files, &sc), fresh(Backend::Files, &sc));
    assert_eq!(
        python(&e1, Backend::Files, &sc),
        python(&e2, Backend::Files, &sc)
    );
    assert_eq!(state_of(&e1, Backend::Files), state_of(&e2, Backend::Files));
}

/// Taşıma sonucu elle doğrulanır (Python'dan bağımsız): açık/iletilmemiş sorular ve `project` alanlı işler yeni sahibe geçer.
#[test]
fn moves_open_questions_and_jobs_only() {
    let sc = sc("elle", r#"{"project": "zqxa", "to": "iso"}"#);
    let e = fresh(Backend::Files, &sc);
    let got = rust(&e, Backend::Files, &sc);
    assert_eq!(
        got[0].as_deref(),
        Some(r#"{"ok": true, "project": "zqxa", "from": "default", "to": "iso"}"#)
    );
    let ids = |rel: &str| -> Vec<String> {
        let v = Json::parse(&std::fs::read_to_string(e.state.join(rel)).unwrap()).unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r.get("id").and_then(Json::as_str).map(String::from))
            .collect()
    };
    assert_eq!(
        ids("steward/questions.json"),
        ["q2", "q4", "q5", "q6", "q7"]
    );
    assert_eq!(
        ids("steward/stewards/iso/questions.json"),
        ["iq", "iq2", "q1", "q3"]
    );
    assert_eq!(ids("steward/jobs.json"), ["j2", "j3"]);
    assert_eq!(ids("steward/stewards/iso/jobs.json"), ["x1", "j1", "j4"]);
    let projects = |rel: &str| {
        let v = Json::parse(&std::fs::read_to_string(e.state.join(rel)).unwrap()).unwrap();
        v.as_object().unwrap().keys().cloned().collect::<Vec<_>>()
    };
    assert!(!projects("steward/projects.json").contains(&"zqxa".to_string()));
    assert_eq!(
        projects("steward/stewards/iso/projects.json"),
        ["isop", "zqxdup", "zqxa"]
    );
}
