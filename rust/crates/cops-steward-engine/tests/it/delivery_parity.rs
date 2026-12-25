//! C8d dilim 32: `delivery::send_verified` Python `_send_verified` ile aynı sonuç, Enter/boşluk/yeniden gönderim ve bekleme dizisini üretir
//! (`parity/delivery_golden.py`; pane görüntüleri betikli sahte).
use cops_steward_engine::delivery::send_verified;
use cops_steward_engine::localsess::{Local, LocalSess};
use serde_json::{json, Value};

struct Fake {
    caps: Vec<String>,
    idx: usize,
    raw: Vec<String>,
}

impl Local for Fake {
    fn session(&mut self, _: &str) -> Option<LocalSess> {
        None
    }
    fn tmux_backed(&mut self, _: u32) -> bool {
        true
    }
    fn pane_ansi(&mut self, _: &str) -> Option<String> {
        None
    }
    fn open_dialog_reason(&mut self, _: &LocalSess) -> String {
        String::new()
    }
    fn capture_ansi(&mut self, _: &str) -> Option<String> {
        let i = self.idx.min(self.caps.len().saturating_sub(1));
        self.idx += 1;
        self.caps.get(i).cloned()
    }
    fn send_raw(&mut self, _: &str, data: &str) -> bool {
        self.raw.push(data.to_string());
        true
    }
}

#[test]
fn send_verified_matches_python() {
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/delivery_golden.json")).unwrap();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let mut l = Fake {
            caps: c["caps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect(),
            idx: 0,
            raw: vec![],
        };
        let mut oks: Vec<bool> = c["send_oks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_bool().unwrap())
            .collect();
        let mut sends: Vec<String> = vec![];
        let mut sleeps: Vec<f64> = vec![];
        let res = send_verified(
            &mut l,
            "s",
            c["cli"].as_str().unwrap(),
            c["message"].as_str().unwrap(),
            &mut |_l, _n, t| {
                sends.push(t.to_string());
                if oks.is_empty() {
                    true
                } else {
                    oks.remove(0)
                }
            },
            &mut |s| sleeps.push(s),
        );
        assert_eq!(res, c["res"].as_str().unwrap(), "{name}: sonuç");
        assert_eq!(json!(l.raw), c["raw"], "{name}: ham tuşlar");
        assert_eq!(json!(sends), c["sends"], "{name}: gönderimler");
        assert_eq!(json!(sleeps), c["sleeps"], "{name}: beklemeler");
        assert_eq!(
            l.idx as i64,
            c["captures"].as_i64().unwrap(),
            "{name}: okuma sayısı"
        );
    }
}
