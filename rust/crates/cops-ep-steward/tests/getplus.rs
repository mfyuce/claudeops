//! G7 dilim 45: `GET /api/steward/{state,list,projects,summary,jobs,services,file,context,cards}` ile GERÇEK
//! `web_steward.http_get` paritesi (files/dual/db). Dış dünya (canlı tarama, uzak host, süreç belleği, git, sağlayıcı) senaryo
//! belgesiyle iki tarafa AYNI verilir (`tests/common/plus.rs`). Kehanet: `ORACLE_PY` (main'in `py/`si) ya da bu ağaçın `py/`si.
mod common;
use common::plus::{assert_defers, assert_plus};
use common::*;
use cops_ep_steward::getplus::PlusEndpoint::{
    self, Cards, Context, File, Jobs, List, Projects, Services, State, Summary,
};
use cops_state::{Backend, Json};
use std::os::unix::fs::symlink;

const SETTINGS: &str = r#"{"stewards": {"iso": {"label": "Isolasyon", "enabled": "on", "mode": "act"}, "rev": {"role": "reviewer"}}}"#;

const PROJECTS: &str = r#"{
 "p1": {"phase": "planned", "priority": 2, "goal": "bir hedef", "notes": "nöt", "visits": 3, "zzz": 1},
 "p2": {"phase": "planning", "priority": 1, "host": "node_b", "cadence_minutes": 60},
 "p3": {"phase": "paused", "priority": 2.5, "host": "local", "only_task": "on"},
 "alpha": {"phase": "done", "priority": 4, "only_task": true},
 "gizli": {"phase": "bogus"},
 "kart": {"phase": "planned"},
 "bad name!": {"phase": "planned"},
 "bozuk": 5
}"#;
const ISO_PROJECTS: &str = r#"{"isoproj": {"phase": "planned", "priority": 3}, "p1x": {}}"#;
const QUESTIONS: &str = r#"[
 {"id": "q1", "project": "p1", "text": "birinci", "created_at": 1700000000.5, "status": "open"},
 {"id": "q2", "project": "p2", "text": "uzak soru", "created_at": 5, "status": "open", "options": ["a", "b"]},
 {"id": "q3", "project": "p1", "text": "cevaplı", "created_at": 6, "status": "answered", "answer": "ok"},
 {"id": "q4", "project": "isoproj", "text": "iso", "created_at": 7}
]"#;
const IDEAS: &str = r#"[{"id": "i1", "text": "fikir", "created_at": 1, "status": "new"}, {"id": "i2", "text": "eski", "created_at": 2, "status": "exported"}]"#;
const STATE: &str = r#"{
 "pending_items": "7", "pending_list": ["a", {"b": 1}], "last_tour": 1699999000.25,
 "shutdown": {"started": 1699990000, "done": null, "cancelled": 0, "left_paused": ["p3"],
              "items": {"p1": {"stage": "devir", "blocked": "x"}, "p2": {"stage": "bekle"}, "p3": 5}},
 "api_err": {"p1": {"since": 1699999900, "nudges": 2, "gave_up": 0}, "p2": "yok"},
 "loop_guard": {"nudge|p1": {"n": 8, "first": 1699999000, "until": 1700000500},
                "nudge|p2": {"n": 5, "first": 1699999100, "until": 0},
                "tek|p3": {"n": 1, "until": 0}, "yanlis": 3},
 "owned": {"p1": "p120261215"}
}"#;
const ISO_STATE: &str = r#"{"pending_items": 2}"#;
const CARD_P1: &str =
    r#"{"next_step": "sonraki adım", "updated_at": 1699999999.5, "goal": "g", "stale": 1}"#;
const CARD_P2: &str = r#"{"next_step": 5, "updated_at": "12.5"}"#;
const SERVICES: &str = r#"{"varaka": {"url": "http://127.0.0.1:1/x", "auth": {"kind": "bearer", "token_file": "@ROOT@/tok/varaka.token"}, "label": "Varaka", "match": "prefix"},
 "ucuz": {"url": 5, "auth": {"token_file": "@ROOT@/tok/yok.token"}, "match": "exact"},
 "bos": {}, "kotu": 5, "Bad": {}}"#;
