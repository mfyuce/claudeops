//! C8d dilim 16: `question_detail.py` (`auto_detail`): detaysız açık sahip sorusuna ucuz modelle (Haiku) otomatik "Detay".
//! Aynı soru (metin+seçenek) için TEK üretim, sonuç (başarısız deneme de) önbellekte (`question_detail_cache.json`, Python ile
//! ORTAK dosya, anlamsal uyum), günlük tavan 20, her hata sessizce detaysız. Çalıştırıcı enjekte edilir; gerçeği `claude -p`.
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MODEL: &str = "claude-haiku-4-5-20251001";
pub const DAILY_CAP: i64 = 20;
pub const TIMEOUT_SECS: u64 = 90;
pub const MAX_DETAIL: usize = 3000;
static LOCK: Mutex<()> = Mutex::new(());

const PROMPT_HEAD: &str = "Aşağıdaki değnekçi sorusunu sahibe, bağlamı hatırlamadığını varsayarak, düz Türkçeyle ve KISA Markdown ile açıkla. Başlıklar: **Durum** (ne oluyor, neden soruluyor), **Seçenekler** (her birinin sonucu/bedeli; seçenek yoksa makul yollar), **Öneri** (tek öneri + gerekçe). Jargon/kısaltmaları aç. Soruda olmayan olgu UYDURMA; bilmediğini 'soruda belirtilmemiş' de. En çok 250 kelime. Yalnız Markdown gövdesini yaz.\n\n";

/// py `_key`: `sha1(text + "\0" + "|".join(options))[:16]`.
pub fn key(text: &str, options: &[String]) -> String {
    let raw = format!("{text}\x00{}", options.join("|"));
    cops_steward_core::pyc::sha1_hex(raw.as_bytes())[..16].to_string()
}

/// py `_PROMPT.format(...)`.
pub fn prompt(project: &str, text: &str, options: &[String]) -> String {
    let project = if project.is_empty() {
        "degnekci"
    } else {
        project
    };
    let opts = if options.is_empty() {
        "(yok, serbest metin)".to_string()
    } else {
        options.join("; ")
    };
    format!("{PROMPT_HEAD}Proje: {project}\nSoru: {text}\nSeçenekler: {opts}\n")
}

fn read(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .unwrap_or_default()
}

fn write(path: &Path, d: &Map<String, Value>) {
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&tmp, Value::Object(d.clone()).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// py `generate_detail`: "" = yok. Önbellekte varsa çalıştırıcı çağrılmaz; tavan dolduysa ya da hata olursa "".
pub fn generate_detail(
    text: &str,
    project: &str,
    options: &[String],
    runner: &dyn Fn(&str) -> Result<String, String>,
    cache_path: &Path,
    daily_cap: i64,
    now: f64,
) -> String {
    let k = key(text, options);
    let day = ((now / 86400.0).floor() as i64).to_string();
    {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut d = read(cache_path);
        if let Some(ent) = d.get("entries").and_then(|e| e.get(&k)) {
            return ent
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }
        let used = d
            .get("days")
            .and_then(|m| m.get(&day))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if used >= daily_cap {
            return String::new();
        }
        d.insert("days".into(), json!({ day.clone(): used + 1 })); // deneme ÖNCE sayılır
        write(cache_path, &d);
    }
    let detail: String = match runner(&prompt(project, text, options)) {
        Ok(out) => out.trim().chars().take(MAX_DETAIL).collect(),
        Err(_) => String::new(),
    };
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut d = read(cache_path);
    let mut entries = match d.remove("entries") {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    entries.insert(k, json!({"detail": detail, "at": now}));
    d.insert("entries".into(), Value::Object(entries));
    write(cache_path, &d);
    detail
}

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
}

/// Çalıştırıcı: istem -> çıktı.
pub type Runner = std::sync::Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// py `_claude_runner`: `claude -p <istem> --model <haiku>` (varsa `nice -n 19` + `ionice -c3`), 90 sn zaman aşımı.
// `Child::kill`: yalnız bu işlevin kendi başlattığı `claude -p` çocuğu, zaman aşımında (PID/süreç ağacı taraması YOK).
#[allow(clippy::disallowed_methods)]
pub fn claude_runner(prompt: &str) -> Result<String, String> {
    let mut argv: Vec<String> = vec![
        "claude".into(),
        "-p".into(),
        prompt.into(),
        "--model".into(),
        MODEL.into(),
    ];
    for pre in [vec!["ionice", "-c3"], vec!["nice", "-n", "19"]] {
        if on_path(pre[0]) {
            let mut v: Vec<String> = pre.iter().map(|s| s.to_string()).collect();
            v.extend(argv);
            argv = v;
        }
    }
    let mut child = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .env("OMP_NUM_THREADS", "4")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null()) // okunmayan stderr borusu dolunca çocuk yazmada kilitlenirdi
        .spawn()
        .map_err(|e| e.to_string())?;
    // stdout beklerken boşaltılır (64 KB'yi aşan çıktı da kilitlemez)
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut pipe) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut pipe, &mut buf);
            let _ = tx.send(buf);
        });
    }
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if start.elapsed() > Duration::from_secs(TIMEOUT_SECS) => {
                let _ = child.kill(); // yalnız kendi çocuğumuz
                let _ = child.wait();
                return Err("timeout".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    };
    if !status.success() {
        return Err(format!("claude: {status}"));
    }
    let out = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}
