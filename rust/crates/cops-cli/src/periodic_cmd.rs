//! `cops periodic handover|handback|owners|rust-run` (C7, YALNIZ Rust'ta; Python `periodic` alt komutları `list/run/set/add/rm` Python'da kalır).
//! Devir mekanizması ve kanıtı: `cops-periodic::handover`, `docs/rs-periodic.md`. Varsayılan KAPALI: hiçbir iş devredilmemiştir.
//! Devir yalnız Rust zamanlayıcı etkinse (`front_periodic_exec` dosyası + copsd yeniden başlatılmış) ve işin Rust yürütücüsü varsa yapılır;
//! aksi halde iş HİÇ koşmaz, bu yüzden komut reddeder.
use cops_periodic::exec::{run_job, ExecError};
use cops_periodic::handover::{handback, handover, HandoverError};
use cops_periodic::state::State;
use cops_state::StateDir;
use std::path::Path;

/// Rust zamanlayıcıyı açan dosya (copsd açılışta bakar).
pub const EXEC_FILE: &str = "front_periodic_exec";

#[derive(Debug, Clone, PartialEq)]
pub enum PeriodicArgs {
    Handover(String),
    Handback(String),
    Owners,
    /// `list` (ya da alt komutsuz): Rust'ta salt okur; kesin bilinmeyen her durumda Python'a ([`list`] `None`).
    List,
    RustRun {
        job: String,
        apply: bool,
    },
}

/// `None` = Python'a (`list/run/set/add/rm` ve bilinmeyenler).
pub fn parse(args: &[String]) -> Option<PeriodicArgs> {
    match args {
        [c, j] if c == "handover" && !j.starts_with('-') => Some(PeriodicArgs::Handover(j.clone())),
        [c, j] if c == "handback" && !j.starts_with('-') => Some(PeriodicArgs::Handback(j.clone())),
        [c] if c == "owners" => Some(PeriodicArgs::Owners),
        [] => Some(PeriodicArgs::List),
        [c] if c == "list" => Some(PeriodicArgs::List),
        [c, j] if c == "rust-run" && !j.starts_with('-') => Some(PeriodicArgs::RustRun {
            job: j.clone(),
            apply: false,
        }),
        [c, j, f] if c == "rust-run" && !j.starts_with('-') && f == "--apply" => {
            Some(PeriodicArgs::RustRun {
                job: j.clone(),
                apply: true,
            })
        }
        _ => None,
    }
}

/// (çıkış kodu, stdout, stderr).
pub fn run(a: &PeriodicArgs, claudeops_dir: &str) -> (i32, String, String) {
    let root = Path::new(claudeops_dir);
    let dir = StateDir::at(root);
    let st = match State::open(&dir.join("periodic.db")) {
        Ok(s) => s,
        Err(e) => return (1, String::new(), format!("{e}\n")),
    };
    match a {
        // `list` main'de `list()` ile (Python'a devir seçeneği); buraya gelmez.
        PeriodicArgs::List => (1, String::new(), "list: Rust yolu main'de\n".into()),
        PeriodicArgs::Owners => match st.owners() {
            Ok(o) if o.is_empty() => (
                0,
                "Rust'ta devredilmiş iş yok (hepsi Python'da)\n".into(),
                String::new(),
            ),
            Ok(o) => {
                let mut s = String::new();
                for (j, e) in o {
                    s.push_str(&format!("{j}\tRust\tenabled={}\n", e.to_compact()));
                }
                (0, s, String::new())
            }
            Err(e) => (1, String::new(), format!("{e}\n")),
        },
        PeriodicArgs::Handover(j) => {
            if !dir.join(EXEC_FILE).is_file() {
                return (
                    1,
                    String::new(),
                    format!("devir reddedildi: Rust zamanlayıcı kapalı ({EXEC_FILE} dosyası yok). Önce dosyayı koyup copsd'yi yeniden başlat; yoksa {j} HİÇ koşmaz.\n"),
                );
            }
            report(
                handover(&dir, &st, j),
                format!("{j}: Rust'a devredildi (Python o işi artık koşmaz)\n"),
            )
        }
        PeriodicArgs::Handback(j) => report(
            handback(&dir, &st, j),
            format!("{j}: Python'a geri verildi\n"),
        ),
        PeriodicArgs::RustRun { job, apply } => match run_job(&dir, &st, job, *apply) {
            Ok(r) => (
                i32::from(!r.ok),
                format!("{}: {}\n", if r.ok { "ok" } else { "HATA" }, r.msg),
                String::new(),
            ),
            Err(
                e @ (ExecError::NotReady(_)
                | ExecError::NotOwned
                | ExecError::Busy
                | ExecError::Unsupported(_)
                | ExecError::Io(_)),
            ) => (1, String::new(), format!("{e}\n")),
        },
    }
}

