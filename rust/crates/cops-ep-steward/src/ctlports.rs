//! G7 dilim 47: `POST /api/steward/{shutdown,tick,tour,up,job/submit,review/exclude}` için DIŞ DÜNYA kapıları. Bu uçlar belge/ayar
//! yazar ama Python'da motor (`tick_once`, `run_tour`), beyin oturumu başlatma (`brain_start`), `models.tsv` geri açma
//! (`close.uncomment_models`), proje klasörü çözümü (`_project_cwd`: roster + instance + canlı süreç taraması), süreç içi `recent`
//! bellek kaydı (`_remember_dry`) ve varaka iş servisine HTTP (`sj.submit_job`, `_notify_approvals`) gibi dış durumlara da
//! dokunur. `copsd` bağlarken gerçek uygulamayı verir (rs-stew.md B13); testte sahte.
//!
//! Kural ([`crate::setports::SetPorts`] ile AYNI): `None` dönen yöntem "bilinmiyor" demektir ve istek Python'a bırakılır; kapılar
//! yan etkiden ÖNCE sorulur (dönüşü `None` olabilecek yan etkili yöntemler istisna: aşağıda her birinde yazılı). ASLA süreç
//! öldürme kodu buraya girmez: `tick`/`tour` motorun işidir, beyin durdurma/başlatma gerçek uygulamanın `kill.py` yoludur.
use cops_state::Json;

/// `sj.submit_job` çağrısı (Python `http_job_submit` kapılarından geçmiş, çözülmüş girdi).
#[derive(Debug, Clone, PartialEq)]
pub struct JobSubmit {
    /// Kimlik (`sid`).
    pub sid: String,
    pub project: String,
    pub kind: String,
    /// `params` (nesne).
    pub params: Json,
    pub spec_text: String,
    /// `sj.resolve_local_files` çıktısı (mutlak yollar, yinelemesiz).
    pub files: Vec<String>,
    pub service: String,
    /// `int(priority) if isinstance(priority, int) and not bool else None`.
    pub priority: Option<i64>,
    /// `str(data.get("approval_ref") or "")`.
    pub approval_ref: String,
    /// `_name_host(project) or LOCAL_HOST_NAME` (`"local"`).
    pub host: String,
}

pub trait CtlPorts: Send + Sync {
    /// `tick_once("manual", sid)`: bir tam tick koşturur, yanıt gövdesi aynen. `None` = Python'a (tick koşturulmadan).
    fn tick_manual(&self, sid: &str) -> Option<Json>;
    /// `run_tour(force=True, cfg=steward_config(sid))`: bir tur, yanıt gövdesi aynen. `None` = Python'a (tur koşturulmadan).
    fn tour_forced(&self, sid: &str) -> Option<Json>;
    /// `with _ctx(sid).lock: brain_start(steward_config(sid))` (`up`); dönüş `brain` alanı. Kendi başına yan etkidir: yalnız Python'un
    /// da çağıracağı noktada çağrılır; `None` = Python'a (ayar yazımı ve `models.tsv` geri açma Python'da TEKRARLANIR: idempotent).
    fn brain_start(&self, sid: &str) -> Option<Json>;
    /// `close.uncomment_models(name) == "restored"` (`up`: `# CLOSED` satırı geri açıldı mı). `None` = Python'un yutmadığı istisna
    /// (Python'da 500): istek Python'a (ayar yazımı tekrarlanır, idempotent).
    fn reopen_models(&self, name: &str) -> Option<bool>;
    /// `_project_cwd(name)`: projenin YEREL klasörü ("" = bilinmiyor / uzak proje). Yalnız `files` boş değilken çağrılır.
    fn project_cwd(&self, name: &str) -> Option<String>;
    /// `_remember_dry` ın bellek kısmı: `_ctx(sid).recent.insert(0, entry)` + `del recent[RECENT_ACTIONS:]` (`entry` =
    /// `{ts, kind, name, reason, ok, dry, detail}`). Günlük satırını (`would:job_submit`) çağıran yazar.
    fn note_dry(&self, sid: &str, entry: &Json);
    /// `sj.submit_job(sid, project, kind, params, spec_text, files, service=, priority=, approval_ref=, host=)`: varaka'ya HTTP;
    /// dönüş yanıt nesnesi aynen. Kendi başına yan etkidir (istek gittikten sonra Python'a DEVİR YOK: `None` yalnız istek hiç
    /// gitmediyse).
    fn submit_job(&self, req: &JobSubmit) -> Option<Json>;
    /// `_notify_approvals(steward_config(sid))` (telefon bildirimi + `approval_phone` bayrağı). Python istisnayı yutar: dönüş yok.
    fn notify_approvals(&self, sid: &str);
}

/// `POST /api/steward/up` için iç uygulama: yalnız `reopen_models` gerçek (`models.tsv`); motor/varaka kapıları "bilinmiyor" (istek
/// Python'a). `brain_start` burada `None`dır, gömen ikili `BrainCtlPorts` ile sarar (`cops-steward-engine`).
pub struct UpPorts {
    pub docs: std::sync::Arc<cops_state::StateDocs>,
}

impl CtlPorts for UpPorts {
    fn tick_manual(&self, _: &str) -> Option<Json> {
        None
    }
    fn tour_forced(&self, _: &str) -> Option<Json> {
        None
    }
    fn brain_start(&self, _: &str) -> Option<Json> {
        None
    }
    fn reopen_models(&self, name: &str) -> Option<bool> {
        cops_state::closed::uncomment(&self.docs, name, false)
            .map_err(|why| eprintln!("copsd: models.tsv geri açma: {why} (Python'a)"))
            .ok()
    }
    fn project_cwd(&self, _: &str) -> Option<String> {
        None
    }
    fn note_dry(&self, _: &str, _: &Json) {}
    fn submit_job(&self, _: &JobSubmit) -> Option<Json> {
        None
    }
    fn notify_approvals(&self, _: &str) {}
}
