//! claude transkriptinden canlı model/effort ve istem önbelleği sıcaklığı (`claude_provider.py`:
//! `_last_assistant_value` ailesi, `last_real_request_epoch`, `live_or_spawn_*`, önbellek ömrü ve effort kuralı).
//!
//! Transkript 20 MB'ı aşabilir: dosya SONDAN, büyüyen bir pencereyle okunur ([`FIRST_WINDOW_BYTES`] x4, en çok
//! [`MAX_WINDOW_BYTES`]); daha geride kalan satır "bilinmiyor"dur. Boyut BİR kez okunur: tarama sırasında eklenen satır
//! görülmez (Python gibi).
//!
//! İki tarafta da nesne olmayan satır/`message` yalnız o satırı atlatır ve `<synthetic>` yer tutucusu model sayılmaz.
//! Python'dan bilerek ayrılan yer (güvenli yön; parite testinde `known` kaydı): metin olmayan model atlanır.

use crate::bg_work::{iso_epoch, Zone};
use crate::live::Live;
use crate::provider::Cli;
use crate::pyfmt::{is_path_part, strip};
use crate::pyjson::Py;
use fancy_regex::Regex;
use std::sync::LazyLock;

/// İlk okunan pencere (`_LAST_MODEL_CHUNK_BYTES`).
pub const FIRST_WINDOW_BYTES: u64 = 65_536;
/// Pencerenin büyümeyi bıraktığı boyut (`_LAST_MODEL_MAX_BYTES`).
pub const MAX_WINDOW_BYTES: u64 = 4_194_304;
/// claude istem önbelleğinin ömrü (1 saatlik sınıf; `PROMPT_CACHE_TTL_SECONDS`).
pub const PROMPT_CACHE_TTL_SECONDS: u64 = 3600;
/// API isteği olmayan yer tutucu satırın modeli (hata/iptal).
const SYNTHETIC_MODEL: &str = "<synthetic>";

/// Canlı effort değişiminin önbelleği BOZDUĞU modeller (`_EFFORT_BUSTS_CACHE_RE`, küçük harfe çevrilmiş ada baştan).
static EFFORT_BUSTS_CACHE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^claude-(?:(?:sonnet|fable|mythos)-5(?!-\d(?!\d))|(?:opus|sonnet|haiku)-4|3)")
        .expect("sabit desen")
});

impl Cli {
    /// Sunucu tarafı istem önbelleğinin ömrü (sn); None = bilinmiyor/ilgisiz (önbellek bilinçli devir uygulanmaz).
    pub fn prompt_cache_ttl_seconds(self) -> Option<u64> {
        match self {
            Cli::Claude => Some(PROMPT_CACHE_TTL_SECONDS),
            Cli::Agy | Cli::Codex | Cli::Copilot | Cli::Ucli | Cli::Shell => None,
        }
    }

    /// `model` oturumunda canlı effort değişimi önbelleği korur mu (varsayılan: korur).
    pub fn effort_switch_keeps_cache(self, model: Option<&str>) -> bool {
        match self {
            Cli::Claude => !EFFORT_BUSTS_CACHE
                .is_match(&model.unwrap_or("").to_lowercase())
                .unwrap_or(false),
            Cli::Agy | Cli::Codex | Cli::Copilot | Cli::Ucli | Cli::Shell => true,
        }
    }
}

/// Alt ajan satırı (`isSidechain`, Python doğruluk değeri): ayrı bir bağlam, oturumun modeli/effort'u/isteği değil.
fn sidechain(row: &Py) -> bool {
    row.get("isSidechain").is_some_and(Py::truthy)
}

/// `message.model`: boş olmayan metin ve gerçek bir model.
fn assistant_model(row: &Py) -> Option<String> {
    if sidechain(row) {
        return None;
    }
    let model = row.get("message")?.get("model")?.as_str()?;
    (!model.is_empty() && model != SYNTHETIC_MODEL).then(|| model.to_string())
}

/// Satırın üst düzey `effort`u; yalnız boş olmayan metin (sayısal/özel değer "bilinmiyor").
fn assistant_effort(row: &Py) -> Option<String> {
    if sidechain(row) {
        return None;
    }
    row.get("effort")?
        .as_str()
        .filter(|e| !e.is_empty())
        .map(String::from)
}

