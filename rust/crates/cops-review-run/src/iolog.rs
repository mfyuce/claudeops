//! `IoLog`: koşunun kalıcı sohbet günlüğü `<ts>.io.jsonl` (Python `web_review.IoLog`, docs/rs-c9.md D3). Her olayda dosyayı açıp
//! ekler (servis çökse de kaybolmaz), sırları maskeler, 50 MiB aşılınca ortasını kırpar. Çıktı baytları Python ile aynıdır
//! (saat sabitken). `&mut self` ile kullanılır: iş parçacıkları arası paylaşım için çağıran `Mutex` sarar (`IoLog: Send + Sync`).
use crate::text::report_tail;
use cops_review_core::py;
use cops_review_core::redact::{dsn_passwords, redact_secrets};
use cops_review_core::store::round_to;
use cops_state::json::{Json, Map};
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub const IO_MAX_BYTES: u64 = 50 * 1024 * 1024;
pub const IO_HEAD_BYTES: u64 = 1024 * 1024;
pub const IO_TAIL_BYTES: u64 = 24 * 1024 * 1024;
/// `stdout` parça-sınırı sözcük tutma üst sınırı (karakter).
pub const OUT_HOLD_MAX: usize = 65536;
/// Bellekte tutulan akış metni üst sınırı (karakter).
pub const DELTA_KEEP_CHARS: usize = 2_000_000;
pub const PREFIX: &str = "UnifiedCLI ";
const TRIM_NOTE: &str = "(ortadaki çıktı boyut sınırı nedeniyle kırpıldı)";

/// Saat kancası (Python `now`): float saniye.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

static TMP_N: AtomicU64 = AtomicU64::new(0);

/// `re.search(r"\S+$", buf)` başlangıcı: arabelleğin sonundaki (ya da tek sondaki `\n`den önceki) boşluksuz parça.
fn hold_start(buf: &str) -> Option<usize> {
    let end = if buf.ends_with('\n') {
        buf.len() - 1
    } else {
        buf.len()
    };
    let mut start = end;
    for (i, c) in buf[..end].char_indices().rev() {
        if py::is_space(c) {
            break;
        }
        start = i;
    }
    (start < end).then_some(start)
}

pub struct IoLog {
    path: String,
    now: Clock,
    max_bytes: u64,
    head: u64,
    tail: u64,
    /// `false` (claude/codex/agy/copilot): öneksiz stderr cevap DEĞİL, system/stderr satırı.
    err_as_delta: bool,
    out_hold_max: usize,
    delta_keep: usize,
    eline: String,
    buf: String,
    at_start: bool,
    hold: String,
    out_hold: String,
    learned: Vec<String>,
    deltas: VecDeque<String>,
    delta_chars: usize,
    ok: bool,
}

impl IoLog {
    /// Dosyayı oluşturur (`append=false` iken keser). Dizin/dosya açılamazsa günlük KAPALI (`ok() == false`), hata fırlatmaz.
    pub fn new(path: &str, now: Clock, err_as_delta: bool, append: bool) -> IoLog {
        let ok = (|| -> std::io::Result<()> {
            if let Some(d) = Path::new(path)
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
            {
                std::fs::create_dir_all(d)?;
            }
            let mut o = OpenOptions::new();
            o.create(true);
            if append {
                o.append(true);
            } else {
                o.write(true).truncate(true);
            }
            o.open(path).map(drop)
        })()
        .is_ok();
        IoLog {
            path: path.to_string(),
            now,
            max_bytes: IO_MAX_BYTES,
            head: IO_HEAD_BYTES,
            tail: IO_TAIL_BYTES,
            err_as_delta,
            out_hold_max: OUT_HOLD_MAX,
            delta_keep: DELTA_KEEP_CHARS,
            eline: String::new(),
            buf: String::new(),
            at_start: true,
            hold: String::new(),
            out_hold: String::new(),
            learned: Vec::new(),
            deltas: VecDeque::new(),
            delta_chars: 0,
            ok,
        }
    }

