//! C7 dilim 15: `chat_remote.pull` (uzak host sohbet arşivi çekme) saf mantığı Rust'ta: pack komutu, kendi geçici dosyalarını silme,
//! `.done`/`.fail` bekleme, parçaları indirip birleştirme. Aktarım [`Transport`] arkasında: GERÇEK panel HTTP aktarımı BU modülde YOK
//! (loopback istemcisi CLI-2 D ile birlikte, `cops_proxy::upstream_guard` üzerinden); `LocalDump` aktarım fabrikası verilmedikçe
//! `remote_pull` [`Unsupported`] kalır. Python karşılığı `py/claudeops/chat_remote.py`; parite `tests/chat_pull.rs` (betikli sahte aktarım).
use crate::chat_backup_run::PullResult;
use cops_tmux::shell_quote;
use std::io::{Read, Write};

/// Python `Transport` Protocol'ü. Hata dizgesi Python'daki `f"{type}: {msg}"` metnidir (çağıran biçimler).
pub trait Transport {
    fn send(&self, cmd: &str) -> Result<(), String>;
    fn idle(&self) -> Result<bool, String>;
    fn root(&self) -> Result<String, String>;
    fn listing(&self, root: &str) -> Result<Vec<String>, String>;
    /// Bayt sayısı; `dest` indirilen dosyayı alır.
    fn download(&self, root: &str, name: &str, dest: &str) -> Result<u64, String>;
}

pub const PART_MB: u64 = 150;
pub const DEFAULT_PATHS: [&str; 4] = [
    ".claude/projects",
    ".claude/history.jsonl",
    ".codex",
    ".gemini",
];
/// `SECRET_EXCLUDES` + `*.key`, `*.pem` (Python `EXCLUDES`).
pub const EXCLUDES: [&str; 10] = [
    "auth.json",
    "auth.lock",
    "google_accounts.json",
    "oauth_creds.json",
    "*oauth-token*",
    "installation_id",
    "*.credentials*",
    "settings.json",
    "*.key",
    "*.pem",
];

pub struct Names {
    pub tmp: String,
    pub tgz: String,
    pub done: String,
    pub fail: String,
    pub parts: String,
}

fn tag_ok(tag: &str) -> bool {
    (1..=24).contains(&tag.len())
        && tag
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Python `names`; geçersiz etiket/gün = `Err("ValueError: etiket/gün geçersiz")`.
pub fn names(tag: &str, day: &str) -> Result<Names, String> {
    if !tag_ok(tag) || day.len() != 8 || !day.bytes().all(|b| b.is_ascii_digit()) {
        return Err("ValueError: etiket/gün geçersiz".into());
    }
    let base = format!(".chatpull-{tag}-{day}");
    Ok(Names {
        tmp: format!("{base}.tgz.part"),
        tgz: format!("{base}.tgz"),
        done: format!("{base}.done"),
        fail: format!("{base}.fail"),
        parts: format!("{base}.tgz.p"),
    })
}

fn o(outdir: &str, name: &str) -> String {
    if outdir.is_empty() {
        name.to_string()
    } else {
        shell_quote(&format!("{}/{}", outdir.trim_end_matches('/'), name))
    }
}

pub fn pack_command(
    tag: &str,
    day: &str,
    paths: Option<&[String]>,
    outdir: &str,
) -> Result<String, String> {
    let n = names(tag, day)?;
    let default: Vec<String> = DEFAULT_PATHS.iter().map(|s| s.to_string()).collect();
    let ps = paths
        .unwrap_or(&default)
        .iter()
        .map(|p| shell_quote(p))
        .collect::<Vec<_>>()
        .join(" ");
    let ex = EXCLUDES
        .iter()
        .map(|e| format!("--exclude={}", shell_quote(e)))
        .collect::<Vec<_>>()
        .join(" ");
    let inner = format!(
        "umask 077; nice -n 19 ionice -c3 tar czf - {ex} --ignore-failed-read -C ~ {ps} 2>/dev/null | split -b {PART_MB}M -d -a 3 - {}; r=(\"${{PIPESTATUS[@]}}\"); [ \"${{r[0]}}\" -le 1 ] && [ \"${{r[1]}}\" -eq 0 ]",
        o(outdir, &n.parts)
    );
    Ok(format!(
        " bash -c {} && touch {} || touch {}",
        shell_quote(&inner),
        o(outdir, &n.done),
        o(outdir, &n.fail)
    ))
}

pub fn cleanup_command(tag: &str, day: &str, outdir: &str) -> Result<String, String> {
    names(tag, day)?;
    let prefix = if outdir.is_empty() {
        String::new()
    } else {
        format!("{}/", outdir.trim_end_matches('/'))
    } + &format!(".chatpull-{tag}-");
    Ok(format!(" rm -f -- {}*", shell_quote(&prefix)))
}

/// Python `_download_parts`: parçaları sırayla indirip `dest`te birleştirir (atomik `.part` -> rename). Parça boşsa 0.
fn download_parts(
    tx: &dyn Transport,
    root: &str,
    parts: &[String],
    dest: &str,
) -> Result<u64, String> {
    let tmp = format!("{dest}.part");
    if let Some(dir) = std::path::Path::new(dest)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("OSError: {e}"))?;
    }
    let res = (|| -> Result<u64, String> {
        let mut out = std::fs::File::create(&tmp).map_err(|e| format!("OSError: {e}"))?;
        let mut total = 0u64;
        for (i, name) in parts.iter().enumerate() {
            let pdest = format!("{dest}.p{i:03}");
            let r = (|| -> Result<Option<u64>, String> {
                let sz = tx.download(root, name, &pdest)?;
                if sz == 0 {
                    return Ok(None);
                }
                let mut f = std::fs::File::open(&pdest).map_err(|e| format!("OSError: {e}"))?;
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let n = f.read(&mut buf).map_err(|e| format!("OSError: {e}"))?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])
                        .map_err(|e| format!("OSError: {e}"))?;
                }
                Ok(Some(sz))
            })();
            let _ = std::fs::remove_file(&pdest);
            match r? {
                None => return Ok(0),
                Some(sz) => total += sz,
            }
        }
        drop(out);
        std::fs::rename(&tmp, dest).map_err(|e| format!("OSError: {e}"))?;
        Ok(total)
    })();
    let _ = std::fs::remove_file(&tmp);
    res
}

