//! copsd ikilisinde JSON ondalıkları Python ile aynı okunmalı (`serde_json` `float_roundtrip`).

#[test]
fn json_float_parse_roundtrips() {
    for i in 0..100_000u32 {
        let x = 1_764_900_000.0_f64 + f64::from(i) * 0.000_012_3;
        let text = serde_json::to_string(&x).unwrap();
        let back: f64 = serde_json::from_str(&text).unwrap();
        assert_eq!(back.to_bits(), x.to_bits(), "{text}");
    }
}
