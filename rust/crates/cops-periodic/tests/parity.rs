//! `schedule` ↔ Python `periodic.parse_cron/cron_due/is_due`: rastgele ama sabit tohumlu girdiler, tek Python süreci.
//! Kural: Rust `Ok(b)` ise Python'un cevabıyla AYNI; Python istisna fırlatıyorsa Rust `Err` (devir); Rust `Err` her zaman serbest
//! (muhafazakâr) ama işlenen oranı alt sınırın üstünde olmalı (test boşa dönmesin).
use cops_periodic::schedule::{cron_due, is_due, wall_from_epoch, Env, Unsupported};
use cops_state::json::Json;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[(self.next() as usize) % v.len()]
    }
}

const PY: &str = r#"
import sys, json, datetime, types
sys.path.insert(0, sys.argv[1])
from claudeops import periodic
cases = json.load(sys.stdin)
out = []
for c in cases:
    try:
        if c["k"] == "cron":
            now = datetime.datetime.fromtimestamp(c["now"])
            last = datetime.datetime.fromtimestamp(c["last"]) if c["last"] is not None else None
            out.append(periodic.cron_due(c["expr"], last, now))
        else:
            pct = c["disk"]
            periodic.shutil.disk_usage = (lambda p: types.SimpleNamespace(total=100, used=pct, free=100 - pct)) if pct is not None else (lambda p: (_ for _ in ()).throw(OSError("x")))
            out.append(periodic.is_due(c["cfg"], c["st"], datetime.datetime.fromtimestamp(c["now"])))
    except Exception:
        out.append("ERR")
