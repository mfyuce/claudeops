//! D5: restart sahiplenmesi (Python `web_review.py` 1045-1092 `AdoptedProc`, 1671-1779 `_report_tail`/`_recover_from_io`/
//! `_recover_restart_report`/`_adoptable`). Bağımsız başlatılmış koşunun kaydı (`detached`, `pid`, `proc_start`, `report`, `target`,
//! `agy_log_dir`) İKİ yönde okunur: Python'un yazdığını Rust, Rust'ın yazdığını Python sahiplenir (kayıt biçimi `runner.rs`ta
//! Python ile aynı alanlarla yazılır). `/proc` kökü enjekte edilebilir (testte sahte kök); `/proc/<pid>/fd` bağlarına dokunulmaz.
use crate::fsx::{proc_stat_in, read_rc};
use crate::redact_guard::redaction_matches_python;
use crate::text::{
    io_path_for, read_text, recover_draft, recover_partial, report_head, report_tail, stream_paths,
    write_report, IO_SUFFIX,
};
use cops_review_core::paths::{draft_path, finding_paths, partial_path};
use cops_review_core::py;
use cops_review_core::redact::redact_secrets;
use cops_review_core::targets::ReviewTarget;
use cops_state::json::{Json, Map};
use std::path::Path;

/// Çıkış kodu bilinmeyen (sinyalle ölmüş) sahiplenilmiş süreç (Python `-15`).
pub const SIGNALLED_RC: i64 = -15;

/// Restart öncesi başlatılmış, artık bizim çocuğumuz OLMAYAN koşu süreci. Canlılık = aynı pid + aynı başlangıç zamanı
/// (zombi/`X` ölü sayılır); çıkış kodu sarmalayıcının `.rc` dosyasından (yoksa `-15`).
#[derive(Debug, Clone)]
pub struct AdoptedProc {
    pub pid: i64,
    pub start: String,
    pub rc_path: String,
    proc_root: String,
    returncode: Option<i64>,
}

impl AdoptedProc {
    pub fn new(pid: i64, start: &str, rc_path: &str, proc_root: &str) -> AdoptedProc {
        AdoptedProc {
            pid,
            start: start.to_string(),
            rc_path: rc_path.to_string(),
            proc_root: proc_root.to_string(),
            returncode: None,
        }
    }

    /// `AdoptedProc.alive`.
    pub fn alive(&self) -> bool {
        let (st, _pg, t) = proc_stat_in(&self.proc_root, self.pid);
        !t.is_empty() && t == self.start && st != "Z" && st != "X"
    }

    /// Sinyal göndermeye YETKİ: canlı + başlangıç saati eşleşir + süreç grubunun lideri (`pgid == pid`: Python'un
    /// `start_new_session` ile başlattığı grup). pid yeniden kullanılmışsa ya da lider değilse HİÇ sinyal gitmez.
    pub fn owns_group(&self) -> bool {
        let (st, pg, t) = proc_stat_in(&self.proc_root, self.pid);
        !t.is_empty()
            && t == self.start
            && st != "Z"
            && st != "X"
            && pg.parse::<i64>().ok() == Some(self.pid)
    }

    /// Sinyal için uygun pid (`owns_group` doğruysa).
    pub fn signal_pid(&self) -> Option<u32> {
        if self.pid > 1 && self.pid <= i64::from(i32::MAX) && self.owns_group() {
            u32::try_from(self.pid).ok()
        } else {
            None
        }
    }

    /// `poll`: ölmüşse çıkış kodu (`.rc` yoksa `-15`), yaşıyorsa `None`.
    pub fn poll(&mut self) -> Option<i64> {
        if self.returncode.is_none() && !self.alive() {
            self.returncode = Some(read_rc(&self.rc_path).unwrap_or(SIGNALLED_RC));
        }
        self.returncode
    }

    pub fn returncode(&self) -> Option<i64> {
        self.returncode
    }
}

/// `_adoptable` sonucu: (hedef, rapor yolu, süreç).
#[derive(Debug, Clone)]
pub struct Adoptable {
    pub target: ReviewTarget,
    pub path: String,
    pub proc: AdoptedProc,
}

fn py_int(v: Option<&Json>) -> Option<i64> {
    match v {
        Some(Json::Int(i)) => Some(*i),
        Some(Json::BigInt(_)) => Some(-1), // Python int ama hiçbir süreç değil
        _ => None,
    }
}

