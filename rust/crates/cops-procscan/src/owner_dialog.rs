//! `owner_dialog.py` + `handover.open_dialog_reason`: oturuma tuş basılırsa bir diyaloğa gidecek mi.
//! İki bağımsız sinyal: sürecin kendi kaydı (`sessions/<pid>.json` `status == "waiting"`, her tür bekleme) ve transkriptteki
//! cevapsız `AskUserQuestion`/`ExitPlanMode` çağrısı. Yalnız claude. Salt okuma.
//!
//! Python'dan KASITLI fark (bkz. [`crate::transcript::jsonl_path_for`], TBD#365): `sid` yoksa Python cwd'deki en yeni
//! transkripte düşer; burada transkript sinyali atlanır (yalnız süreç kaydı kalır). Ortak cwd'de kardeş oturumun
//! transkriptini okumak yanlış "diyalog açık" (ya da yanlış "yok") verirdi.
use crate::py;
use crate::Config;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// `paths._SESSION_RECORD_MAX_BYTES`.
pub const SESSION_RECORD_MAX_BYTES: u64 = 1024 * 1024;
/// `bg_work.TRANSCRIPT_TAIL_BYTES`.
pub const TRANSCRIPT_TAIL_BYTES: u64 = 8 * 1024 * 1024;
const DIALOG_TOOLS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// `paths._read_session_record`: yalnız sınırı aşmayan normal dosya (FIFO açılışta bloklamaz), UTF-8.
fn read_record(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let md = f.metadata().ok()?;
    if !md.is_file() {
        return None;
    }
    let mut raw = Vec::new();
    (&mut f).take(SESSION_RECORD_MAX_BYTES + 1).read_to_end(&mut raw).ok()?;
    (raw.len() as u64 <= SESSION_RECORD_MAX_BYTES).then_some(raw)
}

/// `session_waiting`: (`waitingFor` (boşsa "waiting"; beklemiyor/okunamıyor = ""), bekleyişin başlangıcı = `statusUpdatedAt`/1000;
/// yok/sonlu değil/<=0 = 0).
pub fn session_waiting(cfg: &Config, pid: u32) -> (String, f64) {
    let none = (String::new(), 0.0);
    let Some(raw) = read_record(&cfg.claude_dir.join("sessions").join(format!("{pid}.json"))) else {
        return none;
    };
    let Some(Value::Object(d)) = py::json(&raw) else {
        return none;
    };
    // `d.get("pid") != int(pid)`: Python `==` bool/float/int'i eşit sayar
    let same = match d.get("pid") {
        Some(Value::Number(n)) => n.as_i64() == Some(i64::from(pid)) || n.as_f64() == Some(f64::from(pid)),
        Some(Value::Bool(b)) => i64::from(*b) == i64::from(pid),
        _ => false,
    };
    if !same || d.get("status").and_then(Value::as_str) != Some("waiting") {
        return none;
    }
    let what = match d.get("waitingFor") {
        Some(v) if py::truthy(v) => py::to_str(v),
        _ => "waiting".to_string(),
    };
    let since = d
        .get("statusUpdatedAt")
        .and_then(Value::as_f64)
        .map(|ms| ms / 1000.0)
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(0.0);
    (what, since)
}

/// `session_waiting_for`: pencere girdi bekliyorsa `waitingFor` (boşsa "waiting"), değilse/okunamazsa "".
pub fn session_waiting_for(cfg: &Config, pid: u32) -> String {
    session_waiting(cfg, pid).0
}

