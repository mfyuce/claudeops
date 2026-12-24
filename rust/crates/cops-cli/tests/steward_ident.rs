//! CLI-2 `steward create|remove|transfer` ve `steward service add|rm`: Rust <-> Python PARİTE (stdout, çıkış kodu,
//! `settings.json` baytı, `steward/` ağacının dosya adları + içeriği, günlük satırları). Geçici CLAUDEOPS_DIR; gerçek
//! ayarlara dokunulmaz. Zaman damgaları (`ts`, `.removed/<kimlik>-<tarih>`, `added_at`) maskelenir.
mod common;
use common::{bin, py_cops, Sandbox};
use std::fs;
use std::path::Path;

const SETTINGS: &str =
    r#"{"theme":"dark","stewards":{"iso":{"label":"i"},"rev":{"role":"reviewer"}}}"#;
const PROJ_PR: &str = r#"{"pr":{"name":"pr","phase":"planned","kind":"software","goal":"g","priority":3,"cadence_minutes":240,"notes":"","model":"","effort":"","last_visit":0.0,"last_directive":"","visits":0,"created_at":1.0,"updated_at":2.0,"host":"","review_where":"","local_path":"","only_task":false}}"#;
const QUESTIONS: &str = r#"[{"id":"q1","project":"pr","text":"t","status":"open","created_at":1.0,"delivered_at":0.0}]"#;

fn seed(sb: &Sandbox, settings: Option<&str>, files: &[(&str, &str)]) {
    let d = sb.state();
    let _ = fs::remove_file(d.join("settings.json"));
    let _ = fs::remove_dir_all(d.join("steward"));
    let _ = fs::remove_dir_all(d.join("tok"));
    fs::create_dir_all(d.join("steward/stewards/iso")).unwrap();
    fs::create_dir_all(d.join("steward/stewards/rev")).unwrap();
    fs::create_dir_all(d.join("tok")).unwrap();
    fs::write(d.join("tok/good"), "secret").unwrap();
    fs::write(d.join("tok/loose"), "secret").unwrap();
    #[allow(clippy::useless_conversion)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(d.join("tok/good"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(d.join("tok/loose"), fs::Permissions::from_mode(0o644)).unwrap();
    }
    if let Some(s) = settings {
        fs::write(d.join("settings.json"), s).unwrap();
    }
    for (rel, body) in files {
        let p = d.join("steward").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
}

/// `YYYYMMDD_HHMMSS` -> `#`.
fn mask_stamp(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let is_stamp = i + 15 <= b.len()
            && b[i..i + 8].iter().all(char::is_ascii_digit)
            && b[i + 8] == '_'
            && b[i + 9..i + 15].iter().all(char::is_ascii_digit);
        if is_stamp {
            out.push('#');
            i += 15;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

fn mask_json_times(s: &str) -> String {
    // `"ts": "..."`, `"added_at": 123.4`, `"cwd"`, `"ppid"`
    let mut out = String::new();
    for l in s.lines() {
        let mut l = l.to_string();
        if let Some(i) = l.find("\"event\"") {
            l = l[i..].to_string();
        }
        if let Some(i) = l.find("\"added_at\": ") {
            let tail = &l[i + 12..];
            let end = tail.find([',', '}']).unwrap_or(tail.len());
            l = format!("{}#{}", &l[..i + 12], &tail[end..]);
        }
        out.push_str(&l);
        out.push('\n');
    }
    out
}

fn tree(dir: &Path) -> String {
    let mut rows = Vec::new();
    fn walk(base: &Path, p: &Path, rows: &mut Vec<String>) {
        let mut es: Vec<_> = fs::read_dir(p).unwrap().flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let path = e.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                rows.push(format!("D {}", mask_stamp(&rel)));
                walk(base, &path, rows);
            } else {
                let body = fs::read_to_string(&path).unwrap_or_default();
                let body = if rel.ends_with("log.jsonl") || rel.ends_with("services.json") {
                    mask_json_times(&body)
                } else {
                    body
                };
                rows.push(format!("F {}\n{}", mask_stamp(&rel), body));
            }
        }
    }
    walk(dir, dir, &mut rows);
    rows.join("\n")
}

struct Snap {
    code: Option<i32>,
    out: String,
    err: String,
    settings: Option<Vec<u8>>,
    tree: String,
}

fn snap(sb: &Sandbox, o: &std::process::Output) -> Snap {
    let st = sb.state();
    Snap {
        code: o.status.code(),
        out: mask_stamp(&String::from_utf8_lossy(&o.stdout)),
        err: String::from_utf8_lossy(&o.stderr).into_owned(),
        settings: fs::read(st.join("settings.json")).ok(),
        tree: tree(&st.join("steward")),
    }
}

