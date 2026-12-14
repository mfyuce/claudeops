//! C8d dilim 4: kimlik deposu YAZIMI (soru/fikir/günlük), `steward.py` `add_question_ex`/`answer_question`/`escalate_routine`/
//! `mark_delivered`/`mark_undeliverable`/`add_idea` karşılığı. Karar `cops-steward-core::store` (Python ile parite); burası
//! yalnız G/Ç: `<kök>/.lock` (Python `steward_lock` ile AYNI flock, 10 sn), okuma `Reader` (store_backend'e uyar), yazım `StateDocs`
//! (files|dual|db, 0600). Anahtar KAPALI: bu modülü çağıran canlı yol yok (`Effects` gerçek bağlaması sonraki dilim).
//! Okuma/yazma hatasında hiçbir şey yazılmaz (`Err`); bozuk belge Python gibi yedeklenip ezilmez, hata döner.
use crate::reader::Reader;
use cops_state::fsutil::FileLock;
use cops_state::{Json, StateDocs};
use cops_steward_core::store::{self, AddKind, Added, Answered, Ask, Minted, Reply};
use cops_steward_core::types::{Idea, Question};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LOCK_WAIT: Duration = Duration::from_secs(10);

/// Rastgele hex kaynağı (`secrets.token_hex(n)`): testte sabit dizi verilir.
pub type Hex<'a> = &'a mut dyn FnMut(usize) -> String;