/// `_adoptable(rec)`: kayıt eksikse/bozuksa `None` (eski yol: `partial`).
pub fn adoptable(rec: &Map, proc_root: &str) -> Option<Adoptable> {
    if !py::truthy(rec.get("detached")) {
        return None;
    }
    let t = rec.get("target").and_then(Json::as_object)?;
    let path = rec.get("report").and_then(Json::as_str)?;
    let pid = py_int(rec.get("pid"))?;
    if !path.ends_with(".md") {
        return None;
    }
    if !Path::new(&stream_paths(path).0).exists() {
        return None;
    }
    let s = |k: &str| -> Option<String> { t.get(k).map(py::to_str) };
    let target = ReviewTarget {
        mode: s("mode")?,
        model: s("model")?,
        slug: s("slug")?,
        effort: py::str_or_empty(t.get("effort")),
        lens: py::str_or_empty(t.get("lens")),
    };
    let start = py::str_or_empty(rec.get("proc_start"));
    Some(Adoptable {
        target,
        path: path.to_string(),
        proc: AdoptedProc::new(pid, &start, &stream_paths(path).2, proc_root),
    })
}

/// `_recover_from_io`: ölen koşunun SOHBET KAYDINDAN (`.io.jsonl`) rapor: asistan `result`/`delta` parçaları birleştirilir,
/// son `## R-1` başlığından itibaren alınır.
pub fn recover_from_io(io_path: &str) -> String {
    if std::fs::symlink_metadata(io_path).is_ok_and(|m| m.file_type().is_symlink()) {
        return String::new();
    }
    let Ok(raw) = std::fs::read(io_path) else {
        return String::new();
    };
    let txt = String::from_utf8_lossy(&raw);
    let txt = if txt.contains('\r') {
        txt.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        txt.into_owned()
    };
    let mut parts = String::new();
    for line in txt.split('\n') {
        let Ok(Json::Object(ev)) = Json::parse(line) else {
            continue;
        };
        if py::is_str(ev.get("role"), "assistant")
            && py::str_in(ev.get("kind"), &["result", "delta"])
        {
            parts.push_str(&py::str_or_empty(ev.get("text")));
        }
    }
    report_tail(&parts)
}

/// Kurtarma sonucu: yazılan rapor yolu (`""` = kurtarılacak rapor yok / var olan rapor korunur) ya da `Deferred`
/// (maskeleme Python'dan ayrışabilir: HİÇBİR şey yazılmadı, çağıran kaydı `running` bırakır, Python sahiplenir).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Path(String),
    Deferred,
}

/// `_recover_restart_report(rec)`: diskte kalan taslak (`.model.md`) / `--partial-file` / sohbet kaydı rapor başlığı içeriyorsa
/// maskeli `<ts>.md` olarak yazılır. Rapor yolu `io_file`dan türetilir.
pub fn recover_restart_report(rec: &Map) -> Saved {
    let Some(io) = rec.get("io_file").and_then(Json::as_str) else {
        return Saved::Path(String::new());
    };
    let Some(stem) = io.strip_suffix(IO_SUFFIX) else {
        return Saved::Path(String::new());
    };
    let path = format!("{stem}.md");
    if std::fs::symlink_metadata(&path).is_ok() {
        return Saved::Path(String::new());
    }
    // Maskeleme paritesi koruması: kurtarıcı dosyaları maskeli yeniden yazar; belirsiz Unicode varsa Python'a bırak.
    let mut probe = String::new();
    for p in [draft_path(&path), partial_path(&path), io_path_for(&path)]
        .into_iter()
        .chain(finding_paths(&path))
    {
        probe.push_str(&read_text(&p));
        probe.push('\n');
    }
    if !redaction_matches_python(&probe) {
        return Saved::Deferred;
    }
    let (mut text, _) = recover_draft(&path, "", &[]);
    if !report_head(&text) {
        text = recover_partial(&path, &[]);
    }
    if !report_head(&text) {
        text = recover_from_io(io);
    }
    let text = redact_secrets(&text, &[]);
    if !report_head(&text) {
        return Saved::Path(String::new());
    }
    match write_report(&path, &text) {
        Ok(()) => Saved::Path(path),
        Err(_) => Saved::Path(String::new()),
    }
}
