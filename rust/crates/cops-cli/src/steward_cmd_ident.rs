//! `cops steward create|remove|transfer` ve `steward service add|rm` (CLI-2; Python `commands/steward.py` `cmd_create`,
//! `cmd_remove`, `cmd_transfer`, `cmd_service`). Bunlar PANEL istemcisi DEĞİL: yerel durumu doğrudan yazar
//! (`settings.json`, `.ownership.lock`, `services.json`, `projects.json`), bu yüzden `panel_api` kullanılmaz; yazım
//! `cops_ep_settings::merge::apply` (= `save_settings`), `cops-ep-steward` sarmalayıcıları (`cli_service_add`,
//! `cli_transfer_project`; sunucu ucuyla ortak çekirdek) ve `FileLock` ile yapılır.
//!
//! Python'a devir (argv aynen, yazım YOK): `-` ile başlayan değer, kısaltılmış/yinelenen/`=li` seçenek, seçeneklerden
//! SONRA konumsal, geçersiz `--role`/`--match`, boşluklu ad, `COPS_STEWARD`/db kipi, bozuk belge, kilit zaman aşımı,
//! canlı süreç taramasının güvenilmez olduğu durum (`remove`/`transfer`), `~kullanıcı`/göreli token yolu.

use cops_ep_steward::post::{cli_service_add, cli_transfer_project, Clock};
use cops_ep_steward::{logwrite, store};
use cops_state::fsutil::FileLock;
use cops_state::steward_settings::{brain_name_for, valid_custom_id};
use cops_state::{Json, Map, StateDir, StateDocs};
use cops_steward_core::pyc;
use std::time::Duration;

const ROLES: [&str; 3] = ["steward", "reviewer", "generic"];
const LOCK_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub enum IdentArgs {
    Create {
        sid: String,
        label: String,
        role: String,
    },
    Remove {
        sid: String,
    },
    Transfer {
        project: String,
        target: String,
        to: String,
        force: bool,
    },
    ServiceAdd {
        name: String,
        url: String,
        token_file: String,
        mtch: String,
        label: String,
    },
    ServiceRm {
        name: String,
    },
}

fn pos_ok(v: &str) -> bool {
    !v.is_empty() && !v.starts_with('-') && v == v.trim()
}

/// Seçenek değeri: boş olmayan, `-` ile başlamayan (argparse seçenek/negatif sayı yorumu yok).
fn val_ok(v: &str) -> bool {
    !v.is_empty() && !v.starts_with('-')
}