fn case(settings: Option<&str>, files: &[(&str, &str)], args: &[&str], expect_rust: bool) {
    let sb = Sandbox::new();
    let mut a = vec!["steward"];
    a.extend_from_slice(args);
    seed(&sb, settings, files);
    let py_o = sb.run(&py_cops(), &a);
    let py = snap(&sb, &py_o);
    seed(&sb, settings, files);
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(&a);
    let rs_o = c.output().unwrap();
    if expect_rust {
        let rs = snap(&sb, &rs_o);
        assert_eq!(
            (py.code, &py.out, &py.err),
            (rs.code, &rs.out, &rs.err),
            "stdout {args:?}"
        );
        assert_eq!(py.settings, rs.settings, "settings {args:?}");
        assert_eq!(py.tree, rs.tree, "steward ağacı {args:?}");
    } else {
        assert_eq!(rs_o.status.code(), Some(125), "{args:?} devredilmeliydi");
    }
}

#[test]
fn create_parity() {
    for s in [None, Some("{}"), Some(SETTINGS)] {
        for args in [
            &["create", "ab"][..],
            &["create", "ab", "--label", "Etiket"],
            &["create", "ab", "--label", ""],
            &["create", "ab", "--role", "reviewer"],
            &["create", "ab", "--role", "generic", "--label", "g"],
            &["create", "ab", "--role", "steward"],
            &["create", "abcdefghijklmnop"],
            &["create", "iso"],
            &["create", "Bad"],
            &["create", "a"],
            &["create", "default"],
            &["create", "all"],
            &["create", "degnekci1"],
            &["create", "x1"],
        ] {
            case(s, &[], args, true);
        }
    }
    // Python'a devredilenler
    case(
        Some(SETTINGS),
        &[],
        &["create", "ab", "--role", "bad"],
        false,
    );
    case(Some(SETTINGS), &[], &["create", "ab", "--label=x"], false);
    case(
        Some(SETTINGS),
        &[],
        &["create", "--label", "x", "ab"],
        false,
    );
}

#[test]
fn remove_parity() {
    let files_empty: &[(&str, &str)] = &[("stewards/iso/projects.json", "{}")];
    let files_proj: &[(&str, &str)] = &[("stewards/iso/projects.json", PROJ_PR)];
    for args in [
        &["remove", "iso"][..],
        &["remove", "default"],
        &["remove", "nope"],
        &["remove", "rev"],
    ] {
        case(Some(SETTINGS), files_empty, args, true);
        case(Some(SETTINGS), files_proj, args, true);
        case(Some(SETTINGS), &[], args, true);
        case(None, &[], args, true);
    }
    // 9 proje: ilk 8 ad + "…"
    let rec = PROJ_PR
        .strip_prefix("{\"pr\":")
        .and_then(|r| r.strip_suffix('}'))
        .unwrap();
    let many = (1..=9)
        .map(|i| format!("\"p{i}\":{rec}"))
        .collect::<Vec<_>>()
        .join(",");
    let many = format!("{{{many}}}");
    case(
        Some(SETTINGS),
        &[("stewards/iso/projects.json", &many)],
        &["remove", "iso"],
        true,
    );
}

#[test]
fn transfer_parity() {
    let files: &[(&str, &str)] = &[
        ("projects.json", PROJ_PR),
        ("questions.json", QUESTIONS),
        ("stewards/iso/projects.json", "{}"),
    ];
    for args in [
        &["transfer", "pr", "iso"][..],
        &["transfer", "pr", "--to", "iso"],
        &["transfer", "pr", "iso", "--force"],
        &["transfer", "pr", "--to", "iso", "--force"],
        &["transfer", "pr", "rev"],
        &["transfer", "pr", "default"],
        &["transfer", "pr", "nope"],
        &["transfer", "pr"],
        &["transfer", "yok", "iso"],
    ] {
        case(Some(SETTINGS), files, args, true);
    }
    // iş taşıma
    let with_jobs: &[(&str, &str)] = &[
        ("projects.json", PROJ_PR),
        (
            "jobs.json",
            r#"[{"id":"j1","project":"pr","state":"queued"},{"id":"j2","project":"x"}]"#,
        ),
        ("stewards/iso/projects.json", "{}"),
        ("stewards/iso/jobs.json", "[]"),
    ];
    case(Some(SETTINGS), with_jobs, &["transfer", "pr", "iso"], true);
    // hedefte aynı ad
    let clash: &[(&str, &str)] = &[
        ("projects.json", PROJ_PR),
        ("stewards/iso/projects.json", PROJ_PR),
    ];
    case(Some(SETTINGS), clash, &["transfer", "pr", "iso"], true);
    // Python'a devredilenler
    case(
        Some(SETTINGS),
        files,
        &["transfer", "pr", "--force", "iso"],
        false,
    );
    case(
        Some(SETTINGS),
        files,
        &["transfer", "pr", "--to=iso"],
        false,
    );
}