/// `/dev/urandom`dan `n` bayt, hex.
pub fn urandom_hex(n: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub struct StoreWriter {
    reader: Reader,
    docs: StateDocs,
    sid: String,
    root: PathBuf,
}

fn io<T>(r: Option<T>, what: &str) -> Result<T, String> {
    r.ok_or_else(|| what.to_string())
}

impl StoreWriter {
    pub fn new(dir: &Path, sid: &str) -> StoreWriter {
        let reader = Reader::new(dir);
        let root = reader.root(sid);
        StoreWriter {
            reader,
            docs: StateDocs::new(cops_state::StateDir::at(dir)),
            sid: sid.to_string(),
            root,
        }
    }

    fn lock(&self) -> Result<FileLock, String> {
        let _ = std::fs::create_dir_all(&self.root);
        io(
            FileLock::exclusive_within(&self.root.join(".lock"), LOCK_WAIT).ok(),
            "steward lock timeout",
        )
    }

    fn save(&self, file: &str, v: &Value) -> Result<(), String> {
        let path = self.root.join(file);
        let j = Json::parse(&v.to_string()).map_err(|e| format!("json: {e:?}"))?;
        let name = self.docs.name_for(&path);
        self.docs
            .write(&name, &path, &j, Some(0o600))
            .map(|_| ())
            .map_err(|e| format!("write {file}: {e:?}"))
    }

    fn save_questions(&self, qs: &[Question]) -> Result<(), String> {
        self.save(
            "questions.json",
            &serde_json::to_value(qs).map_err(|e| e.to_string())?,
        )
    }

    fn save_ideas(&self, is: &[Idea]) -> Result<(), String> {
        self.save(
            "ideas.json",
            &serde_json::to_value(is).map_err(|e| e.to_string())?,
        )
    }

    /// `_unique_question_key`: öteki kimliklerin anahtarlarıyla çakışmayan 16 hex.
    fn unique_key(&self, hex: Hex) -> String {
        let mut taken = std::collections::HashSet::new();
        let steward_dir = self.reader.root("default");
        for other in cops_ep_steward::post::discover_ids(&steward_dir) {
            if other != self.sid {
                if let Ok(qs) = self.reader.questions(&other) {
                    taken.extend(qs.into_iter().map(|q| q.key).filter(|k| !k.is_empty()));
                }
            }
        }
        loop {
            let k = hex(8);
            if !taken.contains(&k) {
                return k;
            }
        }
    }

    /// `_new_id(prefix)`: `<prefix><yyyymmdd_HHMMSS>_<4 hex>` (yerel saat).
    fn new_id(prefix: &str, now: f64, hex: Hex) -> String {
        use chrono::TimeZone;
        let stamp = chrono::Local
            .timestamp_opt(now as i64, 0)
            .single()
            .map(|d| d.format("%Y%m%d_%H%M%S").to_string())
            .unwrap_or_default();
        format!("{prefix}{stamp}_{}", hex(2))
    }

    /// `add_question_ex`: (kayıt, `new|reasked|same|merged|promoted`). Boş metin `Err("empty question")`.
    pub fn add_question_ex(
        &self,
        ask: Ask<'_>,
        now: f64,
        hex: Hex,
    ) -> Result<(Question, AddKind), String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let mut mint = || Minted {
            id: Self::new_id("q", now, &mut *hex),
            key: String::new(),
        };
        // anahtar yalnız YENİ soruda gerekir: çekirdek `mint`i o zaman çağırır; ikinci geçişte anahtarı doldur
        let before = qs.len();
        let Added { index, kind, dirty } =
            store::add_question_ex(&mut qs, ask, now, &mut mint).map_err(|e| e.to_string())?;
        if kind == AddKind::New && qs.len() > before {
            qs[index].key = self.unique_key(hex);
        }
        if dirty {
            self.save_questions(&qs)?;
        }
        Ok((qs[index].clone(), kind))
    }

    /// `answer_question`: `None` = soru yok / `only_open` iken açık değil. Boş cevap `Err("empty answer")`.
    pub fn answer_question(
        &self,
        reply: Reply<'_>,
        now: f64,
        hex: Hex,
    ) -> Result<Option<Question>, String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let mut mint = || Minted {
            id: Self::new_id("q", now, &mut *hex),
            key: String::new(),
        };
        let before = qs.len();
        let res =
            store::answer_question(&mut qs, reply, now, &mut mint).map_err(|e| e.to_string())?;
        let index = match res {
            Answered::Missing => return Ok(None),
            Answered::Deferred(i) => i,
            Answered::Done { index, .. } => index,
        };
        if qs.len() > before {
            let k = self.unique_key(hex);
            let last = qs.len() - 1;
            qs[last].key = k;
        }
        self.save_questions(&qs)?;
        Ok(Some(qs[index].clone()))
    }

    fn mutate<F: FnOnce(&mut Vec<Question>) -> bool>(&self, f: F) -> Result<bool, String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let hit = f(&mut qs);
        if hit {
            self.save_questions(&qs)?;
        }
        Ok(hit)
    }

    /// `escalate_routine`: bulunan soru.
    pub fn escalate_routine(&self, id: &str) -> Result<Option<Question>, String> {
        let _l = self.lock()?;
        let mut qs = self.reader.questions(&self.sid)?;
        let Some(i) = store::escalate_routine(&mut qs, id) else {
            return Ok(None);
        };
        self.save_questions(&qs)?;
        Ok(Some(qs[i].clone()))
    }

    pub fn mark_delivered(&self, id: &str, now: f64) -> Result<bool, String> {
        self.mutate(|qs| store::mark_delivered(qs, id, now))
    }

    pub fn mark_undeliverable(&self, id: &str, why: &str, now: f64) -> Result<bool, String> {
        self.mutate(|qs| store::mark_undeliverable(qs, id, why, now))
    }

    /// `add_idea`: yeni fikir. Boş metin `Err("empty idea")`.
    pub fn add_idea(
        &self,
        text: &str,
        source: &str,
        project: &str,
        now: f64,
        hex: Hex,
    ) -> Result<Idea, String> {
        let _l = self.lock()?;
        let mut ideas = self.reader.ideas(&self.sid)?;
        let mut new_id = || Self::new_id("i", now, &mut *hex);
        let i = store::add_idea(&mut ideas, text, source, project, now, &mut new_id)
            .map_err(|e| e.to_string())?;
        self.save_ideas(&ideas)?;
        Ok(ideas[i].clone())
    }

    /// `log_event`: `now` epoch (damga yerel saat).
    pub fn log(&self, event: &str, fields: Vec<(&str, Json)>, now: f64) {
        self.reader.append_log(&self.sid, event, fields, now);
    }
}