/// Satır gerçek bir API isteğinin yanıtıysa damgası: alt ajan satırı, yer tutucu ve token saymayan satır değil.
/// Damga tam 0 ise Python gibi yok sayılır.
fn real_request_epoch(row: &Py, zone: Zone) -> Option<f64> {
    if sidechain(row) {
        return None;
    }
    let message = row.get("message").filter(|m| m.is_object())?;
    match message.get("model") {
        None | Some(Py::Null) => return None,
        Some(Py::Str(m)) if m.is_empty() || m == SYNTHETIC_MODEL => return None,
        Some(_) => {}
    }
    let usage = message.get("usage").filter(|u| u.is_object())?;
    let tokens = [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ]
    .iter()
    .map(|key| match usage.get(key) {
        Some(Py::Int(n)) => i128::from(*n),
        Some(Py::BigInt(s)) => s.parse().unwrap_or(if s.starts_with('-') {
            i128::MIN
        } else {
            i128::MAX
        }),
        _ => 0,
    })
    .fold(0i128, i128::saturating_add);
    if tokens <= 0 {
        return None;
    }
    iso_epoch(row.get("timestamp")?, zone).filter(|t| *t != 0.0)
}

impl Live<'_> {
    /// Dosyanın sonundan geriye, `extract`in değer verdiği en son `type: "assistant"` satırı; bulunamazsa ya da dosya
    /// okunamazsa None. `since` verilirse ondan eski ilk assistant satırında tarama biter (damgasız satır eski sayılmaz).
    fn last_assistant_value<T>(
        &self,
        path: &str,
        since: Option<f64>,
        mut extract: impl FnMut(&Py) -> Option<T>,
    ) -> Option<T> {
        let size = self.probe.file_size(path)?;
        let mut window = FIRST_WINDOW_BYTES;
        loop {
            let start = size.saturating_sub(window);
            let chunk = self.probe.read_range(path, start, size - start)?;
            let text = String::from_utf8_lossy(&chunk);
            for line in text.rsplit('\n') {
                let line = strip(line);
                if line.is_empty() {
                    continue;
                }
                let Some(row) = Py::parse(line) else { continue };
                if row.get("type").and_then(Py::as_str) != Some("assistant") {
                    continue;
                }
                if let Some(since) = since {
                    let at = row
                        .get("timestamp")
                        .and_then(|t| iso_epoch(t, self.clock.zone));
                    if at.is_some_and(|at| at < since) {
                        return None;
                    }
                }
                if let Some(value) = extract(&row) {
                    return Some(value);
                }
            }
            if start == 0 || window >= MAX_WINDOW_BYTES {
                return None;
            }
            window *= 4;
        }
    }

    /// En son assistant satırının modeli. `since`: yalnız o andan (epoch sn, süreç başlangıcı) sonraki satırlar.
    pub fn last_assistant_model(&self, path: &str, since: Option<f64>) -> Option<String> {
        self.last_assistant_value(path, since, assistant_model)
    }

    /// Son yanıt satırıyla AYNI modele ait en son effort. Geriye okurken başka model görülünce tarama biter (model
    /// değiştiyse eski effort taşınmaz); gerçek modeli olmayan satır ne effort verir ne taramayı bitirir.
    pub fn last_assistant_effort(&self, path: &str, since: Option<f64>) -> Option<String> {
        let mut answering: Option<String> = None;
        // `Some(None)`: başka model, dur.
        self.last_assistant_value(path, since, |row| {
            let model = assistant_model(row)?;
            if *answering.get_or_insert_with(|| model.clone()) != model {
                return Some(None);
            }
            assistant_effort(row).map(Some)
        })
        .flatten()
    }

    /// Dosyadaki son gerçek model isteğinin zamanı (epoch sn).
    pub fn last_real_request_epoch(&self, path: &str) -> Option<f64> {
        let zone = self.clock.zone;
        self.last_assistant_value(path, None, |row| real_request_epoch(row, zone))
    }

    /// Transkriptteki canlı model; belirlenemezse (claude değil, konuşma kimliği çözülemiyor, transkript ya da assistant
    /// turu yok) `fallback`. `cli` ham addır: tanınmayan ad claude SAYILMAZ. `pid` yalnız `sid` bilinmiyorken
    /// kullanılır (sürecin kendi kayıt dosyası); süreci öldüren çağıran değeri öldürmeden ÖNCE okumalı.
    pub fn live_or_spawn_model(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<i64>,
    ) -> String {
        self.live_transcript(cli, cwd, sid, pid)
            .and_then(|path| self.last_assistant_model(&path, None))
            .unwrap_or_else(|| fallback.to_string())
    }

    /// [`Live::live_or_spawn_model`]ın effort karşılığı.
    pub fn live_or_spawn_effort(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        fallback: &str,
        pid: Option<i64>,
    ) -> String {
        self.live_transcript(cli, cwd, sid, pid)
            .and_then(|path| self.last_assistant_effort(&path, None))
            .unwrap_or_else(|| fallback.to_string())
    }

    /// Sürecin KENDİ kaydından doğrulanan konuşma kimliği (takılma tespiti, `stuck._own_conversation`): kayıt (pid,
    /// procStart, cwd) ve transkript doğrulanamazsa None; komut satırı kimliği kullanılmaz.
    pub fn own_conversation(&self, cwd: &str, pid: i64) -> Option<String> {
        let path = self.live_transcript(Cli::Claude.name(), cwd, None, Some(pid))?;
        crate::pyfmt::basename(&path)
            .strip_suffix(".jsonl")
            .map(str::to_string)
    }

    /// `live_or_spawn_*`ın okuyacağı transkript. `sid` biliniyorsa tam `<sid>.jsonl`. Bilinmiyorsa YALNIZ sürecin kendi
    /// `sessions/<pid>.json` kaydındaki kimlik ([`Live::session_file_sid`] doğrulaması); kaydın ya da transkriptin
    /// bildirdiği cwd hedeften farklıysa kabul edilmez. cwd'deki en yeni dosya hiç okunmaz (kardeş oturumunkidir).
    fn live_transcript(
        &self,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        pid: Option<i64>,
    ) -> Option<String> {
        if cli != Cli::Claude.name() {
            return None;
        }
        if sid.is_some_and(|s| !s.is_empty()) {
            return self.jsonl_path_for(cwd, sid);
        }
        let (own, record_cwd) = self.session_record(pid?)?;
        if record_cwd.is_some_and(|c| !self.same_path(&c, cwd)) {
            return None;
        }
        let path = self.jsonl_path_for(cwd, Some(&own))?;
        (!self.other_cwd(&self.jsonl_meta(&path), cwd)).then_some(path)
    }

    /// Önbellek sıcaklığı için son gerçek isteğin zamanı. Yalnız TAM eşleşen `<sid>.jsonl` dosyaları okunur ("cwd'deki
    /// en yeni" düşüşü yok: kardeş oturum bunu sıcak gösterirdi). Adaylar cmdline sid'i ve sürecin kendi kayıt dosyasındaki
    /// sid; ikisi de varsa en yeni istek. claude dışında ve eşleşme yoksa None.
    pub fn last_request_epoch(
        &self,
        cli: Cli,
        cwd: &str,
        sid: Option<&str>,
        pid: Option<i64>,
    ) -> Option<f64> {
        if cli != Cli::Claude {
            return None;
        }
        let from_pid = pid.and_then(|p| self.session_file_sid(p));
        let first = sid.filter(|s| !s.is_empty());
        let second = from_pid
            .as_deref()
            .filter(|s| !s.is_empty() && Some(*s) != first);
        let dir = self.probe.claude_project_dir(cwd);
        [first, second]
            .into_iter()
            .flatten()
            .filter(|candidate| is_path_part(candidate))
            .filter_map(|candidate| {
                // `/` ya da NUL taşıyan aday (mutlak yol, `../`) proje dizininin dışını açmaz.
                let path = format!("{dir}/{candidate}.jsonl");
                self.probe
                    .is_file(&path)
                    .then(|| self.last_real_request_epoch(&path))
                    .flatten()
            })
            .reduce(f64::max)
    }
}
