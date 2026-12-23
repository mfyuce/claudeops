//! `web_steward._close_ctx` G/Ç ucu (C8b dilim 3b): `iş yok` kapatma kararının bekleyen-şey kümeleri, SALT OKUNUR.
//!
//! Saf gövde `cops_steward_core::tickctx::close_ctx` (C8a). Burada yalnız kaynaklar: sorular/işler (`reader`), reviewer
//! kimliklerinin `findings.json`ı. Henüz bağlanmayanlar boş döner ve satırın `gaps` listesinde `close_ctx_live` olarak durur:
//! koşan review anahtarları (`web_review.running_keys`, süreç belleği), ilerletme adayları (`_advance_candidates`) ve ders
//! satırları (`_lessons`: `ucli-lessons.md`).
use crate::reader::Reader;
use cops_ep_steward::post;
use cops_steward_core::lessons::Lesson;
use cops_steward_core::nowork::NoWorkCtx;
use cops_steward_core::tickctx::{close_ctx, CloseIo};
use cops_steward_core::types::{Config, Question};
use serde_json::{Map, Value};

/// (ders satırları, kimlik durumları, ilerletme adayları ya da okuma hatası)
pub type CloseInputs<'a> = (
    &'a [Lesson],
    &'a [Map<String, Value>],
    &'a Result<Vec<Map<String, Value>>, String>,
);

pub struct FileCloseIo<'a> {
    pub reader: &'a Reader,
    pub sid: &'a str,
    pub reviewers: Vec<String>,
    pub lessons: Vec<Lesson>,
    pub states: Vec<Map<String, Value>>,
    pub advance: Result<Vec<Map<String, Value>>, String>,
}

impl CloseIo for FileCloseIo<'_> {
    fn questions(&mut self) -> Result<Vec<Question>, String> {
        self.reader.questions(self.sid)
    }
    fn answers(&mut self) -> Result<Vec<Question>, String> {
        self.reader.questions(self.sid)
    }
    fn jobs(&mut self) -> Result<Vec<Map<String, Value>>, String> {
        self.reader.jobs(self.sid)
    }
    fn reviewer_ids(&mut self) -> Result<Vec<String>, String> {
        Ok(self.reviewers.clone())
    }
    fn findings(&mut self, rsid: &str) -> Result<Vec<Value>, String> {
        self.reader.findings(rsid)
    }
    fn advance_candidates(&mut self) -> Result<Vec<Map<String, Value>>, String> {
        self.advance.clone()
    }
    fn running_keys(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn lessons(&mut self) -> Result<(Vec<Lesson>, Vec<Map<String, Value>>), String> {
        Ok((self.lessons.clone(), self.states.clone()))
    }
}

/// `compose_tick`in `close_ctx` geri çağrısının değeri: `(NoWorkCtx, errors)`.
pub fn read_close_ctx(
    reader: &Reader,
    sid: &str,
    cfg: &Config,
    settings: &cops_state::settings::Settings,
    now: f64,
    inputs: CloseInputs<'_>,
) -> (NoWorkCtx, Vec<String>) {
    let reviewers: Vec<String> = post::reviewer_ids(settings).into_iter().collect();
    let mut io = FileCloseIo {
        reader,
        sid,
        reviewers,
        lessons: inputs.0.to_vec(),
        states: inputs.1.to_vec(),
        advance: inputs.2.clone(),
    };
    let ctx = close_ctx(cfg.review_auto_approve, &cfg.lessons_project, now, &mut io);
    let nw = serde_json::from_value::<NoWorkCtx>(ctx.to_doc()).unwrap_or_default();
    (nw, ctx.errors)
}
