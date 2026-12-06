//! C5a KIRMIZI testler (yeşil; copsd bağı C0+C3 sonrası): her vektör aynı başlangıç dosyalarıyla Python kehanetini (gerçek
//! `web._edit_project` vb., tarama/sağlayıcı yamalı) ve Rust işlevini koşar; yanıt gövdesi + roster.tsv + models.tsv +
//! labels.json bayt bayt eşit olmalı. İskelet aşamasında kırmızıydı (`501`); C5a saf kodu yazılınca yeşile döndü (6 Ara).
mod common;
use common::Env;
use cops_ep_registry::{edit, labels, reactivate_toggle, register, retire_idle, Ctx, Reply};
use cops_state::{Backend, Json};

/// Kehanet: yamalı tarama (`running`: [ad, taban]), sağlayıcı (`has_history` = cwd'de "hist" geçer), varsayılan model "dm".
const ORACLE: &str = r#"
import sys
from types import SimpleNamespace as N
from claudeops.commands import web as w
from claudeops import labels as L
spec = json.loads(sys.stdin.read())
w.find_sessions = lambda **kw: [N(name=a, base=b) for a, b in spec["running"]]
w.default_model_for = lambda p: "dm"
w.get_provider = lambda cli: N(name=cli, resolve_resume_id=lambda cwd: "x" if "hist" in cwd else "")
w._find_running_for_action = lambda name: ("exact", [N(name=a, pid=1) for a, b in spec["running"] if a == name]) if any(a == name for a, b in spec["running"]) else ("none", [])
w._start = lambda name, lang="tr": {"__start__": name}
a = spec["body"]
c = spec["call"]
if c == "register":
    r = w._register_project(name=str(a.get("name","")), cwd=str(a.get("cwd","")), model=str(a.get("model","")), cli=str(a.get("cli","")), lang=spec["lang"])
elif c == "edit":
    r = w._edit_project(name=str(a.get("name","")), new_name=str(a.get("new_name","")), new_cwd=str(a.get("new_cwd","")), new_model=str(a.get("new_model","")), new_cli=str(a.get("new_cli","")), lang=spec["lang"])
elif c == "retire":
    r = w._retire(a["name"], lang=spec["lang"])
elif c == "reactivate":
    r = w._reactivate_and_start(a["name"], lang=spec["lang"])
else:
    r = L.api_action(a)
def rd(n):
    p = os.path.join(os.environ["CLAUDEOPS_DIR"], n)
    return open(p, encoding="utf-8").read() if os.path.exists(p) else None
print(json.dumps({"r": r, "roster": rd("roster.tsv"), "models": rd("models.tsv"), "labels": rd("labels.json")}, ensure_ascii=False))
"#;

struct V {
    tag: &'static str,
    call: &'static str,
    lang: &'static str,
    roster: &'static str,
    models: &'static str,
    labels: Option<&'static str>,
    running: &'static [(&'static str, &'static str)],
    body: &'static str,
}

const R: &str = "name\tcwd\tmodel\tcli\nacik\t/tmp\tm1\tclaude\n#kapali\t/tmp\tm2\tcodex\nhist\t/tmp/hist\tm3\tclaude\n";
const M: &str = "name\tmodel\nacik\tm1\n#kapali\tm2\nhist\tm3\n";

const fn v(tag: &'static str, call: &'static str, body: &'static str) -> V {
    V {
        tag,
        call,
        lang: "tr",
        roster: R,
        models: M,
        labels: None,
        running: &[],
        body,
    }
}

