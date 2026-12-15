//! `cops watch` (py/claudeops/commands/watch.py) Rust karşılığının dış-dünya çekirdeği (C11 CLI parçası, dilim 1).
//!
//! Bu dilimde: `SizeFollower` (pencere boyutu -> `/api/term/resize`), ekran kilidi kapısı (`web._screen_locked` +
//! `graphical_session.status`) ve `mirrors.focus_window` (`wmctrl -F -a`). Dış dünya (HTTP, loginctl, wmctrl) trait'lerin
//! arkasında; gerçek süreç/ağ yalnız `sys` içindeki gerçek uygulamalarda. Süreç ÖLDÜRME yok. TUI görüntüleyici (Screen,
//! Viewer, taşıyıcılar, tuş ayrıştırıcı) bu dilimde YOK ve `cops-rs watch` yolu bağlı DEĞİL: komut Python'a devredilir.
pub mod clients;
pub mod cmd;
pub mod context;
pub mod input;
pub mod keys;
pub mod net;
pub mod runner;
pub mod size;
pub mod sys;
pub mod text;
pub mod transport;
pub mod tty;
pub mod unitab;
pub mod view;
pub mod winact;
