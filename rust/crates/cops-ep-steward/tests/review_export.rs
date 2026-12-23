//! C9 üçüncü dilim: `POST /api/steward/review/export` Rust eşi, GERÇEK `web_steward.http_post` ile aynı istek dizisinde BAYT BAYT
//! parite (yanıt + proje klasöründeki hedef dosyalar (+ izinleri) + `findings.json` + günlük + dual/db satırları). Her senaryo iki
//! ayrı geçici dünyada (Python / Rust) koşar: dünya = durum dizini + gerçek `git` depoları (ağ yok); mutlak yollar `<R>`a
//! normalleştirilir. Her şey `TestEnv` kökünde; Rust yanıtındaki her yolun o kökün altında olduğu, geçici dosya kalmadığı denetlenir.
//! Python tarafı: `fleet_status` GERÇEK (`web._fleet_status`), canlı süreç taraması varsayılan BOŞ (Rust tarama kurulu değilse bunu
//! bilemez: canlıya düşen ad `None`). `live` dolu senaryolarda (§29) tarama GERÇEK: dünyaya özgü `claude --remote-control <ad>` argv'li
//! uyku süreçleri (sırayla Python dünyasında, sonra Rust dünyasında; test sonunda öldürülür) hem Python `find_sessions` hem Rust
//! `live_scan` tarafından gerçek `/proc`ta görülür; makinedeki diğer oturumlar ad eşleşmediği için sonucu etkilemez.
mod common;
use common::*;
use cops_ep_state::pyjson;
use cops_ep_steward::post::{
    export_findings_local, handle_plus_scan, AutoRules, Clock, D_PLUS_PATHS,
};
use cops_procscan::Config;
use cops_state::{Backend, Json, Map, StateDocs};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

const EXPORT: &str = "/api/steward/review/export";
const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#;
/// Rapor dosyalarının sabit mtime'ı (`changed_after_review` karşılaştırması).
const REPORT_MTIME: u64 = 1_700_000_000;
/// Eski commit (rapordan ÖNCE) ve yeni commit (rapordan SONRA).
const OLD_COMMIT: &str = "2023-01-01T00:00:00Z";
const NEW_COMMIT: &str = "2023-12-01T00:00:00Z";

/// ep-steward `Map` = review-run `Map` (cops_state::Json IndexMap): aynı tür.
fn to_rr(m: &Map) -> Map {
    m.clone()
}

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
from claudeops.commands import web_steward as ws, web, web_review as wr
time.time = lambda: 1800000000.0
_real = time.strftime
time.strftime = lambda fmt, t=None: _real(fmt, time.gmtime(1800000000))
sw._new_id = lambda p: p + '20270115_080000_abcd'
ws._ACTIONS['fleet_status'] = web._fleet_status
if not os.environ.get('EXPORT_LIVE'):
    ws.find_sessions = lambda measure_cpu=True, **kw: []
for r in json.loads(sys.stdin.read()):
    try:
        if '__by' in r['body']:     # `by=` ile DOĞRUDAN `web_review.export_findings` (otomatik dışa aktarım yolu)
            b = dict(r['body'])
            cfg = ws.steward_config(parse_qs(r['query'])['steward'][0])
            print(json.dumps({'resp': wr.export_findings(cfg, b['project'], b['file'], by=b['__by'], states=tuple(b['states']))}))
            continue
        print(json.dumps({'resp': ws.http_post(r['path'], r['body'], parse_qs(r['query']))}))
    except BaseException as e:
        print(json.dumps({'exc': type(e).__name__}))";

enum Expect {
    /// Rust cevap verir, Python ile birebir.
    Same,
    /// Rust `None` (Python'a), hiçbir şey yazmaz. `py_ok`: Python gerçekten bir yanıt üretir (istisna değil).
    Defer { py_ok: bool },
}

struct Req {
    query: &'static str,
    body: String,
}

