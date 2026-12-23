//! C8d G8a: beyin çalışma alanı işleri (`web_steward.py` `ensure_workspace`, `_brain_close_note`, `_verify_brain_mcp` + `steward.read_brain_mcp`,
//! `steward_ask.decisions_section`). Hepsi dosya işi; saat/uyku/persona kaynağı çağırandan gelir (sahte saatle sınanır). Anahtar KAPALI:
//! canlı bağ yok (G8d `brain_start` bağlar). Python kehanetli parite: `parity/brainws_golden.py` + `tests/brainws_parity.rs`.
//!
//! Bilinçli farklar: `CLAUDE.md` UTF-8 değilse Python `UnicodeDecodeError` fırlatır (OSError değil, yayılır); burada `Err` döner.
//! `brain_mcp.json` değeri `i64`e sığmayan tam sayı ise Python `float()` (taşarsa `OverflowError`, yakalanmaz); burada sıfırlanır.
use cops_state::Json;
use cops_steward_core::{prompts, pyc};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// py `steward_ask.DECISIONS_MAX_CHARS`.
pub const DECISIONS_MAX_CHARS: usize = 8000;

/// py `steward_ask.decisions_section(lang)`: dosya yok/okunamaz/boşsa "". Uzun dosyanın SONU (yeni kararlar) tutulur, kesildiği
/// yazılır (P5-14).
pub fn decisions_section(path: &Path, lang: &str) -> String {
    let Ok(buf) = std::fs::read(path) else {
        return String::new();
    };
    let text = pyc::universal_newlines(&String::from_utf8_lossy(&buf));
    let mut body = pyc::strip(&text).to_string();
    if body.is_empty() {
        return String::new();
    }
    if pyc::len(&body) > DECISIONS_MAX_CHARS {
        let tail = pyc::tail(&body, DECISIONS_MAX_CHARS);
        let kept = match pyc::strip(tail.split_once('\n').map_or("", |(_, rest)| rest)) {
            "" => tail, // tek uzun satır
            rest => rest,
        };
        let note = if lang == "en" {
            format!("(older part cut, full file: {})", path.display())
        } else {
            format!("(eski kısım kesildi, tamamı: {})", path.display())
        };
        body = format!("{note}\n{kept}");
    }
    let title = if lang == "en" {
        "## Owner's standing decisions"
    } else {
        "## Sahibin güncel kalıcı kararları (owner_decisions.md)"
    };
    format!("\n{title}\n{body}\n")
}

/// `ensure_workspace` girdileri (ayar/belge okumaları çağırandadır).
pub struct WorkspaceIn<'a> {
    pub workspace: &'a Path,
    pub sid: &'a str,
    pub label: &'a str,
    pub lang: &'a str,
    pub role: &'a str,
    /// `settings.steward_persona_text` (`str(... or "")`).
    pub shared_persona: &'a str,
    /// `cfg.persona_text` (yalnız default dışı kimlikte okunur).
    pub own_persona: &'a str,
    /// Paketlenmiş `data/steward.md` içeriği (okunamazsa `None`).
    pub bundled: &'a dyn Fn() -> Option<String>,
    /// Kimliğin projelerinden biri uzak host'ta mı.
    pub has_remote: bool,
    /// `owner_decisions.md` yolu (default kimliğin kökü).
    pub decisions_file: &'a Path,
}

/// py `ensure_workspace`: `CLAUDE.md` yolu; aynı içerik varsa yeniden yazmaz.
pub fn ensure_workspace(i: &WorkspaceIn) -> io::Result<PathBuf> {
    std::fs::create_dir_all(i.workspace)?;
    let persona_src = if i.sid == "default" || i.own_persona.is_empty() {
        i.shared_persona
    } else {
        i.own_persona
    };
    let persona = prompts::persona_text(persona_src, i.bundled);
    let mut text =
        prompts::build_workspace_claude_md(&persona, i.lang, i.sid, i.label, i.has_remote, i.role);
    text.push_str(&decisions_section(i.decisions_file, i.lang));
    let path = i.workspace.join("CLAUDE.md");
    if let Ok(b) = std::fs::read(&path) {
        let s = String::from_utf8(b).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if pyc::universal_newlines(&s) == text {
            return Ok(path);
        }
    }
    std::fs::write(&path, text.as_bytes())?;
    Ok(path)
}

