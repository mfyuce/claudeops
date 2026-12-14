//! Reviewer koşucusu (Python `commands/web_review.py`). D1: argv kurucuları + ortam, hepsi SAF (docs/rs-c9.md).
//! D2: yuva tablosu + Evren ölçekleyici (saat ve ağ kancayla).
//! D3: `IoLog`, çıktı metni yardımcıları ve saf sonuç kararı (`outcome`).
//! D5: restart sahiplenmesi (`adopt`, `Runner::recover_on_start`), self doğrulama (`selfverify`), açık koşu bekçisi (`guards`).
//! D6: tick yan işleri (`side`: yazanlar), `-prv` saklama + Fable dizini (`revstore`), git/gh/glab kapısı (`gitrun`).
//! D4: koşu yürütücüsü (`runner`), gerçek süreç/dosya uygulayıcısı (`env`, `fsx`, `lesson`); tek `unsafe` yeri `sys`.
#![deny(unsafe_code)]
pub mod adopt;
pub mod argv;
pub mod env;
pub mod evren_scale;
pub mod fsx;
pub mod gitrun;
pub mod guards;
pub mod iolog;
pub mod job;
pub mod lesson;
pub mod outcome;
pub mod redact_guard;
pub mod revstore;
pub mod runner;
pub mod secret;
pub mod selfverify;
pub mod side;
pub mod slots;
pub mod sys;
pub mod text;
pub mod verify;