const JOBS: &str = r#"[
 {"id": "j1", "service": "varaka", "project": "p1", "kind": "embed", "state": "queued", "created_at": 1700000001.5, "idempotency_key": "k", "artifacts": [], "error": ""},
 {"id": "j2", "service": "varaka", "project": "p1", "kind": "x", "state": "awaiting_approval", "created_at": 1700000002, "approval_state": "pending"},
 {"id": "j3", "service": "ucuz", "project": "p2", "kind": "y", "state": "done", "created_at": 1699999999, "result_summary": "bitti", "position": 0},
 {"id": 4, "service": "varaka", "project": "p3", "state": "paused", "created_at": 1700000002},
 {"id": "j5", "service": "varaka", "state": "", "created_at": 5},
 "atla", 7
]"#;
const ISO_JOBS: &str = r#"[{"id": "ij1", "service": "ucuz", "project": "isoproj", "state": "running", "created_at": 9}]"#;
const INSTANCES: &str = r#"{"version": 1, "instances": {"p120261215": {"cwd": "@ROOT@/proj/p1", "blueprint": "p1", "cli": "claude"}}}"#;

/// Hem Python hem Rust için aynı dünya: proje klasörleri, belgeler, dışarı sembolik bağ, kartlar, işler, servisler.
fn world(e: &Env) {
    let root = e.root.to_string_lossy().to_string();
    let w = |rel: &str, data: &str| e.write(rel, data.replace("@ROOT@", &root));
    w("settings.json", SETTINGS);
    w("steward/projects.json", PROJECTS);
    w("steward/stewards/iso/projects.json", ISO_PROJECTS);
    w("steward/questions.json", QUESTIONS);
    w("steward/ideas.json", IDEAS);
    w("steward/state.json", STATE);
    w("steward/stewards/iso/state.json", ISO_STATE);
    w(
        "steward/stewards/iso/questions.json",
        r#"[{"id": "iq", "project": "isoproj", "text": "t", "created_at": 1, "status": "open"}]"#,
    );
    w("steward/cards/p1.json", CARD_P1);
    w("steward/cards/p2.json", CARD_P2);
    w("steward/cards/bozuk.json", "[1]");
    w("steward/cards/BadName.json", "{}");
    w("steward/cards/notes.txt", "x");
    w("steward/services.json", SERVICES);
    w("steward/jobs.json", JOBS);
    w("steward/stewards/iso/jobs.json", ISO_JOBS);
    w("steward/daily/2026-12-14.md", "özet");
    w("instances.json", INSTANCES);
    w("roster.tsv", "name\tcwd\tmodel\np1\t@ROOT@/proj/p1\tm\np3\t@ROOT@/proj/p3\tm\nkart\t@ROOT@/proj/kart\tm\nisoproj\t@ROOT@/proj/iso\tm\n");
    w(
        "models.tsv",
        "name\tmodel\np1\tm\np3\tm\nkart\tm\nisoproj\tm\n",
    );
    w("tok/varaka.token", "gizli\n");
    std::fs::set_permissions(
        e.state.join("tok/varaka.token"),
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )
    .ok();
    let p1 = e.root.join("proj/p1");
    std::fs::create_dir_all(p1.join(".git")).unwrap();
    std::fs::write(p1.join("PLAN.md"), "plan\r\nikinci\rsatır ç😀\n").unwrap();
    std::fs::write(p1.join("TODO.md"), "x".repeat(2000)).unwrap();
    std::fs::write(p1.join("TOBEDECIDED.md"), b"bozuk \xff\xfe bayt").unwrap();
    std::fs::create_dir_all(p1.join("sub")).unwrap();
    std::fs::write(p1.join("sub/not.txt"), "alt dizin ç").unwrap();
    std::fs::write(p1.join("big.txt"), "b".repeat(30000)).unwrap();
    std::fs::write(e.root.join("disari.txt"), "dışarıda").unwrap();
    symlink(e.root.join("disari.txt"), p1.join("link_out.txt")).unwrap();
    symlink(p1.join("sub/not.txt"), p1.join("link_in.txt")).unwrap();
    std::fs::create_dir_all(e.root.join("proj/p3")).unwrap();
    std::fs::write(e.root.join("proj/p3/GOAL.md"), "hedef").unwrap();
    std::fs::create_dir_all(e.root.join("proj/kart")).unwrap();
    std::fs::create_dir_all(e.root.join("proj/iso")).unwrap();
    std::fs::write(e.root.join("proj/iso/PLAN.md"), "iso plan").unwrap();
}

