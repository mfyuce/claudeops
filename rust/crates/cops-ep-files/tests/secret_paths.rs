//! Durum dizini proje kökünün içindeyken sır dosyaları yazma yollarından da korunur (yalnız geçici dizin).
//! Python ikizi: `py/tests/test_files_secret_write_paths.py`. `None` = Rust reddeder, yanıtı Python verir.
use cops_auth::Token;
use cops_ep_files::hooks::FilesCfg;
use cops_ep_files::mutate::{do_delete, do_mkdir, do_rename, do_write};
use cops_ep_files::resolve::{is_secret, within_roots};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Arc;

#[test]
fn secrets_are_protected_on_write_paths() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().canonicalize().unwrap();
    let state = home.join("dot/state");
    std::fs::create_dir_all(&state).unwrap();
    for (n, text) in [("web.token", "sir"), ("notes.txt", "x")] {
        std::fs::write(state.join(n), text).unwrap();
    }
    std::fs::write(home.join("elsewhere.json"), "sir").unwrap();
    symlink(home.join("elsewhere.json"), state.join("settings.json")).unwrap();
    let cwd = home.to_str().unwrap().to_string();
    let cfg = FilesCfg {
        token: Token::new("NOT-REAL"),
        projects_dir: home.join("nope"),
        state_dir: state.clone(),
        lookup: Arc::new(move |_| Some((cwd.clone(), "codex".to_string()))),
    };
    let s = |p: &Path| p.to_str().unwrap().to_string();

    // yükleme hedefi: ad sır ise, dosya olsun olmasın
    for n in ["web.token", "hosts.json", "settings.json"] {
        assert!(is_secret(&state.join(n), &state), "{n}");
    }
    assert!(
        !is_secret(&home.join("settings.json"), &state),
        "durum dizini dışı"
    );
    // symlink olan sır dosyasının hedefi de sır
    let roots = vec![("project".to_string(), s(&home))];
    assert!(within_roots(&s(&home.join("elsewhere.json")), &roots, &state).is_none());
    assert!(do_write(&cfg, "s1", &s(&home.join("elsewhere.json")), "y", false).is_none());
    assert!(do_delete(&cfg, "s1", &s(&state.join("settings.json"))).is_none());
    // yeni ad / yeni klasör sır adı olamaz
    assert!(do_rename(&cfg, "s1", &s(&state.join("notes.txt")), "hosts.json").is_none());
    assert!(state.join("notes.txt").is_file() && !state.join("hosts.json").exists());
    assert!(do_mkdir(&cfg, "s1", Some(&s(&state)), "hosts.json").is_none());
    // durum dizinini içeren klasör silinemez/taşınamaz
    for t in [state.clone(), home.join("dot")] {
        assert!(do_delete(&cfg, "s1", &s(&t)).is_none(), "{t:?}");
        assert!(do_rename(&cfg, "s1", &s(&t), "moved").is_none(), "{t:?}");
    }
    assert!(state.join("web.token").is_file());
    // durum dizinindeki her dosya kapalı
    for n in [
        "ucli_key_anthropic",
        "claudeops.db",
        "claudeops.db-wal",
        "claudeops.db-shm",
    ] {
        std::fs::write(state.join(n), "sir").unwrap();
        assert!(
            within_roots(&s(&state.join(n)), &roots, &state).is_none(),
            "{n}"
        );
    }
    // kökü durum dizininin içinde olan oturum kendi kökünü görür, dışını (bağla bile) göremez
    let work = state.join("steward/workspace");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("TODO.md"), "t").unwrap();
    symlink(state.join("web.token"), work.join("leak")).unwrap();
    let inner = vec![("project".to_string(), s(&work))];
    assert!(within_roots("TODO.md", &inner, &state).is_some());
    assert!(within_roots("leak", &inner, &state).is_none());
    assert!(within_roots("settings.json", &inner, &state).is_none());
    // sıradan dosyalar serbest
    std::fs::write(home.join("n.txt"), "x").unwrap();
    assert!(do_rename(&cfg, "s1", &s(&home.join("n.txt")), "n2.txt").is_some());
    std::fs::create_dir(home.join("src")).unwrap();
    assert!(do_delete(&cfg, "s1", &s(&home.join("src"))).is_some());
}
