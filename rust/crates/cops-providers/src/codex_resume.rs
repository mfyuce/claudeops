//! codex rollout arşivinde konuşma bulma (`codex_provider.py`: `_session_meta`, `resolve_resume_id`, `_rollout_path`, `_resumable`).
//! Arşiv cwd'ye göre bölünmez: `sessions/*/*/*/*.jsonl`, cwd dosyanın ilk satırından okunur.

use crate::chat::{codex_message, object_line, raw_lines};
use crate::live::Live;
use crate::pyfmt::{basename, join_path};
use crate::pyjson::Py;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

/// cwd taramasında ilk satırı okunan en yeni dosya sayısı.
pub const MAX_ROLLOUT_SCAN: usize = 500;

/// Dosya adının sonundaki konuşma kimliği.
static ROLLOUT_UUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-([0-9a-fA-F]{8}-[0-9a-fA-F-]{27})\.jsonl$").expect("sabit desen")
});

/// Rollout dosya adındaki konuşma kimliği.
pub(crate) fn codex_file_sid(path: &str) -> Option<String> {
    ROLLOUT_UUID
        .captures(basename(path))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Rollout bir oturumun kendi (etkileşimli) konuşması olabilir mi: `codex exec`, MCP ve alt ajan / iç koşular olamaz.
/// Tanınmayan ve kaynaksız kayıt elenmez (`cli`, `vscode`, `custom`, eski sürümler).
fn resumable(meta: &Py) -> bool {
    match meta.get("source") {
        Some(source @ Py::Object(_)) => {
            source.get("subagent").is_none() && source.get("internal").is_none()
        }
        source => {
            !matches!(source.and_then(Py::as_str), Some("exec" | "mcp"))
                && meta.get("thread_source").and_then(Py::as_str) != Some("subagent")
        }
    }
}

impl Live<'_> {
    /// `_rollout_sizes`: bütün rollout dosyaları -> boyut (okunamayan atlanır).
    pub(crate) fn codex_rollout_sizes(&self) -> BTreeMap<String, u64> {
        self.rollout_files(".jsonl")
            .into_iter()
            .filter_map(|p| self.probe.stat(&p).map(|s| (p, s.size)))
            .collect()
    }

    /// `_answered_since`: `offset`ten sonra eklenen kısımda asistan mesajı var mı (dosya yalnız sona eklenerek büyür).
    fn codex_answered_since(&self, path: &str, offset: u64) -> bool {
        self.probe
            .read_range(path, offset, u64::MAX)
            .is_some_and(|data| {
                raw_lines(&data)
                    .filter_map(object_line)
                    .any(|r| matches!(codex_message(&r), Some(("assistant", _))))
            })
    }

    /// `before`dan sonra cevap yazılmış TEK etkileşimli (`source: cli`) rollout dosyası; aday tek değilse None.
    pub(crate) fn codex_discover(&self, cwd: &str, before: &BTreeMap<String, u64>) -> Option<String> {
        let mut found = self
            .codex_rollout_sizes()
            .into_iter()
            .filter(|(path, size)| {
                let offset = before.get(path).copied().unwrap_or(0);
                *size > offset
                    && self.session_meta(path).is_some_and(|meta| {
                        meta.get("cwd")
                            .filter(|c| c.truthy())
                            .is_some_and(|c| self.same_path(&c.py_str(), cwd))
                            && meta.get("source").is_none_or(|s| s.as_str() == Some("cli"))
                    })
                    && self.codex_answered_since(path, offset)
            })
            .map(|(path, _)| path);
        match (found.next(), found.next()) {
            (Some(path), None) => Some(path),
            _ => None,
        }
    }

    /// `dir`in gizli olmayan girdileri (`glob` `*`), tam yol olarak.
    fn visible(&self, dir: &str) -> impl Iterator<Item = String> + '_ {
        let dir = dir.to_string();
        let names = self.probe.list_dir(&dir).unwrap_or_default();
        names
            .into_iter()
            .filter(|n| !n.starts_with('.'))
            .map(move |n| join_path(&dir, &n))
    }

    /// `glob(sessions/*/*/*/*{suffix})`, listeleme sırasıyla.
    fn rollout_files(&self, suffix: &str) -> Vec<String> {
        let mut dirs = vec![self.paths.codex_sessions_dir()];
        for _ in 0..3 {
            dirs = dirs.iter().flat_map(|d| self.visible(d)).collect();
        }
        dirs.iter()
            .flat_map(|d| self.visible(d))
            .filter(|p| basename(p).ends_with(suffix))
            .collect()
    }

    /// İlk satır `session_meta` ise boş olmayan `payload` nesnesi.
    fn session_meta(&self, path: &str) -> Option<Py> {
        let first = self.head_lines(path, 1)?.into_iter().next()?;
        let row = Py::parse(std::str::from_utf8(&first).ok()?)?;
        if row.get("type").and_then(Py::as_str) != Some("session_meta") {
            return None;
        }
        row.get("payload")
            .filter(|p| p.is_object() && p.truthy())
            .cloned()
    }

    /// cwd'si `cwd` olan, [`resumable`] rollout'lar, yeniden eskiye (tembel: ilk satırlar gerektikçe okunur).
    fn rollouts_for<'a>(&'a self, cwd: &'a str) -> impl Iterator<Item = (String, Py)> + 'a {
        self.newest_first(self.rollout_files(".jsonl"))
            .into_iter()
            .take(MAX_ROLLOUT_SCAN)
            .filter_map(move |path| {
                let payload = self.session_meta(&path).filter(resumable)?;
                let raw = payload.get("cwd").filter(|c| c.truthy())?;
                self.same_path(&raw.py_str(), cwd)
                    .then_some((path, payload))
            })
    }

    /// cwd'nin en yeni, başkasının tutmadığı konuşması. En yeni uygun dosyada metin kimlik yoksa tarama orada BİTER
    /// (sonuç yok = taze konuşma; Python gibi).
    pub(crate) fn codex_resume_id(&self, cwd: &str, in_use: &BTreeSet<String>) -> Option<String> {
        for (path, payload) in self.rollouts_for(cwd) {
            let sid = match ROLLOUT_UUID
                .captures(basename(&path))
                .and_then(|c| c.get(1))
            {
                Some(m) => Some(m.as_str().to_string()),
                None => ["id", "session_id"]
                    .iter()
                    .find_map(|k| payload.get(k).filter(|v| v.truthy()))
                    .and_then(|v| v.as_str().map(String::from)),
            };
            if sid.as_ref().is_some_and(|s| in_use.contains(s)) {
                continue;
            }
            return sid;
        }
        None
    }

    /// `sid`in rollout dosyası: adının sonundaki konuşma kimliği TAM `sid` olan ilk dosya (kimliksiz adda `{sid}.jsonl`
    /// ya da `-{sid}.jsonl` ile biten); `sid` yoksa ya da eşleşmezse cwd'nin en yeni dosyası. Kısmi kimlik, joker ya
    /// da `/` taşıyan `sid` başka konuşmanın dosyasını vermez.
    pub fn codex_rollout_path(&self, cwd: &str, sid: Option<&str>) -> Option<String> {
        self.codex_exact_rollout(sid)
            .or_else(|| self.rollouts_for(cwd).next().map(|(path, _)| path))
    }

    /// Konuşma kimliği TAM `sid` olan rollout; yoksa None (cwd'ye ve mtime'a bakmaz).
    pub(crate) fn codex_exact_rollout(&self, sid: Option<&str>) -> Option<String> {
        let sid = sid.filter(|s| !s.is_empty() && !s.contains(['/', '\0']))?;
        self.rollout_files(".jsonl").into_iter().find(|p| {
            let name = basename(p);
            match ROLLOUT_UUID.captures(name).and_then(|c| c.get(1)) {
                Some(m) => m.as_str() == sid,
                None => name
                    .strip_suffix(".jsonl")
                    .and_then(|stem| stem.strip_suffix(sid))
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('-')),
            }
        })
    }
}
