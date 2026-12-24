//! C2: terminal yazma uçları, GERÇEK tmux (yalıtılmış soket) ile. Hedef tam ad (ön ek çakışması), `;` ile biten ve Unicode metin,
//! boş metin (yalın Enter), 64 KiB metin, metnin argv'ye GİRMEMESİ, maskeli pane, `input_id` tekrar teslimi, Python'a bırakılan
//! istekler, resize/set-mode kuralları ve `/ws/term` uyandırması.
mod common;
use common::*;
use cops_auth::authz::RequestView;
use cops_ep_term::resolve::{Live, Probe};
use cops_ep_term::write::{self, WriteHook};
use cops_ep_term::Term;
use cops_proxy::gate::{RouteHook, RouteRequest};
use cops_state::Json;
use cops_tmux::Tmux;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Verilen adları "canlı claude" sayar; `has_session` GERÇEK tmux'a sorar.
struct Fake {
    live: Vec<&'static str>,
    tmux: Tmux,
    /// `open_dialog` cevabı ("" = diyalog yok).
    dialog: &'static str,
}

impl Probe for Fake {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(self
            .live
            .iter()
            .map(|n| Live {
                name: n.to_string(),
                pid: 1,
                cli: "claude".into(),
            })
            .collect())
    }
    fn registered(&self, _: &str) -> bool {
        false
    }
    fn tmux_backed(&self, _: u32) -> bool {
        true
    }
    fn has_session(&self, name: &str) -> bool {
        self.tmux.has_session(name).unwrap_or(false)
    }
    fn open_dialog(&self, _: &str) -> String {
        self.dialog.to_string()
    }
}

fn term(s: &Server, live: Vec<&'static str>) -> Arc<Term> {
    term_dialog(s, live, "")
}

fn term_dialog(s: &Server, live: Vec<&'static str>, dialog: &'static str) -> Arc<Term> {
    Term::new(
        Box::new(Fake {
            live,
            tmux: s.tmux.clone(),
            dialog,
        }),
        s.tmux.clone(),
    )
}

fn view(path: &str) -> RequestView {
    RequestView {
        method: "POST".into(),
        path: path.into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
        peer_loopback: true,
    }
}

/// Kancaya gövde verir: `Some(json)` = Rust cevapladı, `None` = Python'a bırakıldı.
async fn call(t: &Arc<Term>, path: &'static str, body: &str) -> Option<(u16, Json)> {
    let hook = WriteHook::new(t.clone(), path);
    let r = hook
        .handle_or_pass_body(RouteRequest {
            view: view(path),
            body: Ok(bytes::Bytes::from(body.to_string())),
            https: false,
        })
        .await?;
    Some((
        r.status,
        Json::parse(std::str::from_utf8(&r.body).unwrap()).unwrap(),
    ))
}

fn js(s: &str) -> String {
    cops_ep_state::pyjson::dumps(&Json::Str(s.into()))
}

fn is_ok(v: &Json) -> bool {
    v.get("ok").and_then(Json::as_bool) == Some(true)
}

fn code(v: &Json) -> String {
    v.get("code")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string()
}