fn fail(msg: &str) -> PullResult {
    PullResult {
        ok: false,
        skipped: false,
        msg: msg.into(),
    }
}

/// Python `pull`: asla hata vermez. `sleep`/`clock` enjekte (testte sahte saat).
#[allow(clippy::too_many_arguments)]
pub fn pull(
    tx: &dyn Transport,
    tag: &str,
    day: &str,
    dest: &str,
    paths: Option<&[String]>,
    wait_s: f64,
    poll_s: f64,
    sleep: &dyn Fn(f64),
    clock: &dyn Fn() -> f64,
) -> PullResult {
    // istisna yolu da BAŞTAKİ kökü temizler (shell cwd'si iş sırasında değişebilir)
    let used_root = std::cell::OnceCell::<String>::new();
    let body = || -> Result<PullResult, String> {
        let n = names(tag, day)?;
        if !tx.idle()? {
            return Ok(PullResult {
                ok: false,
                skipped: true,
                msg: "shell meşgul, vazgeçildi (sonraki koşuda denenir)".into(),
            });
        }
        let root = tx.root()?;
        let _ = used_root.set(root.clone());
        tx.send(&cleanup_command(tag, day, &root)?)?;
        let t_clean = clock();
        loop {
            let ls0 = tx.listing(&root)?;
            if !(ls0.contains(&n.done) || ls0.contains(&n.fail)) {
                break;
            }
            if clock() - t_clean > wait_s.min(120.0) {
                return Ok(fail(
                    "uzak ön temizlik bitmedi (bayat .done/.fail), vazgeçildi",
                ));
            }
            sleep(poll_s.min(2.0));
        }
        tx.send(&pack_command(tag, day, paths, &root)?)?;
        let t0 = clock();
        let ls = loop {
            let ls = tx.listing(&root)?;
            if ls.contains(&n.done) {
                break ls;
            }
            if ls.contains(&n.fail) {
                tx.send(&cleanup_command(tag, day, &root)?)?;
                return Ok(fail("uzak arşiv oluşturulamadı (.fail)"));
            }
            if clock() - t0 > wait_s {
                tx.send(&cleanup_command(tag, day, &root)?)?;
                return Ok(fail("uzak arşiv zaman aşımı (.done yok)"));
            }
            sleep(poll_s);
        };
        let mut parts: Vec<String> = ls.into_iter().filter(|x| x.starts_with(&n.parts)).collect();
        parts.sort();
        if parts.is_empty() {
            tx.send(&cleanup_command(tag, day, &root)?)?;
            return Ok(fail("uzak arşiv parçası yok"));
        }
        let size = download_parts(tx, &root, &parts, dest)?;
        if size == 0 {
            tx.send(&cleanup_command(tag, day, &root)?)?;
            return Ok(fail("indirilen arşiv boş"));
        }
        tx.send(&cleanup_command(tag, day, &root)?)?;
        Ok(PullResult {
            ok: true,
            skipped: false,
            msg: format!("{tag}: {size} bayt"),
        })
    };
    match body() {
        Ok(r) => r,
        Err(e) => {
            if let Some(root) = used_root.get().cloned().or_else(|| tx.root().ok()) {
                if let Ok(c) = cleanup_command(tag, day, &root) {
                    let _ = tx.send(&c);
                }
            }
            fail(&e.chars().take(200).collect::<String>())
        }
    }
}
