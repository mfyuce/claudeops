//! C8d dilim 32: `_send_verified` (teslim doğrulaması): gönder, sonra pane'i oku; giriş kutusunda `[Pasted text]` ya da mesajın kendisi
//! (gönderilmemiş düz metin) kaldıysa Enter (en çok 3; ikinciden itibaren önce boşluk), mesaj kutu DIŞINDA hiç görünmüyorsa yeniden gönder
//! (en çok 2, gönderim öncesi sayımla: eski aynı başlık yanıltmaz). Gönderim/bekleme/pane okuma enjekte edilir (sahte pane). Anahtar KAPALI.
use crate::localsess::Local;

pub const DELIVERY_VERIFY_POLLS: usize = 12;
pub const DELIVERY_VERIFY_DELAY: f64 = 1.0;
pub const DELIVERY_MAX_ENTERS: usize = 3;
pub const DELIVERY_NUDGE_DELAY: f64 = 0.3;
pub const DELIVERY_MAX_RESENDS: usize = 2;

/// py `_pane_norm`: ANSI atılır, TÜM boşluklar silinir.
pub fn pane_norm(text: &str) -> String {
    cops_tmux::strip_ansi(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn count(hay: &str, needle: &str) -> usize {
    if needle.is_empty() {
        0
    } else {
        hay.matches(needle).count()
    }
}

/// py `_send_verified`: `delivered` | `failed` | `unverified`.
pub fn send_verified(
    local: &mut dyn Local,
    name: &str,
    cli: &str,
    message: &str,
    send: &mut dyn FnMut(&mut dyn Local, &str, &str) -> bool,
    sleep: &mut dyn FnMut(f64),
) -> &'static str {
    let head: String = pane_norm(message).chars().take(40).collect();
    let first = local.capture_ansi(name).unwrap_or_default();
    let first_box = cops_tmux::input_box(&first);
    let before = count(
        &pane_norm(
            first_box
                .as_ref()
                .map_or(first.as_str(), |b| b.outside.as_str()),
        ),
        &head,
    );
    if !send(local, name, message) {
        return "failed";
    }
    if cli == "ucli" || head.is_empty() {
        return "unverified";
    }
    let (mut enters, mut resends) = (0usize, 0usize);
    for i in 0..DELIVERY_VERIFY_POLLS {
        sleep(DELIVERY_VERIFY_DELAY);
        let raw = local.capture_ansi(name).unwrap_or_default();
        let (outside, unsent) = match cops_tmux::input_box(&raw) {
            Some(b) => {
                let unsent = pane_norm(&b.plain).contains("[Pastedtext")
                    || pane_norm(&b.typed).contains(&head);
                (b.outside, unsent)
            }
            None => {
                let plain = cops_tmux::strip_ansi(&raw);
                let lines: Vec<&str> = plain.lines().collect();
                let tail = lines[lines.len().saturating_sub(12)..].join("\n");
                (raw.clone(), pane_norm(&tail).contains("[Pastedtext"))
            }
        };
        if unsent {
            if enters >= DELIVERY_MAX_ENTERS {
                return "failed";
            }
            if enters > 0 {
                local.send_raw(name, " ");
                sleep(DELIVERY_NUDGE_DELAY);
            }
            local.send_raw(name, "\r");
            enters += 1;
            continue;
        }
        if count(&pane_norm(&outside), &head) > before {
            return "delivered";
        }
        if i >= 3 && resends < DELIVERY_MAX_RESENDS {
            resends += 1;
            if !send(local, name, message) {
                return "failed";
            }
        }
    }
    "failed"
}
