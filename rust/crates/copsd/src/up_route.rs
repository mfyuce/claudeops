//! `POST /api/steward/up` (B13). VARSAYILAN KAPALI: YALNIZ durum dizininde [`ACTIVATION_FILE`] varsa, tek kullanıcı kipinde ve gömen
//! ikili [`crate::Hooks::steward_up`] verdiyse kaydedilir (beyni açan kapı steward motoruna bağlı, çekirdek `copsd` onu import ETMEZ).
//! `CTL_PATHS`in ÖTEKİ uçları KAYDEDİLMEZ. Kapı `None` derse gövde Python'a gider (ayar yazımı ve `models.tsv` geri açma Python'da
//! tekrarlanır: idempotent). Geri dönüş: dosyayı sil + restart, ya da `front_force_proxy`ye `/api/steward/up` + SIGHUP.
use crate::routes::RouteCtx;
use cops_ep_steward::ctlhook::StewardCtlHook;
use cops_ep_steward::ctlports::CtlPorts;
use cops_proxy::routes::RouteTable;
use cops_state::{StateDir, StateDocs};
use std::sync::Arc;

/// Durum dizinindeki etkinleştirme dosyası (copsd-ent aynı dosyaya bakarak motor kapısını kurar).
pub const ACTIVATION_FILE: &str = "front_steward_up_local";
pub const PATH: &str = "/api/steward/up";

/// [`crate::Hooks::steward_up`] taşıyıcısı: yazma kipindeki `StateDocs`tan kapıları kurar.
#[derive(Clone)]
pub struct UpFactory(pub Arc<dyn Fn(Arc<StateDocs>) -> Arc<dyn CtlPorts> + Send + Sync>);

impl std::fmt::Debug for UpFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UpFactory")
    }
}

pub(crate) fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    let Some(UpFactory(make)) = ctx.steward_up.clone() else {
        return;
    };
    if ctx.multi_user || !ctx.state_dir.join(ACTIVATION_FILE).is_file() {
        return;
    }
    let docs = Arc::new(
        StateDocs::new(StateDir::at(&ctx.state_dir))
            .with_logger(|m| eprintln!("copsd: statedocs {m}")),
    );
    let ports = make(docs.clone());
    let hook = StewardCtlHook::new(docs, ctx.wake.clone(), ports, ctx.multi_user);
    table.post(PATH, Arc::new(hook));
    eprintln!("copsd: {PATH} Rust'ta");
}
