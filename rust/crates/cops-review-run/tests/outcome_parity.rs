//! D3 paritesi (sonuç kararı): `parity/outcome_golden.py` GERÇEK `web_review._execute`i sahte süreçle koşturur ->
//! `fixtures/outcome.json`. Rust tarafı aynı akışı (IoLog besleme, `derive_text`, `outcome`, dosya yazımı) yeniden kurar ve
//! `update_pair` alanları (SIRALI), `set_block`, `add_findings`, ders/`note_if_capacity` çağrıları, rapor, hata günlüğü,
//! `.usage.jsonl`, kurtarılan dosyalar ve `.io.jsonl` baytlarını karşılaştırır.
use cops_review_core::parse::Finding;
use cops_review_run::iolog::{Clock, IoLog};
use cops_review_run::outcome::{outcome, timeout_secs, Lesson, OutcomeIn};
use cops_review_run::redact_guard::redaction_matches_python;
use cops_review_run::text::{
    derive_text, io_path_for, tail, usage_line, write_error_log, write_report,
};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/outcome.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/outcome.json")).unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn utc_minute(ts: f64) -> String {
    use chrono::TimeZone;
    chrono::Utc
        .timestamp_opt(ts.floor() as i64, 0)
        .single()
        .unwrap()
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

fn rd(p: &str) -> Value {
    std::fs::read(p).ok().map_or(Value::Null, |b| {
        Value::String(String::from_utf8(b).unwrap())
    })
}

/// `[[k, v], ...]` (Python sözlük sırası).
fn pairs(m: &cops_state::json::Map) -> Value {
    let a: Vec<Value> = m
        .iter()
        .map(|(k, v)| json!([k, serde_json::from_str::<Value>(&v.to_compact()).unwrap()]))
        .collect();
    Value::Array(a)
}

