//! Python paritesi (bayt bayt): aynı geçici `CLAUDEOPS_DIR`/`HOME` ile web.py `_status_payload()` alt süreçte çağrılır.
//! Süreç/ağ/bellek alanlarının üreticileri sahteyle değiştirilir; bu dilimin alanları GERÇEK Python kodundan çıkar.
//! Her senaryoda önce Rust okur ve dizine hiçbir şey yazmadığı denetlenir.
mod common;
use common::{py_db, Env};
use cops_ep_state::pyjson;
use cops_ep_status::{file_slice, root_disk_usage, DiskUsage, StatusError};
use cops_state::settings::SettingsReader;
use cops_state::{Backend, Json, Map};
use std::collections::BTreeMap;
use std::path::Path;

const NOW: f64 = 1_800_000_000.25;
const DISK: DiskUsage = DiskUsage {
    total: 1000,
    used: 905,
    free: 50,
};

const PY: &str = "import time, shutil, collections
from claudeops.commands import web as w
from claudeops import periodic
class P:
    def __getattr__(self, name):
        return lambda *a, **k: []
w.PROVIDERS = {k: P() for k in w.PROVIDERS}
w.find_sessions = lambda **k: []
w.duplicates = lambda live: []
w.validate_config = lambda: (True, '', '')
for name in ('default_model_for', 'default_effort_for', '_missing_layout_deps', '_diag_status'):
    setattr(w, name, lambda *a, **k: None)
w.remote_desktop.status = w.extensions.routes = w.ucli_cost.state = lambda: None
w.build_info.info = w.model_usage.summary = lambda: None
w.web_orch.active_summary = lambda: None
w.web_steward.summary = w.web_steward.stewards_summary = lambda **k: None
w.web_hosts.merge_status = lambda payload, **k: payload
disk = collections.namedtuple('D', 'total used free')(1000, 905, 50)
periodic.shutil.disk_usage = lambda p: disk
time.time = lambda: 1800000000.25
p = w._status_payload()
keys = ['closed', 'retired', 'label_defs', 'label_assign', 'cli_list', 'tunnel', 'handover_msg', 'settings',
        'orphan_watch', 'disk_clean', 'orch', 'usage_state', 'snapshot']
