//! `cops steward panic [on|off|status] [--reason R]` (Python `commands/steward.py` `cmd_panic`, `steward.set_panic`).
//! Acil durdurma bayrağı: `steward/PANIC` (makine geneli, `default` kök) doğrudan yazılır/silinir; panel gerekmez.
//! Dosya içeriği `<%Y-%m-%dT%H:%M:%S yerel> <neden>\n` (neden boşsa `cli`). `-s SID` yok sayılır (Python da öyle).
//! Python'a devir: `--reason=R`, birden çok eylem, `-` ile başlayan neden, yazma/silme hatası (Python hatayı bildirir).

use cops_state::{StateDir, StateDocs};
use cops_steward_core::pyc;

#[derive(Debug, Clone, PartialEq)]
pub struct PanicArgs {
    pub action: String,
    pub reason: String,
}

/// `args`: `panic`ten SONRAKİ argümanlar. `None` = Python'a.
pub fn parse(args: &[&str]) -> Option<PanicArgs> {
    let (mut action, mut reason): (Option<String>, Option<String>) = (None, None);
    let mut rest = args;
    while let Some((a, tail)) = rest.split_first() {
        if *a == "--reason" {
            let (v, tail) = tail.split_first()?;
            if v.starts_with('-') || reason.replace((*v).to_string()).is_some() {
                return None;
            }
            rest = tail;
            continue;
        }
        if !matches!(*a, "on" | "off" | "status") || action.replace((*a).to_string()).is_some() {
            return None;
        }
        rest = tail;
    }
    Some(PanicArgs {
        action: action.unwrap_or_else(|| "status".into()),
        reason: reason.unwrap_or_default(),
    })
}

/// `None` = Python'a.
pub fn run(claudeops_dir: &str, a: &PanicArgs, now: f64) -> Option<(String, i32)> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let flag = cops_ep_steward::store::root(&docs, "default").join("PANIC");
    match a.action.as_str() {
        "on" => {
            std::fs::create_dir_all(flag.parent()?).ok()?;
            let why = if a.reason.is_empty() {
                "cli"
            } else {
                a.reason.as_str()
            };
            let stamp = pyc::localtime(now).format("%Y-%m-%dT%H:%M:%S").to_string();
            std::fs::write(&flag, format!("{stamp} {why}\n")).ok()?;
        }
        "off" => match std::fs::remove_file(&flag) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        },
        _ => {}
    }
    let state = if flag.exists() {
        "AÇIK (tüm kimlikler observe gibi)"
    } else {
        "kapalı"
    };
    Some((format!("ACİL DURDURMA: {state}\n"), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_forms() {
        let p = |v: &[&str]| parse(v);
        assert_eq!(p(&[]).unwrap().action, "status");
        assert_eq!(p(&["on", "--reason", "x y"]).unwrap().reason, "x y");
        assert_eq!(p(&["--reason", "r", "off"]).unwrap().action, "off");
        for bad in [
            &["on", "off"][..],
            &["zz"],
            &["--reason"],
            &["--reason=x"],
            &["--reason", "-x"],
            &["--reason", "a", "--reason", "b"],
        ] {
            assert_eq!(p(bad), None, "{bad:?}");
        }
    }
}
