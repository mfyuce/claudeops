//! C7 dilim 7 (U2): oturumsuz kullanım okuması (Python `web._usage_fresh` + `_usage_auth_row` + `_prune_usage_transcripts`). `provider.usage_fresh_argv()` kısa ömürlü
//! süreç koşar (model turu yok): zaman aşımı 45 sn, `CLAUDE_CODE*`/`CLAUDECODE*` ortamı süzülür, cwd `/tmp`, stdin boş, anahtar argv'ye girmez.
//! Sağlayıcıya özgü parça (argv, ayrıştırıcı, "giriş yok" metni, ANSI süzme) dışarıdan ([`Reader`]): bu crate `cops-providers`a bağlanmaz.
//! Henüz hiçbir işe bağlı değil (`usage_refresh` U3/U4 bitmeden devredilemez): canlı etkisi yok.
use cops_state::json::{Json, Map};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const TIMEOUT: Duration = Duration::from_secs(45);

/// Bir girdi: (label, percent, detail), hepsi metin (Python `{"label","percent","detail"}`).
pub type Entry = (String, String, String);

pub struct Reader<'a> {
    pub argv: Vec<String>,
    pub parse: &'a dyn Fn(&str) -> Option<Vec<Entry>>,
    pub auth_missing: &'a dyn Fn(&str) -> bool,
    pub strip_ansi: &'a dyn Fn(&str) -> String,
}

