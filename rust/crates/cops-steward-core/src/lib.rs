//! Değnekçi (steward) SAF çekirdeği: `py/claudeops/steward.py`'nin G/Ç'siz kısmının birebir Rust karşılığı.
//!
//! Kurallar: dosya/süreç/ağ/saat okuması YOK (saat `now` parametresiyle gelir); davranış Python ile aynıdır
//! (parite: `tests/parity`, eşleme tablosu: `docs/rs-stew.md`). Sabitler ve veri tipleri `parity/gen.py` ile üretilir.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod advance;
pub mod ask;
pub mod cards;
pub mod closing;
pub mod compose;
#[allow(clippy::expect_used)] // sabit desenler: derleme `generated` + parite testleriyle sınanır
#[rustfmt::skip]
pub mod consts_gen;
pub mod explain;
pub mod gates;
pub mod generic;
pub mod hosthealth;
pub mod identity;
pub mod idle;
pub mod idletext;
pub mod inserts;
pub mod jobs;
pub mod jobs2;
pub mod keepwarm;
pub mod launch;
pub mod lessons;
pub mod logdedup;
pub mod markers;
pub mod mask;
pub mod notify;
pub mod nowork;
pub mod observe;
pub mod prompts;
pub mod questions;
pub mod quota;
pub mod recovery;
pub mod report;
pub mod sendflow;
pub mod store;
pub mod tbd;
pub mod tbd_bridge;
pub mod tbd_formats;
pub mod tick;
pub mod tickctx;
pub mod todoscan;
pub mod tour;
pub mod watchdecide;
#[rustfmt::skip]
mod types_gen;
#[rustfmt::skip]
mod unicode_gen;
pub mod pyc;
pub mod pylib;
pub mod types;
pub mod world;
