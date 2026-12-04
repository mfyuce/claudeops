//! Salt okunur deneme/parite ikilisi.
//!   cops-procscan list [--no-cpu] [--base AD] [--json]   (`cops list` çıktısı)
//!   cops-procscan scan [--no-cpu]                        (süreç alanları, JSON)
//!   cops-procscan leftovers                              (sahipsiz CLI süreçleri, pane kümesi boş; soket adayları; JSON)
//!   cops-procscan usage TRANSKRIPT.jsonl                 (token toplamı, JSON)
//!   cops-procscan needs-ho DURUM_DIZINI CWD [TRANSKRIPT] (devir sinyalleri, JSON; git'i yalnız okur)

// Ders H5: üretim yolunda panik yok (testler hariç).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use cops_procscan::leftovers::{default_sock_dir, scan_procs, scan_sockets, tmux_probe, ProcsInput};
use cops_procscan::needs_ho::{handover_done, has_real_user_turn, repo_dirty, repo_untracked_count, NeedsHo};
use cops_procscan::status::{OrphanTracker, Probe};
use cops_procscan::transcript::jsonl_path_for;
use cops_procscan::usage::UsageReader;
use cops_procscan::{duplicates, find_sessions, list, Config, CpuMode};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Write;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const USAGE: &str =
    "kullanım: cops-procscan list [--no-cpu] [--base AD] [--json] | scan [--no-cpu] | leftovers | usage DOSYA | needs-ho DURUM CWD [JSONL]";

/// Sinyaller ayrı ayrı; atlanan beklenmeyen tipte transkript kaydı `skipped_rows`ta (`needs_ho` çağrısının).
fn needs_ho_doc(state: &str, cwd: &str, jsonl: Option<&std::path::Path>) -> Value {
    let ho = NeedsHo::new(state);
    let decision = ho.needs_ho(cwd, jsonl);
    json!({
        "needs_ho": decision.value,
        "skipped_rows": decision.skipped,
        "dirty": repo_dirty(cwd),
        "untracked": repo_untracked_count(cwd),
        "committed_since": ho.repo_committed_since(cwd),
        "has_real_user_turn": jsonl.map(|p| has_real_user_turn(p).value),
        "handover_done": jsonl.map(|p| handover_done(p).value),
    })
}

fn run(args: &[String], out: &mut impl Write) -> std::io::Result<bool> {
    let Some((cmd, rest)) = args.split_first() else {
        return Ok(false);
    };
    if cmd == "needs-ho" {
        let (state, cwd, jsonl) = match rest {
            [s, c] => (s, c, None),
            [s, c, j] => (s, c, Some(std::path::Path::new(j))),
            _ => return Ok(false),
        };
        writeln!(out, "{}", needs_ho_doc(state, cwd, jsonl))?;
        return Ok(true);
    }
    if cmd == "usage" {
        let [path] = rest else { return Ok(false) };
        let u = UsageReader::default().usage_for_path(path.as_ref());
        writeln!(out, "{}", json!(u))?;
        return Ok(true);
    }
    // `HOME` yalnız süreç taramasında gerekir (yukarıdaki iki komut yolu çağırandan alır).
    let Some(cfg) = Config::from_env() else { return Ok(false) };
    if cmd == "leftovers" {
        if !rest.is_empty() {
            return Ok(false);
        }
        let known = find_sessions(&cfg, CpuMode::Skip).sessions.iter().map(|s| s.pid).collect();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let report = scan_procs(
            &cfg,
            &ProcsInput {
                known: &known,
                panes: &HashSet::new(),
                own_pid: std::process::id(),
                now: now.as_secs_f64(),
            },
        )?;
        // salt okur: yalnız aday listesi
        let sockets = scan_sockets(&cfg, &default_sock_dir(cfg.uid), now.as_secs_f64(), &mut |name| {
            tmux_probe("/tmp".as_ref(), name)
        })?;
        let mut doc = json!(report);
        doc["sockets"] = json!(sockets);
        writeln!(out, "{doc}")?;
        return Ok(true);
    }
    let (mut no_cpu, mut as_json, mut base) = (false, false, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-cpu" => no_cpu = true,
            "--json" if cmd == "list" || cmd == "ls" => as_json = true,
            "--base" if cmd == "list" || cmd == "ls" => match it.next() {
                Some(b) => base = Some(b.clone()),
                None => return Ok(false),
            },
            _ => return Ok(false),
        }
    }
    let mode = if no_cpu { CpuMode::Skip } else { CpuMode::Sleep };
    match cmd.as_str() {
        "list" | "ls" => {
            let sessions = find_sessions(&cfg, mode).sessions;
            write!(out, "{}", list::render(sessions, base.as_deref(), as_json))?;
        }
        "scan" => {
            let scan = find_sessions(&cfg, mode);
            let probe = Probe::new(&cfg);
            let mut usage = UsageReader::default();
            let rows: Vec<Value> = scan
                .sessions
                .iter()
                .map(|s| {
                    let path = (s.cli == "claude")
                        .then(|| jsonl_path_for(&cfg, &s.cwd, s.sid.as_deref()))
                        .flatten();
                    let mut row = json!(s);
                    let extra = json!({
                        "base": s.base(),
                        "fresh": s.is_fresh(),
                        "tmux": probe.is_tmux_backed(s.pid),
                        "no_terminal": probe.no_terminal(s.pid),
                        "idle_spin": probe.idle_spin(s.pid, s.cpu),
                        "ucli_flags": probe.ucli_flags(s),
                        "usage_total": path.as_deref().and_then(|p| usage.usage_for_path(p)),
                        "transcript": path,
                    });
                    if let (Value::Object(r), Value::Object(e)) = (&mut row, extra) {
                        r.extend(e);
                    }
                    row
                })
                .collect();
            let orphans = OrphanTracker::default().report(&probe, &scan.sessions, 0.0);
            let doc = json!({"sessions": rows, "duplicates": duplicates(&scan.sessions),
                             "mirrors": scan.mirrors, "orphans": orphans, "diag": scan.diag,
                             "agy_learned": scan.agy_learned});
            writeln!(out, "{doc}")?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args, &mut std::io::stdout().lock()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
        // `| head` gibi kapanan boru hata değil
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
