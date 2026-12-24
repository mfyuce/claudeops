//! Katılımcıya enjekte edilen istemler (`web_orch._build_*_dispatch`, `_inline_or_file`, `_write_private`): gövde
//! `INLINE_LIMIT_CHARS`'ı aşarsa TAMAMI koşu dizinine 0600 dosya olarak yazılır, enjekte edilen metin kısaltılmış baş +
//! işaretçi + sözleşme kuyruğudur. Uzak katılımcı o dosyayı okuyamaz: ona tam metin gider ([`deliverable`]). Bağ yok.

use cops_orch_core as orch;
use cops_orch_store::OrchStore;
use cops_state::pycompat::{prefix_chars, strip};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

pub const INLINE_LIMIT_CHARS: usize = 4000;
pub const INLINE_HEAD_CHARS: usize = 2000;

/// `_TOO_LONG_REMOTE`.
pub const TOO_LONG_REMOTE: &str = "prompt too long for a remote participant with this CLI (it cannot read the local run file); not sent";

/// `_Dispatch`: yerel pane'e gidecek (gerekirse dosya işaretçili) `text` ve tam metin `full`.
#[derive(Debug, Clone, PartialEq)]
pub struct Dispatch {
    pub text: String,
    pub full: String,
}

impl Dispatch {
    /// Kısaltılmamış istem: iki metin aynı.
    pub fn inline(text: &str) -> Dispatch {
        Dispatch {
            text: text.to_string(),
            full: text.to_string(),
        }
    }
}

/// `_deliverable`: `host`taki katılımcıya gidecek metin. Uzakta tam metin satır içi gider; sınırı aşıyorsa yalnız claude'a,
/// diğerlerine `None` (gönderilmez).
pub fn deliverable<'a>(host: &str, cli: &str, prompt: &'a Dispatch) -> Option<&'a str> {
    if host == "local" {
        return Some(&prompt.text);
    }
    if char_len(&prompt.full) > INLINE_LIMIT_CHARS && cli != "claude" {
        return None;
    }
    Some(&prompt.full)
}

/// `_write_private`: her zaman 0600; geçici dosya `O_EXCL|O_NOFOLLOW` + `rename` (hedefteki symlink izlenmez, yerini alır).
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let rnd = (u64::from(nanos) ^ (N.fetch_add(1, Ordering::Relaxed) << 20)) & 0xffff_ffff;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}-{rnd:08x}.tmp", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    let res = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(&tmp)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(text.as_bytes())?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// `_inline_or_file`.
pub fn inline_or_file(
    store: &OrchStore<'_>,
    run_id: &str,
    full_prompt: &str,
    head_source: &str,
    contract_tail: &str,
    filename: &str,
) -> Result<Dispatch, String> {
    if char_len(full_prompt) <= INLINE_LIMIT_CHARS {
        return Ok(Dispatch::inline(full_prompt));
    }
    let d = store.run_dir(run_id)?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let fpath = d.join(filename);
    write_private(&fpath, full_prompt).map_err(|e| e.to_string())?;
    let head = prefix_chars(strip(head_source), INLINE_HEAD_CHARS);
    let text = format!(
        "{head}\n\n[... truncated for delivery size (a large paste has been observed to crash one of this fleet's CLIs) — the complete text is at {}, read it if you need the rest before answering ...]\n\n{contract_tail}",
        fpath.display()
    );
    Ok(Dispatch {
        text,
        full: full_prompt.to_string(),
    })
}

pub fn build_dispatch_prompt(
    store: &OrchStore<'_>,
    run_id: &str,
    task: &str,
    verdict_hint: &str,
) -> Result<Dispatch, String> {
    let full = orch::build_worker_prompt(task, verdict_hint);
    inline_or_file(
        store,
        run_id,
        &full,
        task,
        &orch::verdict_contract(),
        "task.md",
    )
}

pub fn build_brief_dispatch(
    store: &OrchStore<'_>,
    run_id: &str,
    task: &str,
) -> Result<Dispatch, String> {
    let full = orch::build_brief_prompt(task);
    inline_or_file(
        store,
        run_id,
        &full,
        task,
        &orch::brief_contract(),
        "brief_task.md",
    )
}

/// Decider: kısaltılan şey `task` değil `bundle`; `task` tek başına sınırı aşıyorsa istemin tamamı `decider_prompt.md`ye.
pub fn build_decider_dispatch(
    store: &OrchStore<'_>,
    run_id: &str,
    task: &str,
    verdict_hint: &str,
    bundle: &str,
) -> Result<Dispatch, String> {
    let full = orch::build_decider_prompt(task, verdict_hint, bundle);
    if char_len(&full) <= INLINE_LIMIT_CHARS {
        return Ok(Dispatch::inline(&full));
    }
    let d = store.run_dir(run_id)?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let fpath = d.join("decider_bundle.md");
    write_private(&fpath, bundle).map_err(|e| e.to_string())?;
    let hint = if strip(verdict_hint).is_empty() {
        String::new()
    } else {
        format!("\n\nVerdict format hint: {}", strip(verdict_hint))
    };
    let text = format!(
        "You are the decider for a team task. Task:\n{}{hint}\n\n[... worker answers too large to inline (a large paste has been observed to crash one of this fleet's CLIs) — read them from {} before answering ...]\n\n{}",
        strip(task),
        fpath.display(),
        orch::verdict_contract()
    );
    if char_len(&text) > INLINE_LIMIT_CHARS {
        // görev metninin kendisi uzun: tamamı tek dosyada
        return inline_or_file(
            store,
            run_id,
            &full,
            task,
            &orch::verdict_contract(),
            "decider_prompt.md",
        );
    }
    Ok(Dispatch { text, full })
}
