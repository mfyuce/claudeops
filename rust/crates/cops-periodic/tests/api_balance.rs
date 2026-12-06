//! U4: `api_balance::collect` ↔ Python `api_balance.collect` (aynı byok/maliyet durumu/ağ yanıtları -> aynı satırlar; yuvarlama köşeleri dahil).
use cops_periodic::api_balance::{collect, Fetch, Net};
use cops_state::json::{Json, Map};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json, io, urllib.error
sys.path.insert(0, sys.argv[1])
from claudeops import api_balance as ab, evren_scale
cases = json.load(sys.stdin)
out = []
for c in cases:
    class R:
        def __init__(s, b): s.b = b
        def __enter__(s): return s
        def __exit__(s, *a): return False
        def read(s): return s.b
    def opener(req, timeout=None, c=c):
        o = c.get("or") or {"kind": "os"}
        k = o["kind"]
        if k == "ok": return R(json.dumps(o["body"]).encode())
        if k == "raw": return R(o["body"].encode())
        if k == "http": raise urllib.error.HTTPError("u", o["code"], "m", {}, None)
        raise OSError("x")
    evren_scale.fetch_quota = lambda key, *a, c=c, **k: c.get("evren")
    try:
        out.append(ab.collect(c["byok"], c.get("cost"), opener))
    except Exception as e:
        out.append({"__error__": type(e).__name__})
json.dump(out, sys.stdout)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

struct Fake {
    or: serde_json::Value,
    evren: serde_json::Value,
}
impl Net for Fake {
    fn openrouter(&self, _key: &str) -> Fetch {
        let o = if self.or.is_null() {
            serde_json::json!({"kind": "os"})
        } else {
            self.or.clone()
        };
        match o["kind"].as_str().unwrap() {
            "ok" => Fetch::Ok(Json::parse(&o["body"].to_string()).unwrap()),
            "raw" => Json::parse(o["body"].as_str().unwrap()).map_or(Fetch::Failed, Fetch::Ok),
            "http" => Fetch::Http(o["code"].as_u64().unwrap() as u16),
            _ => Fetch::Failed,
        }
    }
    fn evren(&self, _key: &str) -> Option<Json> {
        match &self.evren {
            serde_json::Value::Object(_) => Json::parse(&self.evren.to_string()).ok(),
            _ => None,
        }
    }
}