struct Sc {
    name: &'static str,
    reqs: Vec<Req>,
    setup: Box<dyn Fn(&Env)>,
    expect: Expect,
    /// Gerçek canlı tarama senaryosu: (süreç adı, `<R>/proj/<dizin>` = cwd). Boş = tarama yok/boş.
    live: Vec<(String, &'static str)>,
}

// ── dünya kurma yardımcıları ────────────────────────────────────────────────────────────────────────────────────────────

fn git(dir: &Path, args: &[&str], date: Option<&str>) {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1");
    if let Some(d) = date {
        c.env("GIT_COMMITTER_DATE", d).env("GIT_AUTHOR_DATE", d);
    }
    let o = c.output().expect("git");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// Gerçek git deposu: dosyalar yazılır, `date` tarihli tek commit.
fn repo(dir: &Path, files: &[(&str, &str)], date: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"], None);
    for (rel, data) in files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    git(dir, &["add", "-A"], None);
    git(dir, &["commit", "-q", "-m", "x"], Some(date));
}

fn put(path: &Path, data: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

fn set_mtime(path: &Path, secs: u64) {
    let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

/// `<R>/proj/<ad>` (proje klasörleri).
fn pdir(e: &Env, name: &str) -> std::path::PathBuf {
    e.root.join("proj").join(name)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Durum dizini: ayar, `instances.json` (ad -> klasör), `projects.json` (uzak host'lu projeler), bulgular.
fn base(e: &Env, inst: &[(&str, &str)], remote: &[&str], findings: &str) {
    e.write("settings.json", SETTINGS);
    let mut m = Map::new();
    for (name, dir) in inst {
        let mut rec = Map::new();
        rec.insert("cwd".into(), Json::from(s(&pdir(e, dir)).as_str()));
        m.insert((*name).into(), Json::Object(rec));
    }
    let mut doc = Map::new();
    doc.insert("version".into(), Json::Int(1));
    doc.insert("instances".into(), Json::Object(m));
    e.write("instances.json", Json::Object(doc).to_compact());
    let mut projects = Map::new();
    for r in remote {
        let mut rec = Map::new();
        rec.insert("host".into(), Json::from("yuhem"));
        projects.insert((*r).into(), Json::Object(rec));
    }
    e.write("steward/projects.json", Json::Object(projects).to_compact());
    e.write(
        "steward/stewards/rev/findings.json",
        findings.replace("@R@", &s(&e.root)),
    );
}

/// Rapor dosyası (sabit mtime); yol `@R@` ile bulgulara yazılır.
fn report(e: &Env, proj: &str) -> String {
    let p = e.state.join(format!(
        "steward/stewards/rev/reviews/{proj}/ucli/m1/20261201_000000.md"
    ));
    put(&p, "# rapor\n");
    set_mtime(&p, REPORT_MTIME);
    s(&p)
}

/// Bulgu kaydı (`findings.json` değeri).
fn f(
    project: &str,
    state: &str,
    sev: &str,
    where_: &str,
    title: &str,
    body: &str,
    rf: &str,
) -> String {
    let mut m = Map::new();
    for (k, v) in [
        ("project", project),
        ("state", state),
        ("severity", sev),
        ("where", where_),
        ("title", title),
        ("body", body),
        ("review_file", rf),
    ] {
        m.insert(k.into(), Json::from(v));
    }
    Json::Object(m).to_compact()
}

fn doc(rows: &[(&str, String)]) -> String {
    let mut m = Map::new();
    for (id, r) in rows {
        m.insert((*id).into(), Json::parse(r).unwrap());
    }
    Json::Object(m).to_compact()
}

fn req(body: &str) -> Req {
    Req {
        query: "steward=rev",
        body: body.to_string(),
    }
}

fn same(name: &'static str, reqs: Vec<Req>, setup: impl Fn(&Env) + 'static) -> Sc {
    Sc {
        name,
        reqs,
        setup: Box::new(setup),
        expect: Expect::Same,
        live: vec![],
    }
}

/// [`same`] + gerçek canlı tarama: `live` süreçleri iki dünyada da (sırayla) ayakta tutulur.
fn same_live(
    name: &'static str,
    live: Vec<(String, &'static str)>,
    reqs: Vec<Req>,
    setup: impl Fn(&Env) + 'static,
) -> Sc {
    Sc {
        live,
        ..same(name, reqs, setup)
    }
}

fn defer(name: &'static str, py_ok: bool, reqs: Vec<Req>, setup: impl Fn(&Env) + 'static) -> Sc {
    Sc {
        name,
        reqs,
        setup: Box::new(setup),
        expect: Expect::Defer { py_ok },
        live: vec![],
    }
}

/// Tek git projesi (`proj`), `a.py` içinde `alpha` tanımlayıcısı var.
fn simple_world(e: &Env, rows: &[(&str, String)], extra: &[(&str, &str)]) {
    let mut files = vec![("a.py", "def alpha():\n    pass\n"), ("README", "r\n")];
    files.extend_from_slice(extra);
    repo(&pdir(e, "proj"), &files, OLD_COMMIT);
    base(e, &[("proj", "proj")], &[], &doc(rows));
}

fn row(
    id: &'static str,
    e: &Env,
    state: &str,
    title: &str,
    where_: &str,
) -> (&'static str, String) {
    (
        id,
        f(
            "proj",
            state,
            "high",
            where_,
            title,
            "gövde",
            &report(e, "proj"),
        ),
    )
}

// ── senaryolar ─────────────────────────────────────────────────────────────────────────────────────────────────────────

fn scenarios() -> Vec<Sc> {
    let proj = r#"{"project": "proj"}"#;
    let mut v: Vec<Sc> = Vec::new();

    // ── by="auto" (otomatik dışa aktarım; `web_review.export_findings(by="auto")`) ──
    let auto = |states: &str, file: &str| {
        format!(
            r#"{{"project": "proj", "__by": "auto", "states": ["{states}"], "file": "{file}"}}"#
        )
    };
    v.push(same(
        "auto: temiz bulgular yazılır, exported_by",
        vec![req(&auto("approved", "TODO.md"))],
        |e| {
            simple_world(
                e,
                &[
                    row("r1", e, "approved", "`alpha` eksik", "a.py:1"),
                    row("r2", e, "approved", "ikinci", "README:1"),
                ],
                &[],
            )
        },
    ));
    v.push(same(
        "auto: gerçek gizli değer atlanır, diğeri yazılır",
        vec![req(&auto("approved", "TODO.md"))],
        |e| {
            simple_world(
                e,
                &[
                    row(
                        "r1",
                        e,
                        "approved",
                        "config password=hunter2hunter2xyz sızıyor",
                        "a.py:1",
                    ),
                    row("r2", e, "approved", "`alpha` temiz", "a.py:1"),
                ],
                &[],
            )
        },
    ));
    v.push(same(
        "auto: tüm bulgular gizli -> yazılacak yok",
        vec![req(&auto("approved", "TODO.md"))],
        |e| {
            simple_world(
                e,
                &[row(
                    "r1",
                    e,
                    "approved",
                    "api_key=sk-abcdef0123456789abcdef0123 var",
                    "a.py:1",
                )],
                &[],
            )
        },
    ));
    v.push(same(
        "auto: gövdede gizli desen -> gövde çıkar",
        vec![req(&auto("approved", "TODO.md"))],
        |e| {
            let rf = report(e, "proj");
            let rows = [(
                "r1",
                f(
                    "proj",
                    "approved",
                    "high",
                    "a.py:1",
                    "`alpha` temiz başlık",
                    "token password: hunter2hunter2xyz burada",
                    &rf,
                ),
            )];
            simple_world(e, &rows, &[])
        },
    ));
    v.push(same(
        "auto: yalnız sözcük (değer yok) maskeleme no-op, yazılır",
        vec![req(&auto("approved", "TODO.md"))],
        |e| {
            simple_world(
                e,
                &[row(
                    "r1",
                    e,
                    "approved",
                    "`alpha` parola sıfırlama akışı eksik",
                    "a.py:1",
                )],
                &[],
            )
        },
    ));
    v.push(same(
        "auto: unclear -> TOBEDECIDED.md",
        vec![req(&auto("unclear", "TOBEDECIDED.md"))],
        |e| {
            simple_world(
                e,
                &[row("r1", e, "unclear", "`alpha` belirsiz", "a.py:1")],
                &[],
            )
        },
    ));
    v.push(same(
        "auto: ikinci çağrı already (çift yazma yok)",
        vec![
            req(&auto("approved", "TODO.md")),
            req(&auto("approved", "TODO.md")),
        ],
        |e| {
            simple_world(
                e,
                &[row("r1", e, "approved", "`alpha` eksik", "a.py:1")],
                &[],
            )
        },
    ));
    v.push(same("bulgu yok", vec![req(proj)], |e| {
        simple_world(e, &[], &[])
    }));
    v.push(same("tek bulgu, hedef yok", vec![req(proj)], |e| {
        simple_world(
            e,
            &[row("r1", e, "approved", "`alpha` eksik", "a.py:1")],
            &[],
        )
    }));
    v.push(same("çok bulgu, hedef var", vec![req(proj)], |e| {
        let rows = [
            row("r10", e, "approved", "`alpha` birinci", "a.py:1"),
            row("r2", e, "approved", "ikinci sorun", "README:2"),
            row("R1", e, "approved", "üçüncü", "a.py"),
            row("r3", e, "verified", "onaysız", "a.py:1"),
            row("r4", e, "exported", "çoktan", "a.py:1"),
            (
                "r5",
                f("baska", "approved", "low", "x.py:1", "başka proje", "g", ""),
            ),
        ];
        simple_world(
            e,
            &rows,
            &[("TODO.md", "# TODO\n\n- [ ] eski\n\n## Başka\nx\n")],
        )
    }));
    v.push(same("mevcut başlığın altına", vec![req(proj)], |e| {
        let rows = [row("r1", e, "approved", "`alpha` yeni", "a.py:1")];
        simple_world(
            e,
            &rows,
            &[(
                "TODO.md",
                "# T\n\n## Review bulguları (2026-01-01)\n- [ ] (review r0) [high] a.py:1: eski (kaynak: x)\n",
            )],
        )
    }));
    v.push(same("zaten dosyada", vec![req(proj), req(proj)], |e| {
        let rows = [row("r1", e, "approved", "`alpha` x", "a.py:1")];
        simple_world(e, &rows, &[("TODO.md", "# T\n- [ ] (review r1) var\n")])
    }));
    v.push(same("eskimiş bulgu + geçerli", vec![req(proj)], |e| {
        let rows = [
            row("r1", e, "approved", "`yokOlanIsim` kayıp", "a.py:1"),
            row("r2", e, "approved", "`alpha` duruyor", "a.py:2"),
            row("r3", e, "unclear", "ad yok", "a.py:3"),
        ];
        simple_world(e, &rows, &[])
    }));
    v.push(same("hepsi eskimiş", vec![req(proj)], |e| {
        let rows = [
            row("r1", e, "approved", "`yok1` kayıp", "a.py:1"),
            row("r2", e, "approved", "`yok2.metot` kayıp", "a.py:2"),
        ];
        simple_world(e, &rows, &[("TODO.md", "# T\n")])
    }));
    v.push(same("gizli bilgi redaksiyonu", vec![req(proj)], |e| {
        let rf = report(e, "proj");
        let rows = [
            (
                "r1",
                f(
                    "proj",
                    "approved",
                    "high",
                    "a.py:1",
                    "DSN postgresql://user:SuperGizli123@db.example/x sızıyor",
                    "gövde api_key=abcdef1234567890 ve ghp_abcdefghijklmnopqrstuvwxyz0123",
                    &rf,
                ),
            ),
            (
                "r2",
                f(
                    "proj",
                    "approved",
                    "low",
                    "a.py:2",
                    "Bearer abcdefghijklmnop12345678 başlığı",
                    "g",
                    &rf,
                ),
            ),
        ];
        simple_world(e, &rows, &[])
    }));
    v.push(same(
        "kind tbd",
        vec![Req {
            query: "steward=rev",
            body: r#"{"project": "proj", "kind": "tbd"}"#.into(),
        }],
        |e| {
            simple_world(
                e,
                &[row("r1", e, "approved", "`alpha` karar", "a.py:1")],
                &[("TOBEDECIDED.md", "# TBD\n")],
            )
        },
    ));
    fn unv(e: &Env) {
        let rf = report(e, "proj");
        let rows = [
            (
                "r1",
                f(
                    "proj",
                    "new",
                    "high",
                    "a.py:1",
                    "`alpha` düz hata",
                    "g",
                    &rf,
                ),
            ),
            (
                "r2",
                f(
                    "proj",
                    "unclear",
                    "low",
                    "a.py:2",
                    "politika tercih edilmeli",
                    "belirsiz davranış",
                    &rf,
                ),
            ),
            (
                "r3",
                f("proj", "new", "low", "a.py:3", "başka hata", "g", &rf),
            ),
            (
                "r4",
                f("proj", "approved", "low", "a.py:3", "onaylı", "g", &rf),
            ),
        ];
        simple_world(e, &rows, &[]);
    }
    v.push(same(
        "kind rtodo",
        vec![Req {
            query: "steward=rev",
            body: r#"{"project": "proj", "kind": "rtodo"}"#.into(),
        }],
        unv,
    ));
    v.push(same(
        "kind rtbd",
        vec![Req {
            query: "steward=rev",
            body: r#"{"project": "proj", "kind": "rtbd"}"#.into(),
        }],
        unv,
    ));
    v.push(same(
        "kind rtodo mevcut not",
        vec![Req {
            query: "steward=rev",
            body: r#"{"project": "proj", "kind": "rtodo"}"#.into(),
        }],
        |e| {
            let rf = report(e, "proj");
            let mut r = Json::parse(&f("proj", "new", "low", "a.py:3", "x", "g", &rf)).unwrap();
            r.as_object_mut()
                .unwrap()
                .insert("note".into(), Json::from("eski not"));
            simple_world(e, &[("r1", r.to_compact())], &[]);
        },
    ));
    v.push(same(
        "kind geçersiz",
        vec![
            Req {
                query: "steward=rev",
                body: r#"{"project": "proj", "kind": "foo"}"#.into(),
            },
            Req {
                query: "steward=rev",
                body: r#"{"project": "proj", "kind": 5}"#.into(),
            },
        ],
        |e| simple_world(e, &[], &[]),
    ));
    v.push(same(
        "proje geçersiz/boş",
        vec![
            req(r#"{"project": "Bad Name"}"#),
            req("{}"),
            req(r#"{"project": 5}"#),
            req(r#"{"project": ["proj"]}"#),
            req(r#"{"project": "  "}"#),
        ],
        |e| simple_world(e, &[], &[]),
    ));
    v.push(same(
        "proje adı boşluklu",
        vec![req(r#"{"project": " proj "}"#)],
        |e| simple_world(e, &[row("r1", e, "approved", "`alpha` x", "a.py:1")], &[]),
    ));
    v.push(same("proje klasörü yok", vec![req(proj)], |e| {
        // kayıtlı klasör diskte yok
        base(e, &[("proj", "yokKlasor")], &[], "{}");
    }));
    v.push(defer(
        "bilinmeyen proje",
        true,
        vec![req(r#"{"project": "yokproje"}"#)],
        |e| simple_world(e, &[], &[]),
    ));
    v.push(defer(
        "uzak proje",
        true,
        vec![req(r#"{"project": "rem"}"#)],
        |e| {
            repo(&pdir(e, "rem"), &[("a.py", "x\n")], OLD_COMMIT);
            base(
                e,
                &[("rem", "rem")],
                &["rem"],
                &doc(&[row("r1", e, "approved", "t", "a.py:1")]),
            );
        },
    ));
    v.push(same(
        "beyin eylemi",
        vec![req(r#"{"project": "proj", "actor": "brain"}"#)],
        |e| simple_world(e, &[row("r1", e, "approved", "t", "a.py:1")], &[]),
    ));
    v.push(same(
        "reviewer değil",
        vec![
            Req {
                query: "steward=iso",
                body: proj.into(),
            },
            Req {
                query: "",
                body: proj.into(),
            },
        ],
        |e| simple_world(e, &[row("r1", e, "approved", "t", "a.py:1")], &[]),
    ));
    v.push(same(
        "kimlik gövdeden",
        vec![Req {
            query: "",
            body: r#"{"project": "proj", "steward": "rev"}"#.into(),
        }],
        |e| simple_world(e, &[row("r1", e, "approved", "`alpha` t", "a.py:1")], &[]),
    ));
    v.push(defer(
        "bilinmeyen kimlik",
        true,
        vec![Req {
            query: "steward=yok",
            body: proj.into(),
        }],
        |e| simple_world(e, &[row("r1", e, "approved", "t", "a.py:1")], &[]),
    ));

    // ── değişiklik işareti (gerçek git) ─────────────────────────────────────────────────────────────────────────────
    v.push(same(
        "dosya rapordan sonra değişti",
        vec![req(proj)],
        |e| {
            repo(
                &pdir(e, "proj"),
                &[("a.py", "def alpha():\n    pass\n")],
                NEW_COMMIT,
            );
            base(
                e,
                &[("proj", "proj")],
                &[],
                &doc(&[row("r1", e, "approved", "`alpha` x", "a.py:1")]),
            );
        },
    ));
    v.push(same(
        "dosya rapordan önce (değişmedi)",
        vec![req(proj)],
        |e| simple_world(e, &[row("r1", e, "approved", "`alpha` x", "a.py:1")], &[]),
    ));
    v.push(same("where dosyası yok", vec![req(proj)], |e| {
        simple_world(
            e,
            &[
                row("r1", e, "approved", "`alpha` x", "yok.py:1"),
                row("r2", e, "approved", "y", "../disari.py:1"),
            ],
            &[],
        )
    }));
    v.push(same("where markdown bağlantısı", vec![req(proj)], |e| {
        simple_world(
            e,
            &[row(
                "r1",
                e,
                "approved",
                "`alpha` x",
                "[a.py:1](file:///x/a.py#L1)",
            )],
            &[],
        )
    }));

    // ── hedef dosya biçimleri ───────────────────────────────────────────────────────────────────────────────────────
    v.push(same("hedef CRLF", vec![req(proj)], |e| {
        simple_world(
            e,
            &[row("r1", e, "approved", "`alpha` x", "a.py:1")],
            &[("TODO.md", "# T\r\n\r\n- [ ] a\r\n")],
        )
    }));
    v.push(same("hedef boş dosya", vec![req(proj)], |e| {
        simple_world(
            e,
            &[row("r1", e, "approved", "`alpha` x", "a.py:1")],
            &[("TODO.md", "")],
        )
    }));
    v.push(same("unicode ve emoji", vec![req(proj)], |e| {
        let rf = report(e, "proj");
        let rows = [(
            "r1",
            f(
                "proj",
                "approved",
                "orta",
                "a.py:1",
                "Çalışma `alpha` İşlem ğüşıö 😀",
                "gövde",
                &rf,
            ),
        )];
        simple_world(e, &rows, &[("TODO.md", "# Görevler ğ\n")])
    }));
    v.push(defer("hedef dizin", false, vec![req(proj)], |e| {
        simple_world(e, &[row("r1", e, "approved", "`alpha` x", "a.py:1")], &[]);
        std::fs::create_dir_all(pdir(e, "proj").join("TODO.md")).unwrap();
    }));
    v.push(defer("yazma izni yok", false, vec![req(proj)], |e| {
        simple_world(e, &[row("r1", e, "approved", "`alpha` x", "a.py:1")], &[]);
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(pdir(e, "proj"), std::fs::Permissions::from_mode(0o555)).unwrap();
    }));
    v.push(defer("hedef UTF-8 değil", false, vec![req(proj)], |e| {
        simple_world(e, &[row("r1", e, "approved", "`alpha` x", "a.py:1")], &[]);
        std::fs::write(pdir(e, "proj").join("TODO.md"), [0xffu8, 0xfe, b'x']).unwrap();
    }));

    // ── git deposu olmayan klasör, sahte .git ───────────────────────────────────────────────────────────────────────
    v.push(same("git deposu olmayan klasör", vec![req(proj)], |e| {
        let d = pdir(e, "proj");
        put(&d.join("a.py"), "def alpha():\n    pass\n");
        base(
            e,
            &[("proj", "proj")],
            &[],
            &doc(&[row("r1", e, "approved", "`alpha` x", "a.py:1")]),
        );
    }));
    v.push(defer(
        "sahte .git (git hata verir)",
        true,
        vec![req(proj)],
        |e| {
            let d = pdir(e, "proj");
            put(&d.join("a.py"), "def alpha():\n    pass\n");
            std::fs::create_dir_all(d.join(".git")).unwrap();
            base(
                e,
                &[("proj", "proj")],
                &[],
                &doc(&[row("r1", e, "approved", "`alpha` x", "a.py:1")]),
            );
        },
    ));

    // ── sembolik bağlı hedef, worktree ──────────────────────────────────────────────────────────────────────────────
    v.push(same(
        "worktree not bağı ana depoya",
        vec![req(proj)],
        |e| {
            let main = pdir(e, "main");
            repo(
                &main,
                &[("a.py", "def alpha():\n    pass\n"), ("TODO.md", "# ana\n")],
                OLD_COMMIT,
            );
            let wt = pdir(e, "proj");
            git(&main, &["worktree", "add", "-q", "-b", "wt", &s(&wt)], None);
            let _ = std::fs::remove_file(wt.join("TODO.md"));
            std::os::unix::fs::symlink(main.join("TODO.md"), wt.join("TODO.md")).unwrap();
            base(
                e,
                &[("proj", "proj")],
                &[],
                &doc(&[row("r1", e, "approved", "`alpha` x", "a.py:1")]),
            );
        },
    ));
    v.push(same(
        "sembolik bağ yabancı dosyaya",
        vec![req(proj)],
        |e| {
            simple_world(e, &[row("r1", e, "approved", "`alpha` x", "a.py:1")], &[]);
            put(&e.root.join("disarida.md"), "# dışarıda\n");
            std::os::unix::fs::symlink(e.root.join("disarida.md"), pdir(e, "proj").join("TODO.md"))
                .unwrap();
        },
    ));
    v.push(same("sembolik bağ kopuk", vec![req(proj)], |e| {
        simple_world(e, &[row("r1", e, "approved", "`alpha` x", "a.py:1")], &[]);
        std::os::unix::fs::symlink(e.root.join("yok.md"), pdir(e, "proj").join("TODO.md")).unwrap();
    }));
    v.push(same(
        "sembolik bağ kendi dizininde (worktree değil)",
        vec![req(proj)],
        |e| {
            simple_world(
                e,
                &[row("r1", e, "approved", "`alpha` x", "a.py:1")],
                &[("DIGER.md", "# d\n")],
            );
            std::os::unix::fs::symlink("DIGER.md", pdir(e, "proj").join("TODO.md")).unwrap();
        },
    ));

    // ── başka projenin deposuna (where öneki) ───────────────────────────────────────────────────────────────────────
    v.push(same(
        "where öneki başka projenin deposu",
        vec![req(proj)],
        |e| {
            repo(&pdir(e, "proj"), &[("a.py", "x\n")], OLD_COMMIT);
            repo(
                &pdir(e, "other"),
                &[("py/b.py", "def beta():\n    pass\n")],
                OLD_COMMIT,
            );
            let rows = [
                row("r1", e, "approved", "`beta` kayıp", "other/py/b.py:1"),
                row("r2", e, "approved", "`gamma` yok", "other/py/b.py:2"),
                row("r3", e, "approved", "kendi", "a.py:1"),
            ];
            base(e, &[("proj", "proj"), ("other", "other")], &[], &doc(&rows));
        },
    ));
    v.push(same(
        "where öneki: git olmayan hedef çözülemez",
        vec![req(proj)],
        |e| {
            // `proj` git deposu değil, `other/` alt dizini var; `other` kayıtlı ama git deposu değil: yazılacak yer yok
            let d = pdir(e, "proj");
            put(&d.join("other/b.py"), "def beta():\n    pass\n");
            put(&pdir(e, "other").join("b.py"), "x\n");
            base(
                e,
                &[("proj", "proj"), ("other", "other")],
                &[],
                &doc(&[row("r1", e, "approved", "`beta` x", "other/b.py:1")]),
            );
        },
    ));
    v.push(same(
        "where öneki: iki kök, biri bağ reddi",
        vec![req(proj)],
        |e| {
            repo(&pdir(e, "proj"), &[("a.py", "x\n")], OLD_COMMIT);
            repo(
                &pdir(e, "other"),
                &[("b.py", "def beta():\n    pass\n"), ("DIGER.md", "d\n")],
                OLD_COMMIT,
            );
            std::os::unix::fs::symlink("DIGER.md", pdir(e, "other").join("TODO.md")).unwrap();
            let rows = [
                row("r1", e, "approved", "kendi", "a.py:1"),
                row("r2", e, "approved", "`beta` x", "other/b.py:1"),
            ];
            base(e, &[("proj", "proj"), ("other", "other")], &[], &doc(&rows));
        },
    ));
    v.push(defer(
        "where öneki bilinmeyen proje (canlı tarama gerekir)",
        true,
        vec![req(proj)],
        |e| {
            repo(&pdir(e, "proj"), &[("a.py", "x\n")], OLD_COMMIT);
            let rows = [row("r1", e, "approved", "kendi", "bilinmeyenx/b.py:1")];
            base(e, &[("proj", "proj")], &[], &doc(&rows));
        },
    ));
    v.push(defer(
        "iki grup aynı dosyaya çıkar",
        true,
        vec![req(proj)],
        |e| {
            let main = pdir(e, "main");
            repo(
                &main,
                &[("a.py", "def alpha():\n    pass\n"), ("TODO.md", "# ana\n")],
                OLD_COMMIT,
            );
            let wt = pdir(e, "proj");
            git(&main, &["worktree", "add", "-q", "-b", "wt", &s(&wt)], None);
            let _ = std::fs::remove_file(wt.join("TODO.md"));
            std::os::unix::fs::symlink(main.join("TODO.md"), wt.join("TODO.md")).unwrap();
            let rows = [
                row("r1", e, "approved", "`alpha` x", "a.py:1"),
                row("r2", e, "approved", "`alpha` y", "main/a.py:1"),
            ];
            base(e, &[("proj", "proj"), ("main", "main")], &[], &doc(&rows));
        },
    ));

    // ── yalnız canlı taramanın bulabildiği proje (§29): fleet/instances'ta YOK, gerçek `claude --remote-control` süreci ─────────
    // Ad süreç başına benzersiz (makinedeki gerçek oturumlarla çakışmasın); `valid_name` uyumlu.
    let lname = |b: &str| format!("{b}{}", std::process::id());
    let (lo, lx, lz) = (lname("lsonly"), lname("lsother"), lname("lsdecoy"));
    {
        let (lo, body) = (lo.clone(), format!(r#"{{"project": "{}"}}"#, lo));
        v.push(same_live(
            "yalnız canlı tarama: proje klasörü",
            vec![(lo.clone(), "scanonly")],
            vec![req(&body), req(&body)],
            move |e| {
                repo(
                    &pdir(e, "scanonly"),
                    &[
                        ("a.py", "def alpha():\n    pass\n"),
                        ("TODO.md", "# T\n\n- [ ] eski\n"),
                    ],
                    OLD_COMMIT,
                );
                let rf = report(e, &lo);
                let rows = [
                    (
                        "r1",
                        f(&lo, "approved", "high", "a.py:1", "`alpha` eksik", "g", &rf),
                    ),
                    (
                        "r2",
                        f(
                            &lo,
                            "approved",
                            "low",
                            "a.py:2",
                            "`yokOlan` kayıp",
                            "g",
                            &rf,
                        ),
                    ),
                    (
                        "r3",
                        f(&lo, "verified", "low", "a.py:3", "onaysız", "g", &rf),
                    ),
                ];
                base(e, &[], &[], &doc(&rows));
            },
        ));
    }
    {
        let (lo, body) = (
            lo.clone(),
            format!(r#"{{"project": "{}", "kind": "tbd"}}"#, lo),
        );
        v.push(same_live(
            "yalnız canlı tarama: kind tbd, hedef dosya yok",
            vec![(lo.clone(), "scanonly")],
            vec![req(&body)],
            move |e| {
                repo(
                    &pdir(e, "scanonly"),
                    &[("a.py", "def alpha():\n    pass\n")],
                    OLD_COMMIT,
                );
                let rf = report(e, &lo);
                let rows = [(
                    "r1",
                    f(&lo, "approved", "high", "a.py:1", "`alpha` karar", "g", &rf),
                )];
                base(e, &[], &[], &doc(&rows));
            },
        ));
    }
    {
        // süreç var ama AD başka: canlı taramada çözülemez -> "project folder not found" (Python ile aynı; Rust cevaplar)
        let (lo, lz, body) = (
            lo.clone(),
            lz.clone(),
            format!(r#"{{"project": "{}"}}"#, lo),
        );
        v.push(same_live(
            "canlı tarama kurulu, ad eşleşmez: klasör yok",
            vec![(lz, "scanonly")],
            vec![req(&body)],
            move |e| {
                repo(&pdir(e, "scanonly"), &[("a.py", "x\n")], OLD_COMMIT);
                base(e, &[], &[], &doc(&[]));
                let _ = &lo;
            },
        ));
    }
    {
        // proje instances'ta; `where` önekindeki BAŞKA proje yalnız canlıda görünür: kendi deposuna yazılır, kendi deposu eskimiş bulgu
        let (lx, body) = (lx.clone(), r#"{"project": "proj"}"#);
        v.push(same_live(
            "where öneki: yalnız canlı tarama bulur",
            vec![(lx.clone(), "other")],
            vec![req(body)],
            move |e| {
                repo(&pdir(e, "proj"), &[("a.py", "x\n")], OLD_COMMIT);
                repo(
                    &pdir(e, "other"),
                    &[("py/b.py", "def beta():\n    pass\n")],
                    OLD_COMMIT,
                );
                let rows = [
                    row(
                        "r1",
                        e,
                        "approved",
                        "`beta` kayıp",
                        &format!("{lx}/py/b.py:1"),
                    ),
                    row(
                        "r2",
                        e,
                        "approved",
                        "`gamma` yok",
                        &format!("{lx}/py/b.py:2"),
                    ),
                    row("r3", e, "approved", "kendi", "a.py:1"),
                ];
                base(e, &[("proj", "proj")], &[], &doc(&rows));
            },
        ));
    }
    {
        // tarama kurulu, önek HİÇBİR yerde yok: depo çözülemez (Defer değil, Python ile aynı hata yanıtı)
        let lz = lz.clone();
        v.push(same_live(
            "where öneki bilinmeyen proje, tarama kurulu",
            vec![(lz, "decoy")],
            vec![req(r#"{"project": "proj"}"#)],
            |e| {
                repo(&pdir(e, "proj"), &[("a.py", "x\n")], OLD_COMMIT);
                repo(&pdir(e, "decoy"), &[("a.py", "x\n")], OLD_COMMIT);
                let rows = [row("r1", e, "approved", "kendi", "bilinmeyenx/b.py:1")];
                base(e, &[("proj", "proj")], &[], &doc(&rows));
            },
        ));
    }
    {
        // instances ve canlı tarama AYNI adı verir: instances kazanır (tarama çağrılmaz); canlı sürecin cwd'si başka klasör
        let (lo, body) = (lo.clone(), format!(r#"{{"project": "{}"}}"#, lo));
        v.push(same_live(
            "instances canlı taramadan önce gelir",
            vec![(lo.clone(), "decoy")],
            vec![req(&body)],
            move |e| {
                repo(
                    &pdir(e, "scanonly"),
                    &[("a.py", "def alpha():\n    pass\n")],
                    OLD_COMMIT,
                );
                repo(
                    &pdir(e, "decoy"),
                    &[("a.py", "def alpha():\n    pass\n")],
                    OLD_COMMIT,
                );
                let rf = report(e, &lo);
                let rows = [(
                    "r1",
                    f(&lo, "approved", "high", "a.py:1", "`alpha` x", "g", &rf),
                )];
                base(e, &[(lo.as_str(), "scanonly")], &[], &doc(&rows));
            },
        ));
    }

    // ── bozuk/beklenmeyen depo ──────────────────────────────────────────────────────────────────────────────────────
    v.push(defer("bozuk findings.json", true, vec![req(proj)], |e| {
        simple_world(e, &[], &[]);
        e.write("steward/stewards/rev/findings.json", "{bozuk");
    }));
    v.push(defer("findings.json liste", true, vec![req(proj)], |e| {
        simple_world(e, &[], &[]);
        e.write("steward/stewards/rev/findings.json", "[1, 2]");
    }));
    v.push(same("findings yok / bozuk kayıtlar", vec![req(proj)], |e| {
        simple_world(e, &[], &[]);
        e.write(
            "steward/stewards/rev/findings.json",
            r#"{"a": 5, "b": [1], "c": {"project": "proj", "state": "approved", "title": 7, "where": null, "severity": ""}}"#,
        );
    }));
    v
}

// ── karşılaştırma ───────────────────────────────────────────────────────────────────────────────────────────────────────

fn norm(bytes: &[u8], root: &Path) -> Vec<u8> {
    let r = s(root);
    String::from_utf8_lossy(bytes)
        .replace(&r, "<R>")
        .into_bytes()
}

/// Dünyadaki dosyalar (`.git`, kilit, `home/`, DB yan dosyaları ve `diag.log` hariç); sembolik bağlar hedef adıyla, normal dosyalar
/// izin bitleriyle. Yollar ve içerik `<R>`a normalleştirilir.
fn world(root: &Path) -> BTreeMap<String, Vec<u8>> {
    use std::os::unix::fs::PermissionsExt;
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for ent in rd {
            let p = ent.unwrap().path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if rel == "home"
                || name == ".git"
                || name.ends_with(".lock")
                || name == "diag.log"
                || name.starts_with("claudeops.db")
            {
                continue;
            }
            let md = std::fs::symlink_metadata(&p).unwrap();
            if md.file_type().is_symlink() {
                let t = std::fs::read_link(&p).unwrap();
                out.insert(rel, norm(format!("-> {}", t.display()).as_bytes(), root));
            } else if md.is_dir() {
                out.insert(rel, b"<dizin>".to_vec());
                stack.push(p);
            } else {
                let mut data = format!("mode {:o}\n", md.permissions().mode() & 0o777).into_bytes();
                data.extend(norm(&std::fs::read(&p).unwrap_or_default(), root));
                out.insert(rel, data);
            }
        }
    }
    out
}

fn db_rows(e: &Env, b: Backend) -> Vec<(String, Vec<u8>)> {
    if b == Backend::Files {
        return vec![];
    }
    let c = rusqlite::Connection::open(e.state.join("claudeops.db")).unwrap();
    let mut st = c
        .prepare("SELECT name, body FROM docs ORDER BY name")
        .unwrap();
    st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            norm(r.get::<_, String>(1)?.as_bytes(), &e.root),
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn python(e: &Env, b: Backend, sc: &Sc) -> Vec<Json> {
    let reqs = Json::Array(
        sc.reqs
            .iter()
            .map(|r| {
                let mut m = Map::new();
                m.insert("path".into(), Json::from(EXPORT));
                m.insert("query".into(), Json::from(r.query));
                m.insert("body".into(), Json::parse(&r.body).unwrap());
                Json::Object(m)
            })
            .collect(),
    );
    let extra: &[(&str, &Path)] = if sc.live.is_empty() {
        &[]
    } else {
        &[("EXPORT_LIVE", Path::new("1"))]
    };
    let (ok, out, err) = e.py_try(mode(b), PY, &reqs.to_compact(), extra);
    assert!(ok, "python süreci düştü ({}):\n{err}", sc.name);
    out.lines().map(|l| Json::parse(l).unwrap()).collect()
}

fn rust(e: &Env, b: Backend, sc: &Sc) -> Vec<Option<String>> {
    let docs = StateDocs::isolated(e.dir(), Some(b), "");
    let resolve = |_: &str, n: &str| Some(n.to_string());
    let cfg = Config::for_dirs(&e.home, &e.state);
    let scan = (!sc.live.is_empty()).then_some(&cfg);
    sc.reqs
        .iter()
        .map(|r| {
            let body = Json::parse(&r.body).unwrap();
            if let Some(by) = body.get("__by").and_then(Json::as_str) {
                let states: Vec<String> = body
                    .get("states")
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                let st: Vec<&str> = states.iter().map(String::as_str).collect();
                let rules = AutoRules {
                    export_sensitive: &|m: &Map| cops_review_run::side::export_sensitive(&to_rr(m)),
                    body_sensitive: &|m: &Map| cops_review_run::side::body_sensitive(&to_rr(m)),
                };
                return export_findings_local(
                    &docs,
                    &clock(),
                    "rev",
                    scan,
                    body.get("project").unwrap().as_str().unwrap(),
                    body.get("file").unwrap().as_str().unwrap(),
                    &st,
                    by,
                    Some(&rules),
                )
                .map(|v| pyjson::dumps(&v));
            }
            handle_plus_scan(&docs, EXPORT, r.query, &body, &clock(), &resolve, scan)
                .map(|v| pyjson::dumps(&v))
        })
        .collect()
}

/// Geçici dosya (`*.tmp`) kalmamalı.
fn no_stray_tmp(root: &Path, ctx: &str) {
    for k in world(root).keys() {
        assert!(!k.ends_with(".tmp"), "{ctx}: geçici dosya kaldı: {k}");
    }
}

/// Senaryonun canlı süreçleri (cwd = dünyanın `proj/<dizin>`i); düşünce yalnız bu çocuklar öldürülür.
fn spawn_live(e: &Env, sc: &Sc) -> Vec<Sleeper> {
    sc.live
        .iter()
        .map(|(name, dir)| Sleeper::spawn(name, &pdir(e, dir)))
        .collect()
}

fn restore_perms(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let p = root.join("proj/proj");
    if p.exists() {
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn review_export_parity_with_python() {
    assert!(D_PLUS_PATHS.contains(&EXPORT));
    let scs = scenarios();
    assert!(scs.len() >= 25, "senaryo sayısı {}", scs.len());
    let (mut same_n, mut defer_n, mut ok_n) = (0, 0, 0);
    for b in BACKENDS {
        for sc in &scs {
            let ctx = format!("{b:?} {}", sc.name);
            let (pe, re) = (env(b), env(b));
            (sc.setup)(&pe);
            (sc.setup)(&re);
            match sc.expect {
                Expect::Same => {
                    // canlı süreçler dünya başına SIRAYLA ayakta (iki dünyada aynı adlı iki süreç Python'a çift eşleşme verirdi)
                    let py = {
                        let _live = spawn_live(&pe, sc);
                        python(&pe, b, sc)
                    };
                    restore_perms(&pe.root);
                    let rs = {
                        let _live = spawn_live(&re, sc);
                        rust(&re, b, sc)
                    };
                    restore_perms(&re.root);
                    assert_eq!(py.len(), rs.len(), "{ctx}");
                    for (i, (p, r)) in py.iter().zip(&rs).enumerate() {
                        let want = p
                            .get("resp")
                            .unwrap_or_else(|| panic!("{ctx} #{i}: python istisna {p:?}"));
                        let want = String::from_utf8(norm(want.to_compact().as_bytes(), &pe.root))
                            .unwrap();
                        let got = r
                            .as_ref()
                            .unwrap_or_else(|| panic!("{ctx} #{i}: Rust Python'a bıraktı"));
                        // Python `json.dumps` ve `pyjson::dumps` aynı biçimi üretir: sözlük karşılaştırması + bayt
                        let got = String::from_utf8(norm(got.as_bytes(), &re.root)).unwrap();
                        if std::env::var_os("EXPORT_SHOW").is_some() && b == Backend::Files {
                            eprintln!("[{}] #{i} {got}", sc.name);
                        }
                        // yazılan her yol test dünyasının kökü altında
                        let gj = Json::parse(&got).unwrap();
                        let mut paths: Vec<String> = Vec::new();
                        if let Some(Json::Str(f)) = gj.get("file") {
                            paths.push(f.clone());
                        }
                        if let Some(Json::Array(a)) = gj.get("files") {
                            paths.extend(a.iter().filter_map(|x| x.as_str().map(str::to_string)));
                        }
                        for p in paths {
                            assert!(p.starts_with("<R>/"), "{ctx}: kök dışı yol {p}");
                        }
                        if got.starts_with(r#"{"ok": true"#) {
                            ok_n += 1;
                        }
                        assert_eq!(
                            Json::parse(&got).unwrap().to_compact(),
                            want,
                            "{ctx} #{i}: yanıt"
                        );
                        assert!(
                            !got.contains(&s(&pe.root)),
                            "{ctx}: yanıt başka dünyaya işaret ediyor"
                        );
                    }
                    assert_eq!(world(&re.root), world(&pe.root), "{ctx}: dosyalar");
                    assert_eq!(db_rows(&re, b), db_rows(&pe, b), "{ctx}: DB satırları");
                    no_stray_tmp(&re.root, &ctx);
                    same_n += 1;
                }
                Expect::Defer { py_ok } => {
                    let before = world(&re.root);
                    // dual/db okuması belgeleri DB'ye aktarır (Python da): bulgu satırı DEĞİŞMEMİŞ dosyanın aynısı olmalı,
                    // günlük satırı hiç olmamalı
                    let findings_file = std::fs::read_to_string(
                        re.state.join("steward/stewards/rev/findings.json"),
                    )
                    .ok()
                    .and_then(|t| Json::parse(&t).ok());
                    let rs = rust(&re, b, sc);
                    restore_perms(&re.root);
                    assert!(
                        rs.iter().all(Option::is_none),
                        "{ctx}: Python'a bırakmalı {rs:?}"
                    );
                    assert_eq!(world(&re.root), before, "{ctx}: Python'a bırakırken yazdı");
                    for (n, body) in db_rows(&re, b) {
                        assert!(!n.contains("log"), "{ctx}: DB günlüğüne yazdı: {n}");
                        if n.contains("findings") {
                            let got = Json::parse(&String::from_utf8(body).unwrap()).ok();
                            let want = findings_file.as_ref().map(|f| {
                                Json::parse(
                                    &String::from_utf8(norm(f.to_compact().as_bytes(), &re.root))
                                        .unwrap(),
                                )
                                .unwrap()
                            });
                            assert_eq!(got, want, "{ctx}: DB bulguları dosyadan farklı");
                        }
                    }
                    no_stray_tmp(&re.root, &ctx);
                    let py = python(&pe, b, sc);
                    restore_perms(&pe.root);
                    if py_ok {
                        assert!(
                            py.iter().all(|p| p.get("resp").is_some()),
                            "{ctx}: Python istisna verdi {py:?}"
                        );
                    } else {
                        // Python'un bu durumda istisna verdiğini kanıtla: Rust'ın bırakması gerçek bir belirsizlik
                        assert!(
                            py.iter().any(|p| p.get("exc").is_some()),
                            "{ctx}: Python istisna vermedi {py:?}"
                        );
                    }
                    defer_n += 1;
                }
            }
        }
    }
    eprintln!("review_export: same={same_n} defer={defer_n} ok_responses={ok_n}");
    assert!(ok_n >= 60, "başarılı yanıt az: {ok_n}");
}

/// Tarama kurulu değilse ya da `/proc` listelenemezse yalnız-canlı proje Python'a bırakılır ve hiçbir şey yazılmaz.
#[test]
fn live_only_project_defers_without_working_scan() {
    let e = env(Backend::Files);
    let name = format!("lsdefer{}", std::process::id());
    repo(
        &pdir(&e, "scanonly"),
        &[("a.py", "def alpha():\n    pass\n")],
        OLD_COMMIT,
    );
    let rf = report(&e, &name);
    let rows = [(
        "r1",
        f(&name, "approved", "high", "a.py:1", "`alpha` x", "g", &rf),
    )];
    base(&e, &[], &[], &doc(&rows));
    let docs = StateDocs::isolated(e.dir(), Some(Backend::Files), "");
    let resolve = |_: &str, n: &str| Some(n.to_string());
    let body = Json::parse(&format!(r#"{{"project": "{name}"}}"#)).unwrap();
    let before = world(&e.root);
    let run = |scan: Option<&Config>| {
        handle_plus_scan(
            &docs,
            EXPORT,
            "steward=rev",
            &body,
            &clock(),
            &resolve,
            scan,
        )
    };
    assert!(run(None).is_none(), "tarama kurulu değil: Python'a");
    let mut cfg = Config::for_dirs(&e.home, &e.state);
    cfg.proc_root = e.root.join("yok-proc");
    assert!(run(Some(&cfg)).is_none(), "/proc listelenemedi: Python'a");
    assert_eq!(world(&e.root), before, "Python'a bırakırken yazdı");
    no_stray_tmp(&e.root, "defer");
}