#[derive(Debug, PartialEq)]
pub struct Captured {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// `subprocess.run(argv, capture_output, text, timeout, env, cwd, stdin=DEVNULL)`. Başlatılamazsa `Err` (Python `OSError`).
pub fn run_capture(
    argv: &[String],
    timeout: Duration,
    cwd: &Path,
) -> Result<Captured, std::io::Error> {
    let (prog, args) = argv
        .split_first()
        .ok_or_else(|| std::io::Error::other("argv boş"))?;
    let mut cmd = Command::new(prog);
    cmd.args(args).current_dir(cwd).env_clear();
    for (k, v) in std::env::vars_os() {
        if let Some(ks) = k.to_str() {
            if !(ks.starts_with("CLAUDE_CODE") || ks.starts_with("CLAUDECODE")) {
                cmd.env(k, v);
            }
        }
    }
    let out = spawn_wait(cmd, timeout)?;
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    Ok(Captured {
        code: out.code,
        stdout: text(out.stdout),
        stderr: text(out.stderr),
        timed_out: out.timed_out,
    })
}

pub(crate) struct Raw {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
}

/// Çıktıyı arka planda biriktirir; EOF'ta kanalın göndericisi düşer.
fn drain(src: Option<impl Read + Send + 'static>) -> (Arc<Mutex<Vec<u8>>>, Receiver<()>) {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let (done, eof) = channel::<()>();
    let sink = Arc::clone(&buf);
    std::thread::spawn(move || {
        let _done = done;
        let Some(mut src) = src else {
            return;
        };
        let mut chunk = [0u8; 8192];
        loop {
            match src.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => sink
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });
    (buf, eof)
}

/// Hazır komutu stdin boş, çıktılar yakalanarak koşar; süre dolunca KENDİ çocuğunu öldürür. U3 tmux çağrıları da bunu kullanır.
/// Süre, boruyu açık tutan bir torun süreçte de geçerli (Python `communicate` gibi `timed_out`; torun beklenmez).
pub(crate) fn spawn_wait(mut cmd: Command, timeout: Duration) -> Result<Raw, std::io::Error> {
    let mut ch = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let out = drain(ch.stdout.take());
    let err = drain(ch.stderr.take());
    let t0 = Instant::now();
    let (mut code, mut timed_out) = loop {
        match ch.try_wait()? {
            Some(st) => break (st.code(), false),
            None if t0.elapsed() >= timeout => {
                // Kendi çocuğumuz (Python `subprocess.run` zaman aşımında aynısını yapar).
                #[allow(clippy::disallowed_methods)]
                let _ = ch.kill();
                let _ = ch.wait();
                break (None, true);
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let take = |(buf, eof): (Arc<Mutex<Vec<u8>>>, Receiver<()>), timed_out: &mut bool| {
        let left = if *timed_out {
            Duration::from_millis(100)
        } else {
            timeout.saturating_sub(t0.elapsed())
        };
        if eof.recv_timeout(left) == Err(RecvTimeoutError::Timeout) {
            *timed_out = true;
        }
        let bytes = buf.lock().unwrap_or_else(PoisonError::into_inner).clone();
        bytes
    };
    let stdout = take(out, &mut timed_out);
    let stderr = take(err, &mut timed_out);
    if timed_out {
        code = None;
    }
    Ok(Raw {
        code,
        stdout,
        stderr,
        timed_out,
    })
}

fn auth_row(r: &Reader, outputs: &[&str]) -> Option<Json> {
    (r.auth_missing)(&outputs.join("\n")).then(|| {
        let mut m = Map::new();
        m.insert("available".into(), Json::Bool(false));
        m.insert("reason".into(), Json::Str("auth_required".into()));
        Json::Object(m)
    })
}

/// Python `_usage_fresh` karar mantığı (süreç çıktısından satıra). `None` = çağıran öteki yola düşer.
pub fn decide(r: &Reader, run: Result<Captured, std::io::Error>) -> Option<Json> {
    let c = run.ok()?;
    if c.timed_out {
        return auth_row(r, &[&c.stdout, &c.stderr]);
    }
    let ok = c.code == Some(0);
    let entries = if ok {
        (r.parse)(&(r.strip_ansi)(&c.stdout)).filter(|e| !e.is_empty())
    } else {
        None
    };
    let Some(entries) = entries else {
        return if ok {
            None
        } else {
            auth_row(r, &[&c.stdout, &c.stderr])
        };
    };
    Some(entries_row("fresh", entries))
}

/// `{"available": true, "checked_via": via, "entries": [..]}`.
pub(crate) fn entries_row(via: &str, entries: Vec<Entry>) -> Json {
    let list = entries
        .into_iter()
        .map(|(l, p, d)| {
            let mut m = Map::new();
            m.insert("label".into(), Json::Str(l));
            m.insert("percent".into(), Json::Str(p));
            m.insert("detail".into(), Json::Str(d));
            Json::Object(m)
        })
        .collect();
    let mut m = Map::new();
    m.insert("available".into(), Json::Bool(true));
    m.insert("checked_via".into(), Json::Str(via.into()));
    m.insert("entries".into(), Json::Array(list));
    Json::Object(m)
}

/// Python `_prune_usage_transcripts(since, base)`: `since` sonrası, küçük (<= 20 KiB), yalnız `/usage` yerel komutunu içeren (asistan turu olmayan)
/// `.jsonl` dosyalarını siler. Silinen sayı; hiç fırlatmaz (okunamayan dosya atlanır).
pub fn prune_transcripts(base: &Path, since: f64) -> usize {
    let Ok(rd) = std::fs::read_dir(base) else {
        return 0;
    };
    let mut n = 0;
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
            continue;
        }
        let Ok(md) = std::fs::metadata(&path) else {
            continue;
        };
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64());
        if mtime < since || md.len() > 20 * 1024 {
            continue;
        }
        let Ok(txt) = std::fs::read_to_string(&path) else {
            continue;
        };
        if txt.contains("<command-name>/usage</command-name>")
            && !txt.contains("\"type\":\"assistant\"")
            && !txt.contains("\"role\":\"assistant\"")
            && std::fs::remove_file(&path).is_ok()
        {
            n += 1;
        }
    }
    n
}

/// Python `_usage_fresh(provider)`: koş, karar ver; `claude*` ikilisinde transkript temizliği (`transcripts` = `~/.claude/projects/-tmp`).
pub fn read(r: &Reader, timeout: Duration, transcripts: &Path, now: f64) -> Option<Json> {
    if r.argv.is_empty() {
        return None;
    }
    let started = now - 2.0;
    let out = run_capture(&r.argv, timeout, Path::new("/tmp"));
    if Path::new(&r.argv[0])
        .file_name()
        .and_then(|f| f.to_str())
        .is_some_and(|f| f.starts_with("claude"))
    {
        prune_transcripts(transcripts, started);
    }
    decide(r, out)
}
