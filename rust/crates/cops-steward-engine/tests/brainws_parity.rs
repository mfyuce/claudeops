//! C8d G8a: `brainws` Python ile aynı (`parity/brainws_golden.py`; TZ=UTC): `ensure_workspace` (CLAUDE.md içeriği, aynı içerikte yeniden
//! yazmama, CRLF), `brain_close_note`, `verify_brain_mcp` (çağrı sırası dahil) ve `read_brain_mcp`.
use cops_steward_engine::brainws::*;
use serde_json::Value;
use std::path::Path;

fn golden() -> Value {
    std::env::set_var("TZ", "UTC");
    serde_json::from_str(include_str!("../fixtures/brainws_golden.json")).unwrap()
}

fn bytes(v: &Value) -> Option<Vec<u8>> {
    v.as_array()
        .map(|a| a.iter().map(|x| x.as_u64().unwrap() as u8).collect())
}

#[test]
fn ensure_workspace_matches_python() {
    let g = golden();
    let bundled = g["bundled"].as_str().map(str::to_string);
    let root = tempfile::tempdir().unwrap();
    let dec = root.path().join("owner_decisions.md");
    for c in g["workspace"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let _ = std::fs::remove_dir_all(&dec);
        let _ = std::fs::remove_file(&dec);
        if c["dec_dir"].as_bool().unwrap() {
            std::fs::create_dir_all(&dec).unwrap();
        } else if let Some(b) = bytes(&c["dec"]) {
            std::fs::write(&dec, b).unwrap();
        }
        let wsd = root
            .path()
            .join(format!("ws-{}", c["sid"].as_str().unwrap()));
        let _ = std::fs::remove_dir_all(&wsd);
        let b2 = bundled.clone();
        let bf = move || b2.clone();
        let input = WorkspaceIn {
            workspace: &wsd,
            sid: c["sid"].as_str().unwrap(),
            label: c["label"].as_str().unwrap(),
            lang: c["lang"].as_str().unwrap(),
            role: c["role"].as_str().unwrap(),
            shared_persona: c["shared"].as_str().unwrap(),
            own_persona: c["own"].as_str().unwrap(),
            bundled: &bf,
            has_remote: c["remote"].as_bool().unwrap(),
            decisions_file: &dec,
        };
        let cm = wsd.join("CLAUDE.md");
        if let Some(pre) = c["pre"].as_str() {
            ensure_workspace(&input).unwrap();
            let txt = std::fs::read_to_string(&cm).unwrap();
            let body = match pre {
                "AYNI" => txt,
                "FARKLI" => format!("{txt}x"),
                _ => txt.replace('\n', "\r\n"),
            };
            std::fs::write(&cm, body).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&cm)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000))
                .unwrap();
        }
        let r = ensure_workspace(&input);
        assert_eq!(r.is_err(), !c["err"].is_null(), "{name}: hata");
        if let Ok(p) = &r {
            assert!(c["path_ok"].as_bool().unwrap(), "{name}");
            assert_eq!(p, &cm, "{name}: yol");
        }
        if !c["rewritten"].is_null() {
            let m = std::fs::metadata(&cm).unwrap().modified().unwrap();
            let rew = m != std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000);
            assert_eq!(Value::Bool(rew), c["rewritten"], "{name}: yeniden yazma");
        }
        let after = std::fs::read(&cm)
            .ok()
            .map(|b| {
                String::from_utf8(b)
                    .unwrap()
                    .replace(dec.to_str().unwrap(), "<DEC>")
            });
        assert_eq!(after.as_deref(), c["after"].as_str(), "{name}: içerik");
    }
}

#[test]
fn close_note_matches_python() {
    let g = golden();
    let root = tempfile::tempdir().unwrap();
    for c in g["close"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let wsd = root.path().join("ws");
        let _ = std::fs::remove_dir_all(&wsd);
        let _ = std::fs::remove_file(&wsd);
        match c["setup"].as_str().unwrap() {
            "notes" => {
                std::fs::create_dir_all(&wsd).unwrap();
                std::fs::write(wsd.join("NOTLAR.md"), "# eski\n").unwrap();
            }
            "wsfile" => std::fs::write(&wsd, "dosya").unwrap(),
            "notesdir" => std::fs::create_dir_all(wsd.join("NOTLAR.md")).unwrap(),
            _ => {}
        }
        let ho: Vec<String> = c["ho"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        let res = brain_close_note(
            &wsd,
            c["nopen"].as_u64().unwrap() as usize,
            &ho,
            c["now"].as_f64().unwrap(),
        );
        assert_eq!(Value::Bool(res), c["res"], "{name}: sonuç");
        let after = std::fs::read_to_string(wsd.join("NOTLAR.md")).ok();
        assert_eq!(after.as_deref(), c["after"].as_str(), "{name}: NOTLAR.md");
    }
}

#[test]
fn verify_matches_python() {
    for c in golden()["verify"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let reads: Vec<f64> = c["reads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect();
        let step = c["step"].as_f64().unwrap();
        let trace = std::cell::RefCell::new(String::new());
        let t = std::cell::Cell::new(1000.0f64);
        let i = std::cell::Cell::new(0usize);
        let res = verify_brain_mcp(
            c["check"].as_bool().unwrap(),
            c["wait"].as_i64().unwrap(),
            c["since"].as_f64().unwrap(),
            &mut || {
                trace.borrow_mut().push('r');
                let k = i.get().min(reads.len() - 1);
                i.set(i.get() + 1);
                (reads[k], 0.0)
            },
            &mut || {
                trace.borrow_mut().push('t');
                let v = t.get();
                t.set(v + step);
                v
            },
            &mut |s| {
                trace.borrow_mut().push('s');
                t.set(t.get() + s);
            },
        );
        assert_eq!(Value::Bool(res), c["res"], "{name}: sonuç");
        assert_eq!(
            trace.borrow().as_str(),
            c["trace"].as_str().unwrap(),
            "{name}: çağrı sırası"
        );
    }
}

#[test]
fn read_brain_mcp_matches_python() {
    let root = tempfile::tempdir().unwrap();
    let f = root.path().join("brain_mcp.json");
    let num = |v: &Value| -> f64 {
        match v {
            Value::String(s) => match s.as_str() {
                "nan" => f64::NAN,
                "inf" => f64::INFINITY,
                _ => f64::NEG_INFINITY,
            },
            _ => v.as_f64().unwrap(),
        }
    };
    for c in golden()["mcp"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let _ = std::fs::remove_dir_all(&f);
        let _ = std::fs::remove_file(&f);
        if c["dir"].as_bool().unwrap() {
            std::fs::create_dir_all(&f).unwrap();
        } else if let Some(b) = bytes(&c["body"]) {
            std::fs::write(&f, b).unwrap();
        }
        let got = read_brain_mcp(Path::new(&f));
        if c["res"].is_null() {
            continue; // Python istisnası: bu kümede yok
        }
        let want = (num(&c["res"][0]), num(&c["res"][1]));
        let eq = |a: f64, b: f64| (a.is_nan() && b.is_nan()) || a == b;
        assert!(
            eq(got.0, want.0) && eq(got.1, want.1),
            "{name}: {got:?} != {want:?}"
        );
    }
}