print(json.dumps(out))
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn run_python(tz: &str, cases: &str) -> Vec<serde_json::Value> {
    let tmp = tempfile::tempdir().unwrap();
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let mut child = Command::new("python3")
        .args(["-c", PY])
        .arg(&py)
        .env_clear()
        .env("HOME", tmp.path())
        .env("CLAUDEOPS_DIR", tmp.path())
        .env("TZ", tz)
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(cases.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

fn gen(seed: u64, n: usize) -> (String, Vec<serde_json::Value>) {
    use serde_json::json;
    let mut r = Rng(seed);
    let fields: [&[&str]; 5] = [
        &[
            "*", "*/5", "0", "30", "1-5", "*/15", "0,30", "5-10/2", "59", "60", "a", "", "*/0",
            "2/3", "1,,2", "0-59/20",
        ],
        &["*", "3", "0", "23", "24", "*/6", "1-5", "2,14", "22-23"],
        &["*", "1", "15", "31", "32", "*/10", "0", "1-31", "10-20/5"],
        &["*", "1", "12", "13", "*/3", "6-8", "0"],
        &["*", "0", "6", "7", "8", "1-5", "*/2", "0,6", "5-7"],
    ];
    let mut cases = Vec::new();
    let base = 1_780_000_000u64; // 2026
    for _ in 0..n {
        let now = base + r.next() % 60_000_000;
        let now_f = now as f64 + (r.next() % 1000) as f64 / 1000.0;
        if r.next() % 2 == 0 {
            let expr = if r.next() % 12 == 0 {
                (*r.pick(&[
                    "",
                    "   ",
                    "* * * *",
                    "* * * * * *",
                    "x y z a b",
                    "30 3 * * *",
                    " 0  4   *  *  1 ",
                ]))
                .to_string()
            } else {
                (0..5)
                    .map(|i| *r.pick(fields[i]))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let last = match r.next() % 3 {
                0 => None,
                1 => Some(now_f - (r.next() % (48 * 3600)) as f64),
                _ => Some(now_f - (r.next() % 600) as f64),
            };
            cases.push(json!({"k":"cron","expr":expr,"now":now_f,"last":last}));
        } else {
            let enabled = r
                .pick(&[
                    json!("on"),
                    json!("off"),
                    json!(true),
                    json!(false),
                    json!(null),
                    json!("yes"),
                    json!(0),
                    json!(1),
                    json!(" OFF "),
                    json!("Kapalı"),
                ])
                .clone();
            let mut cfg = serde_json::Map::new();
            if r.next() % 8 != 0 {
                cfg.insert("enabled".into(), enabled);
            }
            let sched = r
                .pick(&[
                    json!(""),
                    json!(null),
                    json!("30 3 * * *"),
                    json!("*/10 * * * *"),
                    json!(5),
                    json!("0 */6 * * *"),
                    json!("bad cron"),
                ])
                .clone();
            if r.next() % 3 == 0 {
                cfg.insert("schedule".into(), sched);
            }
            for (k, pool) in [
                (
                    "interval_hours",
                    vec![
                        json!(24),
                        json!(12),
                        json!("6"),
                        json!(0),
                        json!(1.5),
                        json!("x"),
                        json!(48),
                        json!(null),
                        json!(true),
                    ],
                ),
                (
                    "start",
                    vec![
                        json!("03:30"),
                        json!("00:00"),
                        json!("23:59"),
                        json!("7:5"),
                        json!("25:00"),
                        json!("ab"),
                        json!(""),
                        json!(null),
                        json!("12:00"),
                    ],
                ),
                (
                    "retry_hours",
                    vec![json!(0), json!(1), json!(2.5), json!("1"), json!(null)],
                ),
                ("hot_pct", vec![json!(0), json!(50), json!(95), json!("90")]),
                ("hot_interval_hours", vec![json!(0), json!(1), json!(6)]),
            ] {
                if r.next() % 2 == 0 {
                    cfg.insert(k.into(), r.pick(&pool).clone());
                }
            }
            let mut st = serde_json::Map::new();
            let ls = match r.next() % 4 {
                0 => json!(null),
                1 => json!(now_f - (r.next() % (72 * 3600)) as f64),
                2 => json!(now_f - (r.next() % 3600) as f64),
                _ => json!(0),
            };
            if r.next() % 5 != 0 {
                st.insert("last_start".into(), ls);
            }
            for (k, pool) in [
                (
                    "last_ok",
                    vec![json!(true), json!(false), json!(null), json!(1)],
                ),
                (
                    "last_end",
                    vec![
                        json!(now_f - 3600.0),
                        json!(now_f - 40_000.0),
                        json!(0),
                        json!(null),
                    ],
                ),
                (
                    "fail_streak",
                    vec![
                        json!(0),
                        json!(1),
                        json!(2),
                        json!(3),
                        json!(4),
                        json!("2"),
                        json!(null),
                    ],
                ),
            ] {
                if r.next() % 3 != 0 {
                    st.insert(k.into(), r.pick(&pool).clone());
                }
            }
            let disk = *r.pick(&[None, Some(10), Some(60), Some(96)]);
            cases.push(json!({"k":"due","cfg":cfg,"st":st,"now":now_f,"disk":disk}));
        }
    }
    (serde_json::to_string(&cases).unwrap(), cases)
}

fn rust_case(c: &serde_json::Value) -> Result<bool, Unsupported> {
    let now = c["now"].as_f64().unwrap();
    if c["k"] == "cron" {
        let last = match c["last"].as_f64() {
            Some(l) => Some(wall_from_epoch(l)?),
            None => None,
        };
        return cron_due(c["expr"].as_str().unwrap(), last, wall_from_epoch(now)?);
    }
    let parse = |v: &serde_json::Value| match Json::parse(&v.to_string()) {
        Ok(Json::Object(m)) => m,
        _ => panic!("nesne bekleniyordu"),
    };
    let env = Env {
        disk_used_pct: c["disk"].as_f64(),
    };
    is_due(&parse(&c["cfg"]), &parse(&c["st"]), now, &env)
}

fn check(tz: &str, seed: u64, n: usize, min_handled: f64) {
    // SAFETY: testler bu TZ'yi tek iş parçacığında kurar (bu dosyada tek test koşar).
    unsafe { std::env::set_var("TZ", tz) };
    let (text, cases) = gen(seed, n);
    let want = run_python(tz, &text);
    let (mut handled, mut deviations) = (0usize, Vec::new());
    for (c, w) in cases.iter().zip(&want) {
        match rust_case(c) {
            Ok(b) => {
                handled += 1;
                if w != &serde_json::Value::Bool(b) {
                    deviations.push(format!("{c} -> python {w}, rust {b}"));
                }
            }
            Err(Unsupported) => {}
        }
        if w == "ERR" {
            assert!(
                rust_case(c).is_err(),
                "Python istisna verdi, Rust işledi: {c}"
            );
        }
    }
    assert!(
        deviations.is_empty(),
        "{tz}: {} sapma, ilk 3:\n{}",
        deviations.len(),
        deviations
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    let ratio = handled as f64 / cases.len() as f64;
    assert!(
        ratio >= min_handled,
        "{tz}: işlenen oran {ratio:.2} < {min_handled}"
    );
}

#[test]
fn schedule_matches_python() {
    check("Europe/Istanbul", 1, 4000, 0.5);
    check("UTC", 2, 2000, 0.5);
    // DST'li dilim: belirsiz/boşluk saatleri Rust'ta `Unsupported` olmalı, işlenenler aynı çıkmalı
    check("America/New_York", 3, 4000, 0.4);
}