/// `owner_dialog_state`: transkrettki cevapsız diyalog çağrısı var mı (son kullanıcı girdisi zamanı bu çağrıda gerekmez).
pub fn dialog_pending<'a>(lines: impl IntoIterator<Item = &'a str>) -> bool {
    let mut pending: HashMap<String, String> = HashMap::new(); // tool_use_id -> ileti kimliği
    for ln in lines {
        let Some(Value::Object(o)) = py::json(ln.as_bytes()) else {
            continue;
        };
        let kind = o.get("type").and_then(Value::as_str);
        if !matches!(kind, Some("assistant" | "user")) || o.get("isSidechain").is_some_and(py::truthy) {
            continue;
        }
        let msg = o.get("message").and_then(Value::as_object);
        let blocks: &[Value] = msg
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice);
        if kind == Some("assistant") {
            let mid = msg
                .and_then(|m| m.get("id"))
                .filter(|v| py::truthy(v))
                .map(py::to_str)
                .unwrap_or_default();
            pending.retain(|_, m| *m == mid);
            for b in blocks {
                let Some(b) = b.as_object() else { continue };
                if b.get("type").and_then(Value::as_str) == Some("tool_use")
                    && b.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| DIALOG_TOOLS.contains(&n))
                {
                    if let Some(id) = b.get("id").filter(|v| py::truthy(v)) {
                        pending.insert(py::to_str(id), mid.clone());
                    }
                }
            }
            continue;
        }
        for b in blocks {
            let Some(b) = b.as_object() else { continue };
            if b.get("type").and_then(Value::as_str) == Some("tool_result") {
                if let Some(id) = b.get("tool_use_id") {
                    pending.remove(&py::to_str(id));
                }
            }
        }
        let human = o
            .get("origin")
            .and_then(Value::as_object)
            .and_then(|x| x.get("kind"))
            .and_then(Value::as_str)
            == Some("human");
        if human && !o.get("isMeta").is_some_and(py::truthy) {
            pending.clear();
        }
    }
    !pending.is_empty()
}

/// `bg_work.tail_lines`: dosyanın son [`TRANSCRIPT_TAIL_BYTES`] baytının satırları; okunamazsa boş.
fn tail_lines(path: &Path) -> Vec<String> {
    let go = || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(path)?;
        let size = f.seek(SeekFrom::End(0))?;
        f.seek(SeekFrom::Start(size.saturating_sub(TRANSCRIPT_TAIL_BYTES)))?;
        let mut v = Vec::new();
        f.read_to_end(&mut v)?;
        Ok(v)
    };
    match go() {
        Ok(v) => String::from_utf8_lossy(&v).split('\n').map(str::to_string).collect(),
        Err(_) => Vec::new(),
    }
}

/// `handover.open_dialog_reason`: `session:<waitingFor>`, `transcript` ya da "" (diyalog yok / claude değil).
pub fn open_dialog_reason(cfg: &Config, cli: &str, cwd: &str, sid: Option<&str>, pid: u32) -> String {
    reason(cfg, cli, cwd, sid, pid, false)
}

/// `open_dialog_reason(..., strict=True)`: transkript var ama açılamıyorsa `""` yerine `unreadable`. Tuş basacak çağıran
/// bunu kullanır (kapalı tarafa düşer).
pub fn open_dialog_reason_strict(cfg: &Config, cli: &str, cwd: &str, sid: Option<&str>, pid: u32) -> String {
    reason(cfg, cli, cwd, sid, pid, true)
}

fn reason(cfg: &Config, cli: &str, cwd: &str, sid: Option<&str>, pid: u32, strict: bool) -> String {
    if cli != "claude" {
        return String::new();
    }
    let waiting = session_waiting_for(cfg, pid);
    if !waiting.is_empty() {
        return format!("session:{waiting}");
    }
    match crate::transcript::jsonl_path_for(cfg, cwd, sid) {
        Some(p) => {
            // `tail_lines` okuma hatasını yutar: açılamayan dosya burada görünsün
            if strict && p.is_file() && std::fs::File::open(&p).is_err() {
                return "unreadable".into();
            }
            let lines = tail_lines(&p);
            if dialog_pending(lines.iter().map(String::as_str)) {
                "transcript".into()
            } else {
                String::new()
            }
        }
        None => String::new(),
    }
}

