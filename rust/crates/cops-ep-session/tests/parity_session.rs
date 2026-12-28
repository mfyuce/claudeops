//! C5b/C5c KIRMIZI testler (iskelet; bağ yok): her vektör aynı başlangıç dosyaları ve sahte tarama ile Python kehanetini
//! (`tests/probe.py`: gerçek `web._start/_stop/_close_project/_retire`, `spawn_session`/`kill_session_and_parent`/bekleme/guard
//! yamalı, çağrılar günlüğe) ve Rust planlayıcıyı koşar: yanıt + ÇAĞRI SIRASI + roster/models bayt bayt eşit olmalı (Y6).
//! `#[ignore]`: iskelet `implemented=false`. Kırmızıyı görmek: `cargo test -p cops-ep-session -- --ignored`.
mod common;
use common::Env;
use cops_ep_session::{
    plan_adopt, plan_close, plan_compact, plan_handover, plan_new_chat, plan_retire, plan_start,
    plan_stop, Call, Ctx, Plan, Proc,
};
use cops_state::{Backend, Json};

const PROBE: &str = include_str!("probe.py");
const R: &str = "name\tcwd\tmodel\tcli\nacik\t/tmp\tm1\tclaude\nkapali\t/tmp\tm2\tcodex\n#emekli\t/tmp\tm3\tclaude\n";
const M: &str = "name\tmodel\nacik\tm1\n#kapali\tm2\n#emekli\tm3\n";

type P = (&'static str, &'static str, u32, &'static str, &'static str);

struct V {
    tag: &'static str,
    call: &'static str,
    lang: &'static str,
    running: &'static [P],
    body: &'static str,
}

const fn v(tag: &'static str, call: &'static str, body: &'static str) -> V {
    V {
        tag,
        call,
        lang: "tr",
        running: &[],
        body,
    }
}

const A: P = ("acik", "acik", 100, "/tmp", "claude");
const A2: P = ("acik20261206", "acik", 101, "/tmp", "claude");
const A3: P = ("acik20261206_1", "acik", 102, "/tmp", "claude");

