//! `cops steward [-s SID] on|off` (Python `commands/steward.py` `cmd_toggle`, `--all` HARİÇ): `steward.enabled` (ya da
//! `stewards.<SID>.enabled`) `on|off` yazar (`cops_ep_settings::merge::apply`), `enable|disable` denetim olayını ekler,
//! `on` iken modu açıklar. Python'a devir: `off --all`, birleştirme `Pass` döndürürse (hiçbir şey yazılmadan), bozuk ayar.

use cops_state::{Json, Map, StateDir, StateDocs};
use cops_steward_core::pyc;

pub(crate) fn mark_human_off(docs: &StateDocs, sid: &str, now: f64) {
    let root = cops_ep_steward::store::root(docs, sid);
    let _ = std::fs::create_dir_all(&root);
    let wait = std::time::Duration::from_secs(10);
    let Ok(_lock) = cops_state::fsutil::FileLock::exclusive_within(&root.join(".lock"), wait)
    else {
        return;
    };
    let path = root.join("state.json");
    let mut st = match cops_ep_steward::store::load(docs, &path) {
        Some(Some(Json::Object(m))) => m,
        Some(None) => Map::new(),
        _ => return, // bozuk belge: Python gibi ezilmez
    };
    st.insert("human_off".into(), Json::Float(now));
    let _ = docs.write(&docs.name_for(&path), &path, &Json::Object(st), Some(0o600));
}

/// `on`: true. `None` = Python'a.
pub fn run(claudeops_dir: &str, sid: &str, on: bool, now: f64) -> Option<(String, i32)> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let ro = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    cops_ep_steward::store::settings(&ro)?; // bozuk ayar: Python
    let val = if on { "on" } else { "off" };
    let mut blk = Map::new();
    blk.insert("enabled".into(), Json::from(val));
    let mut body = Map::new();
    if sid == "default" {
        body.insert("steward".into(), Json::Object(blk));
    } else {
        let mut per = Map::new();
        per.insert(sid.to_string(), Json::Object(blk));
        body.insert("stewards".into(), Json::Object(per));
    }
    match cops_ep_settings::merge::apply(
        &docs,
        &StateDir::at(claudeops_dir),
        cops_ep_settings::merge::SETTINGS_PATH,
        Json::Object(body).to_compact().as_bytes(),
    ) {
        cops_ep_settings::merge::Outcome::Reply(_) => {}
        cops_ep_settings::merge::Outcome::Pass => return None,
    }
    if !on {
        // py `_mark_human_off`: kota bekçisi insanın kapattığı kimliği kendiliğinden açmaz (best-effort)
        mark_human_off(&docs, sid, now);
    }
    // `_audit_cli`: caller/cwd/ppid (best-effort)
    if let Ok(cwd) = std::env::current_dir() {
        let root = cops_ep_steward::store::root(&docs, sid);
        let stamp = pyc::localtime(now).format("%Y-%m-%dT%H:%M:%S").to_string();
        #[allow(unsafe_code)]
        let ppid = i64::from(unsafe { libc::getppid() });
        cops_ep_steward::logwrite::log_event(
            &docs,
            &root,
            if on { "enable" } else { "disable" },
            vec![
                ("source", Json::from("cli")),
                (
                    "caller",
                    Json::Str(std::env::var("COPS_NAME").unwrap_or_default()),
                ),
                ("cwd", Json::Str(cwd.to_string_lossy().into_owned())),
                ("ppid", Json::Int(ppid)),
            ],
            &stamp,
            now,
        );
    }
    let tag = if sid == "default" {
        String::new()
    } else {
        format!(" [{sid}]")
    };
    let mut out = format!(
        "✓ değnekçi{tag} {} (panel çalışıyorsa bir sonraki tick'ten itibaren geçerli)\n",
        if on { "AÇIK" } else { "KAPALI" }
    );
    if on {
        let cfg = cops_ep_steward::store::settings(&ro)?
            .steward_config(sid)
            .ok()?;
        let flag = if sid == "default" {
            String::new()
        } else {
            format!(" -s {sid}")
        };
        match cfg.get("mode") {
            Some(Json::Str(m)) if m == "observe" => out.push_str(&format!(
                "  mod=observe: oturumlara DOKUNULMAZ, yapılacaklar `would:` olarak kaydedilir, günde bir özet gelir (act için: py/cops steward{flag} config mode act)\n"
            )),
            Some(Json::Str(_)) => out.push_str("  mod=act: değnekçi oturumları açar/durdurur/direktif verir\n"),
            _ => return None,
        }
    }
    Some((out, 0))
}