/// Python `open_dialog_reason(strict=True)`: var olan transkript açılamıyorsa "" yerine "unreadable" (tuş basacak çağıran
/// kapalı tarafa düşsün).
pub fn open_dialog_reason_strict(cfg: &Config, cli: &str, cwd: &str, sid: Option<&str>, pid: u32) -> String {
    let found = open_dialog_reason(cfg, cli, cwd, sid, pid);
    if !found.is_empty() || cli != "claude" {
        return found;
    }
    match crate::transcript::jsonl_path_for(cfg, cwd, sid) {
        Some(p) if p.is_file() && std::fs::File::open(&p).is_err() => "unreadable".into(),
        _ => found,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(dir: &Path) -> Config {
        Config::for_dirs(dir, dir)
    }

    #[test]
    fn pending_dialog_until_answered_or_human_types() {
        let ask =
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","name":"AskUserQuestion","id":"t1"}]}}"#;
        let ans = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}"#;
        let human = r#"{"type":"user","origin":{"kind":"human"},"message":{"content":"x"}}"#;
        let next = r#"{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"x"}]}}"#;
        let side = r#"{"type":"assistant","isSidechain":true,"message":{"id":"m9","content":[{"type":"tool_use","name":"ExitPlanMode","id":"t9"}]}}"#;
        assert!(dialog_pending([ask]));
        assert!(!dialog_pending([ask, ans]));
        assert!(!dialog_pending([ask, human]));
        assert!(!dialog_pending([ask, next]), "sonraki tur eski çağrıyı kapatır");
        assert!(!dialog_pending([side]));
        assert!(!dialog_pending(["", "bozuk{", "[]"]));
        let meta = r#"{"type":"user","origin":{"kind":"human"},"isMeta":true,"message":{"content":"x"}}"#;
        assert!(dialog_pending([ask, meta]));
    }

    #[test]
    fn waiting_record_and_transcript_signals() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".claude/sessions")).unwrap();
        let c = cfg(d.path());
        assert_eq!(open_dialog_reason(&c, "codex", "/w", Some("s"), 7), "");
        std::fs::write(
            d.path().join(".claude/sessions/7.json"),
            r#"{"pid":7,"status":"waiting","waitingFor":"input needed"}"#,
        )
        .unwrap();
        assert_eq!(open_dialog_reason(&c, "claude", "/w", Some("s"), 7), "session:input needed");
        std::fs::write(d.path().join(".claude/sessions/7.json"), r#"{"pid":7,"status":"waiting"}"#).unwrap();
        assert_eq!(session_waiting_for(&c, 7), "waiting");
        std::fs::write(d.path().join(".claude/sessions/7.json"), r#"{"pid":8,"status":"waiting"}"#).unwrap();
        assert_eq!(session_waiting_for(&c, 7), "", "başka pid'in kaydı");
        std::fs::write(d.path().join(".claude/sessions/7.json"), r#"{"pid":7,"status":"idle"}"#).unwrap();
        // transkript
        let proj = d.path().join(".claude/projects").join(crate::transcript::encode_cwd("/w"));
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(
            proj.join("s.jsonl"),
            "{\"type\":\"assistant\",\"message\":{\"id\":\"m\",\"content\":[{\"type\":\"tool_use\",\"name\":\"ExitPlanMode\",\"id\":\"p\"}]}}\n",
        )
        .unwrap();
        assert_eq!(open_dialog_reason(&c, "claude", "/w", Some("s"), 7), "transcript");
        assert_eq!(open_dialog_reason_strict(&c, "claude", "/w", Some("s"), 7), "transcript");
        use std::os::unix::fs::PermissionsExt;
        let f = proj.join("s.jsonl");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
        // root her dosyayı açar: o durumda bu iki denetim anlamsız
        if std::fs::File::open(&f).is_err() {
            assert_eq!(open_dialog_reason(&c, "claude", "/w", Some("s"), 7), "");
            assert_eq!(open_dialog_reason_strict(&c, "claude", "/w", Some("s"), 7), "unreadable");
        }
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            open_dialog_reason(&c, "claude", "/w", None, 7),
            "",
            "sid yok: transkript atlanır"
        );
    }
}
