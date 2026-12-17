//! G8e tüketici ucu: `POST /api/steward/brain` (beyin başlat/durdur). VARSAYILAN KAPALI: YALNIZ durum dizininde
//! [`ACTIVATION_FILE`] varsa, tek kullanıcı kipinde ve gömen ikili [`crate::Hooks::steward_brain`] verdiyse kaydedilir (gerçek
//! uygulama steward motoruna bağlı olduğundan çekirdek `copsd` onu import ETMEZ). `SET_PATHS`in ÖTEKİ uçları KAYDEDİLMEZ.
//! Kapı `None` derse gövde Python'a gider. Geri dönüş: dosyayı sil + restart, ya da `front_force_proxy`ye `/api/steward/brain`
//! + SIGHUP.
use crate::routes::RouteCtx;
use cops_ep_steward::sethook::StewardSetHook;
use cops_ep_steward::setports::SetPorts;
use cops_proxy::routes::RouteTable;
use cops_state::{StateDir, StateDocs};
use std::sync::Arc;

/// Durum dizinindeki etkinleştirme dosyası (copsd-ent aynı dosyaya bakarak motor kapısını kurar).
pub const ACTIVATION_FILE: &str = "front_brain_local";
pub const PATH: &str = "/api/steward/brain";

/// [`crate::Hooks::steward_brain`] taşıyıcısı (`RouteCtx` `Debug` ister).
#[derive(Clone)]
pub struct BrainPorts(pub Arc<dyn SetPorts>);

impl std::fmt::Debug for BrainPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BrainPorts")
    }
}

pub(crate) fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    let Some(BrainPorts(ports)) = ctx.steward_brain.clone() else {
        return;
    };
    if ctx.multi_user || !ctx.state_dir.join(ACTIVATION_FILE).is_file() {
        return;
    }
    let docs = Arc::new(
        StateDocs::new(StateDir::at(&ctx.state_dir))
            .with_logger(|m| eprintln!("copsd: statedocs {m}")),
    );
    let hook = StewardSetHook::new(docs, ctx.wake.clone(), ports, ctx.multi_user);
    table.post(PATH, Arc::new(hook));
    eprintln!("copsd: {PATH} (G8e) Rust'ta");
}