fn vectors() -> Vec<V> {
    vec![
        // C5b start
        v("start-ok", "start", r#"{"name":"acik"}"#),
        v(
            "start-fresh-ve-secenekler",
            "start",
            r#"{"name":"acik","fresh":true,"hidden":true,"model":"mx","permission_mode":"plan","effort":"high"}"#,
        ),
        v(
            "start-cli-degisir-model-varsayilan",
            "start",
            r#"{"name":"acik","cli":"codex"}"#,
        ),
        v("start-kapali-aktif-degil", "start", r#"{"name":"kapali"}"#),
        v("start-emekli-aktif-degil", "start", r#"{"name":"emekli"}"#),
        v("start-kayitsiz", "start", r#"{"name":"yok"}"#),
        V {
            running: &[A],
            ..v("start-zaten-calisiyor", "start", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A2],
            ..v(
                "start-adas-calisirken-tam-ad-acilir",
                "start",
                r#"{"name":"acik"}"#,
            )
        },
        V {
            lang: "en",
            ..v("start-en", "start", r#"{"name":"yok"}"#)
        },
        // C5c stop
        v("stop-calismiyor", "stop", r#"{"name":"acik"}"#),
        V {
            running: &[A],
            ..v("stop-tam-ad", "stop", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A2],
            ..v("stop-tek-taban-adi", "stop", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A2, A3],
            ..v("stop-belirsiz-iki-taban", "stop", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A, A2],
            ..v("stop-tam-ad-adasi-oldurmez", "stop", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A2],
            ..v(
                "stop-exact-taban-adi-reddedilir",
                "stop",
                r#"{"name":"acik","exact":true}"#,
            )
        },
        V {
            running: &[A],
            ..v(
                "stop-exact-tam-ad",
                "stop",
                r#"{"name":"acik","exact":true}"#,
            )
        },
        // C5c close
        V {
            running: &[A],
            ..v("close-calisan", "close", r#"{"name":"acik"}"#)
        },
        v("close-durmus", "close", r#"{"name":"acik"}"#),
        v("close-zaten-kapali", "close", r#"{"name":"kapali"}"#),
        v("close-emekli", "close", r#"{"name":"emekli"}"#),
        v("close-tanimsiz", "close", r#"{"name":"yok"}"#),
        V {
            running: &[A2, A3],
            ..v("close-belirsiz", "close", r#"{"name":"acik"}"#)
        },
        // handover
        V {
            running: &[A],
            ..v("ho-ok", "handover", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A],
            lang: "en",
            ..v(
                "ho-en-extra",
                "handover",
                r#"{"name":"acik","extra":"soru 1"}"#,
            )
        },
        v("ho-calismiyor", "handover", r#"{"name":"acik"}"#),
        V {
            running: &[A2, A3],
            ..v("ho-belirsiz", "handover", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A2],
            ..v(
                "ho-exact-taban-reddedilir",
                "handover",
                r#"{"name":"acik","exact":true}"#,
            )
        },
        V {
            running: &[A2],
            ..v("ho-tek-taban-cozulmus-ad", "handover", r#"{"name":"acik"}"#)
        },
        V {
            running: &[("acik", "acik", 999, "/tmp", "claude")],
            ..v("ho-tmuxsuz", "handover", r#"{"name":"acik"}"#)
        },
        V {
            running: &[("acik", "acik", 100, "/tmp", "shell")],
            ..v("ho-konusma-yok", "handover", r#"{"name":"acik"}"#)
        },
        V {
            running: &[("acik", "acik", 777, "/tmp", "claude")],
            ..v("ho-diyalog-acik", "handover", r#"{"name":"acik"}"#)
        },
        V {
            running: &[("acik", "acik", 100, "/tmp", "ucli")],
            ..v(
                "ho-ucli-satir-birlestirir",
                "handover",
                r#"{"name":"acik","extra":"x"}"#,
            )
        },
        // compact
        V {
            running: &[A],
            ..v("cp-ok", "compact", r#"{"name":"acik"}"#)
        },
        v("cp-calismiyor", "compact", r#"{"name":"acik"}"#),
        V {
            running: &[A2, A3],
            ..v("cp-belirsiz", "compact", r#"{"name":"acik"}"#)
        },
        V {
            running: &[("kapali", "kapali", 103, "/tmp", "codex")],
            ..v("cp-cli-desteklemiyor", "compact", r#"{"name":"kapali"}"#)
        },
        V {
            running: &[("zzz", "zzz", 104, "/nojsonl", "claude")],
            ..v("cp-jsonl-yok", "compact", r#"{"name":"zzz"}"#)
        },
        // new-chat
        v("nc-ok", "newchat", r#"{"name":"acik"}"#),
        V {
            running: &[A2],
            ..v("nc-adas-var-sonek", "newchat", r#"{"name":"acik"}"#)
        },
        v("nc-kayitsiz", "newchat", r#"{"name":"yok"}"#),
        v(
            "nc-secenekler-cli-degisir",
            "newchat",
            r#"{"name":"acik","cli":"codex","permission_mode":"plan","effort":"high"}"#,
        ),
        v(
            "nc-kapali-blueprint",
            "newchat",
            r#"{"name":"kapali","model":"mx"}"#,
        ),
        // adopt
        V {
            running: &[A],
            ..v("ad-ayni-ad", "adopt", r#"{"old_name":"acik"}"#)
        },
        V {
            running: &[("zzz", "zzz", 104, "/tmp", "claude")],
            ..v(
                "ad-yeni-ad-roster-yazar",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni","model":"mx"}"#,
            )
        },
        V {
            running: &[A],
            ..v(
                "ad-gecersiz-ad",
                "adopt",
                r#"{"old_name":"acik","new_name":"Yeni!"}"#,
            )
        },
        v(
            "ad-calismiyor",
            "adopt",
            r#"{"old_name":"acik","new_name":"x"}"#,
        ),
        V {
            running: &[A2, A3],
            ..v(
                "ad-belirsiz",
                "adopt",
                r#"{"old_name":"acik","new_name":"x"}"#,
            )
        },
        V {
            running: &[A],
            ..v(
                "ad-ad-kullanimda",
                "adopt",
                r#"{"old_name":"acik","new_name":"kapali"}"#,
            )
        },
        V {
            running: &[("zzz", "zzz", 104, "/tmp", "codex")],
            ..v(
                "ad-codex-modu",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni2","effort":"high"}"#,
            )
        },
        // shell içinde elle açılan CLI (pid 555): ad-hedefli eylem ve adopt hiçbir şeye dokunmadan reddedilir
        V {
            running: &[("zzz", "zzz", 555, "/tmp", "claude")],
            ..v("ad-shell-icinde", "adopt", r#"{"old_name":"zzz"}"#)
        },
        V {
            running: &[("zzz", "zzz", 555, "/tmp", "claude")],
            ..v(
                "ad-shell-icinde-yeni-ad",
                "adopt",
                r#"{"old_name":"zzz","new_name":"yeni"}"#,
            )
        },
        V {
            running: &[("zzz", "zzz", 555, "/tmp", "claude")],
            ..v("ho-shell-icinde", "handover", r#"{"name":"zzz"}"#)
        },
        // C5c retire (süreç kolu)
        V {
            running: &[A],
            ..v("retire-calisan-olur", "retire", r#"{"name":"acik"}"#)
        },
        V {
            running: &[A2, A3],
            ..v("retire-belirsiz", "retire", r#"{"name":"acik"}"#)
        },
        v("retire-zaten", "retire", r#"{"name":"emekli"}"#),
    ]
}

fn setup(e: &Env) {
    e.write("roster.tsv", R);
    e.write("models.tsv", M);
}

fn running_of(v: &V) -> Vec<Proc> {
    v.running
        .iter()
        .map(|(n, b, pid, cwd, cli)| Proc {
            name: n.to_string(),
            base: b.to_string(),
            pid: *pid,
            cwd: cwd.to_string(),
            cli: cli.to_string(),
            sid: String::new(),
            model: "m".into(),
        })
        .collect()
}

/// Python `str()` biçiminde, anahtarı sıralı tek satır (`probe.py` günlük biçimi).
fn fmt_call(c: &Call) -> String {
    match c {
        Call::Spawn(kv) => {
            let mut kv = kv.clone();
            kv.sort();
            format!(
                "spawn|{}",
                kv.iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("|")
            )
        }
        Call::Kill { pid, name } => format!("kill|pid={pid}|name={name}"),
        Call::ParentClosed(n) => format!("parent_closed|{n}"),
        Call::SendKeys { name, text } => format!("send|{name}|{text}"),
    }
}

fn snapshot(e: &Env, reply: &Json, calls: Vec<String>) -> Json {
    let rd = |n: &str| match std::fs::read_to_string(e.state.join(n)) {
        Ok(s) => Json::from(s),
        Err(_) => Json::Null,
    };
    let mut m = cops_state::Map::new();
    m.insert("r".into(), reply.clone());
    m.insert(
        "calls".into(),
        Json::Array(calls.into_iter().map(Json::from).collect()),
    );
    m.insert("roster".into(), rd("roster.tsv"));
    m.insert("models".into(), rd("models.tsv"));
    m.insert(
        "instances".into(),
        match std::fs::read_to_string(e.state.join("instances.json")) {
            Ok(t) => {
                let mut d = Json::parse(&t).unwrap();
                if let Json::Object(top) = &mut d {
                    if let Some(Json::Object(items)) = top.get_mut("instances") {
                        for v in items.values_mut() {
                            if let Json::Object(o) = v {
                                o.insert("created_at".into(), Json::Int(0));
                            }
                        }
                    }
                }
                d
            }
            Err(_) => Json::Null,
        },
    );
    Json::Object(m)
}

fn rust_side(v: &V) -> Json {
    let e = Env::new();
    setup(&e);
    let docs = e.docs(Backend::Files);
    let running = running_of(v);
    let (dm, de) = (|_: &str| "dm".to_string(), |_: &str| "medium".to_string());
    let ctx = Ctx {
        docs: &docs,
        lang: v.lang,
        running: &running,
        display: ":0",
        default_model: &dm,
        default_effort: &de,
        resolved_model: &|_, stored| stored.to_string(),
        today: "20261206",
        host_session: &|pid, _| (pid == 555).then(|| "shell_x".to_string()),
        tmux_backed: &|pid| pid != 999,
        has_conversation: &|cli| cli != "shell",
        open_dialog: &|p| {
            if p.pid == 777 {
                "session:x".into()
            } else {
                String::new()
            }
        },
        compact_command: &|cli| (cli == "claude").then(|| "/compact".to_string()),
        has_jsonl: &|cwd, _| cwd != "/nojsonl",
        first_permission_mode: &|cli| {
            match cli {
                "ucli" => "read-only",
                _ => "auto",
            }
            .to_string()
        },
        prepare_input: &|cli, t| {
            if cli == "ucli" {
                t.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                t.to_string()
            }
        },
        handover_message: &|lang| {
            if lang == "en" {
                "HO-EN".into()
            } else {
                "HO-TR".into()
            }
        },
    };
    let body = Json::parse(v.body).unwrap();
    let plan: Plan = match v.call {
        "start" => plan_start(&ctx, &body),
        "stop" => plan_stop(&ctx, &body),
        "close" => plan_close(&ctx, &body),
        "handover" => plan_handover(
            &ctx,
            &body,
            body.get("extra").and_then(Json::as_str).unwrap_or(""),
        ),
        "compact" => plan_compact(&ctx, &body),
        "newchat" => plan_new_chat(&ctx, &body),
        "adopt" => plan_adopt(&ctx, &body),
        _ => plan_retire(&ctx, &body),
    };
    assert!(plan.implemented, "{}: planlayıcı uygulanmadı", v.tag);
    snapshot(&e, &plan.reply, plan.calls.iter().map(fmt_call).collect())
}

fn oracle(v: &V) -> Json {
    let e = Env::new();
    setup(&e);
    let running: Vec<String> = v
        .running
        .iter()
        .map(|(n, b, pid, cwd, cli)| format!("[\"{n}\",\"{b}\",{pid},\"{cwd}\",\"{cli}\"]"))
        .collect();
    let spec = format!(
        "{{\"call\":\"{}\",\"lang\":\"{}\",\"running\":[{}],\"body\":{}}}",
        v.call,
        v.lang,
        running.join(","),
        v.body
    );
    Json::parse(e.py_in("files", PROBE, &spec).trim_end()).unwrap()
}

#[test]
fn session_plans_match_python() {
    let mut bad = Vec::new();
    for v in vectors() {
        let want = oracle(&v);
        let got = std::panic::catch_unwind(|| rust_side(&v));
        match got {
            Ok(g) if g.to_compact() == want.to_compact() => {}
            Ok(g) => bad.push(format!(
                "{}:\n  rust   {}\n  python {}",
                v.tag,
                g.to_compact(),
                want.to_compact()
            )),
            Err(_) => bad.push(format!("{}: iskelet", v.tag)),
        }
    }
    assert!(
        bad.is_empty(),
        "{} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// GÜVENLİK sözleşmesi (kehanet üzerinde YEŞİL; Rust planı aynı çağrı günlüğüyle eşit olacağı için ona da geçer): hiçbir planda hedef dışı pid öldürülmez; belirsiz ya da tam ad olmayan hedefte
/// (`exact`) hiç `Kill` yok; `Kill` pid'leri yalnız çözülmüş hedefin pid'leri.
#[test]
fn oracle_kills_only_resolved_targets() {
    for v in vectors().into_iter().filter(|v| v.call != "start") {
        let want = oracle(&v);
        let killed: Vec<&str> = want
            .get("calls")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .filter_map(Json::as_str)
            .filter(|c| c.starts_with("kill|"))
            .collect();
        let allowed: Vec<String> = v
            .running
            .iter()
            .map(|p| format!("kill|pid={}|name={}", p.2, p.0))
            .collect();
        assert!(
            killed.iter().all(|k| allowed.contains(&k.to_string())),
            "{}: {killed:?}",
            v.tag
        );
        if v.tag.contains("belirsiz") || v.tag.contains("reddedilir") || v.tag.contains("adasi") {
            assert!(
                killed.len() <= usize::from(v.tag.contains("adasi")),
                "{}: belirsiz hedefte öldürme: {killed:?}",
                v.tag
            );
        }
    }
}

/// YEŞİL: kehanet her vektörde çalışır ve ana Python kararlarını sabitler (Rust'tan bağımsız).
#[test]
fn oracle_vectors_pin_python_behaviour() {
    let get = |tag: &str| {
        let v = vectors().into_iter().find(|x| x.tag == tag).unwrap();
        oracle(&v)
    };
    let code = |tag: &str| {
        get(tag)
            .get("r")
            .and_then(|r| r.get("code"))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string()
    };
    let calls = |tag: &str| -> Vec<String> {
        get(tag)
            .get("calls")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .filter_map(|c| c.as_str().map(String::from))
            .collect()
    };
    assert_eq!(calls("start-ok").len(), 1);
    assert!(calls("start-ok")[0].starts_with("spawn|cli=claude|"));
    assert_eq!(code("start-kapali-aktif-degil"), "not_active");
    assert_eq!(code("start-zaten-calisiyor"), "already_running");
    assert!(calls("start-zaten-calisiyor").is_empty());
    assert_eq!(code("stop-calismiyor"), "not_running");
    assert_eq!(code("stop-belirsiz-iki-taban"), "ambiguous_name");
    assert!(
        calls("stop-belirsiz-iki-taban").is_empty(),
        "belirsizde öldürme yok"
    );
    assert_eq!(
        calls("stop-tam-ad"),
        ["kill|pid=100|name=acik", "parent_closed|acik"]
    );
    assert_eq!(
        calls("stop-tam-ad-adasi-oldurmez"),
        ["kill|pid=100|name=acik", "parent_closed|acik"]
    );
    assert!(calls("stop-exact-taban-adi-reddedilir").is_empty());
    assert_eq!(code("close-zaten-kapali"), "already_closed");
    assert_eq!(code("close-emekli"), "retired_needs_reactivate");
    assert_eq!(code("retire-zaten"), "already_retired");
    assert!(calls("retire-belirsiz").is_empty());
}
