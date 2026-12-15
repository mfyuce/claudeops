//! `periodic rust-run chat_backup`: yalnız kuru koşu; `--apply` bu yoldan ERİŞİLEMEZ. Yalnız geçici dizin.
use cops_cli::periodic_cmd::{parse, run, PeriodicArgs};

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn apply_is_unreachable_for_chat_backup() {
    let td = tempfile::tempdir().unwrap();
    let a = parse(&v(&["rust-run", "chat_backup", "--apply"])).unwrap();
    let (code, out, err) = run(&a, td.path().to_str().unwrap());
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert!(err.contains("erişilemez"), "{err}");
    // yan etki yok: durum dizininde yedek/manifest yok
    assert!(!td.path().join("periodic_manifest.json").exists());
}

#[test]
fn unsupported_subcommand_lists_empty() {
    let td = tempfile::tempdir().unwrap();
    assert_eq!(
        parse(&v(&["unsupported"])),
        Some(PeriodicArgs::Unsupported)
    );
    let (code, out, _) = run(&PeriodicArgs::Unsupported, td.path().to_str().unwrap());
    assert_eq!(code, 0);
    assert!(out.contains("kaydı yok"));
}