/// py `_brain_close_note`: `NOTLAR.md` sonuna belirlenimli kapanış bloğu; asla fırlatmaz. `ho_pending`: durumdaki `ho_pending` anahtarları
/// (sıralanır), `open_questions`: `status == "open"` soru sayısı, `now`: epoch (yerel saat `%Y-%m-%d %H:%M`).
pub fn brain_close_note(
    workspace: &Path,
    open_questions: usize,
    ho_pending: &[String],
    now: f64,
) -> bool {
    let mut keys: Vec<&String> = ho_pending.iter().collect();
    keys.sort();
    let list = keys
        .iter()
        .map(|k| pyc::repr_str(k))
        .collect::<Vec<_>>()
        .join(", ");
    let when = pyc::localtime(now).format("%Y-%m-%d %H:%M");
    let lines = [
        format!("\n## Kapanış notu {when} (motor yazdı, model turu yok)"),
        format!("- açık soru sayısı: {open_questions}; ho bekleyen: [{list}]"),
        "- yeni açılışta durumu `steward_*` araçlarıyla taze oku; bu not yalnız izdir.".to_string(),
    ];
    let go = || -> io::Result<()> {
        std::fs::create_dir_all(workspace)?;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(workspace.join("NOTLAR.md"))?;
        f.write_all((lines.join("\n") + "\n").as_bytes())
    };
    go().is_ok()
}

/// py `steward.read_brain_mcp`: `(connected_at, call_at)`; okuma/ayrıştırma hatası ya da nesne olmayan belge = `(0.0, 0.0)`.
pub fn read_brain_mcp(path: &Path) -> (f64, f64) {
    let float_of = |v: Option<&Json>| -> Option<f64> {
        let v = match v {
            None => return Some(0.0),
            Some(v) => v,
        };
        if !v.truthy() {
            return Some(0.0); // `x or 0.0`
        }
        match v {
            Json::Bool(b) => Some(f64::from(u8::from(*b))),
            Json::Int(i) => Some(*i as f64),
            Json::BigInt(s) => s.parse::<f64>().ok().filter(|f| f.is_finite()),
            Json::Float(f) => Some(*f),
            Json::Str(s) => pyc::to_float(&serde_json::Value::String(s.clone())),
            _ => None, // dolu liste/nesne: TypeError
        }
    };
    let zero = (0.0, 0.0);
    let Ok(bytes) = std::fs::read(path) else {
        return zero;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return zero;
    };
    let Ok(Json::Object(m)) = Json::parse(&text) else {
        return zero;
    };
    match (float_of(m.get("connected_at")), float_of(m.get("call_at"))) {
        (Some(a), Some(b)) => (a, b),
        _ => zero,
    }
}

/// py `_verify_brain_mcp`: açılıştan (`since`) sonra MCP `initialize` alındı mı. `check` kapalıysa true; `wait_seconds` (negatif = 0) kadar
/// 1 sn aralıkla bekler. `read` = `read_brain_mcp`, `now`/`sleep` enjekte.
pub fn verify_brain_mcp(
    check: bool,
    wait_seconds: i64,
    since: f64,
    read: &mut dyn FnMut() -> (f64, f64),
    now: &mut dyn FnMut() -> f64,
    sleep: &mut dyn FnMut(f64),
) -> bool {
    if !check {
        return true;
    }
    let deadline = now() + wait_seconds.max(0) as f64;
    loop {
        if read().0 >= since {
            return true;
        }
        if now() >= deadline {
            return false;
        }
        sleep(1.0);
    }
}

/// py `steward.touch_brain_mcp(sid, kind, now)`: MCP sunucusunun nabzı (`connect` = initialize, `call` = tools/call; başka kind `call_at` yazar).
/// `connected_at`/`call_at` dosyasını (`root/brain_mcp.json`, `indent=2`) yeniden yazar; HİÇ hata fırlatmaz. `call`da bağlanma
/// zamanı yoksa (0) aynı an yazılır. Dosya izni Python `atomic_write_json` gibi umask varsayılanı.
pub fn touch_brain_mcp(root: &Path, file: &Path, kind: &str, now: f64) {
    let (conn, call) = read_brain_mcp(file);
    let (mut conn, mut call) = (conn, call);
    if kind == "connect" {
        conn = now;
    } else {
        call = now;
    }
    if kind == "call" && conn == 0.0 {
        conn = now;
    }
    let mut m = cops_state::Map::new();
    m.insert("connected_at".into(), Json::Float(conn));
    m.insert("call_at".into(), Json::Float(call));
    let body = Json::Object(m).to_indented();
    let go = || -> io::Result<()> {
        std::fs::create_dir_all(root)?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(&tmp, body.as_bytes())?;
        std::fs::rename(&tmp, file)
    };
    let _ = go();
}
