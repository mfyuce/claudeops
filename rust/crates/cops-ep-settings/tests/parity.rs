//! C6a: Python `web._save_settings` / `_settings_byok` ile bayt eşitliği (yanıt gövdesi + `settings.json`). Rust'ın devrettiği
//! (`Pass`) durumlarda dosyaya HİÇ dokunulmaz. Sır değerleri yanıtta görünmez.
use cops_ep_settings::merge::{apply, Outcome, BYOK_PATH, SETTINGS_PATH};
use cops_state::{StateDir, StateDocs};
use std::path::{Path, PathBuf};
use std::process::Command;

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web
path, body = sys.argv[2], sys.argv[3].encode()
data = json.loads(body or b"{}")
if path == "/api/settings":
    res = web._save_settings({k: v for k, v in data.items() if k != "lang"})
else:
    res = web._settings_byok(data)
sys.stdout.write(json.dumps(res))
"#;

/// Gerçek kullanıcının Python site tabanı (sahte HOME altında `websockets` vb. bulunsun; yalnız okunur).
fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn python(dir: &Path, path: &str, body: &str) -> String {
    let o = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .arg(path)
        .arg(body)
        .env_clear()
        .env("HOME", dir)
        .env("CLAUDEOPS_DIR", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

fn rust(dir: &Path, path: &str, body: &str) -> Outcome {
    let sd = StateDir::at(dir);
    apply(&StateDocs::new(sd.clone()), &sd, path, body.as_bytes())
}

fn seed(dir: &Path, text: Option<&str>) {
    let f = dir.join("settings.json");
    match text {
        Some(t) => std::fs::write(f, t).unwrap(),
        None => {
            let _ = std::fs::remove_file(f);
        }
    }
}

fn read(dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(dir.join("settings.json")).ok()
}

const KEYS: &str = r#"{"byok":{"claude":{"ANTHROPIC_API_KEY":"sk-test-gercek","OTHER_KEY":"x"},"codex":{"OPENAI_API_KEY":"sk-test-ikinci"}},"default_model":{"claude":"opus","agy":"g"}}"#;

/// (başlangıç dosyası, uç, gövde)
fn handled() -> Vec<(Option<&'static str>, &'static str, &'static str)> {
    let s = SETTINGS_PATH;
    let b = BYOK_PATH;
    vec![
        (None, s, r#"{"theme":"dark"}"#),
        (None, s, r#"{}"#),
        (None, s, r#"{"theme":null,"lang":"en"}"#),
        (
            Some("{}"),
            s,
            r#"{"theme":"light","bilinmeyen":1,"fleet_sort":"cwd"}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"default_model":{"claude":"sonnet","agy":""}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"default_model":{"claude":"","agy":""},"default_effort":{"claude":"high"}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"ucli_web":{"allow_fetch_domains":["a.org"," ","b.org"],"search_docker":false,"x":0,"y":7}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"ucli_web":{"search_docker":true,"z":null,"türkçe":"çğış"}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"byok":{"claude":{"NEW_KEY":"sk-test-yeni"}}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"byok":{"claude":{"ANTHROPIC_API_KEY":true}}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"byok":{"claude":{"ANTHROPIC_API_KEY":false,"OTHER_KEY":true}}}"#,
        ),
        (Some(KEYS), s, r#"{"stewards":{"iso":{"mode":"act"}}}"#),
        (
            Some(r#"{"stewards":{"iso":{"mode":"act","a":"1"},"two":{"b":"2"}}}"#),
            s,
            r#"{"stewards":{"iso":{"c":"3","a":""}}}"#,
        ),
        (
            Some(r#"{"stewards":{"iso":{"a":"1"},"two":{"b":"2"}}}"#),
            s,
            r#"{"stewards":{"iso":null,"yeni":{"enabled":true,"n":0,"l":["a"," ","b"]}}}"#,
        ),
        (
            Some(r#"{"stewards":{"iso":{"a":"1"},"bozuk":5}}"#),
            s,
            r#"{"stewards":{"default":{"a":"1"},"X":{"a":1},"degnekci":{"a":1},"all":{"a":1},"ok":5}}"#,
        ),
        (Some(KEYS), s, r#"{"stewards":5}"#),
        (
            Some(KEYS),
            s,
            r#"{"stewards":{"iso":{"a":null,"b":false}}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"byok":{"claude":{"ANTHROPIC_API_KEY":"","OTHER_KEY":""}}}"#,
        ),
        (
            Some(KEYS),
            s,
            r#"{"byok":{"codex":{"OPENAI_API_KEY":""},"claude":{"kötü ad":"v","GOOD_1":"v"}}}"#,
        ),
        (Some(KEYS), s, r#"{"byok":5}"#),
        (Some(KEYS), s, r#"{"byok":{"claude":7,"agy":{"A_B":"c"}}}"#),
        (
            Some(KEYS),
            s,
            r#"{"byok":{"claude":{"ANTHROPIC_API_KEY":null,"X_Y":0}}}"#,
        ),
        (
            Some(r#"{"byok":{"claude":{"K_1":"v"}},"theme":"dark","gizli_degil":1}"#),
            s,
            r#"{"handover_effort":"max"}"#,
        ),
        (Some(KEYS), b, r#"{}"#),
        (
            Some(KEYS),
            b,
            r#"{"cli":"claude","env":"ANTHROPIC_API_KEY","value":"sk-test-yeni-2"}"#,
        ),
        (
            Some(KEYS),
            b,
            r#"{"cli":"claude","env":"OTHER_KEY","value":""}"#,
        ),
        (
            Some(KEYS),
            b,
            r#"{"cli":"codex","env":"OPENAI_API_KEY","value":"","host":"local"}"#,
        ),
        (
            Some(KEYS),
            b,
            r#"{"cli":"agy","env":"G_KEY","value":"v","host":"  "}"#,
        ),
        (None, b, r#"{"cli":"claude","env":"A_B","value":"v"}"#),
        (Some(KEYS), b, r#"{"cli":"claude","env":"a_b","value":"v"}"#),
        (
            Some(KEYS),
            b,
            r#"{"cli":"claude","env":"A_B","value":"v\nw"}"#,
        ),
        (Some(KEYS), b, r#"{"cli":"claude","env":"A_B","value":5}"#),
        (Some(KEYS), b, r#"{"cli":5,"env":"A_B","value":"v"}"#),
    ]
}

/// Rust'ın devretmesi gereken gövdeler (yan etki ya da Python'a özgü yorum).
fn passed() -> Vec<(Option<&'static str>, &'static str, &'static str)> {
    let s = SETTINGS_PATH;
    let b = BYOK_PATH;
    vec![
        (Some(KEYS), s, r#"{"tunnel_protocol":"quic"}"#),
        (Some(KEYS), s, r#"{"ucli_cost":{"daily_cap_usd":5}}"#),
        (Some(KEYS), s, r#"{"routing_guidance":"off"}"#),
        (Some(KEYS), s, r#"{"routing_guidance_text":"x"}"#),
        (Some(KEYS), s, r#"{"usage_mode":"tek"}"#),
        (Some(KEYS), s, r#"{"stewards":{"iso":{"x":1.5}}}"#),
        (Some(KEYS), s, r#"{"stewards":{"iso":{"x":{"a":1}}}}"#),
        (Some(KEYS), s, r#"{"ucli_services":[]}"#),
        (Some(KEYS), s, r#"{"theme":"mor"}"#),
        (Some(KEYS), s, r#"{"theme":["x"]}"#),
        (Some(KEYS), s, r#"{"default_model":"düz değer"}"#),
        (Some(KEYS), s, r#"{"default_model":{"claude":1.5}}"#),
        (Some(KEYS), s, r#"{"default_model":{"claude":[1,2]}}"#),
        (Some(KEYS), s, r#"{"default_model":{"claude":{"a":1}}}"#),
        (
            Some(KEYS),
            s,
            r#"{"byok":{"claude":{"ANTHROPIC_API_KEY":5}}}"#,
        ),
        (Some(KEYS), b, r#"{"cli":"nope","env":"A_B","value":"v"}"#),
        (Some(KEYS), s, r#"[1]"#),
        (Some(KEYS), s, r#"bozuk"#),
        (Some("{bozuk"), s, r#"{"theme":"dark"}"#),
        (Some("[1]"), s, r#"{"theme":"dark"}"#),
        (
            Some(KEYS),
            b,
            r#"{"cli":"claude","env":"A_B","value":"v","host":"node_b"}"#,
        ),
        (
            Some(KEYS),
            b,
            r#"{"cli":"claude","env":"A_B","value":"v","host":5}"#,
        ),
        (
            Some(r#"{"byok":{"claude":"bozuk"}}"#),
            s,
            r#"{"byok":{"claude":{"A_B":"v"}}}"#,
        ),
    ]
}

fn secrets_absent(reply: &str) {
    for s in ["sk-test-gercek", "sk-test-ikinci", "sk-test-yeni"] {
        assert!(!reply.contains(s), "yanıtta sır: {reply}");
    }
}

#[test]
fn handled_cases_match_python() {
    for (i, (init, path, body)) in handled().into_iter().enumerate() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        seed(a.path(), init);
        seed(b.path(), init);
        let want = python(a.path(), path, body);
        let got = rust(b.path(), path, body);
        let what = format!("#{i} {path} {body}");
        match got {
            Outcome::Reply(r) => {
                assert_eq!(r, want, "{what}: yanıt");
                secrets_absent(&r);
            }
            Outcome::Pass => panic!("{what}: Rust devretti, işlemesi beklenirdi"),
        }
        assert_eq!(
            read(a.path()).map(|v| String::from_utf8(v).unwrap()),
            read(b.path()).map(|v| String::from_utf8(v).unwrap()),
            "{what}: settings.json"
        );
    }
}

#[test]
fn passed_cases_touch_nothing() {
    for (i, (init, path, body)) in passed().into_iter().enumerate() {
        let d = tempfile::tempdir().unwrap();
        seed(d.path(), init);
        let before = read(d.path());
        assert_eq!(
            rust(d.path(), path, body),
            Outcome::Pass,
            "#{i} {path} {body}"
        );
        assert_eq!(read(d.path()), before, "#{i}: dosya değişti");
        assert!(
            !std::fs::read_dir(d.path()).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("corrupt")),
            "#{i}: bozuk yedek yazıldı (Python'un işi)"
        );
    }
}

/// Maske yankısı: gerçek anahtar bool maskeyle ezilmez (Python düzeltmesiyle aynı kural).
#[test]
fn mask_echo_never_overwrites_real_key() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path(), Some(KEYS));
    let Outcome::Reply(r) = rust(
        d.path(),
        SETTINGS_PATH,
        r#"{"byok":{"claude":{"ANTHROPIC_API_KEY":true,"OTHER_KEY":false}},"theme":"dark"}"#,
    ) else {
        panic!("devredildi");
    };
    secrets_absent(&r);
    let file = String::from_utf8(read(d.path()).unwrap()).unwrap();
    assert!(
        file.contains("sk-test-gercek") && !file.contains("\"True\""),
        "{file}"
    );
}
