//! Reviewer koşucusu (Python `commands/web_review.py`). D1: argv kurucuları + ortam, hepsi SAF (docs/rs-c9.md).
//! D2: yuva tablosu + Evren ölçekleyici (saat ve ağ kancayla).
//! D3: `IoLog`, çıktı metni yardımcıları ve saf sonuç kararı (`outcome`).
#![forbid(unsafe_code)]
pub mod argv;
pub mod evren_scale;
pub mod iolog;
pub mod job;
pub mod outcome;
pub mod redact_guard;
pub mod secret;
pub mod slots;
pub mod text;
pub mod verify;
