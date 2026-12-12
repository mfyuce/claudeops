//! `cops steward exclude-check` (CLI-2 dilim E2a; Python `commands/steward.py::cmd_exclude_check` + `exclude_check.py`).
//! YALNIZ rapor: Rust hiçbir dosya yazmaz; git çağrıları salt okunur (`rev-parse --git-path info/exclude`, `ls-files`).
//!
//! Python'a devir (argv aynen): `-s/--steward`, ek argüman, `COPS_STEWARD`/`CLAUDEOPS_DB_URL` dolu, bozuk/okunamayan
//! `projects.json` ya da instances belgesi, dize olmayan `host`/`cwd`, NUL içeren `cwd`, git başlatılamıyor ya da 15 sn'de
//! bitmiyor, git çıktısı (stdout/stderr) UTF-8 değil, `ls-files` çıktısında beklenmeyen satır.

use crate::steward_cmd_b as b;
use cops_ep_steward::store;
use cops_state::instances::Instances;
use cops_state::{pycompat, Json, StateDocs};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const FILES: [&str; 2] = ["RTODO.md", "RTBD.md"];

#[derive(Debug, PartialEq)]
enum State {
    Ok,
    MissingExclude,
    Tracked,
    NotGit,
    NoDir,
}

struct Row {
    project: String,
    state: State,
    not_excluded: Vec<&'static str>,
    tracked: Vec<String>,
}

/// `Ok(Some(stdout))` = çıkış 0; `Ok(None)` = başka çıkış kodu (Python `None`); `Err` = devir.
fn git(cwd: &str, args: &[&str]) -> Result<Option<String>, &'static str> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|_| "git başlatılamadı")?;
    let (Some(mut so), Some(mut se)) = (child.stdout.take(), child.stderr.take()) else {
        #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
        let _ = child.kill();
        let _ = child.wait();
        return Err("git boruları açılamadı");
    };
    let t1 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let t2 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
                let _ = child.kill();
                let _ = child.wait();
                return Err("git zaman aşımı/bekleme hatası");
            }
        }
    };
    let out = t1.join().map_err(|_| "git çıktısı okunamadı")?;
    let err = t2.join().map_err(|_| "git çıktısı okunamadı")?;
    let out = String::from_utf8(out).map_err(|_| "git stdout UTF-8 değil")?;
    String::from_utf8(err).map_err(|_| "git stderr UTF-8 değil")?;
    Ok(status.success().then_some(out))
}

/// `exclude_path`: `Ok("")` = depo değil.
fn exclude_path(cwd: &str) -> Result<String, &'static str> {
    let Some(out) = git(cwd, &["rev-parse", "--git-path", "info/exclude"])? else {
        return Ok(String::new());
    };
    let p = pycompat::strip(&out);
    if p.is_empty() {
        return Ok(String::new());
    }
    Ok(if Path::new(p).is_absolute() {
        p.to_string()
    } else {
        Path::new(cwd).join(p).to_string_lossy().into_owned()
    })
}

/// `_excluded_names` (metin kipi: `\r\n`/`\r` satır sonu, UTF-8 errors=replace).
fn excluded_names(path: &str) -> Vec<String> {
    let Ok(raw) = std::fs::read(path) else {
        return vec![];
    };
    let s = String::from_utf8_lossy(&raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    s.split('\n')
        .map(pycompat::strip)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('!'))
        .map(|l| l.trim_start_matches('/').to_string())
        .collect()
}

fn check_repo(name: &str, cwd: &str) -> Result<Row, &'static str> {
    let mut row = Row {
        project: name.to_string(),
        state: State::NoDir,
        not_excluded: vec![],
        tracked: vec![],
    };
    if cwd.is_empty() {
        return Ok(row);
    }
    if cwd.contains('\0') {
        return Err("cwd NUL içeriyor");
    }
    if !Path::new(cwd).is_dir() {
        return Ok(row);
    }
    let ex = exclude_path(cwd)?;
    if ex.is_empty() {
        row.state = State::NotGit;
        return Ok(row);
    }
    let names = excluded_names(&ex);
    row.not_excluded = FILES
        .iter()
        .copied()
        .filter(|f| !names.iter().any(|n| n == f))
        .collect();
    let mut args = vec!["ls-files", "--"];
    args.extend(FILES);
    let out = git(cwd, &args)?.unwrap_or_default();
    for ln in out.split('\n').filter(|l| !l.is_empty()) {
        if !FILES.contains(&ln) {
            return Err("ls-files beklenmeyen satır");
        }
        row.tracked.push(ln.to_string());
    }
    row.state = if !row.tracked.is_empty() {
        State::Tracked
    } else if !row.not_excluded.is_empty() {
        State::MissingExclude
    } else {
        State::Ok
    };
    Ok(row)
}

fn format_report(rows: &[Row]) -> String {
    let mut out: Vec<String> = Vec::new();
    for r in rows {
        match r.state {
            State::Ok => {}
            State::Tracked => out.push(format!(
                "{}: IZ VAR, git'te izleniyor: {} (git rm --cached gerekir; otomatik yapilmaz)",
                r.project,
                r.tracked.join(", ")
            )),
            State::MissingExclude => out.push(format!(
                "{}: .git/info/exclude'da yok: {} (elle ekleyin; otomatik yazilmaz)",
                r.project,
                r.not_excluded.join(", ")
            )),
            State::NotGit => out.push(format!("{}: atlandi (not_git)", r.project)),
            State::NoDir => out.push(format!("{}: atlandi (no_dir)", r.project)),
        }
    }
    if out.is_empty() {
        "tum projelerde RTODO.md/RTBD.md exclude'da, iz yok".to_string()
    } else {
        out.join("\n")
    }
}

/// `Err` = Python'a devret. Dönüş: (stdout metni, çıkış kodu).
pub fn exclude_check(docs: &StateDocs, sid: &str) -> Result<(String, i32), &'static str> {
    let entries = b::load_projects_of(docs, sid).ok_or("projects.json okunamadı/bozuk")?;
    let inst = match Instances::new(docs).read_strict() {
        Ok(j) => j,
        Err(_) => return Err("instances belgesi okunamadı/bozuk"),
    };
    if store::unsafe_number(&inst) {
        return Err("instances sayı güvensiz");
    }
    let records = match inst.get("instances") {
        Some(Json::Object(m)) => m,
        _ => return Err("instances şekli"),
    };
    let mut dirs: Vec<(String, String)> = Vec::new();
    for (name, m) in &entries {
        let host = b::host_of(m.get("host")).ok_or("dize olmayan host")?;
        if !host.is_empty() {
            continue;
        }
        let cwd = match records.get(name) {
            Some(Json::Object(r)) => match r.get("cwd") {
                None => String::new(),
                Some(j) if !j.truthy() => String::new(),
                Some(Json::Str(s)) => s.clone(),
                Some(_) => return Err("dize olmayan cwd"),
            },
            _ => String::new(),
        };
        dirs.push((name.clone(), cwd));
    }
    dirs.sort();
    dirs.dedup_by(|a, b| a.0 == b.0);
    let mut rows = Vec::new();
    for (n, c) in &dirs {
        rows.push(check_repo(n, c)?);
    }
    let bad = rows
        .iter()
        .any(|r| matches!(r.state, State::Tracked | State::MissingExclude));
    Ok((format!("{}\n", format_report(&rows)), i32::from(bad)))
}
