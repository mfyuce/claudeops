//! C5a kayıt yazımı: roster.tsv/models.tsv + labels.json yazan uçların saf çekirdeği (HTTP bağı C0 sonrası).
//! 6 Ara rs-prov: saf uç kodu YAZILDI (register, edit, retire_idle, reactivate_toggle, labels); `tests/parity_registry.rs` Python kehaneti ile yeşil.
//! copsd'ye BAĞLI DEĞİL (C0 + C3 sonrası ayrı iş; bağ yokken canlı davranış değişmez).
//! Sözleşme ve eşleme tablosu: docs/rs-ep-registry.md.
pub mod err;
pub mod labels;
use cops_state::{Json, StateDocs};

/// Uç yanıtı: HTTP durumu + gövde + (varsa) K5 olay adı (`authz.EVENT_PATHS`; başarıda yanıttan ÖNCE yayılır).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Json,
    pub event: Option<&'static str>,
}

/// Çağıranın sağladığı dış bilgi (tarama ve sağlayıcı bilgisi bu crate'te YOK).
pub struct Ctx<'a> {
    pub docs: &'a StateDocs,
    /// `Accept-Language`ten çözülen dil ("en" dışı hepsi tr).
    pub lang: &'a str,
    /// Canlı süreçlerin `(ad, taban ad)` listesi (`find_sessions(measure_cpu=False)`).
    pub running: &'a [(String, String)],
    /// `default_model_for(get_provider(cli))`.
    pub default_model: &'a dyn Fn(&str) -> String,
    /// `get_provider(cli).resolve_resume_id(cwd)` dolu mu (eski klasörde konuşma geçmişi var mı).
    pub has_history: &'a dyn Fn(&str, &str) -> bool,
}

use cops_state::instances::Instances;
use cops_state::roster::{ProjectState, RegisterError, Roster, Tsv, DEFAULT_CLI, PROVIDERS};
use cops_state::{pycompat, Map};

/// `str(data.get(key, ""))`.
fn field(body: &Json, key: &str) -> String {
    match body.get(key) {
        None => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(v) => pycompat::repr(v),
    }
}

fn reply(status: u16, body: Json, event: Option<&'static str>) -> Reply {
    Reply {
        status,
        body,
        event,
    }
}

fn ok_body(extra: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(true));
    for (k, v) in extra {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

/// `_err(lang, key, **kw)` (200: Python `_json_notify` hata gövdesini de 200 ile döner).
fn err_reply(lang: &str, key: &str, args: &[(&str, &str)]) -> Reply {
    match err::err(lang, key, args) {
        Ok(b) => reply(200, b, None),
        Err(e) => internal(&format!("{e:?}")),
    }
}

fn internal(msg: &str) -> Reply {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::from(msg.to_string()));
    reply(500, Json::Object(m), None)
}

fn empty_label(lang: &str) -> &'static str {
    if lang == "en" {
        "(empty)"
    } else {
        "(boş)"
    }
}

fn running_hit(c: &Ctx, name: &str) -> Option<String> {
    c.running
        .iter()
        .find(|(n, b)| n == name || b == name)
        .map(|(n, _)| n.clone())
}

/// `POST /api/register` (`_register_project`; oturum AÇMAZ). Başarıda K5 olayı `created`.
pub fn register(c: &Ctx, body: &Json) -> Reply {
    let name = field(body, "name");
    let n = pycompat::strip(&name).to_string();
    let r = Roster::new(c.docs).register_project(
        &name,
        &field(body, "cwd"),
        &field(body, "model"),
        &field(body, "cli"),
        c.running,
        |cli| (c.default_model)(cli),
    );
    match r {
        Ok(()) => reply(200, ok_body(vec![]), Some("created")),
        Err(e) => match e {
            RegisterError::InvalidName => err_reply(c.lang, "invalid_name", &[]),
            RegisterError::AlreadyRegistered => {
                err_reply(c.lang, "already_registered", &[("name", &n)])
            }
            RegisterError::NameInUse => err_reply(c.lang, "name_in_use", &[("new_name", &n)]),
            RegisterError::ConflictsRunning { other } => err_reply(
                c.lang,
                "conflicts_running",
                &[("name", &n), ("other", &other)],
            ),
            RegisterError::DirNotFound { cwd } => {
                let shown = if cwd.is_empty() {
                    empty_label(c.lang).to_string()
                } else {
                    cwd
                };
                err_reply(c.lang, "dir_not_found", &[("cwd", &shown)])
            }
            RegisterError::CwdBadChars => err_reply(c.lang, "cwd_bad_chars", &[]),
            RegisterError::ModelBadChars => err_reply(c.lang, "model_bad_chars", &[]),
            RegisterError::Io(e) => internal(&format!("io: {e}")),
        },
    }
}