/// Pane komutu: stdin'i `file`a yazar (satır satır).
fn sink(s: &Server, session: &str, file: &Path) {
    s.spawn(session, &format!("cat > {}", sq(&file.to_string_lossy())));
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_target_never_reaches_prefix_sibling() {
    let s = Server::new();
    let (fa, fab) = (s.path().join("a.txt"), s.path().join("ab.txt"));
    // `a` YOK (tmux'ta), yalnız `ab` var: ön ek eşleşmesi olsaydı metin `ab`ye giderdi
    sink(&s, "ab", &fab);
    let t = term(&s, vec!["a"]);
    let (st, v) = call(&t, write::INPUT_PATH, r#"{"name": "a", "text": "SIZINTI"}"#)
        .await
        .unwrap();
    assert_eq!(st, 200);
    assert!(!is_ok(&v), "{v:?}");
    assert_eq!(code(&v), "term_session_gone");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(read(&fab), "", "ön ek kardeşine yazıldı");
    // ikisi de varken yalnız tam ad
    sink(&s, "a", &fa);
    let t = term(&s, vec!["a", "ab"]);
    let (_, v) = call(
        &t,
        write::INPUT_PATH,
        r#"{"name": "a", "text": "yalniz-a"}"#,
    )
    .await
    .unwrap();
    assert!(is_ok(&v), "{v:?}");
    wait_until(|| read(&fa).contains("yalniz-a"), "a'ya yazıldı");
    assert_eq!(read(&fab), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn semicolon_unicode_and_empty_text() {
    let s = Server::new();
    let f = s.path().join("o.txt");
    sink(&s, "x", &f);
    let t = term(&s, vec!["x"]);
    for text in ["bitis;", "çğüşıö 日本語 😀;", "a\\; b", ";"] {
        let body = format!(r#"{{"name": "x", "text": {}}}"#, js(text));
        let (_, v) = call(&t, write::INPUT_PATH, &body).await.unwrap();
        assert!(is_ok(&v), "{text:?}: {v:?}");
        wait_until(|| read(&f).lines().any(|l| l == text), text);
    }
    // boş metin: yalın Enter (boş satır)
    let before = read(&f).lines().count();
    let (_, v) = call(&t, write::INPUT_PATH, r#"{"name": "x", "text": ""}"#)
        .await
        .unwrap();
    assert!(is_ok(&v), "{v:?}");
    wait_until(|| read(&f).lines().count() == before + 1, "boş satır");
}

#[tokio::test(flavor = "multi_thread")]
async fn big_text_64k_arrives_whole() {
    let s = Server::new();
    let f = s.path().join("big.txt");
    sink(&s, "x", &f);
    let t = term(&s, vec!["x"]);
    let line = "k".repeat(63);
    let text = vec![line.as_str(); 1024].join("\n"); // ~64 KiB
    assert!(text.len() >= 64 * 1000);
    let body = format!(r#"{{"name": "x", "text": {}}}"#, js(&text));
    let (_, v) = call(&t, write::INPUT_PATH, &body).await.unwrap();
    assert!(is_ok(&v), "{v:?}");
    wait_until(|| read(&f).lines().count() >= 1024, "64 KiB satırları");
    assert_eq!(
        read(&f).lines().filter(|l| *l == line).count(),
        1024,
        "satır kaybı/bozulması"
    );
}

/// tmux yerine geçen sarmalayıcı: her çağrının argv'sini günlüğe yazar, sonra gerçek tmux'u çalıştırır.
fn logging_tmux(s: &Server) -> (Tmux, PathBuf) {
    let log = s.path().join("argv.log");
    let script = s.path().join("tmux-wrap.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\nexec tmux \"$@\"\n",
            sq(&log.to_string_lossy())
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (s.tmux.clone().program(&script), log)
}

#[tokio::test(flavor = "multi_thread")]
async fn text_and_raw_data_never_enter_argv() {
    let s = Server::new();
    let f = s.path().join("o.txt");
    sink(&s, "x", &f);
    let (wrapped, log) = logging_tmux(&s);
    let t = Term::new(
        Box::new(Fake {
            live: vec!["x"],
            tmux: wrapped.clone(),
            dialog: "",
        }),
        wrapped,
    );
    let (_, v) = call(
        &t,
        write::INPUT_PATH,
        r#"{"name": "x", "text": "GIZLI-METIN-123"}"#,
    )
    .await
    .unwrap();
    assert!(is_ok(&v), "{v:?}");
    let (_, v) = call(
        &t,
        write::RAW_PATH,
        r#"{"name": "x", "data": "GIZLI-HAM-456\n"}"#,
    )
    .await
    .unwrap();
    assert!(is_ok(&v), "{v:?}");
    wait_until(|| read(&f).contains("GIZLI-HAM-456"), "ham veri");
    let argv = read(&log);
    assert!(
        argv.contains("load-buffer"),
        "stdin tamponu kullanılmadı: {argv}"
    );
    assert!(!argv.contains("GIZLI"), "metin/veri argv'ye girdi:\n{argv}");
}

#[tokio::test(flavor = "multi_thread")]
async fn masked_pane_human_input_goes_but_auto_is_refused() {
    let s = Server::new();
    let script = fake_script(s.path());
    s.spawn("m", &cli_command(&script, "claude", "m", 3, "-", "mask"));
    wait_until(|| s.screen("m").contains("DONE"), "maskeli pane hazır");
    assert_eq!(s.tmux.pane_is_masked_input("m"), Some(true));
    let t = term(&s, vec!["m"]);
    // insanın yazdığı (parola yazmak meşru): Rust yazar
    let (_, v) = call(&t, write::INPUT_PATH, r#"{"name": "m", "text": "parola"}"#)
        .await
        .unwrap();
    assert!(is_ok(&v), "{v:?}");
    // motorun yazdığı: Rust reddeder (Python `term_mask_blocked`, code `mask_blocked`), pane'e hiçbir şey gitmez
    let (st, v) = call(
        &t,
        write::INPUT_PATH,
        r#"{"name": "m", "text": "MOTOR", "auto": true}"#,
    )
    .await
    .expect("auto:true Rust'ta cevaplanmalı");
    assert_eq!(st, 200);
    assert_eq!(
        v.get("code").and_then(Json::as_str),
        Some("mask_blocked"),
        "{v:?}"
    );
    assert!(!is_ok(&v));
    assert!(!s.screen("m").contains("MOTOR"));
}

#[tokio::test(flavor = "multi_thread")]
async fn auto_input_is_sent_on_clean_pane_but_not_into_an_open_dialog() {
    let s = Server::new();
    s.spawn("x", "cat");
    wait_until(
        || s.tmux.pane_is_masked_input("x") == Some(false),
        "temiz pane",
    );
    // diyalog yok: gider
    let t = term(&s, vec!["x"]);
    let (_, v) = call(
        &t,
        write::INPUT_PATH,
        r#"{"name": "x", "text": "MOTOR-1", "auto": true}"#,
    )
    .await
    .unwrap();
    assert!(is_ok(&v), "{v:?}");
    wait_until(|| s.screen("x").contains("MOTOR-1"), "metin pane'e ulaştı");
    // açık diyalog: gönderilmez, `question_open`, TR/EN metin
    let t = term_dialog(&s, vec!["x"], "session:input needed");
    let (_, v) = call(
        &t,
        write::INPUT_PATH,
        r#"{"name": "x", "text": "MOTOR-2", "auto": true, "lang": "en"}"#,
    )
    .await
    .unwrap();
    assert_eq!(
        v.get("code").and_then(Json::as_str),
        Some("question_open"),
        "{v:?}"
    );
    assert!(v
        .get("error")
        .and_then(Json::as_str)
        .unwrap()
        .contains("waiting on a dialog"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!s.screen("x").contains("MOTOR-2"));
    // auto yalnız `/api/term/input`te anlamlı: key yolunda yok sayılır (Python gibi)
    let (_, v) = call(
        &t,
        write::KEY_PATH,
        r#"{"name": "x", "key": "Enter", "auto": true}"#,
    )
    .await
    .unwrap();
    assert!(is_ok(&v), "{v:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn left_to_python_cases() {
    let s = Server::new();
    s.spawn("x", "cat >/dev/null");
    let t = term(&s, vec!["x"]);
    for body in [
        r#"{"name": "x", "text": "a", "host": "node_b"}"#,
        r#"{"name": "x", "text": 5}"#,
        r#"{"name": 5, "text": "a"}"#,
        r#"[1]"#,
        r#"bozuk"#,
    ] {
        assert!(
            call(&t, write::INPUT_PATH, body).await.is_none(),
            "Python'a bırakılmadı: {body}"
        );
    }
    // yerel host adları Rust'ta
    for body in [
        r#"{"name": "x", "text": "a", "host": "local"}"#,
        r#"{"name": "x", "text": "a", "host": ""}"#,
        r#"{"name": "x", "text": "a", "host": null}"#,
    ] {
        assert!(call(&t, write::INPUT_PATH, body).await.is_some(), "{body}");
    }
    // imzalı iletim başlığı: `route` Python'a bırakır
    let hook = WriteHook::new(t.clone(), write::INPUT_PATH);
    let mut v = view(write::INPUT_PATH);
    assert!(hook.route(&v).is_some());
    v.headers.push(("x-cops-fwd-sig".into(), "1".into()));
    assert!(hook.route(&v).is_none());
    let mut v = view(write::INPUT_PATH);
    v.raw_query = "host=node_b".into();
    assert!(hook.route(&v).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn name_required_and_input_id_dedup() {
    let s = Server::new();
    let f = s.path().join("o.txt");
    sink(&s, "x", &f);
    let t = term(&s, vec!["x"]);
    let (st, v) = call(&t, write::INPUT_PATH, r#"{"name": "  ", "text": "a"}"#)
        .await
        .unwrap();
    assert_eq!((st, code(&v).as_str()), (400, "name_required"));
    let b = r#"{"name": "x", "text": "bir-kez", "input_id": "id1"}"#;
    let (_, v) = call(&t, write::INPUT_PATH, b).await.unwrap();
    assert!(is_ok(&v) && v.get("dup").is_none(), "{v:?}");
    let (_, v) = call(&t, write::INPUT_PATH, b).await.unwrap();
    assert_eq!(v.get("dup").and_then(Json::as_bool), Some(true), "{v:?}");
    wait_until(|| read(&f).contains("bir-kez"), "yazıldı");
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert_eq!(read(&f).matches("bir-kez").count(), 1, "çift yazım");
    // başarısız yazım kaydı bırakır: yeniden deneme gerçekten yazabilsin
    let t2 = term(&s, vec!["yok"]);
    let b = r#"{"name": "yok", "text": "x", "input_id": "id2"}"#;
    let (_, v) = call(&t2, write::INPUT_PATH, b).await.unwrap();
    assert!(!is_ok(&v));
    let (_, v) = call(&t2, write::INPUT_PATH, b).await.unwrap();
    assert!(v.get("dup").is_none(), "başarısız istek kaydı bırakmadı");
}

#[tokio::test(flavor = "multi_thread")]
async fn key_raw_limits_and_special_keys() {
    let s = Server::new();
    let f = s.path().join("o.txt");
    sink(&s, "x", &f);
    let t = term(&s, vec!["x"]);
    let (_, v) = call(&t, write::KEY_PATH, r#"{"name": "x", "key": "C-z"}"#)
        .await
        .unwrap();
    assert_eq!(code(&v), "invalid_key");
    let (_, v) = call(&t, write::KEY_PATH, r#"{"name": "x", "key": "Enter"}"#)
        .await
        .unwrap();
    assert!(is_ok(&v), "{v:?}");
    let long = "z".repeat(write::MAX_RAW_CHARS + 1);
    let (_, v) = call(
        &t,
        write::RAW_PATH,
        &format!(r#"{{"name": "x", "data": "{long}"}}"#),
    )
    .await
    .unwrap();
    assert_eq!(code(&v), "term_raw_too_long");
    let (_, v) = call(&t, write::RAW_PATH, r#"{"name": "x", "data": ""}"#)
        .await
        .unwrap();
    assert!(is_ok(&v), "{v:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_validates_and_set_mode_rejects_non_claude() {
    let s = Server::new();
    s.spawn("x", "cat >/dev/null");
    let t = term(&s, vec!["x"]);
    for body in [
        r#"{"name": "x", "cols": 10, "rows": 24}"#,
        r#"{"name": "x", "cols": 80.0, "rows": 24}"#,
        r#"{"name": "x", "cols": true, "rows": 24}"#,
        r#"{"name": "x", "cols": "80", "rows": 24}"#,
        r#"{"name": "x", "cols": 80, "rows": 4}"#,
        r#"{"name": "x"}"#,
    ] {
        let (_, v) = call(&t, write::RESIZE_PATH, body).await.unwrap();
        assert_eq!(code(&v), "resize_bad_size", "{body}: {v:?}");
    }
    let (_, v) = call(
        &t,
        write::RESIZE_PATH,
        r#"{"name": "x", "cols": 120, "rows": 40}"#,
    )
    .await
    .unwrap();
    assert!(is_ok(&v), "{v:?}");
    assert_eq!(v.get("cols").and_then(Json::as_i64), Some(120));
    let sz = s.tmux.pane_size("x").unwrap();
    assert_eq!((sz.cols, sz.rows), (120, 40));
    let (_, v) = call(&t, write::RESIZE_PATH, r#"{"name": "x", "release": true}"#)
        .await
        .unwrap();
    assert!(is_ok(&v) && v.get("released").is_some(), "{v:?}");
    // Fake cli = claude ama mod hedefi döngüde olmayan ad
    let (_, v) = call(
        &t,
        write::SET_MODE_PATH,
        r#"{"name": "x", "mode": "bypassPermissions-yok"}"#,
    )
    .await
    .unwrap();
    assert_eq!(code(&v), "mode_not_cyclable", "{v:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn write_wakes_ws_loops() {
    let s = Server::new();
    s.spawn("x", "cat >/dev/null");
    let t = term(&s, vec!["x"]);
    let waiter = {
        let t = t.clone();
        tokio::spawn(async move {
            tokio::time::timeout(std::time::Duration::from_secs(5), t.activity().notified())
                .await
                .is_ok()
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (_, v) = call(&t, write::KEY_PATH, r#"{"name": "x", "key": "Tab"}"#)
        .await
        .unwrap();
    assert!(is_ok(&v), "{v:?}");
    assert!(waiter.await.unwrap(), "uyandırma gelmedi");
}

/// `exact:true` (Python `_term_resolve(exact=True)`): yalnız TAM ad; taban ad (`rsx` -> `rsx20261215`), yok ve auto yolu da
/// `{"ok": false, "error": "no_exact_match"}` ve pane'e HİÇBİR ŞEY gitmez; `exact:false`/`1` normal çözüm; `key` yolu `exact`i yok sayar.
#[tokio::test(flavor = "multi_thread")]
async fn exact_true_requires_full_name() {
    let s = Server::new();
    let f = s.path().join("e.txt");
    sink(&s, "rsx20261215", &f);
    let t = term(&s, vec!["rsx20261215"]);
    for body in [
        r#"{"name": "rsx", "text": "SIZINTI", "exact": true}"#,
        r#"{"name": "rsx", "text": "SIZINTI", "exact": true, "auto": true}"#,
        r#"{"name": "yok", "text": "SIZINTI", "exact": true, "lang": "en"}"#,
    ] {
        let (st, v) = call(&t, write::INPUT_PATH, body).await.unwrap();
        assert_eq!(st, 200);
        assert_eq!(
            v,
            cops_state::Json::parse(r#"{"ok": false, "error": "no_exact_match"}"#).unwrap(),
            "{body}"
        );
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(read(&f), "", "tam ad olmayan isteğe yazıldı");
    // tam ad: yazılır (auto dahil)
    for body in [
        r#"{"name": "rsx20261215", "text": "tam-1", "exact": true}"#,
        r#"{"name": "rsx20261215", "text": "tam-2", "exact": true, "auto": true}"#,
        r#"{"name": "rsx", "text": "taban-3", "exact": false}"#,
        r#"{"name": "rsx", "text": "taban-4", "exact": 1}"#,
    ] {
        let (_, v) = call(&t, write::INPUT_PATH, body).await.unwrap();
        assert!(is_ok(&v), "{body}: {v:?}");
    }
    wait_until(
        || {
            ["tam-1", "tam-2", "taban-3", "taban-4"]
                .iter()
                .all(|x| read(&f).contains(x))
        },
        "tam ad ve normal yollar yazıldı",
    );
    // key yolu `exact`i yok sayar (Python `_term_key` `_term_resolve(name)`)
    let (_, v) = call(
        &t,
        write::KEY_PATH,
        r#"{"name": "rsx", "key": "Enter", "exact": true}"#,
    )
    .await
    .unwrap();
    assert!(is_ok(&v), "{v:?}");
}
