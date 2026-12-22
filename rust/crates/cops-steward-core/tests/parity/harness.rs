#![allow(dead_code)] // yardımcıların tümü her grupta kullanılmaz
use cops_steward_core::types::SessionView;
use flate2::read::GzDecoder;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

pub fn vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/vectors")
}

/// Kaydedilmiş tek çağrı: Python argümanları (ada göre), `_now()` değeri, geri çağrı tabloları.
pub struct Case {
    pub args: Map<String, Value>,
    pub now: f64,
    pub callbacks: Map<String, Value>,
    /// Python'un yerinde DEĞİŞTİRDİĞİ argümanlar (çağrı sonrası hâlleri).
    pub after: Map<String, Value>,
    pub ret: Value,
}

impl Case {
    /// Zorunlu argüman.
    pub fn arg<T: DeserializeOwned>(&self, name: &str) -> T {
        let v = self.args.get(name).unwrap_or_else(|| panic!("argüman yok: {name}"));
        serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("argüman çözülemedi: {name}: {e}: {v}"))
    }

    /// Verilmemiş (Python varsayılanı geçerli) ya da `None` olabilen argüman.
    pub fn opt<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        match self.args.get(name) {
            None | Some(Value::Null) => None,
            Some(_) => Some(self.arg(name)),
        }
    }

    /// Verilmemişse Python'daki varsayılan.
    pub fn or<T: DeserializeOwned>(&self, name: &str, default: T) -> T {
        if self.args.contains_key(name) {
            self.arg(name)
        } else {
            default
        }
    }

    pub fn str(&self, name: &str) -> String {
        self.arg(name)
    }

    /// Kaydedilmiş geri çağrı: `[[argümanlar], sonuç]` çiftlerinden arama tablosu (anahtar = argümanların JSON'u).
    pub fn callback(&self, name: &str) -> Option<HashMap<String, Value>> {
        let pairs = self.callbacks.get(name)?.as_array()?;
        Some(pairs.iter().map(|p| (p[0].to_string(), p[1].clone())).collect())
    }
}

pub type Lookup = Box<dyn Fn(&str) -> Value>;

/// Tek metin argümanlı geri çağrı (`proje -> sonuç`): parametre verilmemişse `None`; kayıtsız çağrı test hatasıdır.
/// Python'da istisna fırlatan çağrının sonucu elle girdilerde `null`dur.
pub fn by_name(c: &Case, name: &str) -> Option<Lookup> {
    let table = c.callback(name)?;
    let name = name.to_string();
    Some(Box::new(move |arg: &str| {
        let key = serde_json::json!([arg]).to_string();
        table.get(&key).unwrap_or_else(|| panic!("kayıtsız çağrı: {name}({arg})")).clone()
    }))
}

pub type ReadyLookup = Box<dyn Fn(&SessionView, &[String]) -> Vec<String>>;

/// `ready_check(view, paths)` geri çağrısı: satır `[[görünüm, yollar], sonuç]`; görünüm adı ve yollarla aranır.
pub fn ready_lookup(c: &Case) -> Option<ReadyLookup> {
    let table = c.callback("ready_check")?;
    let rows: Vec<(Value, Value)> =
        table.into_iter().map(|(k, v)| (serde_json::from_str(&k).expect("anahtar"), v)).collect();
    Some(Box::new(move |view: &SessionView, paths: &[String]| {
        let want = serde_json::json!(paths);
        let row = rows.iter().find(|(k, _)| k[0]["name"] == view.name.as_str() && k[1] == want);
        let (_, got) = row.unwrap_or_else(|| panic!("kayıtsız çağrı: ready_check({}, {want})", view.name));
        serde_json::from_value(got.clone()).expect("liste")
    }))
}

/// JSON eşitliği: sayılar değerce (1 == 1.0), nesnelerde anahtar sırası önemsiz.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            x == y || matches!((x.as_f64(), y.as_f64()), (Some(p), Some(q)) if (p - q).abs() <= 1e-6)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).is_some_and(|q| same(p, q)))
        }
        _ => a == b,
    }
}