fn scn(e: &Env, text: &str) -> Json {
    Json::parse(&text.replace("@ROOT@", &e.root.to_string_lossy())).unwrap()
}

fn all_backends(f: impl Fn(&Env, Backend)) {
    for b in BACKENDS {
        let e = env(b);
        world(&e);
        f(&e, b);
    }
}

const EMPTY: &str = "{}";

#[test]
fn projects_cards_services_jobs() {
    all_backends(|e, b| {
        let s = scn(e, EMPTY);
        let busy = scn(e, r#"{"busy": true}"#);
        assert_plus(
            e,
            b,
            &[
                (Projects, "", &s),
                (Projects, "steward=iso", &s),
                (Projects, "steward=rev", &s),
                (Cards, "", &s),
                (Cards, "steward=iso", &busy),
                (Cards, "", &busy),
                (Services, "", &s),
                (Services, "steward=yok", &s),
                (Jobs, "", &s),
                (Jobs, "state=all", &s),
                (Jobs, "state=done", &s),
                (Jobs, "state=paused", &s),
                (Jobs, "state=bos&project=p1", &s),
                (Jobs, "state=all&project=p1", &s),
                (Jobs, "state=all&id=j3", &s),
                (Jobs, "state=all&id=4", &s),
                (Jobs, "state=all&id=None", &s),
                (Jobs, "steward=iso&state=all", &s),
                (Jobs, "steward=iso", &s),
                (Jobs, "state=%20done", &s),
            ],
        );
        for q in [
            "refresh=1",
            "refresh=true&state=all",
            "kinds=1",
            "kinds=true",
        ] {
            assert_defers(e, b, Jobs, q, &s);
        }
        assert_defers(e, b, Jobs, "steward=yok", &s);
    });
}

#[test]
fn list_and_state() {
    all_backends(|e, b| {
        let plain = scn(e, EMPTY);
        let rich = scn(
            e,
            r#"{
 "live": [
   {"name": "p120261215", "cwd": "@ROOT@/proj/p1", "sid": "abc", "cli": "claude", "model": "sonnet"},
   {"name": "degnekci", "cwd": "/tmp", "cli": "claude", "model": null},
   {"name": "kart", "cwd": "@ROOT@/proj/kart", "cli": "codex"},
   {"name": "p2", "cwd": "/yerel/p2", "cli": "claude"},
   {"name": "serbest", "cwd": "/x", "cli": "agy", "model": "m"}],
 "remote_running": [{"name": "p2", "cwd": "/uzak/p2", "cli": "claude", "model": "opus", "host": "node_b"},
                    {"name": "p220261215", "cwd": "/uzak/p2", "cli": "claude", "model": null, "host": ""}],
 "open_tbd": {"p1": 3, "p2": 0}, "open_work": {"p1": 12, "p3": 1},
 "health": {"node_b": {"state": "ok", "api": 3, "age": 4}},
 "runtime": {
   "default": {"recent": [{"ev": 1}, {"ev": 2}, {"ev": 3}, {"ev": 4}, {"ev": 5}, {"ev": 6}],
               "last_tick": {"at": 1699999990.5, "trigger": "timer", "actions": 2, "dry": 0, "error": ""},
               "idle_why": {"at": 1699999991.5, "by": {"p1": {"code": "x", "text": "t", "detail": ""}, "alpha": {}}},
               "conflicts": ["ortak"]},
   "iso": {"recent": [{"ev": "iso"}]}},
 "now": 1700000000.0}"#,
        );
        // uzak projenin (p2, host node_b) YEREL adaşı o projenin çalıştığını göstermez
        let adas = scn(
            e,
            r#"{"live": [{"name": "p2", "cwd": "/yerel/p2", "cli": "claude"}, {"name": "p120261215", "cwd": "/x", "cli": "codex"}]}"#,
        );
        let out = assert_plus(e, b, &[(State, "", &adas)]);
        assert!(
            out[0].contains("\"name\": \"p2\"")
                && !out[0].contains("\"session\": {\"name\": \"p2\"")
        );
        let forms = [
            (List, ""),
            (State, ""),
            (State, "steward=iso"),
            (State, "steward=rev"),
        ];
        let mut cases: Vec<(PlusEndpoint, &str, &Json)> = Vec::new();
        for (ep, q) in forms {
            cases.push((ep, q, &plain));
            cases.push((ep, q, &rich));
        }
        let out = assert_plus(e, b, &cases);
        assert!(out[3].contains("\"session\"") && out[3].contains("p120261215"));
        assert!(out[3].contains("\"remote_hosts\"") && out[3].contains("\"shutdown\""));
        assert_defers(e, b, State, "steward=yok", &rich);
        assert_defers(e, b, State, "", &scn(e, r#"{"live_fails": true}"#));
        assert_defers(e, b, Cards, "", &scn(e, r#"{"busy_unknown": true}"#));
    });
}

#[test]
fn file_context_summary() {
    all_backends(|e, b| {
        let plain = scn(e, EMPTY);
        let live = scn(
            e,
            r###"{
 "live": [{"name": "p1", "cwd": "@ROOT@/proj/p1", "sid": "s1", "cli": "claude", "model": "sonnet"},
          {"name": "isoproj", "cwd": "", "cli": "codex"}],
 "git": {"@ROOT@/proj/p1": "## main\n M a.rs"},
 "last_exchange": {"claude|@ROOT@/proj/p1": {"user": "u", "assistant": "a"}},
 "today": "2026-12-15"}"###,
        );
        let p1 = "name=p1";
        let cases: Vec<(PlusEndpoint, &str, &Json)> = vec![
            (File, "name=p1&path=PLAN.md", &plain),
            (File, "name=p1&path=sub/not.txt", &plain),
            (File, "name=p1&path=TODO.md&max=100", &plain),
            (File, "name=p1&path=TODO.md&max=0", &plain),
            (File, "name=p1&path=TODO.md&max=abc", &plain),
            (File, "name=p1&path=TODO.md&max=99999999", &plain),
            (File, "name=p1&path=big.txt", &plain),
            (File, "name=p1&path=TOBEDECIDED.md", &plain),
            (File, "name=p1&path=link_in.txt", &plain),
            (File, "name=p1&path=link_out.txt", &plain),
            (File, "name=p1&path=..%2Fp3%2FGOAL.md", &plain),
            (File, "name=p1&path=%2Fetc%2Fpasswd", &plain),
            (File, "name=p1&path=", &plain),
            (File, "name=p1&path=sub%2F..%2FPLAN.md", &plain),
            (File, "name=p3&path=GOAL.md", &plain),
            (File, "name=yokproje&path=GOAL.md", &plain),
            (File, "name=BAD!&path=GOAL.md", &plain),
            (File, "name=&path=GOAL.md", &plain),
            (File, "steward=iso&name=isoproj&path=PLAN.md", &plain),
            (File, "steward=iso&name=p1&path=PLAN.md", &plain),
            (File, "steward=iso&name=p3&path=GOAL.md", &plain),
            (File, "name=isoproj&path=PLAN.md", &live),
            (Context, "name=p1", &live),
            (Context, "name=p1&docs=1", &live),
            (Context, "name=p1&docs=true", &plain),
            (Context, "name=p3", &plain),
            (Context, "name=p3&docs=1", &plain),
            (Context, "name=kart", &live),
            (Context, "name=p120261215", &live),
            (Context, "name=yokproje", &plain),
            (Context, "name=BAD!", &plain),
            (Context, "name=isoproj", &live),
            (Context, "steward=iso&name=isoproj", &live),
            (Context, "steward=iso&name=p1", &live),
            (Context, "steward=iso&name=p3&docs=1", &live),
            (Context, "name=alpha", &plain),
            (Summary, "", &live),
            (Summary, "date=2026-12-14", &live),
            (Summary, "date=2026-12-14&lang=en", &live),
            (Summary, "date=2026-12-14&lang=xx", &live),
            (Summary, "date=2026-12-13&lang=tr&steward=iso", &live),
            (Summary, "date=2026-02-30", &live),
            (Summary, "date=abc", &live),
            (Summary, "date=2026-13-01", &live),
            (Summary, "date=0000-01-01", &live),
            (Summary, "date=2026-1-5", &live),
            (Summary, "date=2026-12-14x", &live),
            (Summary, "date=%202026-12-14%20", &live),
            (Summary, "date=2024-02-29", &live),
            (Summary, "steward=rev&date=2026-12-14", &live),
        ];
        assert_plus(e, b, &cases);
        let _ = p1;
        // uzak proje: host-routed okuma Python'da
        assert_defers(e, b, Context, "name=p2", &plain);
        assert_defers(e, b, File, "name=p2&path=PLAN.md", &plain);
        assert_defers(e, b, Summary, "steward=yok", &plain);
        assert_defers(e, b, Context, "steward=yok&name=p1", &plain);
    });
}

/// R2-02: ad kalıbına uymayan (rakamla başlayan) roster adında da kimlik kapısı çalışır: `iso` kendisinin olmayan dosyayı okuyamaz.
#[test]
fn file_gate_covers_names_outside_the_pattern() {
    all_backends(|e, b| {
        let root = e.root.to_string_lossy().to_string();
        e.write(
            "roster.tsv",
            format!("name\tcwd\tmodel\n3dmodel\t{root}/proj/p3\tm\nisoproj\t{root}/proj/iso\tm\n"),
        );
        e.write("models.tsv", "name\tmodel\n3dmodel\tm\nisoproj\tm\n");
        let plain = scn(e, EMPTY);
        let cases: Vec<(PlusEndpoint, &str, &Json)> = vec![
            (File, "steward=iso&name=3dmodel&path=GOAL.md", &plain),
            (File, "steward=iso&name=BAD!&path=GOAL.md", &plain),
            (File, "steward=iso&name=&path=GOAL.md", &plain),
            (File, "steward=iso&name=isoproj&path=PLAN.md", &plain),
        ];
        assert_plus(e, b, &cases);
        let docs = e.ro(b);
        let out = cops_ep_steward::fileview::file(
            &docs,
            &common::plus::Fake(scn(e, EMPTY)),
            "steward=iso&name=3dmodel&path=GOAL.md",
        )
        .expect("yanıt");
        assert_eq!(out.get("ok"), Some(&Json::Bool(false)), "{out:?}");
        assert_eq!(out.get("text"), None, "{out:?}");
    });
}

#[test]
fn empty_world_and_edges() {
    for b in BACKENDS {
        let e = env(b);
        e.write("settings.json", SETTINGS);
        let plain = scn(&e, EMPTY);
        let cases: Vec<(PlusEndpoint, &str, &Json)> = vec![
            (List, "", &plain),
            (State, "", &plain),
            (State, "steward=iso", &plain),
            (Projects, "", &plain),
            (Cards, "", &plain),
            (Services, "", &plain),
            (Jobs, "", &plain),
            (Summary, "date=2026-12-14", &plain),
            (Summary, "", &plain),
            (File, "name=p1&path=PLAN.md", &plain),
            (Context, "name=p1", &plain),
        ];
        assert_plus(&e, b, &cases);
    }
    // proje/iş/kart belgeleri tuhaf ama Python'un kabul ettiği biçimde
    for b in BACKENDS {
        let e = env(b);
        world(&e);
        e.write("steward/jobs.json", r#"{"not": "list"}"#);
        e.write("steward/stewards/iso/jobs.json", "[]");
        e.write(
            "steward/projects.json",
            r#"{"p1": {"phase": "planned", "priority": true}, "p2": {"priority": 2.0, "host": " node_b "}, "p3": {"priority": 2}}"#,
        );
        let plain = scn(&e, EMPTY);
        let rich = scn(
            &e,
            r#"{"remote_running": [{"name": "p2", "cwd": "/u", "cli": "claude", "model": "m", "host": "node_b"}],
                "open_tbd": {"p1": 1}, "open_work": {"p2": 2}}"#,
        );
        assert_plus(
            &e,
            b,
            &[
                (Jobs, "state=all", &plain),
                (Services, "", &plain),
                (State, "", &rich),
                (List, "", &plain),
                (Projects, "", &plain),
                (File, "steward=iso&name=p2&path=PLAN.md", &plain),
                (Context, "steward=iso&name=p2", &plain),
            ],
        );
    }
}

#[test]
fn passes_to_python_when_unsure() {
    let s = |e: &Env| scn(e, EMPTY);
    let cases: Vec<(&str, &str, PlusEndpoint, &str)> = vec![
        // bozuk belge: Python kanıt yedeği yazar
        ("steward/projects.json", "{", Projects, ""),
        ("steward/projects.json", "{", State, ""),
        ("steward/projects.json", "{", List, ""),
        ("steward/projects.json", "{", Cards, ""),
        ("steward/questions.json", "[", State, ""),
        ("steward/state.json", "{", List, ""),
        ("steward/services.json", "{", Services, ""),
        ("steward/jobs.json", "[", Jobs, ""),
        ("steward/cards/p1.json", "{", Projects, ""),
        // Python'un TypeError/ValueError vereceği ya da farklı yazacağı değerler
        (
            "steward/projects.json",
            r#"{"a": {"priority": "x"}, "b": {"priority": 1}}"#,
            State,
            "",
        ),
        (
            "steward/projects.json",
            r#"{"a": {"phase": ["x"]}}"#,
            Projects,
            "",
        ),
        (
            "steward/projects.json",
            r#"{"a": {"host": 5}}"#,
            Projects,
            "",
        ),
        (
            "steward/projects.json",
            r#"{"a": {"priority": 1e400}}"#,
            Projects,
            "",
        ),
        ("steward/state.json", r#"{"pending_items": [1]}"#, List, ""),
        (
            "steward/state.json",
            r#"{"pending_list": "abc"}"#,
            State,
            "",
        ),
        (
            "steward/state.json",
            r#"{"loop_guard": {"k|x": {"until": [1]}}}"#,
            State,
            "",
        ),
        ("steward/state.json", r#"{"loop_guard": "x"}"#, List, ""),
        (
            "steward/state.json",
            r#"{"api_err": {"p": {"since": [1]}}}"#,
            List,
            "",
        ),
        (
            "steward/state.json",
            r#"{"shutdown": {"items": "x"}}"#,
            State,
            "",
        ),
        (
            "steward/state.json",
            r#"{"pending_items": 99999999999999999999}"#,
            State,
            "",
        ),
        (
            "steward/services.json",
            r#"{"a": {"auth": {"token_file": ["x"]}}}"#,
            Services,
            "",
        ),
        (
            "steward/services.json",
            r#"{"a": {"auth": {"token_file": "~kimse/x"}}}"#,
            Services,
            "",
        ),
        (
            "steward/jobs.json",
            r#"[{"id": "j", "created_at": "x"}]"#,
            Jobs,
            "state=all",
        ),
        (
            "steward/jobs.json",
            r#"[{"id": "j", "created_at": [1]}]"#,
            Jobs,
            "state=all",
        ),
        (
            "steward/cards/p1.json",
            r#"{"updated_at": [1]}"#,
            Projects,
            "",
        ),
        (
            "steward/cards/p1.json",
            r#"{"updated_at": 1e999}"#,
            Cards,
            "",
        ),
        (
            "steward/cards/p1.json",
            r#"{"updated_at": 1e999}"#,
            Context,
            "name=p1",
        ),
    ];
    for b in BACKENDS {
        for (file, body, ep, q) in &cases {
            let e = env(b);
            world(&e);
            e.write(file, body);
            assert_defers(&e, b, *ep, q, &s(&e));
        }
        let e = env(b);
        world(&e);
        // `idle_why` kaydı sözlük değil: `dict(why, at=..)` Python'da istisna
        let bad = scn(
            &e,
            r#"{"runtime": {"default": {"idle_why": {"by": {"p1": "x"}}}}}"#,
        );
        assert_defers(&e, b, State, "", &bad);
        // uzak host'lu proje: host-routed okuma
        assert_defers(&e, b, Context, "name=p2", &s(&e));
        assert_defers(&e, b, File, "name=p2&path=PLAN.md", &s(&e));
        // `refresh`/`kinds` varaka'ya ağ çağrısı
        assert_defers(&e, b, Jobs, "refresh=1", &s(&e));
    }
}

#[test]
fn hook_routes_only_local_get_and_answers() {
    use cops_auth::authz::RequestView;
    use cops_ep_steward::getplus::StewardPlusHook;
    use cops_proxy::gate::RouteHook;
    use std::sync::Arc;
    let e = env(Backend::Files);
    world(&e);
    let view = |method: &str, path: &str, q: &str, hdr: &[(&str, &str)]| RequestView {
        method: method.into(),
        path: path.into(),
        raw_query: q.into(),
        headers: hdr
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        client_ip: "127.0.0.1".parse().unwrap(),
        peer_loopback: true,
    };
    let ports: Arc<dyn cops_ep_steward::getports::GetPorts> =
        Arc::new(common::plus::Fake(scn(&e, EMPTY)));
    let docs = Arc::new(e.ro(Backend::Files));
    let hook = StewardPlusHook::new(Services, docs.clone(), ports.clone(), false);
    assert!(hook
        .route(&view("GET", "/api/steward/services", "", &[]))
        .is_some());
    assert!(hook
        .route(&view("POST", "/api/steward/services", "", &[]))
        .is_none());
    assert!(hook
        .route(&view("GET", "/api/steward/jobs", "", &[]))
        .is_none());
    assert!(hook
        .route(&view("GET", "/api/steward/services", "host=node_b", &[]))
        .is_none());
    assert!(hook
        .route(&view(
            "GET",
            "/api/steward/services",
            "",
            &[("X-Cops-Fwd-User", "u")]
        ))
        .is_none());
    let multi = StewardPlusHook::new(Services, docs.clone(), ports.clone(), true);
    assert!(multi
        .route(&view("GET", "/api/steward/services", "", &[]))
        .is_none());
    assert!(hook.may_pass());
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let resp = rt
        .block_on(hook.handle_or_pass(view("GET", "/api/steward/services", "", &[])))
        .expect("yanıt");
    assert_eq!(resp.status, 200);
    assert!(String::from_utf8_lossy(&resp.body).contains("\"varaka\""));
    // bilinmeyen kimlik Python'a
    let (docs2, ports2) = (docs.clone(), ports.clone());
    let jobs = StewardPlusHook::new(Jobs, docs, ports, false);
    assert!(rt
        .block_on(jobs.handle_or_pass(view("GET", "/api/steward/jobs", "steward=yok", &[])))
        .is_none());
    // dilim 48: `review/lessons` kancası (reviewer kimliği yanıtlanır, reviewer olmayan Python'un red gövdesini alır, bilinmeyen Python'a)
    let lessons = StewardPlusHook::new(PlusEndpoint::Lessons, docs2.clone(), ports2.clone(), false);
    assert!(lessons
        .route(&view(
            "GET",
            "/api/steward/review/lessons",
            "steward=rev",
            &[]
        ))
        .is_some());
    assert!(lessons
        .route(&view(
            "GET",
            "/api/steward/review/lessons",
            "host=node_b",
            &[]
        ))
        .is_none());
    assert!(lessons
        .route(&view("POST", "/api/steward/review/lessons", "", &[]))
        .is_none());
    let body = |q: &str| {
        rt.block_on(lessons.handle_or_pass(view("GET", "/api/steward/review/lessons", q, &[])))
            .map(|r| String::from_utf8_lossy(&r.body).to_string())
    };
    assert!(body("steward=rev").unwrap().contains("\"lessons\": []"));
    assert!(body("")
        .unwrap()
        .contains("steward default is not a reviewer"));
    assert_eq!(body("steward=yok"), None);
    let all: Vec<&str> = PlusEndpoint::ALL.iter().map(|e| e.path()).collect();
    assert_eq!(all.len(), 10);
    assert!(all.contains(&"/api/steward/review/lessons"));
    for ep in PlusEndpoint::ALL {
        assert!(ep.path().starts_with("/api/steward/"));
    }
}

/// `DOCS_ONLY` uçları gerçek bağda (`DocsOnlyPorts`) sahte kapıyla AYNI baytları verir ve dizine yazmaz: kapı çağrılmaz.
#[test]
fn docs_only_endpoints_do_not_need_ports() {
    use cops_ep_steward::getplus::PlusEndpoint;
    use cops_ep_steward::getports::DocsOnlyPorts;
    all_backends(|e, b| {
        let s = scn(e, EMPTY);
        for ep in PlusEndpoint::DOCS_ONLY {
            for q in ["", "steward=iso", "state=all", "state=done&project=p1"] {
                let fake = common::plus::rust_plus(e, b, ep, q, &s);
                let real = ep
                    .answer(&e.ro(b), &DocsOnlyPorts, q)
                    .map(|v| cops_ep_state::pyjson::dumps(&v));
                assert!(real.is_some(), "{b:?} {} ?{q}: Python'a düştü", ep.path());
                assert_eq!(real, fake, "{b:?} {} ?{q}", ep.path());
            }
        }
    });
}