/// `a`: `steward`den SONRAKİ argümanlar (kimlik seçeneği ayrılmış). `None` = Python'a.
pub fn parse(a: &[&str]) -> Option<IdentArgs> {
    match a {
        ["create", sid, rest @ ..] if pos_ok(sid) => {
            let (mut label, mut role) = (None::<String>, None::<String>);
            let mut r = rest;
            while let Some((o, tail)) = r.split_first() {
                let (v, tail) = tail.split_first()?;
                match *o {
                    "--label" if label.is_none() && (v.is_empty() || val_ok(v)) => {
                        label = Some((*v).to_string());
                    }
                    "--role" if role.is_none() && ROLES.contains(v) => {
                        role = Some((*v).to_string());
                    }
                    _ => return None,
                }
                r = tail;
            }
            Some(IdentArgs::Create {
                sid: (*sid).into(),
                label: label.unwrap_or_default(),
                role: role.unwrap_or_else(|| "steward".into()),
            })
        }
        ["remove", sid] if pos_ok(sid) => Some(IdentArgs::Remove { sid: (*sid).into() }),
        ["transfer", project, rest @ ..] if pos_ok(project) => {
            let (target, mut r) = match rest.first() {
                Some(t) if !t.starts_with('-') => {
                    if !pos_ok(t) {
                        return None;
                    }
                    ((*t).to_string(), &rest[1..])
                }
                _ => (String::new(), rest),
            };
            let (mut to, mut force) = (None::<String>, false);
            while let Some((o, tail)) = r.split_first() {
                match *o {
                    "--force" if !force => {
                        force = true;
                        r = tail;
                    }
                    "--to" if to.is_none() => {
                        let (v, tail) = tail.split_first()?;
                        if !val_ok(v) {
                            return None;
                        }
                        to = Some((*v).to_string());
                        r = tail;
                    }
                    _ => return None,
                }
            }
            Some(IdentArgs::Transfer {
                project: (*project).into(),
                target,
                to: to.unwrap_or_default(),
                force,
            })
        }
        ["service", "add", name, rest @ ..] if pos_ok(name) => {
            let (mut url, mut tf, mut mtch, mut label) = (None, None, None, None::<String>);
            let mut r = rest;
            while let Some((o, tail)) = r.split_first() {
                let (v, tail) = tail.split_first()?;
                match *o {
                    "--url" if url.is_none() && val_ok(v) => url = Some((*v).to_string()),
                    "--token-file" if tf.is_none() && val_ok(v) => tf = Some((*v).to_string()),
                    "--match" if mtch.is_none() && (*v == "prefix" || *v == "exact") => {
                        mtch = Some((*v).to_string());
                    }
                    "--label" if label.is_none() && (v.is_empty() || val_ok(v)) => {
                        label = Some((*v).to_string());
                    }
                    _ => return None,
                }
                r = tail;
            }
            Some(IdentArgs::ServiceAdd {
                name: (*name).into(),
                url: url?,
                token_file: tf?,
                mtch: mtch.unwrap_or_else(|| "prefix".into()),
                label: label.unwrap_or_default(),
            })
        }
        ["service", "rm", name] if pos_ok(name) => Some(IdentArgs::ServiceRm {
            name: (*name).into(),
        }),
        _ => None,
    }
}

fn s(v: &str) -> Json {
    Json::from(v)
}

fn clock(now: f64) -> Clock {
    Clock {
        now,
        stamp: pyc::localtime(now).format("%Y-%m-%dT%H:%M:%S").to_string(),
        id_suffix: String::new(),
    }
}

fn cfg_str(cfg: &cops_state::steward_settings::StewardConfig, k: &str) -> Option<String> {
    cfg.get(k).and_then(Json::as_str).map(str::to_string)
}

/// `merge::apply` ile `save_settings(yama)`; `None` = Python'a (yazım olmadı).
fn save(claudeops_dir: &str, patch: Map) -> Option<()> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    match cops_ep_settings::merge::apply(
        &docs,
        &StateDir::at(claudeops_dir),
        cops_ep_settings::merge::SETTINGS_PATH,
        Json::Object(patch).to_compact().as_bytes(),
    ) {
        cops_ep_settings::merge::Outcome::Reply(_) => Some(()),
        cops_ep_settings::merge::Outcome::Pass => None,
    }
}

fn read_settings(claudeops_dir: &str) -> Option<cops_state::settings::Settings> {
    let ro = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    store::settings(&ro)
}

/// `None` = Python'a. `(stdout, çıkış kodu)`. `running`: `_project_running(ad)` (gerçek süreç taraması).
pub fn run(
    claudeops_dir: &str,
    a: &IdentArgs,
    running: &dyn Fn(&str) -> Option<bool>,
    now: f64,
) -> Option<(String, i32)> {
    match a {
        IdentArgs::Create { sid, label, role } => create(claudeops_dir, sid, label, role, now),
        IdentArgs::Remove { sid } => remove(claudeops_dir, sid, running, now),
        IdentArgs::Transfer {
            project,
            target,
            to,
            force,
        } => transfer(claudeops_dir, project, target, to, *force, running, now),
        IdentArgs::ServiceAdd {
            name,
            url,
            token_file,
            mtch,
            label,
        } => service_add(claudeops_dir, name, url, token_file, mtch, label, now),
        IdentArgs::ServiceRm { name } => service_rm(claudeops_dir, name),
    }
}