/// Kaydedilmiş vektörler + (varsa) elle yazılmış girdiler (`fixtures/hand`, parity/hand_cases.py).
pub fn cases(function: &str) -> Vec<Case> {
    let name = format!("{function}.jsonl.gz");
    // hiçbir Python testinin çağırmadığı işlevde yalnız elle girdiler vardır (`run` boş kümeyi reddeder)
    let recorded = vectors_dir().join(&name);
    let mut all = if recorded.exists() { cases_in(&recorded, false) } else { Vec::new() };
    let hand = vectors_dir().with_file_name("hand").join(name);
    if hand.exists() {
        all.extend(cases_in(&hand, false));
    }
    all
}

/// serde_json (`float_roundtrip` özelliği kapalı; Cargo.toml değişmez) ondalık yazımı her zaman EN YAKIN f64'e
/// yuvarlamaz, 1 ulp sapabilir: 17 haneli zaman damgasında (ulp ~0,24 µs) mikro saniye yuvarlaması Python'dan ayrışır
/// (C8a quota `_week_day_index`: Python `...0267015` -> 26701 µs, sapmış girdi 26702). Satırdaki sayı yazımları metin
/// sırasıyla (Python `json.dumps` sırası = `preserve_order` sırası) `str::parse` (doğru yuvarlar) ile yeniden okunur;
/// tamsayılar olduğu gibi kalır. Yazım sayısı değer sayısını tutmazsa test hatası.
pub fn exact_floats(line: &str, v: &mut Value) {
    let mut tokens = number_tokens(line).into_iter();
    fix_floats(v, &mut tokens);
    assert!(tokens.next().is_none(), "sayı yazımı fazla: {}", clip(line));
}

/// JSON satırındaki sayı yazımları (dizgelerin içi atlanır).
fn number_tokens(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let (mut out, mut i, mut in_str) = (Vec::new(), 0, false);
    while let Some(&b) = bytes.get(i) {
        if in_str {
            match b {
                b'\\' => i += 1, // kaçışın ardındaki bayt ASCII'dir, atlanır
                b'"' => in_str = false,
                _ => {}
            }
            i += 1;
        } else if b == b'"' {
            in_str = true;
            i += 1;
        } else if b == b'-' || b.is_ascii_digit() {
            let start = i;
            while bytes.get(i).is_some_and(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')) {
                i += 1;
            }
            out.push(line.get(start..i).expect("ASCII sınırı"));
        } else {
            i += 1;
        }
    }
    out
}