fn tsv_unsafe(v: &str) -> bool {
    v.contains(['\t', '\n', '\r'])
}

/// `POST /api/edit` (`_edit_project`; DURMUŞ projeyi yerinde değiştirir). Başarıda K5 olayı `renamed`.
pub fn edit(c: &Ctx, body: &Json) -> Reply {
    let lang = c.lang;
    let roster = Roster::new(c.docs);
    let name = pycompat::strip(&field(body, "name")).to_string();
    let rows = match roster.raw_rows(Tsv::Roster) {
        Ok(r) => r,
        Err(e) => return internal(&format!("io: {e}")),
    };
    // Python `{r["name"]: r ...}`: yinelenen adda SON satır geçer
    let mut by: indexmap::IndexMap<String, &cops_state::roster::RawRow> = Default::default();
    for r in rows.iter().filter(|r| r.name != "name") {
        by.insert(r.name.clone(), r);
    }
    let Some(old) = by.get(&name) else {
        return err_reply(lang, "not_registered", &[("name", &name)]);
    };
    if running_hit(c, &name).is_some() {
        return err_reply(lang, "edit_while_running", &[("name", &name)]);
    }
    let new_name = pycompat::strip(&field(body, "new_name")).to_string();
    if !cops_state::roster::valid_project_name(&new_name) {
        return err_reply(lang, "invalid_name", &[]);
    }
    if new_name != name {
        if by.contains_key(&new_name) {
            return err_reply(lang, "already_registered", &[("name", &new_name)]);
        }
        if Instances::new(c.docs).get(&new_name).is_some() {
            return err_reply(lang, "name_in_use", &[("new_name", &new_name)]);
        }
        if let Some(other) = running_hit(c, &new_name) {
            return err_reply(
                lang,
                "conflicts_running",
                &[("name", &new_name), ("other", &other)],
            );
        }
    }
    let new_cwd = cops_state::paths::expanduser(pycompat::strip(&field(body, "new_cwd")));
    if new_cwd.is_empty() {
        return err_reply(lang, "dir_not_found", &[("cwd", empty_label(lang))]);
    }
    if tsv_unsafe(&new_cwd) {
        return err_reply(lang, "cwd_bad_chars", &[]);
    }
    let old_cwd = old.rest.first().cloned().unwrap_or_default();
    let old_cli = old
        .rest
        .get(2)
        .filter(|c| old.rest.len() >= 3 && PROVIDERS.contains(&c.as_str()))
        .map_or(DEFAULT_CLI.to_string(), Clone::clone);
    let want_cli = field(body, "new_cli");
    let chosen_cli = Some(pycompat::strip(&want_cli))
        .filter(|c| PROVIDERS.contains(c))
        .map_or(old_cli.clone(), String::from);
    let chosen_model = match pycompat::strip(&field(body, "new_model")) {
        "" => (c.default_model)(&chosen_cli),
        m => m.to_string(),
    };
    if tsv_unsafe(&chosen_model) {
        return err_reply(lang, "model_bad_chars", &[]);
    }
    let mut warnings: Vec<Json> = vec![];
    let warn = |key: &str, cwd: &str| -> Json {
        Json::from(err::msg(lang, key, &[("cwd", cwd)]).unwrap_or_default())
    };
    if !std::path::Path::new(&new_cwd).is_dir() {
        warnings.push(warn("edit_warn_dir_not_found", &new_cwd));
    }
    if new_cwd != old_cwd && (c.has_history)(&old_cli, &old_cwd) {
        warnings.push(warn("edit_warn_orphans_history", &old_cwd));
    }
    if new_name != name {
        // roster'dan ÖNCE (Python 2cd42218): burada hata olursa hiçbir şey değişmemiş olur; sonraki TSV yazımı düşerse yeniden deneme tutarlı kılar
        if let Err(e) = Instances::new(c.docs).rename_blueprint(&name, &new_name) {
            return internal(&format!("instances: {e}"));
        }
    }
    let guard = match roster.lock() {
        Ok(g) => g,
        Err(e) => return internal(&format!("io: {e}")),
    };
    let w1 = guard.replace(
        Tsv::Roster,
        &name,
        &[&new_name, &new_cwd, &chosen_model, &chosen_cli],
    );
    let w2 = guard.replace(Tsv::Models, &name, &[&new_name, &chosen_model]);
    if let Err(e) = w1.and(w2) {
        return internal(&format!("io: {e}"));
    }
    drop(guard);
    reply(
        200,
        ok_body(vec![
            ("name", Json::from(new_name)),
            ("warnings", Json::Array(warnings)),
        ]),
        Some("renamed"),
    )
}