#[test]
fn matches_python() {
    let all = serde_json::json!({"UCLI_API_KEY": " k1 ", "ANTHROPIC_API_KEY": "k2", "OPENROUTER_API_KEY": "k3", "GROQ_API_KEY": "k4"});
    let or_ok = |usage: serde_json::Value, limit: serde_json::Value, left: serde_json::Value| serde_json::json!({"kind": "ok", "body": {"data": {"usage": usage, "limit": limit, "limit_remaining": left}}});
    let full_cost = serde_json::json!({"today_usd": 1.239, "cap_usd": 5, "pct": 24.78, "credit_left_usd": 10.005,
        "days_left": 12, "credit_until": "2026-12-20", "daily_budget_usd": 0.8333});
    let evren_full = serde_json::json!({"daily_limit_tokens": 15000000, "daily_remaining_tokens": 12345678, "daily_reset_at": "03:00",
        "cap": 1000000, "used_tokens": 250000, "window_minutes": 5, "reset_at": "21:05", "concurrency_limit": 8, "concurrent_requests": 2});
    let cases = vec![
        serde_json::json!({"byok": all, "cost": full_cost, "or": or_ok(serde_json::json!(3.5), serde_json::json!(10), serde_json::json!(6.5)), "evren": evren_full}),
        // yuvarlama köşeleri: 0.125 -> $0.12, %0.5 -> 0, %12.5 -> 12, 2.5 -> 2
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": or_ok(serde_json::json!(0.125), serde_json::json!(25), serde_json::json!(24.875))}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": or_ok(serde_json::json!(0.005), serde_json::json!(1), serde_json::json!(0.995))}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": or_ok(serde_json::json!(0.125), serde_json::json!(1), serde_json::json!(0.875))}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": or_ok(serde_json::json!(1.5), serde_json::json!(100), serde_json::json!(null))}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": or_ok(serde_json::json!(null), serde_json::json!(null), serde_json::json!(null))}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": or_ok(serde_json::json!("abc"), serde_json::json!(0), serde_json::json!("x"))}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": or_ok(serde_json::json!("2.5"), serde_json::json!("10"), serde_json::json!(7.5))}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "http", "code": 401}}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "http", "code": 403}}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "http", "code": 500}}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "os"}}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "raw", "body": "{bozuk"}}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "ok", "body": {"data": null}}}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "ok", "body": [1]}}),
        serde_json::json!({"byok": {"OPENROUTER_API_KEY": "k"}, "or": {"kind": "ok", "body": []}}),
        // Evren
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": null}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {}}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {"daily_limit_tokens": 999, "daily_remaining_tokens": 1500}}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {"daily_limit_tokens": 0, "daily_remaining_tokens": 0}}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {"daily_limit_tokens": "x", "daily_remaining_tokens": 2500000, "daily_reset_at": 5}}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {"cap": 1000, "used_tokens": 1500}}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {"cap": "a", "used_tokens": 1, "window_minutes": 10.5}}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {"concurrency_limit": 4}}),
        serde_json::json!({"byok": {"UCLI_API_KEY": "k"}, "evren": {"concurrency_limit": 4, "concurrent_requests": 3.5}}),
        // Anthropic yerel tahmin
        serde_json::json!({"byok": {"ANTHROPIC_API_KEY": "k"}, "cost": null}),
        serde_json::json!({"byok": {"ANTHROPIC_API_KEY": "k"}, "cost": {}}),
        serde_json::json!({"byok": {"ANTHROPIC_API_KEY": "k"}, "cost": {"today_usd": 0.0}}),
        serde_json::json!({"byok": {"ANTHROPIC_API_KEY": "k"}, "cost": {"today_usd": 2, "cap_usd": 0, "pct": null}}),
        serde_json::json!({"byok": {"ANTHROPIC_API_KEY": "k"}, "cost": {"today_usd": 2.0, "cap_usd": 3.5, "pct": 99.99, "credit_left_usd": 0, "days_left": 0, "credit_until": null}}),
        serde_json::json!({"byok": {"ANTHROPIC_API_KEY": "k"}, "cost": {"today_usd": "x", "pct": "bozuk"}}),
        // anahtar kuralları
        serde_json::json!({"byok": {"UCLI_API_KEY": "   ", "GROQ_API_KEY": "g"}, "evren": evren_full}),
        serde_json::json!({"byok": {}}),
        serde_json::json!({"byok": {"GROQ_API_KEY": 5}}),
    ];
    let mut ch = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", "/nonexistent")
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(
            serde_json::Value::Array(cases.clone())
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let py: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    for (i, c) in cases.iter().enumerate() {
        let byok = match Json::parse(&c["byok"].to_string()).unwrap() {
            Json::Object(m) => m,
            _ => Map::new(),
        };
        let cost = (!c["cost"].is_null()).then(|| Json::parse(&c["cost"].to_string()).unwrap());
        let net = Fake {
            or: c["or"].clone(),
            evren: c["evren"].clone(),
        };
        let got = collect(&byok, cost.as_ref(), &net);
        if py[i].get("__error__").is_some() {
            assert!(
                got.is_err(),
                "olay {i}: Python istisna, Rust Err olmalı: {got:?}"
            );
            continue;
        }
        let got = got.unwrap_or_else(|e| panic!("olay {i}: {e}"));
        let got: serde_json::Value = serde_json::from_str(&Json::Object(got).to_compact()).unwrap();
        assert_eq!(got, py[i], "olay {i}: {c}");
    }
}