fn create(
    claudeops_dir: &str,
    sid: &str,
    label: &str,
    role: &str,
    now: f64,
) -> Option<(String, i32)> {
    let err = |m: String| Some((format!("{m}\n"), 1));
    if !valid_custom_id(sid) {
        return err(format!(
            "hata: geçersiz kimlik {}: ^[a-z]{{2,16}}$, rezerve değil ('default', 'all', ...), 'degnekci' ile başlamaz",
            pyc::repr_str(sid)
        ));
    }
    let settings = read_settings(claudeops_dir)?;
    if settings.steward_ids().iter().any(|i| i == sid) {
        return err(format!("hata: '{sid}' zaten tanımlı"));
    }
    let mut block = Map::new();
    block.insert("label".into(), s(label));
    block.insert("enabled".into(), s("off"));
    block.insert("mode".into(), s("observe"));
    if role != "steward" {
        block.insert("role".into(), s(role));
    }
    let mut per = Map::new();
    per.insert(sid.to_string(), Json::Object(block));
    let mut patch = Map::new();
    patch.insert("stewards".into(), Json::Object(per));
    save(claudeops_dir, patch)?;
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let root = store::root(&docs, sid);
    std::fs::create_dir_all(&root).ok()?;
    let c = clock(now);
    logwrite::log_event(
        &docs,
        &root,
        "create",
        vec![("label", s(label)), ("role", s(role)), ("source", s("cli"))],
        &c.stamp,
        now,
    );
    let cfg = read_settings(claudeops_dir)?.steward_config(sid).ok()?;
    let rootp = root.to_string_lossy().into_owned();
    let (mode, brain) = (cfg_str(&cfg, "mode")?, cfg_str(&cfg, "brain_name")?);
    let out = match cfg_str(&cfg, "role")?.as_str() {
        "reviewer" => format!(
            "✓ reviewer değnekçi '{sid}' oluşturuldu (KAPALI; beyin yok, proje sahibi olamaz, oturuma dokunmaz); dizin: {rootp}\n  açmak için: py/cops steward -s {sid} on\n"
        ),
        "generic" => format!(
            "✓ generic değnekçi '{sid}' oluşturuldu (KAPALI, mod={mode}, beyin={brain}, ana oturum {} + {}; beynin Opus/Fable/high isteği sahibin onayına bağlı); dizin: {rootp}\n  proje ekle/çıkar: py/cops steward -s {sid} set PROJE --phase planned / drop PROJE   açmak için: py/cops steward -s {sid} on\n",
            cfg_str(&cfg, "planned_model")?,
            cfg_str(&cfg, "planned_effort")?
        ),
        _ => format!(
            "✓ değnekçi '{sid}' oluşturuldu (KAPALI, mod={mode}, beyin={brain}); dizin: {rootp}\n  proje devri: py/cops steward transfer PROJE {sid}   açmak için: py/cops steward -s {sid} on\n"
        ),
    };
    Some((out, 0))
}