/// Hedef için canlı süreç var mı (`_find_running_for_action`: tam ad YA DA kayıtsız taban eşleşmesi; belirsizlik de "var").
fn has_target(c: &Ctx, name: &str) -> bool {
    c.running.iter().any(|(n, _)| n == name)
        || c.running
            .iter()
            .any(|(n, b)| b == name && Instances::new(c.docs).get(n).is_none())
}

/// `POST /api/retire` kütüğü: hedef için canlı süreç YOKSA yazımı yapar. `None` = süreç var ya da belirsiz ad: Python'a
/// bırakılır (öldürme C5c semantiği). Başarıda K5 olayı `retired`.
pub fn retire_idle(c: &Ctx, name: &str) -> Option<Reply> {
    let name = pycompat::strip(name);
    let roster = Roster::new(c.docs);
    let fleet = match roster.fleet_status() {
        Ok(f) => f,
        Err(e) => return Some(internal(&format!("io: {e}"))),
    };
    let Some(info) = fleet.get(name) else {
        if Instances::new(c.docs).get(name).is_some() {
            // `_stop_instance`: instance'ın kapalı/emekli hali yok, durdur (süreç yoksa no-op)
            return (!has_target(c, name))
                .then(|| reply(200, ok_body(vec![("instance", Json::Bool(true))]), None));
        }
        return Some(err_reply(c.lang, "undefined", &[("name", name)]));
    };
    if info.state == ProjectState::Retired {
        return Some(err_reply(c.lang, "already_retired", &[("name", name)]));
    }
    if has_target(c, name) {
        return None;
    }
    let guard = match roster.lock() {
        Ok(g) => g,
        Err(e) => return Some(internal(&format!("io: {e}"))),
    };
    let r = guard
        .set_active(Tsv::Models, name, false)
        .and(guard.set_active(Tsv::Roster, name, false));
    Some(match r {
        Ok(_) => reply(200, ok_body(vec![]), Some("retired")),
        Err(e) => internal(&format!("io: {e}")),
    })
}

/// `POST /api/reactivate`in başlatmadan ÖNCEKİ kısmı: hata yanıtı ya da `None` (iki TSV'de `#` kalktı; `_start` C5b).
pub fn reactivate_toggle(c: &Ctx, name: &str) -> Option<Reply> {
    let name = pycompat::strip(name);
    let roster = Roster::new(c.docs);
    let fleet = match roster.fleet_status() {
        Ok(f) => f,
        Err(e) => return Some(internal(&format!("io: {e}"))),
    };
    let Some(info) = fleet.get(name) else {
        return Some(err_reply(c.lang, "undefined", &[("name", name)]));
    };
    if info.state == ProjectState::Active {
        return Some(err_reply(c.lang, "already_active", &[("name", name)]));
    }
    let guard = match roster.lock() {
        Ok(g) => g,
        Err(e) => return Some(internal(&format!("io: {e}"))),
    };
    match guard
        .set_active(Tsv::Models, name, true)
        .and(guard.set_active(Tsv::Roster, name, true))
    {
        Ok(_) => None,
        Err(e) => Some(internal(&format!("io: {e}"))),
    }
}

/// `POST /api/labels` (`labels.api_action`; insan-yalnız kapısı çağıranda, `host` alanı yok sayılır). Durum: ok 200, değilse 400.
pub fn labels(docs: &StateDocs, body: &Json) -> Reply {
    labels::api_action(docs, body)
}

/// `POST /api/instances/forget` (`web._instance_forget`; yerel host). Geçmiş'ten gizler, kaydı SİLMEZ (isim rezerve kalır),
/// konuşma geçmişine DOKUNMAZ. `None` = Python'a bırak (kayıt nesne değil / yazım reddedildi: Python kendi hatasını verir).
/// Boş `name`: 400 `name_required` (Python `_json(..., status=400)`); olay YOK (uç `authz.EVENT_PATHS`te değil).
pub fn instance_forget(c: &Ctx, body: &Json) -> Option<Reply> {
    let name = pycompat::strip(&field(body, "name")).to_string();
    if name.is_empty() {
        let r = err_reply(c.lang, "name_required", &[]);
        return Some(Reply { status: 400, ..r });
    }
    let inst = Instances::new(c.docs);
    match inst.get(&name) {
        None | Some(Json::Null) => {
            return Some(err_reply(c.lang, "unknown_instance", &[("name", &name)]))
        }
        Some(Json::Object(rec)) => {
            if rec.get("forgotten").is_some_and(Json::truthy) {
                return Some(err_reply(c.lang, "unknown_instance", &[("name", &name)]));
            }
        }
        Some(_) => return None,
    }
    if c.running.iter().any(|(n, _)| *n == name) {
        return Some(err_reply(c.lang, "forget_running", &[("name", &name)]));
    }
    inst.forget(&name).ok()?;
    Some(reply(200, ok_body(vec![]), None))
}
