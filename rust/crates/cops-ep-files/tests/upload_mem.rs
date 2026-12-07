//! Bellek tavanı: 192 MiB'lık sahte gövde akışı sırasında süreç tepe belleği (VmHWM) artışı sınırlı kalmalı (tampon yok).
//! Ayrı test ikilisi = ayrı süreç: başka testin belleği karışmaz.
mod common_up;
use common_up::*;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

fn hwm_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_hundred_mib_class_upload_streams_with_bounded_memory() {
    const TOTAL: u64 = 192 * 1024 * 1024;
    let r = rig("mem").await;
    let before = hwm_kb();
    let mut s = TcpStream::connect(r.addr).await.unwrap();
    s.write_all(head("name=s1&filename=big.bin", TOTAL, true).as_bytes())
        .await
        .unwrap();
    let chunk = vec![0xABu8; 1024 * 1024];
    for i in 0..(TOTAL / chunk.len() as u64) {
        let mut c = chunk.clone();
        c[0] = (i % 251) as u8;
        s.write_all(&c).await.unwrap();
    }
    let resp = read_all(&mut s).await;
    let after = hwm_kb();
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    let dest = r.proj.join("big.bin");
    let meta = std::fs::metadata(&dest).unwrap();
    assert_eq!(meta.len(), TOTAL);
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(&dest).unwrap();
        let mut b = [0u8; 2];
        f.seek(SeekFrom::Start(TOTAL - 1024 * 1024)).unwrap();
        f.read_exact(&mut b).unwrap();
        assert_eq!(b[0], ((TOTAL / 1024 / 1024 - 1) % 251) as u8);
        assert_eq!(b[1], 0xAB);
    }
    let delta_mb = (after.saturating_sub(before)) / 1024;
    println!("VmHWM artışı: {delta_mb} MiB ({TOTAL} bayt yüklendi)");
    assert!(
        delta_mb < 40,
        "bellek tavanı aşıldı: {delta_mb} MiB (gövde tamponlanıyor olabilir)"
    );
    assert!(leftovers(&r.proj).is_empty());
    let _ = std::fs::remove_dir_all(&r.root);
}
