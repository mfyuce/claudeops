//! Oturum kimliği ve devam: hangi konuşma `--resume` edilecek, durmuş oturumun konuşması, canlı kimlik keşfi
//! (`CliProvider.resolve_resume_id`/`sid_for_stopped_session`/`snapshot_for_live_sid`/`discover_live_sid`,
//! `spawn._ids_held_by_others`) ve transkript okuyucularının ortak yardımcıları. Sağlayıcı kuralları kendi modülünde:
//! `claude_resume`, `codex_resume`, `agy_resume`, `copilot`.
//!
//! `None` = "devam edilecek konuşma yok ya da bilinmiyor" (çağıran taze açar). Python'un istisna attığı bozuk girdilerde
//! (UTF-8 olmayan dosya, nesne olmayan satır, metin olmayan kimlik, okunamayan dizin) burada yalnız o aday atlanır.

use crate::claude_resume::MetaCache;
use crate::codex_resume::codex_file_sid;
use crate::live::Live;
use crate::provider::Cli;
use crate::pyfmt::{abspath, normpath};
use cops_procscan::Session;
use std::collections::{BTreeMap, BTreeSet};

/// İlk satır(lar) okumasının üst sınırı (Python sınırsız); sınırda yarım kalan satır yok sayılır.
pub const HEAD_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// [`Live::head_lines`]ın okuma adımı.
const HEAD_CHUNK_BYTES: u64 = 65_536;

/// Süreç taramasının (rs/proc `find_sessions`) bu modülün baktığı alanları.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveSession<'a> {
    pub name: &'a str,
    pub sid: Option<&'a str>,
}

/// BAŞKA canlı oturumları tanımlayan dizeler: `--resume` ettikleri kimlikler VE adları. `name` adlı oturum dışarıda
/// (tam eşleşme). `live` None = süreç taraması başarısız: boş küme (spawn engellenmez, Python gibi).
pub fn ids_held_by_others(name: &str, live: Option<&[LiveSession<'_>]>) -> BTreeSet<String> {
    live.unwrap_or_default()
        .iter()
        .filter(|s| s.name != name)
        .flat_map(|s| [s.sid.unwrap_or(""), s.name])
        .filter(|id| !id.is_empty())
        .map(String::from)
        .collect()
}

/// Süreç taraması (`find_sessions(measure_cpu=False)`); `None` = tarama yapılamadı.
pub type ScanFn<'a> = &'a dyn Fn() -> Option<Vec<Session>>;

/// [`Live::snapshot_for_live_sid`] sonucu (Python'daki opak değer). `pids`: o anda bu cwd'de çalışan aynı CLI oturumları,
/// `None` = bilinmiyor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveSnapshot {
    /// Var olan konuşma kimlikleri.
    Agy(BTreeSet<String>),
    /// Rollout dosyası -> boyut.
    Codex {
        pids: Option<BTreeSet<u32>>,
        sizes: BTreeMap<String, u64>,
    },
    /// cwd'deki konuşma -> yanıtı dolu son `turn_index`; `None` = depo okunamadı.
    Copilot {
        pids: Option<BTreeSet<u32>>,
        answered: Option<BTreeMap<String, i64>>,
    },
}