    /// Kırpma sınırları (Python kurucu `max_bytes`/`head`/`tail`).
    pub fn with_limits(mut self, max_bytes: u64, head: u64, tail: u64) -> IoLog {
        self.max_bytes = max_bytes;
        self.head = head;
        self.tail = tail;
        self
    }

    /// Bellek sınırları (Python modül sabitleri `OUT_HOLD_MAX`, `DELTA_KEEP_CHARS`; testte küçültülür).
    pub fn with_memory_limits(mut self, out_hold_max: usize, delta_keep: usize) -> IoLog {
        self.out_hold_max = out_hold_max;
        self.delta_keep = delta_keep;
        self
    }

    pub fn ok(&self) -> bool {
        self.ok
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn event(&mut self, role: &str, text: &str, kind: &str) {
        if !self.ok || text.is_empty() {
            return;
        }
        for s in dsn_passwords(text) {
            if !self.learned.contains(&s) {
                self.learned.push(s);
            }
        }
        let mut rec = Map::new();
        rec.insert("ts".into(), Json::Float(round_to((self.now)(), 3)));
        rec.insert("role".into(), role.into());
        rec.insert("text".into(), redact_secrets(text, &self.learned).into());
        if !kind.is_empty() {
            rec.insert("kind".into(), kind.into());
        }
        let line = format!("{}\n", Json::Object(rec).to_compact());
        let res = (|| -> std::io::Result<()> {
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?;
            f.write_all(line.as_bytes())?;
            if f.metadata()?.len() > self.max_bytes {
                drop(f);
                self.trim()?;
            }
            Ok(())
        })();
        if res.is_err() {
            self.ok = false;
        }
    }

    /// `_trim`: baş (son tam satıra dek) + not + son (ilk tam satırdan sonrası). Dosya `tail`den küçükse arama hatası = günlük kapanır.
    fn trim(&self) -> std::io::Result<()> {
        let mut f = std::fs::File::open(&self.path)?;
        let mut head = Vec::new();
        Read::by_ref(&mut f)
            .take(self.head)
            .read_to_end(&mut head)?;
        f.seek(SeekFrom::End(-i64::try_from(self.tail).unwrap_or(i64::MAX)))?;
        let mut tail = Vec::new();
        f.read_to_end(&mut tail)?;
        let head_end = head.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        head.truncate(head_end);
        let tail = tail
            .iter()
            .position(|b| *b == b'\n')
            .map_or(&[][..], |i| &tail[i + 1..]);
        let mut note = Map::new();
        note.insert("ts".into(), Json::Float(round_to((self.now)(), 3)));
        note.insert("role".into(), "system".into());
        note.insert("kind".into(), "trim".into());
        note.insert("text".into(), TRIM_NOTE.into());
        let note = format!("{}\n", Json::Object(note).to_compact());
        let tmp = format!(
            "{}.{}.{}.tmp",
            self.path,
            std::process::id(),
            TMP_N.fetch_add(1, Ordering::Relaxed)
        );
        let mut out = std::fs::File::create(&tmp)?;
        let res = out
            .write_all(&head)
            .and_then(|()| out.write_all(note.as_bytes()))
            .and_then(|()| out.write_all(tail))
            .and_then(|()| std::fs::rename(&tmp, &self.path));
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }

    pub fn system(&mut self, msg: &str) {
        self.event("system", msg, "");
    }

    /// stdout: `stream=false` tek JSON sonuç; `stream=true` (4096 baytlık parçalar) sondaki bölünmüş sözcük bir sonraki
    /// parçaya dek tutulur (parça sınırında bölünen sır redact'ten kaçmasın). `OUT_HOLD_MAX` aşılırsa olduğu gibi yazılır.
    pub fn out(&mut self, text: &str, stream: bool) {
        if !stream {
            self.event("assistant", text, "result");
            return;
        }
        let mut buf = std::mem::take(&mut self.out_hold);
        buf.push_str(text);
        if let Some(s) = hold_start(&buf) {
            if buf[s..].chars().count() <= self.out_hold_max {
                self.out_hold = buf[s..].to_string();
                buf.truncate(s);
            }
        }
        self.event("assistant", &buf, "result");
    }

    pub fn out_flush(&mut self) {
        let tail = std::mem::take(&mut self.out_hold);
        self.event("assistant", &tail, "result");
    }

    fn delta(&mut self, text: &str, fin: bool) {
        let mut buf = std::mem::take(&mut self.hold);
        buf.push_str(text);
        if !fin {
            if let Some(s) = hold_start(&buf) {
                self.hold = buf[s..].to_string();
                buf.truncate(s);
            }
        }
        self.event("assistant", &buf, "delta");
        if !buf.is_empty() {
            let red = redact_secrets(&buf, &self.learned);
            self.delta_chars += red.chars().count();
            self.deltas.push_back(red);
            while self.delta_chars > self.delta_keep && self.deltas.len() > 1 {
                if let Some(old) = self.deltas.pop_front() {
                    self.delta_chars -= old.chars().count();
                }
            }
        }
    }

    /// Akışta DSN'den öğrenilmiş parolalar.
    pub fn learned(&self) -> Vec<String> {
        self.learned.clone()
    }

    /// Akışta o ana dek gelen cevap metni (maskeli, `DELTA_KEEP_CHARS` ile sınırlı; sondaki kısım).
    pub fn streamed_text(&mut self) -> String {
        self.delta("", true);
        py::strip(&self.deltas.iter().map(String::as_str).collect::<String>()).to_string()
    }

    /// Akıştaki cevaptan SON `## R-1 | P.. |` başlığından itibaren kısım (yoksa "").
    pub fn streamed_report(&mut self) -> String {
        self.delta("", true);
        report_tail(&self.deltas.iter().map(String::as_str).collect::<String>())
    }

    pub fn feed_err(&mut self, txt: &str) {
        self.buf.push_str(txt);
        while !self.buf.is_empty() {
            if self.at_start {
                if self.buf.starts_with(PREFIX) {
                    let Some(i) = self.buf.find('\n') else {
                        break;
                    };
                    let rest = self.buf[..i].to_string();
                    self.buf.drain(..=i);
                    self.line(&rest[PREFIX.len()..]);
                    continue;
                }
                if self.buf.len() < PREFIX.len() && PREFIX.starts_with(self.buf.as_str()) {
                    break;
                }
                self.at_start = false;
            }
            match self.buf.find('\n') {
                None => {
                    let b = std::mem::take(&mut self.buf);
                    self.plain(&b, false);
                    break;
                }
                Some(i) => {
                    let chunk = self.buf[..=i].to_string();
                    self.buf.drain(..=i);
                    self.plain(&chunk, false);
                    self.at_start = true;
                }
            }
        }
    }

    fn plain(&mut self, txt: &str, fin: bool) {
        if self.err_as_delta {
            self.delta(txt, fin);
            return;
        }
        self.eline.push_str(txt);
        while let Some(i) = self.eline.find('\n') {
            let line = self.eline[..i].to_string();
            self.eline.drain(..=i);
            if !py::strip(&line).is_empty() {
                self.event("system", &line, "stderr");
            }
        }
        if fin && !py::strip(&self.eline).is_empty() {
            let l = self.eline.clone();
            self.event("system", &l, "stderr");
        }
        if fin {
            self.eline.clear();
        }
    }

    fn line(&mut self, rest: &str) {
        for (pre, role, kind) in [
            ("tool:", "tool", "call"),
            ("model:", "assistant", "model"),
            ("reasoning:", "assistant", "reasoning"),
        ] {
            if let Some(r) = rest.strip_prefix(pre) {
                self.event(role, py::strip(r), kind);
                return;
            }
        }
        self.event("system", &format!("{PREFIX}{rest}"), "ucli");
    }

    pub fn close(&mut self) {
        let tail = std::mem::take(&mut self.buf);
        if !tail.is_empty() {
            if self.at_start && tail.starts_with(PREFIX) {
                self.line(&tail[PREFIX.len()..]);
            } else {
                self.plain(&tail, true);
            }
        }
        self.plain("", true);
    }
}
