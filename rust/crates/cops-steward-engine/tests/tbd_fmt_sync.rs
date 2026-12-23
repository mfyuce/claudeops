//! TBD biçim okuyucusu bağı: anahtar KAPALIYKEN hiçbir şey olmaz; AÇIKKEN yalnız Strong soru olur, Weak ayrı listeye gider.
//! Yalnız geçici durum dizini; canlıya dokunmaz.
use cops_steward_engine::storewrite::StoreWriter;

const DOC: &str = "### 31) Kota ne olsun?\nÖneri: A\n\n### 32) Belki?\nBu olabilir mi?\n";

fn hexer() -> impl FnMut(usize) -> String {
    let mut n = 0u64;
    move |len| {
        n += 1;
        format!("{:0>width$x}", n, width = len * 2)
    }
}

#[test]
fn key_off_does_nothing_key_on_opens_strong_only() {
    let d = tempfile::tempdir().unwrap();
    let w = StoreWriter::new(d.path(), "default");
    let docs = vec![("p".to_string(), DOC.to_string())];
    let mut h = hexer();
    assert!(!w.tbd_fmt_enabled());
    assert_eq!(w.sync_tbd_fmt(&docs, 1.0, &mut h).unwrap(), 0);
    assert!(w
        .reader()
        .questions("default")
        .unwrap_or_default()
        .is_empty());
    assert!(
        !w.root().join("tbd_fmt_list.json").exists(),
        "kapalıyken dosya yazılmadı"
    );

    std::fs::write(d.path().join("front_tbd_formats"), "").unwrap();
    assert_eq!(w.sync_tbd_fmt(&docs, 2.0, &mut h).unwrap(), 1);
    let qs = w.reader().questions("default").unwrap();
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].source, "tbd-fmt:31");
    let list = std::fs::read_to_string(w.root().join("tbd_fmt_list.json")).unwrap();
    assert!(list.contains("\"32\"") && list.contains("weak"), "{list}");
    // ikinci koşu: yeni soru yok (aynı soru iki kez açılmaz)
    assert_eq!(w.sync_tbd_fmt(&docs, 3.0, &mut h).unwrap(), 0);
    assert_eq!(w.reader().questions("default").unwrap().len(), 1);
}