#[test]
fn service_parity() {
    // token dosyası yolu sandbox'a bağlı: mutlak yol her iki süreçte de aynı olsun diye seed sonrası hesaplanır
    for (args_tail, expect) in [
        (vec!["service", "rm", "gw"], true),
        (vec!["service", "rm", "yok"], true),
        (vec!["service", "rm", "varaka"], true),
    ] {
        let files: &[(&str, &str)] = &[(
            "services.json",
            r#"{"gw":{"url":"http://127.0.0.1:1","auth":{"kind":"bearer","token_file":"/x"},"match":"prefix","label":"gw","watch":true,"passive":true,"added_at":1.5},"varaka":{"url":"http://127.0.0.1:2"},"bozuk":3}"#,
        )];
        case(Some(SETTINGS), files, &args_tail, expect);
        case(Some(SETTINGS), &[], &args_tail, expect);
    }
}

/// `add` için sandbox yolu her koşuda aynı olmalı: tek sandbox kurup iki koşuyu orada yapar.
#[test]
fn service_add_parity() {
    let sb = Sandbox::new();
    let good = sb.state().join("tok/good").to_string_lossy().into_owned();
    let loose = sb.state().join("tok/loose").to_string_lossy().into_owned();
    let exist: &[(&str, &str)] = &[(
        "services.json",
        r#"{"varaka":{"url":"http://127.0.0.1:2","match":"exact"}}"#,
    )];
    let proj: &[(&str, &str)] = &[("projects.json", PROJ_PR)];
    let run = |files: &[(&str, &str)], args: &[&str], expect_rust: bool| {
        let mut a = vec!["steward"];
        a.extend_from_slice(args);
        seed(&sb, Some(SETTINGS), files);
        let py = snap(&sb, &sb.run(&py_cops(), &a));
        seed(&sb, Some(SETTINGS), files);
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(&a);
        let o = c.output().unwrap();
        if expect_rust {
            let rs = snap(&sb, &o);
            assert_eq!(
                (py.code, &py.out, &py.err),
                (rs.code, &rs.out, &rs.err),
                "{args:?}"
            );
            assert_eq!(py.settings, rs.settings, "{args:?}");
            assert_eq!(py.tree, rs.tree, "{args:?}");
        } else {
            assert_eq!(o.status.code(), Some(125), "{args:?} devredilmeliydi");
        }
    };
    let add = |name: &str, extra: &[&str]| {
        let mut v = vec!["service".to_string(), "add".into(), name.into()];
        v.extend(extra.iter().map(|s| (*s).to_string()));
        v
    };
    for (name, extra) in [
        (
            "gw2",
            vec!["--url", "http://127.0.0.1:9", "--token-file", &good[..]],
        ),
        (
            "gw2",
            vec![
                "--url",
                "http://127.0.0.1:9/",
                "--token-file",
                &good[..],
                "--match",
                "exact",
            ],
        ),
        (
            "gw2",
            vec![
                "--url",
                "https://h.example/api/",
                "--token-file",
                &good[..],
                "--label",
                "Etiket",
            ],
        ),
        (
            "gw2",
            vec!["--url", "http://127.0.0.1:9", "--token-file", &loose[..]],
        ),
        (
            "gw2",
            vec!["--url", "http://127.0.0.1:9", "--token-file", "/yok/dosya"],
        ),
        (
            "varaka",
            vec!["--url", "http://127.0.0.1:9", "--token-file", &good[..]],
        ),
        (
            "Bad",
            vec!["--url", "http://127.0.0.1:9", "--token-file", &good[..]],
        ),
        (
            "pr",
            vec!["--url", "http://127.0.0.1:9", "--token-file", &good[..]],
        ),
        (
            "pro",
            vec!["--url", "http://127.0.0.1:9", "--token-file", &good[..]],
        ),
        (
            "pro",
            vec![
                "--url",
                "http://127.0.0.1:9",
                "--token-file",
                &good[..],
                "--match",
                "exact",
            ],
        ),
        (
            "degnekci",
            vec!["--url", "http://127.0.0.1:9", "--token-file", &good[..]],
        ),
        // NP-6: genel adrese şifresiz http iki tarafta aynı ileti
        ("gw2", vec!["--url", "http://h", "--token-file", &good[..]]),
    ] {
        let v = add(name, &extra);
        let r: Vec<&str> = v.iter().map(String::as_str).collect();
        run(exist, &r, true);
        run(proj, &r, true);
    }
    // Python'a devredilenler: eksik zorunlu seçenek, ftp adresi, göreli token yolu
    for extra in [
        vec!["--url", "http://127.0.0.1:9"],
        vec!["--url", "ftp://h", "--token-file", &good[..]],
        vec!["--url", "http://u:p@h", "--token-file", &good[..]],
        vec!["--url", "https://h", "--token-file", "tok/good"],
    ] {
        let v = add("gw3", &extra);
        let r: Vec<&str> = v.iter().map(String::as_str).collect();
        run(exist, &r, false);
    }
}