impl Live<'_> {
    /// `cwd` için devam edilecek konuşma. `in_use`: [`ids_held_by_others`]; buradaki hiçbir kimlik dönmez.
    /// `session_name` yalnız claude (başlık tercihi) ve agy (öğrenilen kimlik) için anlamlı.
    pub fn resolve_resume_id(
        &self,
        cli: Cli,
        cwd: &str,
        in_use: &BTreeSet<String>,
        session_name: &str,
    ) -> Option<String> {
        match cli {
            Cli::Claude => self.claude_resume_id(cwd, in_use, session_name),
            Cli::Codex => self.codex_resume_id(cwd, in_use),
            Cli::Agy => self.agy_resume_id(cwd, in_use, session_name),
            Cli::Copilot => self.copilot_resume_id(cwd, in_use),
            // shell'de konuşma yok; ucli'de "resume" oturum adının kendisi.
            Cli::Shell | Cli::Ucli => None,
        }
    }

    /// DURMUŞ oturumun konuşma kimliği, ADINDAN. Yalnız kesin eşleşme döner; None = çağıran eski davranışa düşer.
    pub fn sid_for_stopped_session(
        &self,
        cli: Cli,
        cwd: &str,
        session_name: &str,
        cache: &MetaCache,
    ) -> Option<String> {
        match cli {
            Cli::Claude => self.claude_stopped_sid(cwd, session_name, cache),
            Cli::Agy => self.agy_stopped_sid(session_name),
            Cli::Ucli => Some(session_name.to_string()).filter(|n| !n.is_empty()),
            Cli::Codex | Cli::Copilot | Cli::Shell => None,
        }
    }

    /// Mesaj gönderilmeden ÖNCE alınan durum; [`Live::discover_live_sid`]e verilir. None = bu CLI'da gerekmiyor (claude kendi
    /// kimliğini süreç kaydından okur). None dışı değer aynı zamanda "kimlik bulunana kadar cwd'nin en yenisini okuma"
    /// demektir: o konuşma kardeş oturumunki olabilir.
    pub fn snapshot_for_live_sid(&self, cli: Cli, cwd: &str, scan: ScanFn<'_>) -> Option<LiveSnapshot> {
        match cli {
            Cli::Agy => Some(LiveSnapshot::Agy(self.agy_conversation_ids())),
            Cli::Codex => Some(LiveSnapshot::Codex {
                pids: self.live_pids_in(cli, cwd, scan),
                sizes: self.codex_rollout_sizes(),
            }),
            Cli::Copilot => Some(LiveSnapshot::Copilot {
                pids: self.live_pids_in(cli, cwd, scan),
                answered: self.copilot_answered_turns(cwd),
            }),
            Cli::Claude | Cli::Shell | Cli::Ucli => None,
        }
    }

    /// `snapshot`tan sonra beliren (agy) ya da cevap yazılmış (codex, copilot) TEK konuşma; hiç ya da birden çoksa None
    /// (tahmin yok). codex/copilot deposu konuşmanın hangi sürecin olduğunu yazmaz: aynı cwd'de başka oturum varsa da None.
    pub fn discover_live_sid(&self, cwd: &str, snapshot: &LiveSnapshot, scan: ScanFn<'_>) -> Option<String> {
        match snapshot {
            LiveSnapshot::Agy(before) => self.agy_discover(before),
            LiveSnapshot::Codex { pids, sizes } => self
                .codex_discover(cwd, sizes)
                .filter(|_| self.only_session(Cli::Codex, cwd, pids.as_ref(), scan))
                .and_then(|path| codex_file_sid(&path)),
            LiveSnapshot::Copilot { pids, answered } => self
                .copilot_discover(cwd, answered.as_ref()?)
                .filter(|_| self.only_session(Cli::Copilot, cwd, pids.as_ref(), scan)),
        }
    }

    /// Bu cwd'de çalışan `cli` oturumlarının süreçleri; tarama yapılamazsa None (bilinmiyor).
    fn live_pids_in(&self, cli: Cli, cwd: &str, scan: ScanFn<'_>) -> Option<BTreeSet<u32>> {
        let sessions = scan()?;
        Some(
            sessions
                .iter()
                .filter(|s| s.cli == cli.name() && normpath(&s.cwd) == normpath(cwd))
                .map(|s| s.pid)
                .collect(),
        )
    }

    /// Tur boyunca cwd'deki tek `cli` oturumu aynı süreç miydi: değilse yeni yazılan konuşma kardeşinki olabilir.
    fn only_session(&self, cli: Cli, cwd: &str, before: Option<&BTreeSet<u32>>, scan: ScanFn<'_>) -> bool {
        before.is_some_and(|b| b.len() == 1 && self.live_pids_in(cli, cwd, scan).as_ref() == Some(b))
    }

    /// `normpath(abspath(a)) == normpath(abspath(b))`.
    pub(crate) fn same_path(&self, a: &str, b: &str) -> bool {
        let cwd = self.probe.current_dir();
        abspath(a, &cwd) == abspath(b, &cwd)
    }

    /// `_safe_mtime`: `st_mtime` (float saniye); okunamazsa 0.
    pub(crate) fn safe_mtime(&self, path: &str) -> f64 {
        self.probe.stat(path).map_or(0.0, |s| {
            s.mtime_ns.div_euclid(1_000_000_000) as f64
                + 1e-9 * s.mtime_ns.rem_euclid(1_000_000_000) as f64
        })
    }

    /// Yeniden eskiye; eşit zamanlıların listeleme sırası korunur.
    pub(crate) fn newest_first(&self, paths: Vec<String>) -> Vec<String> {
        let mut timed: Vec<(f64, String)> = paths
            .into_iter()
            .map(|p| (self.safe_mtime(&p), p))
            .collect();
        timed.sort_by(|a, b| b.0.total_cmp(&a.0));
        timed.into_iter().map(|(_, p)| p).collect()
    }

    /// Dosyanın ilk `count` satırı (metin kipi satır sonları: `\n`, `\r\n`, `\r`), en çok [`HEAD_MAX_BYTES`] okunarak.
    /// Açılamayan dosya None.
    pub(crate) fn head_lines(&self, path: &str, count: usize) -> Option<Vec<Vec<u8>>> {
        let mut data = Vec::new();
        let mut ends = 0;
        loop {
            let want = HEAD_CHUNK_BYTES.min(HEAD_MAX_BYTES - data.len() as u64);
            let chunk = self.probe.read_range(path, data.len() as u64, want)?;
            let short = (chunk.len() as u64) < want;
            ends += chunk.iter().filter(|b| matches!(b, b'\n' | b'\r')).count();
            data.extend(chunk);
            let end = short || data.len() as u64 >= HEAD_MAX_BYTES;
            // `\r\n` iki sayılır: yeterlilik gerçek satırlarla ölçülür.
            if end || ends >= count {
                let truncated = !short && end;
                let mut lines = universal_lines(&data);
                let open = !data.ends_with(b"\n") && !data.ends_with(b"\r");
                if open && (truncated || !end) {
                    lines.pop();
                }
                if end || lines.len() >= count {
                    lines.truncate(count);
                    return Some(lines);
                }
            }
        }
    }
}

/// Evrensel satır sonlarıyla bölünmüş satırlar (sonlandırıcısız); sondaki sonlandırıcı boş satır üretmez.
pub(crate) fn universal_lines(data: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < data.len() {
        if matches!(data[i], b'\n' | b'\r') {
            out.push(data[start..i].to_vec());
            if data[i] == b'\r' && data.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < data.len() {
        out.push(data[start..].to_vec());
    }
    out
}