fn finding_json(f: &Finding) -> Value {
    json!({"ref": f.r#ref, "severity": f.severity, "where": f.r#where, "title": f.title, "body": f.body})
}

/// Sayı eşitliği (8 ile 8.0 aynı) ve dizi/nesne özyinelemesi.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn check(v: &Value, dir: &Path, now: f64) {
    let name = s(&v["name"]);
    let (inp, py) = (&v["in"], &v["py"]);
    let (mode, model) = (s(&inp["mode"]), s(&inp["model"]));
    let (out, err) = (s(&inp["out"]), s(&inp["err"]));
    let rc = inp["rc"].as_i64();
    let (timed_out, cancelled) = (
        inp["timed_out"].as_bool().unwrap(),
        inp["cancelled"].as_bool().unwrap(),
    );
    let ucli = py["ucli"].as_bool().unwrap();
    let slug = s(&py["slug"]);
    let root = dir.to_str().unwrap();
    let path = format!("{root}/20261211132000.md");
    let stem = &path[..path.len() - 3];
    let norm = |t: &str| t.replace(root, "@ROOT@");
    let f = &inp["files"];
    if let Some(d) = f["draft"].as_str() {
        std::fs::write(format!("{stem}.model.md"), d).unwrap();
    }
    if let Some(p) = f["partial"].as_str() {
        std::fs::write(format!("{stem}.partial.json"), p).unwrap();
    }
    let fnd: Vec<(i64, String)> = f["findings"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| (p[0].as_i64().unwrap(), s(&p[1]).to_string()))
                .collect()
        })
        .unwrap_or_default();
    for (n, t) in &fnd {
        std::fs::write(format!("{stem}.f{n:02}.md"), t).unwrap();
    }
    // Python akışının canlı olayları (sahte, akışsız süreç yolu)
    let clock: Clock = Arc::new(move || now);
    let mut live = IoLog::new(&io_path_for(&path), clock, ucli, false);
    let prompt = s(&inp["prompt"]);
    if !prompt.is_empty() {
        live.event("user", prompt, "prompt");
    }
    live.system(&format!(
        "başladı: proj {mode}/{slug}, pid None. {}",
        if ucli {
            "Çıktı canlı akar."
        } else {
            "Çıktı iş bitince gelir."
        }
    ));
    live.out(out, false);
    live.feed_err(err);
    let mut up: Vec<Value> = vec![json!([["pid", null]])];
    let (mut blocks, mut adds, mut lessons, mut skipped, mut notes) =
        (vec![], vec![], vec![], vec![], vec![]);
    let timeout = timeout_secs(inp["timeout_minutes"].as_f64().unwrap());
    let d = derive_text(mode, &path, out, timed_out, timeout, &mut live);
    let learned = live.learned();
    let oin = OutcomeIn {
        mode,
        model,
        target_key: s(&py["target_key"]),
        path: &path,
        text: &d.text,
        recovered: d.recovered,
        out,
        err,
        jerr: &d.jerr,
        rc,
        cancelled,
        timed_out,
        timeout_secs: timeout,
        learned: &learned,
        now,
        copilot_reset: inp["copilot_reset"].as_f64(),
        agy_log: s(&inp["agy_log"]),
        local_fmt: &utc_minute,
    };
    match outcome(&oin) {
        Err(e) => {
            let msg = tail(&e.0, &[]);
            up.push(json!([
                ["status", "error"],
                ["finished_at", now],
                ["error", msg]
            ]));
            let py_last = py["update_pair"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .clone();
            let want = py_last.as_array().unwrap()[2][1]
                .as_str()
                .unwrap()
                .to_string();
            assert_eq!(
                msg.split(':').next(),
                want.split(':').next(),
                "{name}: istisna türü"
            );
            assert_eq!(py["update_pair"].as_array().unwrap().len(), 2, "{name}");
            live.close();
            return;
        }
        Ok(o) => {
            if let Some((p, ev)) = &o.usage {
                cops_state::fsutil::atomic_write_text(Path::new(p), &usage_line(ev), Some(0o600))
                    .unwrap();
            }
            if o.file.is_some() {
                write_report(&path, &d.text).unwrap();
            }
            let ef = if o.write_error_log {
                write_error_log(
                    &path, &o.status, &o.error, rc, timed_out, &d.jerr, out, err, &learned,
                )
            } else {
                String::new()
            };
            let fields = o.fields(&ef);
            live.system(&format!(
                "bitti: {}{}{}",
                o.status,
                if o.error.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", o.error)
                },
                o.file
                    .as_ref()
                    .map_or(String::new(), |p| format!("; dosya: {p}"))
            ));
            live.close();
            if let Some(fs) = &o.add_findings {
                adds.push(json!([
                    norm(&path),
                    fs.iter().map(finding_json).collect::<Vec<_>>()
                ]));
            }
            up.push(pairs(&fields));
            if let Some(b) = &o.block {
                blocks.push(json!([b.key, b.until, b.reason]));
            }
            match o.lesson {
                Lesson::Write => lessons.push(json!(["proj", o.status, o.error, learned])),
                Lesson::SkippedProvider => skipped.push(json!([o.status])),
                Lesson::None => {}
            }
            if let Some(n) = &o.capacity_note {
                notes.push(json!(n));
            }
        }
    }
    live.close();
    // update_pair: yollar @ROOT@a normalize edilip sıralı çiftler karşılaştırılır
    let got_up: Value = serde_json::from_str(&norm(&Value::Array(up).to_string())).unwrap();
    assert!(
        same(&got_up, &py["update_pair"]),
        "{name}: update_pair\n got {got_up}\nwant {}",
        py["update_pair"]
    );
    assert!(
        same(&Value::Array(blocks), &py["set_block"]),
        "{name}: set_block"
    );
    assert!(
        same(&Value::Array(adds), &py["add_findings"]),
        "{name}: add_findings"
    );
    assert!(same(&Value::Array(lessons), &py["lesson"]), "{name}: ders");
    assert!(
        same(&Value::Array(skipped), &py["skipped"]),
        "{name}: ders atlandı"
    );
    assert!(
        same(&Value::Array(notes), &py["note"]),
        "{name}: kapasite notu"
    );
    assert_eq!(rd(&path), py["report"], "{name}: rapor");
    assert_eq!(
        rd(&format!("{stem}.error.txt")),
        py["error_file"],
        "{name}: hata günlüğü"
    );
    assert_eq!(
        rd(&format!("{stem}.usage.jsonl")),
        py["usage_file"],
        "{name}: usage"
    );
    assert_eq!(
        rd(&format!("{stem}.model.md")),
        py["draft_after"],
        "{name}: taslak"
    );
    assert_eq!(
        rd(&format!("{stem}.partial.json")),
        py["partial_after"],
        "{name}: partial"
    );
    let fa: Vec<Value> = fnd
        .iter()
        .map(|(n, _)| rd(&format!("{stem}.f{n:02}.md")))
        .collect();
    assert_eq!(
        Value::Array(fa),
        py["findings_after"],
        "{name}: bulgu dosyaları"
    );
    let io = rd(&format!("{stem}.io.jsonl"));
    let io = io
        .as_str()
        .map(|t| Value::String(norm(t)))
        .unwrap_or(Value::Null);
    assert_eq!(io, py["io"], "{name}: .io.jsonl");
    // anahtar sızıntı denetimi: yazılan hiçbir dosyada ham sahte anahtar kalmaz (kurtarılan taslak/partial/bulgu dosyaları dahil)
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let body = std::fs::read_to_string(&p).unwrap_or_default();
        assert!(
            !body.contains("sk-Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2"),
            "{name}: sızıntı {}",
            p.display()
        );
    }
}

#[test]
fn outcome_matches_python_execute() {
    let fx = fixture();
    let now = fx["now"].as_f64().unwrap();
    let base = tempfile::tempdir().unwrap();
    let mut n = 0;
    for v in fx["vectors"].as_array().unwrap() {
        n += 1;
        let dir = base.path().join(format!("s{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        // giriş metinleri maskeleme paritesini bozmamalı
        let all = format!("{} {} {}", v["in"]["out"], v["in"]["err"], v["in"]["files"]);
        assert!(
            redaction_matches_python(&all),
            "{}: belirsiz metin",
            v["name"]
        );
        check(v, &dir, now);
    }
    assert!(n >= 90, "sonuç vektörü: {n}");
}

fn _assert_sync<T: Sync + Send>() {}
#[test]
fn outcome_types_are_sync() {
    _assert_sync::<cops_review_run::outcome::Outcome>();
    _assert_sync::<IoLog>();
}
