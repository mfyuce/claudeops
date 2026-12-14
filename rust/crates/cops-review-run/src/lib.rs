//! Reviewer koşucusu (Python `commands/web_review.py`). D1: argv kurucuları + ortam, hepsi SAF (docs/rs-c9.md).
//! D2: yuva tablosu + Evren ölçekleyici (saat ve ağ kancayla).
#![forbid(unsafe_code)]
pub mod argv;
pub mod evren_scale;
pub mod job;
pub mod secret;
pub mod slots;
pub mod verify;