/// Python `str(x)` (yalnız `enabled`/`interval_hours`/`start` gibi sade değerler); bilinmeyen biçim `None`.
fn pystr(v: &cops_state::Json) -> Option<String> {
    use cops_state::Json;
    Some(match v {
        Json::Null => "None".into(),
        Json::Bool(b) => if *b { "True" } else { "False" }.into(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => cops_state::json::py_float_repr(*f),
        Json::Str(s) => s.clone(),
        _ => return None,
    })
}

/// Python `float(x or 24)`; çevrilemeyen (Python `ValueError` verir) `None`.
fn float_or_24(v: Option<&cops_state::Json>) -> Option<f64> {
    use cops_state::Json;
    match v {
        None => Some(24.0),
        Some(x) if !x.truthy() => Some(24.0),
        Some(Json::Int(i)) => Some(*i as f64),
        Some(Json::Float(f)) => Some(*f),
        Some(Json::Bool(_)) => Some(1.0),
        Some(Json::Str(s)) => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()),
        _ => None,
    }
}

/// Python `_fmt(ts)`: yerel `%m-%d %H:%M` ya da `-`.
fn fmt_ts(v: Option<&cops_state::Json>) -> Option<String> {
    let ts = match v {
        None => return Some("-".into()),
        Some(x) if !x.truthy() => return Some("-".into()),
        Some(x) => x.as_f64()?,
    };
    // SAFETY: sıfırlanmış `tm`, geçerli işaretçiler.
    unsafe {
        let t = ts.floor() as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        Some(format!(
            "{:02}-{:02} {:02}:{:02}",
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min
        ))
    }
}

/// Python `py/cops periodic` (liste) çıktısı. `None` = Python'a devret (Rust kesin bilmiyor; hiçbir şey yazılmadı, durum DB'si açılmaz/oluşmaz).
pub fn list(claudeops_dir: &str) -> Option<String> {
    use cops_periodic::api::{overview, Ctx, Reply};
    use cops_periodic::schedule::Env;
    let root = Path::new(claudeops_dir);
    let dir = StateDir::at(root);
    let dbp = dir.join("periodic.db");
    let st = if dbp.is_file() {
        State::open(&dbp).ok()?
    } else {
        State::open_memory().ok()?
    };
    let now = cops_state::now();
    let ctx = Ctx {
        dir: &dir,
        state: &st,
        now,
        env: Env {
            disk_used_pct: cops_periodic::api::disk_used_pct(),
        },
    };
    let Reply::Json { status: 200, body } = overview(&ctx) else {
        return None;
    };
    let ov = cops_state::Json::parse(&body).ok()?;
    let jobs = ov.get("jobs")?.as_object()?;
    let mut out = format!(
        "{:16} {:5} {:22} {:14} {}\n",
        "iş", "açık", "zamanlama", "son başlangıç", "sonuç"
    );
    for (n, j) in jobs {
        let c = j.get("config")?.as_object()?;
        let s = j.get("state")?.as_object()?;
        let sched = match c.get("schedule").filter(|x| x.truthy()) {
            Some(x) => pystr(x)?,
            None => {
                if float_or_24(c.get("interval_hours"))? >= 24.0 {
                    format!(
                        "günlük {}",
                        pystr(c.get("start").unwrap_or(&cops_state::Json::Null))?
                    )
                } else {
                    format!(
                        "{} saatte bir",
                        pystr(c.get("interval_hours").unwrap_or(&cops_state::Json::Null))?
                    )
                }
            }
        };
        let res = if s.contains_key("last_ok") {
            let ok = s.get("last_ok").is_some_and(cops_state::Json::truthy);
            let msg = match s.get("last_msg") {
                None => String::new(),
                Some(m) => pystr(m)?,
            };
            format!(
                "{}{}",
                if ok { "ok " } else { "HATA " },
                msg.chars().take(70).collect::<String>()
            )
        } else {
            "-".to_string()
        };
        let enabled = pystr(c.get("enabled").unwrap_or(&cops_state::Json::Null))?;
        let start = fmt_ts(s.get("last_start"))?;
        out.push_str(&format!(
            "{} {} {} {} {res}\n",
            pad(n, 16),
            pad(&enabled, 5),
            pad(&sched, 22),
            pad(&start, 14),
        ));
    }
    Some(out)
}