out = {k: p[k] for k in keys}
out['orch'] = {k: p['orch'][k] for k in ('draft', 'recent')}
sys.stdout.write(json.dumps(out))";

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let key = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                out.insert(key, b"<dizin>".to_vec());
                stack.push(p);
            } else {
                out.insert(key, std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

fn mode(b: Backend) -> &'static str {
    match b {
        Backend::Files => "files",
        Backend::Dual => "dual",
        Backend::Db => "db",
    }
}

fn rust(e: &Env, b: Backend) -> Result<Map, StatusError> {
    let before = snapshot(&e.root);
    let out = file_slice(&e.ro(b), &SettingsReader::new(e.dir()), NOW, Some(DISK));
    assert_eq!(
        snapshot(&e.root),
        before,
        "Rust okuması dizine yazdı ({b:?})"
    );
    out
}

/// Alan alan karşılaştırır (hata iletisi okunur kalsın), sonra tüm gövdeyi bayt bayt.
fn assert_same(e: &Env, b: Backend) -> Map {
    let rust = rust(e, b).unwrap_or_else(|err| panic!("rust hata ({b:?}): {err}"));
    let (ok, out, err) = e.py_try(mode(b), PY, "", &[]);
    assert!(ok, "python hata ({b:?}):\n{err}");
    let Json::Object(py) = Json::parse(&out).unwrap() else {
        panic!("nesne değil: {out}")
    };
    for (k, v) in &py {
        let mine = rust.get(k).map(pyjson::dumps);
        assert_eq!(mine, Some(pyjson::dumps(v)), "{k} ({b:?})");
    }
    assert_eq!(pyjson::dumps(&Json::Object(rust.clone())), out, "{b:?}");
    rust
}

fn text(m: &Map) -> String {
    pyjson::dumps(&Json::Object(m.clone()))
}

fn rich(e: &Env) {
    e.write(
        "models.tsv",
        "name\tmodel\nzeta\topus\n#Alfa\tsonnet\n#beta\thaiku\ngamma\tm\r\n#ae20261101\tx\n#dup\tilk\ndup\tson\nyok\tm\n\
         #\u{c7}ad\tm\naktif\tm\n#B2\tm\n",
    );
    e.write(
        "roster.tsv",
        "name\tcwd\tmodel\tcli\nzeta\t/a/Z/\topus\tcodex\n#Alfa\t/w/z\ts\tbogus\nbeta\t/w/A\th\nae20261101\t/w/ae//x/..\tx\tagy\n\
         #gamma\t\n#dup\t/d\n#\u{c7}ad\t/\u{fc}\naktif\t/k\n#B2\t/a\n",
    );
    e.write(
        "labels.json",
        r##"{"version": 7, "defs": {"mine": {"color": "#AbCdEf", "desc": "açıklama"}, "kotu-renk": {"color": "red", "desc": 12.5},
 "stuck": {"color": "#000000"}, "Bad": {}, "liste": [1], "uzun": {"desc": ["a", {"b": null}]}, "bos": {}},
 "assign": {"Alfa": ["stuck", "Kotu", 3, "mine"], "ae": ["periodic"], "beta": [], "": ["stuck"], "zeta": "stuck", "B2": ["!"]}}"##,
    );
    e.write("tunnel_url.txt", "\u{1f} https://x.example\r\nikinci \n");
    e.write("tunnel_label.txt", "  \n");
    e.write(
        "settings.json",
        r#"{"fleet_sort": "name", "theme": "dark", "bilinmeyen": "SIZMASIN-0",
 "byok": {"claude": {"ANTHROPIC_API_KEY": "SIZMASIN-1", "BOS": "", "SAYI": 0, "IC": {"k": "SIZMASIN-2"}, "L": ["SIZMASIN-3"]},
          "codex": "SIZMASIN-4", "agy": ["SIZMASIN-5"], "ucli": {}},
 "ucli_services": [{"id": "Abc", "env": "KEY_X", "endpoint": "https://e.example/v1/", "models": "a, b\na", "key": "SIZMASIN-6"}, 5],
 "default_model": "x", "history_warn_at": 12.5}"#,
    );
    e.write(
        "periodic.json",
        r#"{"jobs": {"disk_clean": {"enabled": " HAYIR ", "mode": "dry", "docker": null, "x": 1}}}"#,
    );
    e.write(
        "periodic_state.json",
        r#"{"disk_clean": {"last_end": 5.5, "last_ok": false, "last_msg": "çık", "detail": {"removed": 1}},
 "orphan_watch": {"last_end": 7, "last_ok": true, "detail": {"sockets": {"orphans": ["a", "b"]}, "procs": [{}], "hogs": "", "at": 1.5}}}"#,
    );
    e.write(
        "usage_state.json",
        r#"{"at": 1799999000, "source": "periodic", "providers": {"claude": {"available": true, "age_secs": "eski", "ok_at": 1799999900.5, "entries": [1]},
 "agy": {"ok_at": null, "available": false}, "codex": {"ok_at": "1799990000"}, "x": 5}}"#,
    );
    e.write(
        "snapshots.json",
        r#"[{"saved_at": 1, "kind": "manual", "sessions": []}, 7, {"saved_at": 1.7e9, "kind": "closing", "sessions": [{}, {}],
 "mirrors": [{"host": "h", "name": "n"}, {"host": " h ", "name": "n "}, {"host": "", "name": "n"}, 4, {"host": 3, "name": true}]}, "son"]"#,
    );
    e.write(
        "orchestration/draft.json",
        r#"{"participants": [{"host": "local", "name": "a"}]}"#,
    );
    for i in 0..7 {
        e.write(
            &format!("orchestration/runs/r2026120{i}_000000_ab.json"),
            format!(r#"{{"id": "r{i}", "results": [{{"text": "ğ"}}]}}"#),
        );
    }
    e.write("orchestration/runs/r20261209_000000_bozuk.json", "{yarim");
    e.write("orchestration/runs/r20261208_000000_liste.json", "[1]");
    e.write("orchestration/runs/zz.txt", r#"{"id": "txt"}"#);
}

#[test]
fn empty_state() {
    let e = Env::new();
    let out = assert_same(&e, Backend::Files);
    assert!(text(&out).contains(r#""count": 0"#));
}

#[test]
fn rich_fixture_all_backends() {
    for b in [Backend::Files, Backend::Dual, Backend::Db] {
        let e = Env::new();
        if b != Backend::Files {
            py_db(&e, "");
        }
        rich(&e);
        let out = text(&assert_same(&e, b));
        assert!(!out.contains("SIZMASIN"), "sır sızdı: {out}");
        assert!(out.contains(r#""ANTHROPIC_API_KEY": true"#), "{out}");
        assert!(out.contains(r#""label_key": "ae""#), "{out}");
        assert!(out.contains(r#""count": 2, "mirrors": 2"#), "{out}");
        assert!(out.contains(r#""pct": 95"#), "{out}");
        assert!(out.contains(r#""id": "r2""#) && !out.contains(r#""id": "r1""#));
    }
}

#[test]
fn fleet_sort_cwd() {
    let e = Env::new();
    rich(&e);
    let by_name = text(&assert_same(&e, Backend::Files));
    e.write("settings.json", r#"{"fleet_sort": "cwd"}"#);
    let by_cwd = text(&assert_same(&e, Backend::Files));
    let head = |s: &str| s[..s.find("label_defs").unwrap()].to_string();
    assert_ne!(head(&by_name), head(&by_cwd));
}

/// `byok` ve `settings.json`un her bozuk/beklenmedik şekli: sır değeri hiçbir koşulda çıkmaz.
#[test]
fn settings_shapes_never_leak() {
    let deep = format!(
        r#"{{"byok": {{"c": {{"K": {}"SIZMASIN"{}}}}}}}"#,
        "[".repeat(600),
        "]".repeat(600)
    );
    for body in [
        r#"{"byok": "SIZMASIN"}"#,
        r#"{"byok": ["SIZMASIN"]}"#,
        r#"{"byok": [{"claude": {"K": "SIZMASIN"}}]}"#,
        r#"{"byok": null}"#,
        r#"{"byok": {"claude": null, "codex": "SIZMASIN", "agy": 5}}"#,
        r#"{"byok": {"claude": {"K": "SIZMASIN"}}, "byok": {"claude": {"K": "SIZMASIN"}}}"#,
        r#"{"byok": {"claude": {"K": "SIZMASIN\ud800"}}}"#,
        r#"["SIZMASIN"]"#,
        r#"{"byok": {"claude": {"K": "SIZMASIN"}}"#,
        "\u{feff}{\"byok\": {\"c\": {\"K\": \"SIZMASIN\"}}}",
        deep.as_str(),
    ] {
        let e = Env::new();
        e.write("settings.json", body);
        let out = text(&assert_same(&e, Backend::Files));
        assert!(!out.contains("SIZMASIN"), "{body}: {out}");
    }
}

/// D2a-1: uç nokta URL'sindeki `kullanıcı:parola@` ve `ntfy_topic` tarayıcıya gitmez (iki tarafta aynı).
#[test]
fn endpoint_userinfo_and_ntfy_topic_never_leak() {
    for body in [
        r#"{"ucli_endpoint": "https://kul:SIZMASIN@host.example/v1",
            "ucli_services": [{"id": "xx", "env": "XX_KEY", "endpoint": "http://a:SIZMASIN@h:8080/v1/"},
                              {"id": "yy", "env": "YY_KEY", "endpoint": "https://temiz.example/v1"}],
            "stewards": {"iso": {"label": "i", "ntfy_topic": "SIZMASIN"}, "bos": {"ntfy_topic": ""}, "diger": {"label": "d"}, "kotu": 5}}"#,
        r#"{"ucli_endpoint": 5, "stewards": [1]}"#,
        r#"{"ucli_endpoint": "https://@@SIZMASIN@h/x@y", "stewards": {"a": {"ntfy_topic": null}}}"#,
    ] {
        let e = Env::new();
        e.write("settings.json", body);
        let out = text(&assert_same(&e, Backend::Files));
        assert!(!out.contains("SIZMASIN"), "{body}: {out}");
    }
}

/// Bozuk girdiler: Python'un yuttuğu her şey Rust'ta da aynı sonucu verir.
#[test]
fn tolerated_broken_inputs() {
    let e = Env::new();
    for f in [
        "labels.json",
        "periodic.json",
        "periodic_state.json",
        "usage_state.json",
        "snapshots.json",
        "orchestration/draft.json",
    ] {
        e.write(f, "{yarim");
    }
    // bozuk snapshots varken legacy diriltilmez
    e.write("last_snapshot.json", r#"{"sessions": [{}]}"#);
    assert!(text(&assert_same(&e, Backend::Files)).contains(r#""count": 0"#));
    e.write("snapshots.json", r#"{"liste": "degil"}"#);
    e.write("labels.json", r#"{"defs": [], "assign": 3}"#);
    e.write("orchestration/draft.json", r#"{"participants": {}}"#);
    for body in [
        r#"{"at": "yazi"}"#,
        r#"{"providers": [1]}"#,
        r#"{"providers": {"a": {"ok_at": [1]}}}"#,
        r#"{"at": NaN}"#,
        r#"{"at": 1e308, "providers": {"a": {"ok_at": -1e19}}}"#,
        r#"{"at": true, "providers": 0, "source": 0}"#,
        "[1]",
    ] {
        e.write("usage_state.json", body);
        assert_same(&e, Backend::Files);
    }
}

/// B5: bozuk/okunamayan `periodic.json` varsayılana düşmez: `disk_clean` "açık" görünmez.
#[test]
fn broken_periodic_config_is_not_shown_as_enabled() {
    let bad = [
        &br#"{"jobs": {"disk_clean": {"enabled": "off"}"#[..],
        b"",
        b"[]",
        b"null",
        br#"{"jobs": []}"#,
        br#"{"jobs": null}"#,
        br#"{"custom": 3}"#,
        br#"{"jobs": {"disk_clean": "off"}}"#,
        br#"{"jobs": {"orphan_watch": 1}}"#,
        b"\xff\xfe{}",
    ];
    let ok = [
        &b"{}"[..],
        br#"{"jobs": {"bilinmeyen": 1}}"#,
        br#"{"jobs": {"disk_clean": {"mode": "dry"}}, "custom": {"x": 1}}"#,
    ];
    for (body, on) in bad
        .iter()
        .map(|b| (*b, false))
        .chain(ok.iter().map(|b| (*b, true)))
    {
        let e = Env::new();
        e.write("periodic.json", body);
        let out = assert_same(&e, Backend::Files);
        let enabled = out.get("disk_clean").and_then(|d| d.get("enabled"));
        assert_eq!(
            enabled,
            Some(&Json::Bool(on)),
            "{}",
            String::from_utf8_lossy(body)
        );
    }
}

#[test]
fn legacy_snapshot_not_migrated_on_disk() {
    let e = Env::new();
    for body in [
        r#"{"saved_at": 12.5, "sessions": [{}, {}, {}]}"#,
        r#"{"saved_at": 0, "sessions": []}"#,
        r#"{"sessions": "x"}"#,
        "[]",
    ] {
        e.write("last_snapshot.json", body);
        assert_same(&e, Backend::Files);
        assert!(!e.state.join("snapshots.json").exists());
    }
}

/// db kipi: belge yalnız DB'de / dosya DB'den farklı.
#[test]
fn db_truth() {
    let e = Env::new();
    py_db(
        &e,
        r#"st.set_doc('snapshots', [{"saved_at": 3, "kind": "manual", "sessions": [1, 2]}])
st.set_doc('orchestration/draft', {"participants": [{"name": "db"}]})
st.set_doc('orchestration/runs/r1', {"id": "db-run"})"#,
    );
    e.write(
        "orchestration/draft.json",
        r#"{"participants": [{"name": "dosya"}]}"#,
    );
    e.write("orchestration/runs/r1.json", r#"{"id": "dosya-run"}"#);
    let out = text(&assert_same(&e, Backend::Db));
    assert!(
        out.contains("db-run") && !out.contains("dosya-run"),
        "{out}"
    );
}

/// D2a-1: eskiden `/api/status`u düşüren bozuk veri artık Python'da da Rust'ta da yutulur (aynı çıktı).
#[test]
fn formerly_fatal_data_is_tolerated() {
    for (file, body) in [
        ("tunnel_url.txt", &b"\xff\xfe"[..]),
        ("last_snapshot.json", &b"\xff"[..]),
        ("snapshots.json", &br#"[{"sessions": 5}]"#[..]),
        (
            "snapshots.json",
            &br#"[{"sessions": "abc", "mirrors": "xyz"}]"#[..],
        ),
        ("snapshots.json", &br#"[{"mirrors": 5}]"#[..]),
        ("periodic_state.json", &br#"{"orphan_watch": 5}"#[..]),
        (
            "periodic_state.json",
            &br#"{"orphan_watch": {"detail": {"procs": 5, "hogs": "ab", "sockets": []}}}"#[..],
        ),
        ("periodic_state.json", &br#"{"disk_clean": [1]}"#[..]),
        (
            "periodic_state.json",
            &br#"{"disk_clean": {"detail": 7}}"#[..],
        ),
    ] {
        let e = Env::new();
        e.write(file, body);
        assert_same(&e, Backend::Files);
    }
}

/// Python'un `/api/status`i düşürdüğü veri Rust'ta hata (uydurma yok).
#[test]
fn python_failures_are_errors() {
    let e = Env::new();
    e.write("models.tsv", &b"\xff\n"[..]);
    let got = rust(&e, Backend::Files).map(|_| ());
    assert_eq!(got.unwrap_err().field, "closed");
    let (ok, out, _) = e.py_try("files", PY, "", &[]);
    assert!(!ok, "Python hata vermedi (models.tsv): {out}");
}

#[test]
fn real_disk_usage_like_python() {
    let e = Env::new();
    let mine = root_disk_usage().unwrap();
    let out = e.py(
        "files",
        "import shutil\nu = shutil.disk_usage('/')\nsys.stdout.write(f'{u.total} {u.used} {u.free}')",
    );
    let py: Vec<u64> = out.split(' ').map(|n| n.parse().unwrap()).collect();
    assert_eq!(mine.total, py[0]);
    // iki okuma arasında dolu/boş değişebilir
    for (a, b) in [(mine.used, py[1]), (mine.free, py[2])] {
        assert!(a.abs_diff(b) < 1 << 30, "{a} {b}");
    }
}
