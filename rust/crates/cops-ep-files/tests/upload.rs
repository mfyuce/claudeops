//! C6 sonrası: akışlı yükleme, davranış testleri (bellek tavanı `upload_mem.rs`te, ayrı süreç).
mod common_up;
use common_up::*;
use std::os::unix::fs::PermissionsExt;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_writes_file_atomically_and_answers_like_python() {
    let r = rig("ok").await;
    let resp = post(r.addr, "name=s1&filename=a.txt&lang=en", b"merhaba", true).await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    let dest = r.proj.join("a.txt");
    assert!(
        resp.ends_with(&format!(
            "{{\"ok\": true, \"path\": \"{}\"}}",
            dest.display()
        )),
        "{resp}"
    );
    assert!(resp.to_lowercase().contains("connection: close"), "{resp}");
    assert_eq!(std::fs::read(&dest).unwrap(), b"merhaba");
    assert_eq!(
        std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert!(leftovers(&r.proj).is_empty());
    // alt dizin (path=) ve tür/ad temizliği: yalnız basename
    let resp = post(
        r.addr,
        &format!(
            "name=s1&filename=x/y.bin&path={}",
            r.proj.join("sub").display()
        ),
        b"1",
        true,
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert_eq!(std::fs::read(r.proj.join("sub/y.bin")).unwrap(), b"1");
    // var olan: overwrite yok -> Python'a (dosya DEĞİŞMEZ); overwrite=1 -> değişir, izin korunur
    let resp = post(r.addr, "name=s1&filename=a.txt", b"YENI", true).await;
    assert!(resp.contains("UPSTREAM|POST /api/files/upload"), "{resp}");
    assert_eq!(std::fs::read(&dest).unwrap(), b"merhaba");
    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).unwrap();
    let resp = post(r.addr, "name=s1&filename=a.txt&overwrite=1", b"YENI", true).await;
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert_eq!(std::fs::read(&dest).unwrap(), b"YENI");
    assert_eq!(
        std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
        0o755,
        "+x korunur"
    );
    assert!(leftovers(&r.proj).is_empty());
    let _ = std::fs::remove_dir_all(&r.root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deterministic_errors_are_answered_and_the_rest_goes_to_python_untouched() {
    let r = rig("err").await;
    let cases: [(&str, &str, &[u8]); 3] = [
        ("lang=en", "400", b"x"),                   // name yok
        ("name=s1&lang=en", "400", b"x"),           // filename yok
        ("name=s1&filename=a&lang=en", "400", b""), // gövde boş (Content-Length 0)
    ];
    for (q, st, body) in cases {
        let resp = post(r.addr, q, body, true).await;
        assert!(resp.starts_with(&format!("HTTP/1.1 {st}")), "{q}: {resp}");
    }
    let a = post(r.addr, "lang=en", b"x", true).await;
    assert!(
        a.ends_with(
            "{\"ok\": false, \"error\": \"name is required\", \"code\": \"name_required\"}"
        ),
        "{a}"
    );
    let b = post(r.addr, "name=s1&lang=en", b"x", true).await;
    assert!(b.contains("\"code\": \"filename_required\""), "{b}");
    let c = post(r.addr, "name=s1&filename=a", b"", true).await;
    assert!(
        c.contains("\"code\": \"files_empty_upload\"")
            && c.contains("g\\u00f6nderilen dosya bo\\u015f"),
        "{c}"
    );
    // 200 MiB + 1: gövde HİÇ gönderilmeden 413
    let mut s = TcpStream::connect(r.addr).await.unwrap();
    s.write_all(head("name=s1&filename=big", 200 * 1024 * 1024 + 1, true).as_bytes())
        .await
        .unwrap();
    let resp = read_all(&mut s).await;
    assert!(
        resp.starts_with("HTTP/1.1 413")
            && resp.contains("files_upload_too_large")
            && resp.contains(">200MB"),
        "{resp}"
    );
    // kimliksiz: 401, hiçbir şey yazılmaz
    let resp = post(r.addr, "name=s1&filename=z", b"x", false).await;
    assert!(resp.starts_with("HTTP/1.1 401"), "{resp}");
    // Python'a gidenler: gövde okunmadan, dosya oluşmaz
    for (what, q) in [
        ("uzak host", "name=s1&filename=z&host=node_b"),
        ("bilinmeyen oturum", "name=yok&filename=z"),
        ("geçersiz ad", "name=s1&filename=.."),
        (
            "kök dışı hedef",
            &format!("name=s1&filename=z&path={}", r.root.display()),
        ),
        (
            "olmayan hedef dizin",
            &format!("name=s1&filename=z&path={}", r.proj.join("yok").display()),
        ),
    ] {
        let resp = post(r.addr, q, b"gizli", true).await;
        assert!(
            resp.contains("UPSTREAM|POST /api/files/upload"),
            "{what}: {resp}"
        );
    }
    assert!(!r.proj.join("z").exists() && !r.root.join("z").exists());
    assert!(leftovers(&r.proj).is_empty());
    let _ = std::fs::remove_dir_all(&r.root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropped_connection_leaves_neither_file_nor_temp() {
    let r = rig("drop").await;
    let mut s = TcpStream::connect(r.addr).await.unwrap();
    s.write_all(head("name=s1&filename=half.bin", 3 * 1024 * 1024, true).as_bytes())
        .await
        .unwrap();
    s.write_all(&vec![7u8; 1024 * 1024 + 10]).await.unwrap(); // > 1 MiB: tmp açıldı, yarım
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    drop(s);
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if leftovers(&r.proj).is_empty() {
            break;
        }
    }
    assert!(
        leftovers(&r.proj).is_empty(),
        "geçici dosya kaldı: {:?}",
        leftovers(&r.proj)
    );
    assert!(!r.proj.join("half.bin").exists());
    let _ = std::fs::remove_dir_all(&r.root);
}