/// Python `f"{s:N}"`: karakter sayısına göre sağdan boşluk (kesmez).
fn pad(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len >= n {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(n - len))
    }
}

fn report(r: Result<(), HandoverError>, ok_msg: String) -> (i32, String, String) {
    match r {
        Ok(()) => (0, ok_msg, String::new()),
        Err(e) => (1, String::new(), format!("{e}\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_known_and_python_rest() {
        assert_eq!(
            parse(&v(&["handover", "orphan_watch"])),
            Some(PeriodicArgs::Handover("orphan_watch".into()))
        );
        assert_eq!(
            parse(&v(&["handback", "orphan_watch"])),
            Some(PeriodicArgs::Handback("orphan_watch".into()))
        );
        assert_eq!(parse(&v(&["owners"])), Some(PeriodicArgs::Owners));
        assert_eq!(parse(&v(&["list"])), Some(PeriodicArgs::List));
        assert_eq!(parse(&v(&[])), Some(PeriodicArgs::List));
        assert_eq!(
            parse(&v(&["rust-run", "orphan_watch", "--apply"])),
            Some(PeriodicArgs::RustRun {
                job: "orphan_watch".into(),
                apply: true
            })
        );
        for a in [
            &["list", "x"][..],
            &["run", "x"],
            &["set", "a", "b=c"],
            &["handover"],
            &["handover", "-x"],
            &["owners", "x"],
        ] {
            assert_eq!(parse(&v(a)), None, "{a:?}");
        }
    }

    #[test]
    fn handover_refused_without_exec_file_then_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().to_str().unwrap();
        let h = PeriodicArgs::Handover("orphan_watch".into());
        let (c, _, e) = run(&h, p);
        assert_eq!(c, 1);
        assert!(e.contains("front_periodic_exec"), "{e}");
        assert!(
            !d.path().join("periodic.json").exists(),
            "reddedilen devir hiçbir şey yazmaz"
        );
        std::fs::write(d.path().join(EXEC_FILE), "").unwrap();
        assert_eq!(run(&h, p).0, 0);
        let (_, o, _) = run(&PeriodicArgs::Owners, p);
        assert!(o.starts_with("orphan_watch\tRust"), "{o}");
        assert_eq!(run(&h, p).0, 1, "ikinci devir reddedilir");
        assert_eq!(
            run(&PeriodicArgs::Handover("chat_backup".into()), p).0,
            1,
            "yürütücüsüz iş devredilmez"
        );
        assert_eq!(run(&PeriodicArgs::Handback("orphan_watch".into()), p).0, 0);
        assert!(run(&PeriodicArgs::Owners, p).1.contains("yok"));
        assert_eq!(run(&PeriodicArgs::Handback("orphan_watch".into()), p).0, 1);
    }

    #[test]
    fn rust_run_needs_ownership() {
        let d = tempfile::tempdir().unwrap();
        let (c, _, e) = run(
            &PeriodicArgs::RustRun {
                job: "orphan_watch".into(),
                apply: false,
            },
            d.path().to_str().unwrap(),
        );
        assert_eq!(c, 1);
        assert!(e.contains("Rust'ta değil"), "{e}");
    }
}