fn vectors() -> Vec<V> {
    let run = &[("acik", "acik")];
    vec![
        // register
        v(
            "reg-ok",
            "register",
            r#"{"name":"yeni","cwd":"/tmp","model":"","cli":"codex"}"#,
        ),
        v(
            "reg-gecersiz-ad",
            "register",
            r#"{"name":"Yeni","cwd":"/tmp"}"#,
        ),
        v("reg-var", "register", r#"{"name":"acik","cwd":"/tmp"}"#),
        V {
            running: &[("yeni20261206", "yeni")],
            ..v(
                "reg-calisan-cakisir",
                "register",
                r#"{"name":"yeni","cwd":"/tmp"}"#,
            )
        },
        v(
            "reg-dizin-yok",
            "register",
            r#"{"name":"yeni","cwd":"/yok/dizin"}"#,
        ),
        V {
            lang: "en",
            ..v("reg-en", "register", r#"{"name":"acik","cwd":"/tmp"}"#)
        },
        // edit
        v(
            "edit-ad-degisir-kapali-korunur",
            "edit",
            r##"{"name":"kapali","new_name":"yenikapali","new_cwd":"/tmp","new_model":"mx"}"##,
        ),
        v(
            "edit-cli-degisir-model-varsayilan",
            "edit",
            r#"{"name":"acik","new_name":"acik","new_cwd":"/tmp","new_cli":"codex"}"#,
        ),
        V {
            running: run,
            ..v(
                "edit-calisirken",
                "edit",
                r#"{"name":"acik","new_name":"acik2","new_cwd":"/tmp"}"#,
            )
        },
        v(
            "edit-kayitsiz",
            "edit",
            r#"{"name":"yok","new_name":"yok","new_cwd":"/tmp"}"#,
        ),
        v(
            "edit-cakisan-yeni-ad",
            "edit",
            r#"{"name":"acik","new_name":"hist","new_cwd":"/tmp"}"#,
        ),
        v(
            "edit-uyari-dizin-yok-ve-gecmis",
            "edit",
            r#"{"name":"hist","new_name":"hist","new_cwd":"/yok/yeni"}"#,
        ),
        v(
            "edit-sekmeli-model",
            "edit",
            r#"{"name":"acik","new_name":"acik","new_cwd":"/tmp","new_model":"a\tb"}"#,
        ),
        // retire (süreç yok) ve reactivate (başlatmadan önceki kısım)
        v("retire-ok", "retire", r#"{"name":"acik"}"#),
        v("retire-zaten", "retire", r#"{"name":"kapali"}"#),
        v("retire-tanimsiz", "retire", r#"{"name":"yok"}"#),
        v("reactivate-ok", "reactivate", r#"{"name":"kapali"}"#),
        v("reactivate-zaten-aktif", "reactivate", r#"{"name":"acik"}"#),
        v("reactivate-tanimsiz", "reactivate", r#"{"name":"yok"}"#),
        // labels
        // ek kenar vakaları (yeşil çevirme turu)
        v(
            "reg-bosluklu-ad-ve-dizin",
            "register",
            r#"{"name":" yeni ","cwd":" /tmp "}"#,
        ),
        v(
            "reg-model-sayi",
            "register",
            r#"{"name":"yeni","cwd":"/tmp","model":5}"#,
        ),
        V {
            roster: "name\tcwd\tmodel\tcli\nacik\t/tmp\tm1\tclaude\nacik\t/tmp/hist\tm9\tcodex\n",
            models: "name\tmodel\nacik\tm1\n",
            ..v(
                "edit-yinelenen-satir",
                "edit",
                r#"{"name":"acik","new_name":"acik","new_cwd":"/tmp/hist","new_model":"zz"}"#,
            )
        },
        v(
            "edit-bos-dizin",
            "edit",
            r#"{"name":"acik","new_name":"acik","new_cwd":"  "}"#,
        ),
        v(
            "edit-gecersiz-yeni-ad",
            "edit",
            r#"{"name":"acik","new_name":"Acik","new_cwd":"/tmp"}"#,
        ),
        v("lab-ad-sayi", "labels", r#"{"name":5,"add":["a"]}"#),
        v(
            "lab-define-bosluklu-renk",
            "labels",
            r##"{"define":{"name":"mavi","color":"  #00FF00 ","desc":"d"}}"##,
        ),
        V {
            labels: Some(
                r##"{"version":1,"defs":{"BÜYÜK":{"color":"#000000"},"stuck":{"color":"#000000"},"ok":{"color":"#112233"},"bozuk":5},"assign":{"acik":["ok","BÜYÜK",3,"x"],"":["a"],"bos":[],"z":"str"}}"##,
            ),
            ..v(
                "lab-bozuk-dosya-ayiklanir",
                "labels",
                r#"{"name":"yeni","add":["ok"]}"#,
            )
        },
        V {
            labels: Some(
                r#"{"version":1,"defs":{"a1":{},"b1":{}},"assign":{"p":["a1","b1","a2","a3","a4","a5","a6","a7","a8","a9","a10","a11","a12","a13","a14","a15","a16","a17","a18","a19","a20","a21","a22","a23"]}}"#,
            ),
            ..v(
                "lab-projede-24-sinir",
                "labels",
                r#"{"name":"p","add":["yeni1"]}"#,
            )
        },
        V {
            labels: Some(r#"{"version":1,"defs":{"a1":{}},"assign":{"p":["a1"]}}"#),
            ..v(
                "lab-silinen-tanim-projeden-cikar",
                "labels",
                r#"{"delete":"a1"}"#,
            )
        },
        v(
            "lab-ayni-ekle-cikar-cikar-kazanir",
            "labels",
            r#"{"name":"acik","add":["x1","x1"],"remove":["x1"]}"#,
        ),
        v(
            "lab-add-sifir",
            "labels",
            r#"{"name":"acik","add":0,"remove":null}"#,
        ),
        v("lab-body-bos", "labels", r#"{}"#),
        V {
            labels: Some(
                r#"{"version":1,"defs":{"d0":{},"d1":{},"d2":{},"d3":{},"d4":{},"d5":{},"d6":{},"d7":{},"d8":{},"d9":{},"d10":{},"d11":{},"d12":{},"d13":{},"d14":{},"d15":{},"d16":{},"d17":{},"d18":{},"d19":{},"d20":{},"d21":{},"d22":{},"d23":{},"d24":{},"d25":{},"d26":{},"d27":{},"d28":{},"d29":{},"d30":{},"d31":{},"d32":{},"d33":{},"d34":{},"d35":{},"d36":{},"d37":{},"d38":{},"d39":{},"d40":{},"d41":{},"d42":{},"d43":{},"d44":{},"d45":{},"d46":{},"d47":{},"d48":{},"d49":{},"d50":{},"d51":{},"d52":{},"d53":{},"d54":{},"d55":{},"d56":{},"d57":{},"d58":{},"d59":{},"d60":{},"d61":{},"d62":{},"d63":{}},"assign":{}}"#,
            ),
            ..v(
                "lab-64-tanim-siniri",
                "labels",
                r#"{"name":"p","add":["yeni1"]}"#,
            )
        },
        v(
            "lab-desc-250",
            "labels",
            r#"{"define":{"name":"uzun","desc":"şşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşşş"}}"#,
        ),
        v(
            "lab-ekle-otomatik-tanim",
            "labels",
            r#"{"name":"acik","add":["yeni-etiket","stuck"]}"#,
        ),
        V {
            labels: Some(
                r##"{"version":1,"defs":{"x":{"color":"#112233","desc":"d"}},"assign":{"acik":["x","periodic"]}}"##,
            ),
            ..v(
                "lab-cikar-bos-olunca-sil",
                "labels",
                r#"{"name":"acik","remove":["x","periodic"]}"#,
            )
        },
        v(
            "lab-gecersiz-ad",
            "labels",
            r#"{"name":"acik","add":["BÜYÜK"]}"#,
        ),
        v("lab-ad-bos", "labels", r#"{"name":"","add":["a"]}"#),
        v("lab-liste-degil", "labels", r#"{"name":"acik","add":"a"}"#),
        v(
            "lab-define",
            "labels",
            r##"{"define":{"name":"mavi","color":"#0000ff","desc":"x"}}"##,
        ),
        v(
            "lab-define-sistem",
            "labels",
            r##"{"define":{"name":"stuck","color":"#0000ff"}}"##,
        ),
        v(
            "lab-define-renk-bozuk",
            "labels",
            r#"{"define":{"name":"mavi","color":"mavi"}}"#,
        ),
        v("lab-delete", "labels", r#"{"delete":"yok-etiket"}"#),
    ]
}

fn setup(e: &Env, v: &V) {
    e.write("roster.tsv", v.roster);
    e.write("models.tsv", v.models);
    if let Some(l) = v.labels {
        e.write("labels.json", l);
    }
}

fn snapshot(e: &Env, reply: &Json) -> Json {
    let rd = |n: &str| match std::fs::read_to_string(e.state.join(n)) {
        Ok(s) => Json::from(s),
        Err(_) => Json::Null,
    };
    let mut m = cops_state::Map::new();
    m.insert("r".into(), reply.clone());
    m.insert("roster".into(), rd("roster.tsv"));
    m.insert("models".into(), rd("models.tsv"));
    m.insert("labels".into(), rd("labels.json"));
    Json::Object(m)
}

fn rust_side(v: &V) -> (Env, Json) {
    let e = Env::new();
    setup(&e, v);
    let docs = e.docs(Backend::Files);
    let running: Vec<(String, String)> = v
        .running
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    let dm = |_: &str| "dm".to_string();
    let hh = |_: &str, cwd: &str| cwd.contains("hist");
    let ctx = Ctx {
        docs: &docs,
        lang: v.lang,
        running: &running,
        default_model: &dm,
        has_history: &hh,
    };
    let body = Json::parse(v.body).unwrap();
    let name = body
        .get("name")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string();
    let reply: Reply = match v.call {
        "register" => register(&ctx, &body),
        "edit" => edit(&ctx, &body),
        // `None` = Python'a devret (süreç var); kehanet aynı sürece ayrı vektörde bakılır
        "retire" => retire_idle(&ctx, &name).expect("süreç yok: Rust yazar"),
        // başarıda `_start` sahtesi {"__start__": ad} döner; Rust yalnız başlatma ÖNCESİNİ yazar
        "reactivate" => reactivate_toggle(&ctx, &name).unwrap_or(Reply {
            status: 200,
            body: Json::parse(&format!("{{\"__start__\":\"{name}\"}}")).unwrap(),
            event: None,
        }),
        _ => labels(&docs, &body),
    };
    let snap = snapshot(&e, &reply.body);
    (e, snap)
}

fn oracle(v: &V) -> Json {
    let e = Env::new();
    setup(&e, v);
    let running: Vec<Json> = v
        .running
        .iter()
        .map(|(a, b)| Json::parse(&format!("[\"{a}\",\"{b}\"]")).unwrap())
        .collect();
    let spec = format!(
        "{{\"call\":\"{}\",\"lang\":\"{}\",\"running\":{},\"body\":{}}}",
        v.call,
        v.lang,
        Json::Array(running).to_compact(),
        v.body
    );
    Json::parse(e.py_in("files", ORACLE, &spec).trim_end()).unwrap()
}

#[test]
fn registry_writes_match_python() {
    let mut bad = Vec::new();
    for v in vectors() {
        let (_e, got) = rust_side(&v);
        let want = oracle(&v);
        if got.to_compact() != want.to_compact() {
            bad.push(format!(
                "{}:\n  rust  {}\n  python {}",
                v.tag,
                got.to_compact(),
                want.to_compact()
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// Süreç çalışırken `retire` Rust'ta yazmaz (öldürme C5c): Python'a devir.
#[test]
fn retire_with_running_process_defers_to_python() {
    let v = V {
        running: &[("acik", "acik")],
        ..v("retire-calisan", "retire", r#"{"name":"acik"}"#)
    };
    let e = Env::new();
    setup(&e, &v);
    let docs = e.docs(Backend::Files);
    let running = vec![("acik".to_string(), "acik".to_string())];
    let (dm, hh) = (|_: &str| String::new(), |_: &str, _: &str| false);
    let ctx = Ctx {
        docs: &docs,
        lang: "tr",
        running: &running,
        default_model: &dm,
        has_history: &hh,
    };
    assert!(retire_idle(&ctx, "acik").is_none());
    assert_eq!(e.read("roster.tsv"), R, "devirde dosyaya dokunulmaz");
}

/// Başarı yanıtları K5 olayını taşır (`authz.EVENT_PATHS`): register=created, edit=renamed, retire=retired, reactivate=reactivated.
#[test]
fn success_replies_carry_k5_events() {
    for (tag, want) in [
        ("reg-ok", "created"),
        ("edit-ad-degisir-kapali-korunur", "renamed"),
        ("retire-ok", "retired"),
    ] {
        let v = vectors().into_iter().find(|x| x.tag == tag).unwrap();
        let e = Env::new();
        setup(&e, &v);
        let docs = e.docs(Backend::Files);
        let (dm, hh) = (|_: &str| "dm".to_string(), |_: &str, _: &str| false);
        let ctx = Ctx {
            docs: &docs,
            lang: "tr",
            running: &[],
            default_model: &dm,
            has_history: &hh,
        };
        let body = Json::parse(v.body).unwrap();
        let r = match v.call {
            "register" => register(&ctx, &body),
            "edit" => edit(&ctx, &body),
            _ => retire_idle(&ctx, "acik").unwrap(),
        };
        assert_eq!(r.event, Some(want), "{tag}");
    }
}

/// YEŞİL: kehanet her vektörde çalışır ve beklenen Python kararını verir (vektörlerin kendisi sınanır; Rust'tan bağımsız).
#[test]
fn oracle_vectors_pin_python_behaviour() {
    let code = |tag: &str| -> (bool, String) {
        let v = vectors().into_iter().find(|x| x.tag == tag).unwrap();
        let o = oracle(&v);
        let r = o.get("r").unwrap();
        (
            r.get("ok") == Some(&Json::Bool(true)),
            r.get("code")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
        )
    };
    assert_eq!(code("reg-ok"), (true, String::new()));
    assert_eq!(code("reg-gecersiz-ad").1, "invalid_name");
    assert_eq!(code("reg-var").1, "already_registered");
    assert_eq!(code("reg-calisan-cakisir").1, "conflicts_running");
    assert_eq!(code("reg-dizin-yok").1, "dir_not_found");
    assert_eq!(code("edit-calisirken").1, "edit_while_running");
    assert_eq!(code("edit-kayitsiz").1, "not_registered");
    assert_eq!(code("edit-cakisan-yeni-ad").1, "already_registered");
    assert_eq!(code("edit-sekmeli-model").1, "model_bad_chars");
    assert_eq!(
        code("edit-ad-degisir-kapali-korunur"),
        (true, String::new())
    );
    assert_eq!(code("retire-zaten").1, "already_retired");
    assert_eq!(code("retire-tanimsiz").1, "undefined");
    assert_eq!(code("reactivate-zaten-aktif").1, "already_active");
    assert!(code("retire-ok").0);
    assert!(code("lab-ekle-otomatik-tanim").0);
    assert!(
        !code("lab-gecersiz-ad").0 && !code("lab-define-sistem").0 && !code("lab-liste-degil").0
    );
    let err_of = |tag: &str| {
        let v = vectors().into_iter().find(|x| x.tag == tag).unwrap();
        oracle(&v)
            .get("r")
            .and_then(|r| r.get("error"))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(err_of("lab-projede-24-sinir"), "projede çok fazla etiket");
    assert_eq!(err_of("lab-64-tanim-siniri"), "çok fazla etiket tanımı");
    assert_eq!(err_of("lab-body-bos"), "proje adı boş");
    assert_eq!(err_of("lab-add-sifir"), "");
    assert!(code("edit-yinelenen-satir").0 && code("edit-bos-dizin").1 == "dir_not_found");
    for v in vectors() {
        oracle(&v); // hiçbiri Python istisnası vermez
    }
}
