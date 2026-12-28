//! C8b: değnekçi motorunun GÖLGE kip iskeleti (`docs/rs-stew.md` "C8b plan", tasarım `docs/rs-c8-steward-engine-design.md`).
//!
//! Bir gölge tick: kimliğin ayarı ve belgeleri SALT OKUNUR ([`reader`]), görünümler kurulur ([`views`]), C8a saf zinciri
//! (`cops_steward_core::compose::compose_tick`) koşar ve sonuç YALNIZ motorun kendi gölge db'sine yazılır ([`shadowdb`]).
//! Hiçbir eylem uygulanmaz: tmux, süreç açma, ağ yazımı ve `cops-state` yazıcıları bu crate'te YOKTUR. Henüz bağlanmamış
//! girdiler her satırın `gaps` listesinde adıyla durur (karşılaştırma raporu bunları ayrı sınıflar).
pub mod apply;
pub mod audit;
pub mod brainlife;
pub mod brainopts;
pub mod brainws;
pub mod callers;
pub mod cardjob;
pub mod closectx;
pub mod compare;
pub mod convert;
pub mod delivery;
pub mod directive_in;
pub mod engine;
pub mod extras;
pub mod facts;
pub mod gate;
pub mod httpface;
pub mod ideaexport;
pub mod jobpoll;
pub mod jobport;
pub mod live;
pub mod manualtour;
pub mod localsess;
pub mod mcpsteward;
pub use cops_review_core::ntfy;
pub mod persist;
pub mod qa_in;
pub mod question_detail;
/// `qa_log` ortak crate'te (`cops-ep-steward::qalog`: rsproc `steward answer` da kullanır); eski yol korunur.
pub mod qalog {
    pub use cops_ep_steward::qalog::*;
}
pub mod live_wire;
pub mod quotaguard;
pub mod reader;
pub mod realfx;
pub mod realports;
pub mod realports_brain;
pub mod realports_brainctl;
pub mod realports_brainwire;
pub mod realports_dir;
pub mod realports_get;
pub mod realports_handover;
pub mod realports_misc;
pub mod realports_ops;
pub mod realports_post;
pub mod realports_qhost;
pub mod realports_quota;
pub mod realports_sess;
pub mod realports_tourctx;
pub mod realports_tz;
pub mod realports_wire;
pub mod realports_wiredata;
pub mod remote;
pub mod remote_facts;
pub mod remotesess;
pub mod sendfx;
pub mod shadow;
pub mod shadowdb;
pub mod sidebind;
pub mod statusfile;
pub mod storewrite;
pub mod tickloop;
pub mod tickpost;
pub mod tickprep;
pub mod tickside;
pub mod ticktail;
pub mod tododoc;
pub mod todofs;
pub mod tourrun;
pub mod varaka_http;
pub mod views;
pub mod wake;
pub mod worldx;
