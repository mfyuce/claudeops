//! G7 dilim 46: `POST /api/steward/{register,project,identity/create,identity/remove,config,quota,enable,brain}` için DIŞ DÜNYA
//! kapıları. Bu uçlar belge/ayar yazar ama Python'da süreç taraması, oturum başlatma/durdurma, uzak host önbelleği, roster
//! kaydı (`web._register_project`), `git init`, `models.tsv` düzenlemesi (`close.uncomment_models`), etiket dosyası ve çalışan
//! review işleri gibi dış durumlara da bakar. `copsd` bağlarken gerçek uygulamayı verir (rs-stew.md B12); testte sahte.
//!
//! Kural: `None` dönen yöntem "bilinmiyor" demektir ve istek Python'a bırakılır (hiçbir şey yazılmadan: kapılar yan etkiden ÖNCE
//! sorulur). İSTİSNA: `brain_control`, `register_project`, `git_init`, `reopen_models`, `remove_labels` kendi başına yan etkidir ve
//! yalnız Python'un da o noktada çağıracağı koşulda çağrılır; `reopen_models`/`remove_labels` Python'da `try/except` içindedir:
//! `None` = "istisna yutuldu" (yazım/günlük yok), isteği Python'a DEVRETMEZ (proje kaydı o noktada zaten yazılmıştır). ASLA süreç
//! öldürme kodu buraya girmez: durdurma `brain_control` gerçek uygulamasının işidir (`kill.py` yolu).
use cops_state::Json;

pub trait SetPorts: Send + Sync {
    /// `_running(brain_name) is not None` (`identity/remove`: çalışan beyin oturumu var mı).
    fn brain_running(&self, brain_name: &str) -> Option<bool>;
    /// `web_review.running_keys(sid)` (çalışan review işi anahtarları, sırasıyla).
    fn running_reviews(&self, sid: &str) -> Option<Vec<String>>;
    /// `http_brain`: `with _ctx(sid).lock: brain_start(cfg) if action == "start" else brain_stop(cfg)`; dönüş yanıt gövdesi.
    fn brain_control(&self, sid: &str, start: bool) -> Option<Json>;
    /// `hosts_mod.get_host(host) is not None`.
    fn host_known(&self, host: &str) -> Option<bool>;
    /// `_remote_files_gate(host, sid)` (`remote_actions` açık + kayıtlı + taze, geri çekilmede değil host).
    fn remote_files_gate(&self, host: &str, sid: &str) -> Option<bool>;
    /// `_in_remote_roster(name, host)` (host'un TAZE önbelleğinde `registered` satırı).
    fn in_remote_roster(&self, name: &str, host: &str) -> Option<bool>;
    /// `name in (_act("fleet_status") or {})`.
    fn fleet_has(&self, name: &str) -> Option<bool>;
    /// `_act("register_project", name, cwd, model=, cli=, lang=)` (roster + models.tsv; oturum açmaz). Yanıt gövdesi aynen.
    fn register_project(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        cli: &str,
        lang: &str,
    ) -> Option<Json>;
    /// `git init -q` (`cwd` içinde; hata Python'da yutulur).
    fn git_init(&self, cwd: &str);
    /// `close.uncomment_models(name) == "restored"`; `None` = Python'un yuttuğu istisna (günlük yazılmaz).
    fn reopen_models(&self, name: &str) -> Option<bool>;
    /// `labels.auto_remove(project)`: kalkan etiketler (boşsa dosyaya/loga dokunulmaz); `None` = Python'un yuttuğu istisna.
    fn remove_labels(&self, project: &str) -> Option<Vec<String>>;
}

/// Hiçbir şey bilmeyen kapı: her yöntem `None` (istek Python'a). İki kullanım: `shutdown_start --only`nun `phase="paused"`
/// upsert'i (hiçbir kapı çağrılmaz: `host` alanı yok, `remove_labels` yalnız paused/done -> planned/planning geçişinde) ve
/// yalnız bir kapısı gerçek olan sarmalayıcıların iç uygulaması (`BrainSetPorts<NoSetPorts>`).
pub struct NoSetPorts;

impl SetPorts for NoSetPorts {
    fn brain_running(&self, _: &str) -> Option<bool> {
        None
    }
    fn running_reviews(&self, _: &str) -> Option<Vec<String>> {
        None
    }
    fn brain_control(&self, _: &str, _: bool) -> Option<Json> {
        None
    }
    fn host_known(&self, _: &str) -> Option<bool> {
        None
    }
    fn remote_files_gate(&self, _: &str, _: &str) -> Option<bool> {
        None
    }
    fn in_remote_roster(&self, _: &str, _: &str) -> Option<bool> {
        None
    }
    fn fleet_has(&self, _: &str) -> Option<bool> {
        None
    }
    fn register_project(&self, _: &str, _: &str, _: &str, _: &str, _: &str) -> Option<Json> {
        None
    }
    fn git_init(&self, _: &str) {}
    fn reopen_models(&self, _: &str) -> Option<bool> {
        None
    }
    fn remove_labels(&self, _: &str) -> Option<Vec<String>> {
        None
    }
}