fn fix_floats<'a, I: Iterator<Item = &'a str>>(v: &mut Value, tokens: &mut I) {
    match v {
        Value::Number(n) => {
            let t = tokens.next().expect("sayı yazımı eksik");
            if n.is_f64() {
                let f: f64 = t.parse().unwrap_or_else(|e| panic!("{t}: {e}"));
                *n = serde_json::Number::from_f64(f).unwrap_or_else(|| panic!("{t}: sonlu değil"));
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| fix_floats(x, tokens)),
        Value::Object(o) => o.values_mut().for_each(|x| fix_floats(x, tokens)),
        _ => {}
    }
}

#[test]
fn exact_floats_reads_python_repr() {
    let line = r#"{"s":"a\"1.5\\","x":[1828431190.0267015,2,1e+20,100000000000000000000],"y":{"z":null,"w":-0.5}}"#;
    let mut v: Value = serde_json::from_str(line).expect("json");
    exact_floats(line, &mut v);
    let want: f64 = "1828431190.0267015".parse().expect("f64");
    assert_eq!(v["x"][0].as_f64().map(f64::to_bits), Some(want.to_bits()));
    assert_eq!(v["x"][1].as_i64(), Some(2));
    assert_eq!(v["x"][2].as_f64(), Some(1e20));
    assert_eq!(v["x"][3].as_f64(), Some(1e20));
    assert_eq!(v["y"]["w"].as_f64(), Some(-0.5));
    assert_eq!(v["s"], Value::from("a\"1.5\\"));
}

fn cases_in(path: &std::path::Path, exact: bool) -> Vec<Case> {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    BufReader::new(GzDecoder::new(file))
        .lines()
        .map(|l| {
            let l = l.expect("satır");
            let mut v: Value = serde_json::from_str(&l).expect("vektör JSON");
            if exact {
                exact_floats(&l, &mut v);
            }
            let map = |v: &mut Value, k: &str| {
                v.get_mut(k).and_then(|x| x.as_object_mut()).map(std::mem::take).unwrap_or_default()
            };
            Case {
                args: map(&mut v, "args"),
                callbacks: map(&mut v, "callbacks"),
                after: map(&mut v, "after"),
                now: v["now"].as_f64().unwrap_or(0.0),
                ret: v["ret"].take(),
            }
        })
        .collect()
}

/// İşlevin tüm vektörlerini oynat; ilk 3 farkı göster.
pub fn run(function: &str, call: impl Fn(&Case) -> Value) {
    replay(function, cases(function), call);
}

/// C8a dilim vektörleri: `fixtures/c8a/<ad>.jsonl.gz` (`parity/c8a_<dilim>.py` GERÇEK Python'dan üretir; `<ad>` modülle
/// nitelenmiş Python adı, ör. `steward_keepwarm.plan_keepwarm`).
pub fn run_c8a(function: &str, call: impl Fn(&Case) -> Value) {
    let path = vectors_dir().with_file_name("c8a").join(format!("{function}.jsonl.gz"));
    assert!(path.exists(), "{}: yok (önce `python3 -I parity/c8a_<dilim>.py`)", path.display());
    replay(function, cases_in(&path, true), call);
}

fn replay(function: &str, all: Vec<Case>, call: impl Fn(&Case) -> Value) {
    // Testler TZ=UTC ile kaydedildi (yerel saat biçimleyen işlevler).
    static TZ: std::sync::Once = std::sync::Once::new();
    TZ.call_once(|| std::env::set_var("TZ", "UTC"));
    assert!(!all.is_empty(), "{function}: vektör yok");
    let mut bad = Vec::new();
    for (i, c) in all.iter().enumerate() {
        let got = call(c);
        if !same(&got, &c.ret) {
            bad.push(format!(
                "#{i}\n  args: {}\n  python: {}\n  rust:   {}",
                clip(&Value::Object(c.args.clone()).to_string()),
                clip(&c.ret.to_string()),
                clip(&got.to_string())
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{function}: {}/{} fark\n{}",
        bad.len(),
        all.len(),
        bad.iter().take(3).cloned().collect::<Vec<_>>().join("\n")
    );
}

fn clip(s: &str) -> String {
    let n = std::env::var("COPS_PARITY_CLIP").ok().and_then(|v| v.parse().ok()).unwrap_or(1500);
    s.chars().take(n).collect()
}

/// `parity!(python_adı, test_adı, |c| ifade)`: vektörleri oynatan bir `#[test]` tanımlar; ifade serileştirilebilir döner.
#[allow(unused_macros)]
macro_rules! parity {
    ($py:literal, $name:ident, |$c:ident| $body:expr) => {
        #[test]
        fn $name() {
            $crate::harness::run($py, |$c: &$crate::harness::Case| serde_json::to_value($body).expect("serileştirme"));
        }
    };
}
#[allow(unused_imports)]
pub(crate) use parity;

/// Python kümesi (vektörde `repr` sırasıyla dizi) ile Rust kümesini sıradan bağımsız karşılaştırır.
pub fn as_set<T: serde::Serialize + DeserializeOwned + Ord>(c: &Case, got: std::collections::BTreeSet<T>) -> Value {
    match serde_json::from_value::<std::collections::BTreeSet<T>>(c.ret.clone()) {
        Ok(want) if want == got => c.ret.clone(),
        _ => serde_json::to_value(got).expect("küme"),
    }
}

/// Python istisnasının vektördeki biçimi.
pub fn py_error(class: &str, msg: impl std::fmt::Display) -> Value {
    serde_json::json!({"__error__": class, "msg": msg.to_string()})
}
