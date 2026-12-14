//! `cops steward [-s SID] on|off` (Python `commands/steward.py` `cmd_toggle`, `--all` HARİÇ): `steward.enabled` (ya da
//! `stewards.<SID>.enabled`) `on|off` yazar (`cops_ep_settings::merge::apply`), `enable|disable` denetim olayını ekler,
//! `on` iken modu açıklar. Python'a devir: `off --all`, birleştirme `Pass` döndürürse (hiçbir şey yazılmadan), bozuk ayar.

use cops_state::{Json, Map, StateDir, StateDocs};
use cops_steward_core::pyc;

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