fn remove(
    claudeops_dir: &str,
    sid: &str,
    running: &dyn Fn(&str) -> Option<bool>,
    now: f64,
) -> Option<(String, i32)> {
    let err = |m: String| Some((format!("{m}\n"), 1));
    if sid == "default" {
        return err("hata: 'default' silinemez".into());
    }
    let settings = read_settings(claudeops_dir)?;
    if !settings.steward_ids().iter().any(|i| i == sid) {
        return err(format!(
            "hata: bilinmeyen değnekçi kimliği: {}",
            pyc::repr_str(sid)
        ));
    }
    let brain = brain_name_for(sid);
    if running(&brain)? {
        return err(format!(
            "hata: '{sid}' kimliğinin beyin oturumu '{brain}' ÇALIŞIYOR; önce kapatın (panel Durdur), sonra silin"
        ));
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let steward_dir = docs.dir().join("steward");
    let _own = FileLock::exclusive_within(&steward_dir.join(".ownership.lock"), LOCK_WAIT).ok()?;
    let root = store::root(&docs, sid);
    let mut names: Vec<String> = match store::load(&docs, &root.join("projects.json"))? {
        None => Vec::new(),
        Some(Json::Object(m)) => {
            let mut v = Vec::new();
            for (k, rec) in &m {
                if !crate::steward_cmd_b::valid_name(k) || rec.as_object().is_none() {
                    return None; // `load_projects`ın süzgeci/normalleştirmesi: Python
                }
                v.push(k.clone());
            }
            v
        }
        Some(_) => return None,
    };
    names.sort();
    if !names.is_empty() {
        let head: Vec<&str> = names.iter().take(8).map(String::as_str).collect();
        return err(format!(
            "hata: '{sid}' kimliğinin projesi var ({}{}): önce devredin (py/cops steward transfer PROJE <başka-kimlik>)",
            head.join(", "),
            if names.len() > 8 { "…" } else { "" }
        ));
    }
    let mut dest = String::new();
    if root.is_dir() {
        let parent = root.parent()?;
        let stamp = pyc::localtime(now).format("%Y%m%d_%H%M%S").to_string();
        let d = parent.join(".removed").join(format!("{sid}-{stamp}"));
        std::fs::create_dir_all(d.parent()?).ok()?;
        std::fs::rename(&root, &d).ok()?;
        dest = d.to_string_lossy().into_owned();
    }
    let mut per = Map::new();
    per.insert(sid.to_string(), Json::Null);
    let mut patch = Map::new();
    patch.insert("stewards".into(), Json::Object(per));
    if save(claudeops_dir, patch).is_none() {
        // yazım başarısız: dizini geri koy (Python istisnası kendi metnini verir)
        if !dest.is_empty() {
            let _ = std::fs::rename(&dest, &root);
        }
        return None;
    }
    let tail = if dest.is_empty() {
        String::new()
    } else {
        format!(" (dizin: {dest})")
    };
    Some((
        format!(
            "✓ değnekçi '{sid}' silindi{tail}; beyin oturumu '{}' çalışıyorsa panel Durdur ile kapatın\n",
            brain_name_for(sid)
        ),
        0,
    ))
}

fn transfer(
    claudeops_dir: &str,
    project: &str,
    target: &str,
    to: &str,
    force: bool,
    running: &dyn Fn(&str) -> Option<bool>,
    now: f64,
) -> Option<(String, i32)> {
    let err = |m: String| Some((format!("{m}\n"), 1));
    let tgt = if to.is_empty() { target } else { to };
    if tgt.is_empty() {
        return err("hata: hedef kimlik gerekli: py/cops steward transfer PROJE SID".into());
    }
    let settings = read_settings(claudeops_dir)?;
    let ids = settings.steward_ids();
    if !ids.iter().any(|i| i == tgt) {
        return err(format!(
            "hata: bilinmeyen değnekçi kimliği: {} (tanımlı: {})",
            pyc::repr_str(tgt),
            ids.join(", ")
        ));
    }
    if !force && running(project)? {
        return err(format!(
            "hata: '{project}' oturumu ÇALIŞIYOR; önce kapatın (panel Durdur) ya da --force"
        ));
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let reviewers = cops_ep_steward::post::reviewer_ids(&settings);
    let reply = cli_transfer_project(&docs, &clock(now), project, tgt, &ids, &reviewers)?;
    let m = reply.as_object()?;
    if m.get("ok").is_some_and(Json::truthy) {
        let src = m.get("from")?.as_str()?;
        return Some((
            format!(
                "✓ '{project}' {src} -> {tgt} devredildi (kayıt + açık/iletilmemiş sorular + bekleyen işler)\n"
            ),
            0,
        ));
    }
    err(format!("hata: {}", m.get("error")?.as_str()?))
}

fn service_add(
    claudeops_dir: &str,
    name: &str,
    url: &str,
    token_file: &str,
    mtch: &str,
    label: &str,
    now: f64,
) -> Option<(String, i32)> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let mut data = Map::new();
    data.insert("name".into(), s(name));
    data.insert("url".into(), s(url));
    data.insert("token_file".into(), s(token_file));
    data.insert("match".into(), s(mtch));
    data.insert("label".into(), s(label));
    let reply = cli_service_add(&docs, &clock(now), &data)?;
    let m = reply.as_object()?;
    if !m.get("ok").is_some_and(Json::truthy) {
        return Some((format!("hata: {}\n", m.get("error")?.as_str()?), 1));
    }
    // kayıt `services.json`dan okunur: `rec['url']` (doğrulanmış) ve `rec['match']`
    let path = docs.dir().join("steward/services.json");
    let Some(Json::Object(all)) = store::load(&docs, &path)? else {
        return None;
    };
    let rec = all.get(name)?.as_object()?;
    let mut out = format!(
        "✓ servis '{name}' kaydedildi ({}, {}): oturumlarına hiçbir değnekçi eylemi gitmez\n",
        rec.get("url")?.as_str()?,
        rec.get("match")?.as_str()?
    );
    let warn = m.get("warning").and_then(Json::as_str).unwrap_or("");
    if !warn.is_empty() {
        out.push_str(&format!("uyarı: {warn}\n"));
    }
    Some((out, 0))
}

fn service_rm(claudeops_dir: &str, name: &str) -> Option<(String, i32)> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let path = docs.dir().join("steward/services.json");
    let _own =
        FileLock::exclusive_within(&docs.dir().join("steward/.ownership.lock"), LOCK_WAIT).ok()?;
    let loaded = store::load(&docs, &path)?;
    if loaded.as_ref().is_some_and(store::unsafe_number) {
        return None;
    }
    let mut svcs: Map = match loaded {
        Some(Json::Object(m)) => m
            .into_iter()
            .filter(|(n, v)| crate::steward_cmd_b::valid_name(n) && v.as_object().is_some())
            .collect(),
        _ => Map::new(),
    };
    if svcs.shift_remove(name).is_none() {
        return Some((format!("hata: servis '{name}' kayıtlı değil\n"), 1));
    }
    let nm = docs.name_for(&path);
    docs.write(&nm, &path, &Json::Object(svcs), Some(0o600))
        .ok()?;
    Some((format!("✓ servis '{name}' silindi\n"), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Option<IdentArgs> {
        parse(a)
    }

    #[test]
    fn parses() {
        assert_eq!(
            p(&["create", "iso", "--label", "x", "--role", "reviewer"]),
            Some(IdentArgs::Create {
                sid: "iso".into(),
                label: "x".into(),
                role: "reviewer".into()
            })
        );
        assert_eq!(p(&["create", "iso", "--role", "bad"]), None);
        assert_eq!(p(&["create", "iso", "--label=x"]), None);
        assert_eq!(p(&["create", "iso", "--label", "-x"]), None);
        assert_eq!(
            p(&["remove", "iso"]),
            Some(IdentArgs::Remove { sid: "iso".into() })
        );
        assert!(p(&["transfer", "pr", "iso", "--force"]).is_some());
        assert!(p(&["transfer", "pr", "--to", "iso"]).is_some());
        assert_eq!(p(&["transfer", "pr", "--force", "iso"]), None);
        assert_eq!(p(&["service", "add", "n", "--url", "http://x"]), None);
        assert!(p(&[
            "service",
            "add",
            "n",
            "--url",
            "http://x",
            "--token-file",
            "f"
        ])
        .is_some());
        assert!(p(&["service", "rm", "n"]).is_some());
        assert_eq!(p(&["service", "rm", "n", "x"]), None);
    }
}
