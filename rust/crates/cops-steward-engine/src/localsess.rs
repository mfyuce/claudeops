//! C8d dilim 24: yerel oturum/tmux OKUMA bağı (rs/prov + rs/tmux kütüphaneleri üzerine; anahtar KAPALI). `Effects`ın üç okuma yöntemi:
//! `local_tmux_session` (`_running` + `is_tmux_backed`), `box_has_typed_input` (`tmux_pane_snapshot` + `typed_input_in_box`) ve
//! `dialog_refusal` (`open_dialog_reason` + `send_refused_dialog` olayı). Gönderim/başlatma/durdurma burada YOK (sonraki dilimler).
use serde_json::{json, Value};

/// `_running(name)` sonucundan gereken alanlar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSess {
    pub name: String,
    pub cli: String,
    pub cwd: String,
    pub sid: Option<String>,
    pub pid: u32,
}

/// Yerel oturum/pane okuma portu. Gerçeği [`crate::live::LiveFacts`] (procscan + `cops-tmux`), testte sahte.
pub trait Local {
    /// `_running(name)`: AD TAM eşleşen çalışan yerel oturum.
    fn session(&mut self, name: &str) -> Option<LocalSess>;
    /// `is_tmux_backed(pid)`.
    fn tmux_backed(&mut self, pid: u32) -> bool;
    /// `tmux_pane_snapshot(name)[1]`: görünür ekran, renkli (`-e`); okunamazsa `None`.
    fn pane_ansi(&mut self, name: &str) -> Option<String>;
    /// `open_dialog_reason(cli, cwd, sid, pid)`: "" = diyalog yok.
    fn open_dialog_reason(&mut self, s: &LocalSess) -> String;
    /// `strip_ansi(tmux_capture(name))` (son 2000 satır); okunamazsa `None`.
    fn capture_plain(&mut self, _name: &str) -> Option<String> {
        None
    }
    /// `tmux_send_keys(name, text, settle_delay=)` (gizli girdi koruması AÇIK): gönderildi mi.
    fn send_text(&mut self, _name: &str, _text: &str, _settle_secs: f64) -> bool {
        false
    }
    /// `tmux_capture(name)`: son 2000 satır, renkli (`-e`); okunamazsa `None`.
    fn capture_ansi(&mut self, _name: &str) -> Option<String> {
        None
    }
    /// `tmux_send_raw(name, data, guard=True)`: ham veri (Enter eklenmez); gönderildi mi.
    fn send_raw(&mut self, _name: &str, _data: &str) -> bool {
        false
    }
    /// Kayıtlı klasörde güven diyaloğunu geç (`trust_dialog.handle`); varsayılan: geçme (kör tuş YOK).
    fn recover_trust(&mut self, _name: &str) -> bool {
        false
    }
}

/// py `s is not None and is_tmux_backed(s.pid)`.
pub fn local_tmux_session(l: &mut dyn Local, name: &str) -> bool {
    match l.session(name) {
        Some(s) => l.tmux_backed(s.pid),
        None => false,
    }
}

/// py `_box_has_typed_input(name, cli)`: pane okunamaz / kutu bulunamaz / hata = `false` (eski davranış: dürtme gider).
/// `ucli` kutusu (`ucli>` istemi) ayrı okuyucu ister: bu dilimde BAĞLANMADI, `false`.
pub fn box_has_typed_input(l: &mut dyn Local, name: &str) -> bool {
    let cli = l.session(name).map(|s| s.cli).unwrap_or_default();
    if cli == "ucli" {
        return false;
    }
    l.pane_ansi(name)
        .and_then(|t| cops_tmux::typed_input_in_box(&t))
        == Some(true)
}

/// py `_dialog_refusal(s, sid)`: açık diyalog varsa `(olay alanları, sonuç)`.
pub fn dialog_refusal(l: &mut dyn Local, name: &str) -> Option<(String, Value)> {
    let s = l.session(name)?;
    let reason = l.open_dialog_reason(&s);
    if reason.is_empty() {
        return None;
    }
    Some((
        reason,
        json!({"ok": false, "error": "question_open", "code": "question_open", "name": s.name}),
    ))
}
