//! W99 `POST /api/snapshot/resume` (`web._snapshot_resume`): kaydedilmiş bir snapshot'taki her oturumu sırayla açar.
//! Python ile bire bir: zaten çalışan atlanır, 863 `superseded`, türev adlı kayıtsız ad `origin=snapshot` instance kaydı,
//! diğer kayıtsız ad `_register_project` blueprint'i, kapalı/emekli blueprint iki TSV'de tek kilitte aktive edilir, sonra snapshot'ın
//! KENDİ model/permission_mode/effort/cli alanlarıyla `_start` (mevcut `plan_start` + `apply_start` yolu; kopya yok).
//!
//! Karar ile yan etki iç içe olduğundan (her `_start` bir önceki oturumların taramaya yansımasına bağlı) bu modül bir planlayıcı
//! değil, ORKESTRATÖRDÜR: yan etkili adımlar [`ResumeEnv`] üzerinden yapılır. Python gibi `fleet` ve canlı tarama döngüden ÖNCE
//! BİR KEZ alınır (sonraki satırlar BAYAT görür: aynı adı iki kez içeren snapshot'ta ikinci blueprint kaydı `already_registered`
//! olur, Python'da da böyle); `_start` ve `_register_project` kendi TAZE taramasını/fleet'ini kullanır.
//!
//! Python'a BIRAKILANLAR ([`Resumed::Defer`], hiçbir yan etki yapılmadan ÖNCE karar): boş olmayan `mirrors` (cops watch pencereleri,
//! `_snapshot_resume_mirrors`), beklenmeyen şekilli kayıt (liste olmayan `sessions`/`mirrors`, sözlük olmayan oturum öğesi:
//! Python `AttributeError` verirdi), okunamayan roster, açılacak herhangi bir satırın ucli olması (maliyet payı süreç başına).
//! Çok kullanıcı kipi ve uzak `host` kancada (`copsd::session_hook`): `snapshot/*` yolları Python'da host-routed DEĞİL, gövdedeki
//! `host` yok sayılır.
use crate::{err_in, obj, Ctx, Host, Plan, Proc};
use cops_ep_registry::Ctx as RegCtx;
use cops_state::instances::{
    derived_name, infer_blueprint, Instances, Launch, NewInstance, DIAG_PREFIX,
};
use cops_state::roster::{
    blueprint_cwds, Project, ProjectState, Roster, Tsv, DEFAULT_CLI, PROVIDERS,
};
use cops_state::{pycompat, Json, Map, StateDocs};
use std::collections::HashSet;

/// Yan etkilerin kapısı. Gerçek uygulama copsd'de (`RealHost` + canlı bağımlılıklar), testte sahte.
pub trait ResumeEnv {
    fn docs(&self) -> &StateDocs;
    fn lang(&self) -> &str;
    /// `find_sessions(measure_cpu=False)` taze tarama.
    fn scan(&self) -> Vec<Proc>;
    /// `default_model_for(get_provider(cli))` (`_register_project` için).
    fn default_model(&self, cli: &str) -> String;
    /// `_start` bağlamı: TAZE taramayla [`Ctx`] ve [`Host`] kurar, `f`yi çağırır (her çağrıda yeniden; Python `_start` de her
    /// çağrıda taze `_fleet_status`/`find_sessions` yapar).
    fn with_start(&self, f: &mut dyn FnMut(&Ctx, &dyn Host));
}

/// Orkestratör sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum Resumed {
    /// HTTP 200 gövdesi (hata gövdeleri dahil: Python `_json_notify` onları da 200 verir).
    Reply(Json),
    /// Python'a bırak (HİÇBİR yan etki yapılmadı); neden tanılama içindir.
    Defer(&'static str),
}

/// `/api/snapshot/resume` gövdesindeki `saved_at` (Python dispatch): `Absent` = yok/`null`; `Invalid` = 400
/// `saved_at must be a number`; `Unsupported` = Python'un başka türlü davranacağı değer (BigInt: `OverflowError` olabilir; Python'a).
pub enum SavedAt {
    Absent,
    At(f64),
    Invalid,
    Unsupported,
}

/// `float(data.get("saved_at"))` (`TypeError`/`ValueError` = [`SavedAt::Invalid`]).
pub fn parse_saved_at(body: &Json) -> SavedAt {
    match body.get("saved_at") {
        None | Some(Json::Null) => SavedAt::Absent,
        Some(Json::Bool(b)) => SavedAt::At(if *b { 1.0 } else { 0.0 }),
        Some(Json::Int(i)) => SavedAt::At(*i as f64),
        Some(Json::Float(f)) => SavedAt::At(*f),
        Some(Json::Str(s)) => pycompat::parse_float(s).map_or(SavedAt::Invalid, SavedAt::At),
        Some(Json::BigInt(_)) => SavedAt::Unsupported,
        Some(Json::Array(_) | Json::Object(_)) => SavedAt::Invalid,
    }
}

/// `str(x or "")` (`str(entry.get(k) or "")`).
fn s(entry: &Json, k: &str) -> String {
    pycompat::str_or_empty(entry.get(k))
}

/// `inst_mod.get_instance(name)` var mı (`Null` kaydı yok sayılır).
fn instance_of(docs: &StateDocs, name: &str) -> Option<Json> {
    Instances::new(docs)
        .get(name)
        .filter(|v| !matches!(v, Json::Null))
}

fn fail_row(name: &str, error: Json) -> Json {
    obj(vec![
        ("name", Json::from(name)),
        ("status", Json::from("failed")),
        ("error", error),
    ])
}

fn row(name: &str, status: &str) -> Json {
    obj(vec![
        ("name", Json::from(name)),
        ("status", Json::from(status)),
    ])
}

/// `_start` çağrısı: `plan_start` + (kapı geçerse) `apply_start`. `None` = seçilen cli ucli (Python'a bırakılırdı); döngü içinde
/// bu yalnız ön denetimden sonra durum değişirse olur (yarış): satır `failed` olur, oturum AÇILMAZ.
/// copsd `Kind::Start` kolu da bunu kullanır (kopya yok).
pub fn start_session(ctx: &Ctx, host: &dyn Host, lang: &str, body: &Json) -> Option<Json> {
    let plan: Plan = crate::plan_start(ctx, body);
    let is_ucli = plan.calls.iter().any(|c| match c {
        crate::Call::Spawn(a) => a.iter().any(|(k, v)| k == "cli" && v == "ucli"),
        _ => false,
    });
    if is_ucli {
        return None;
    }
    if plan.calls.is_empty() {
        return Some(plan.reply);
    }
    let name = pycompat::strip(&crate::field(body, "name")).to_string();
    let in_roster = Roster::new(ctx.docs)
        .fleet_status()
        .map(|f| f.contains_key(&name))
        .unwrap_or(false);
    let rec_is_instance = !in_roster && instance_of(ctx.docs, &name).is_some();
    Some(crate::apply_start(host, lang, &plan, rec_is_instance).reply)
}

/// Satırın SEÇECEĞİ cli (ucli ön denetimi): `_start` `chosen_cli` kuralı, kayıt biçimine göre kaynak cli.
fn effective_cli(
    entry_cli: &str,
    info: Option<&Project>,
    rec: Option<&Json>,
    derived: bool,
) -> String {
    let want = pycompat::strip(entry_cli);
    let src = if let Some(i) = info {
        i.cli.clone()
    } else if let Some(r) = rec {
        r.get("cli")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string()
    } else if derived {
        // `record_instance(cli=cli if cli in PROVIDERS else DEFAULT_CLI)` (soyulmadan)
        if PROVIDERS.contains(&entry_cli) {
            entry_cli.to_string()
        } else {
            DEFAULT_CLI.to_string()
        }
    } else {
        // `_register_project`: `cli.strip() in PROVIDERS`
        if PROVIDERS.contains(&want) {
            want.to_string()
        } else {
            DEFAULT_CLI.to_string()
        }
    };
    if PROVIDERS.contains(&want) {
        want.to_string()
    } else {
        src
    }
}

/// `normalize_mirrors` sonrası dolu mu (`[{"host","name"}]`, her ikisi de soyulunca dolu).
fn has_mirrors(v: Option<&Json>) -> Result<bool, &'static str> {
    match v {
        None => Ok(false),
        Some(x) if !x.truthy() => Ok(false),
        Some(Json::Array(a)) => Ok(a.iter().any(|m| {
            m.as_object().is_some() && {
                let t = |k: &str| pycompat::strip(&pycompat::str_or_empty(m.get(k))).to_string();
                !t("host").is_empty() && !t("name").is_empty()
            }
        })),
        Some(_) => Err("mirrors_shape"),
    }
}

/// `snapshot.get_snapshot(saved_at)` ya da `load_latest_snapshot()` (`all` = `_load_all()`: en eski önce).
fn select(all: &[Json], saved_at: Option<f64>) -> Result<Option<&Json>, ()> {
    match saved_at {
        None => Ok(all.last()),
        Some(t) => {
            if t.is_nan() {
                return Err(()); // `nan == nan` Python'da yanlış
            }
            all.iter()
                .find(|x| x.get("saved_at").is_some_and(|v| v.py_eq(&Json::Float(t))))
                .map(Some)
                .ok_or(())
        }
    }
}

/// Orkestratör. `all` = `snapshot._load_all()` (çağıran okur: `cops_ep_status::snapshot_entries`).
pub fn snapshot_resume(
    env: &dyn ResumeEnv,
    all: &[Json],
    saved_at: Option<f64>,
    hidden: bool,
) -> Resumed {
    let lang = env.lang().to_string();
    let docs = env.docs();
    let snap = match select(all, saved_at) {
        Ok(x) => x,
        Err(()) => return Resumed::Reply(err_in(&lang, "snapshot_not_found", &[])),
    };
    let empty = Json::object();
    let snap = snap.unwrap_or(&empty);
    let entries: &[Json] = match snap.get("sessions") {
        None => &[],
        Some(v) if !v.truthy() => &[],
        Some(Json::Array(a)) => a,
        Some(_) => return Resumed::Defer("sessions_shape"),
    };
    match has_mirrors(snap.get("mirrors")) {
        Err(why) => return Resumed::Defer(why),
        Ok(true) => return Resumed::Defer("mirrors"),
        Ok(false) => {}
    }
    if entries.is_empty() {
        return Resumed::Reply(err_in(&lang, "no_snapshot", &[]));
    }
    if entries.iter().any(|e| e.as_object().is_none()) {
        return Resumed::Defer("entry_shape");
    }
    let Ok(fleet) = Roster::new(docs).fleet_status() else {
        return Resumed::Defer("roster_unreadable");
    };
    let live: Vec<Proc> = env.scan();
    let live_names: HashSet<&str> = live.iter().map(|p| p.name.as_str()).collect();
    let live_cwd_names: Vec<(&str, &str)> = live
        .iter()
        .map(|p| (p.name.as_str(), p.cwd.as_str()))
        .collect();

    // ---- ön denetim: açılacak satırlardan biri ucli ise TÜMÜ Python'a (maliyet payı süreç başına, yan etkiden önce karar) ----
    for e in entries {
        let name = pycompat::strip(&s(e, "name")).to_string();
        if name.is_empty() || live_names.contains(name.as_str()) {
            continue;
        }
        let cwd = s(e, "cwd");
        let derived = derived_name(&name);
        if let Some((prefix, _, _)) = derived {
            if superseded(prefix, &cwd, &live_cwd_names) {
                continue;
            }
        }
        let info = fleet.get(&name);
        let rec = instance_of(docs, &name);
        if effective_cli(&s(e, "cli"), info, rec.as_ref(), derived.is_some()) == "ucli" {
            return Resumed::Defer("ucli");
        }
    }

    let mut results: Vec<Json> = Vec::new();
    for e in entries {
        let name = pycompat::strip(&s(e, "name")).to_string();
        if name.is_empty() {
            continue;
        }
        if live_names.contains(name.as_str()) {
            results.push(row(&name, "already_running"));
            continue;
        }
        let cwd = s(e, "cwd");
        let cli = s(e, "cli");
        let model = s(e, "model");
        let mode = s(e, "permission_mode");
        let effort = s(e, "effort");
        let derived = derived_name(&name);
        if let Some((prefix, _, _)) = derived {
            if superseded(prefix, &cwd, &live_cwd_names) {
                let mut r = row(&name, "already_running");
                if let Some(m) = r.as_object_mut() {
                    m.insert("superseded".into(), Json::Bool(true));
                }
                results.push(r);
                continue;
            }
        }
        let info = fleet.get(&name);
        if info.is_none() && instance_of(docs, &name).is_none() {
            if let Some((prefix, _, _)) = derived {
                let bp = if prefix == DIAG_PREFIX {
                    None
                } else {
                    infer_blueprint(&name, &cwd, &blueprint_cwds(&fleet))
                };
                let rec = Instances::new(docs).record(
                    &name,
                    &NewInstance {
                        blueprint: bp,
                        cwd: cwd.clone(),
                        origin: "snapshot".into(),
                        created_at: None,
                        launch: Launch {
                            cli: if PROVIDERS.contains(&cli.as_str()) {
                                cli.clone()
                            } else {
                                DEFAULT_CLI.to_string()
                            },
                            model: model.clone(),
                            permission_mode: mode.clone(),
                            effort: effort.clone(),
                            cli_opts: Map::new(),
                        },
                    },
                );
                if let Err(err) = rec {
                    results.push(fail_row(&name, Json::from(format!("io: {err}"))));
                    continue;
                }
            } else {
                let running: Vec<(String, String)> =
                    env.scan().into_iter().map(|p| (p.name, p.base)).collect();
                let dm = |c: &str| env.default_model(c);
                let rc = RegCtx {
                    docs,
                    lang: &lang,
                    running: &running,
                    default_model: &dm,
                    has_history: &|_, _| false,
                };
                let body = obj(vec![
                    ("name", Json::from(name.as_str())),
                    ("cwd", Json::from(cwd.as_str())),
                    ("model", Json::from(model.as_str())),
                    ("cli", Json::from(cli.as_str())),
                ]);
                let reg = cops_ep_registry::register(&rc, &body).body;
                if !reg.get("ok").is_some_and(Json::truthy) {
                    results.push(fail_row(
                        &name,
                        reg.get("error").cloned().unwrap_or(Json::Null),
                    ));
                    continue;
                }
            }
        } else if info.is_some_and(|i| i.state != ProjectState::Active) {
            let r = Roster::new(docs).lock().and_then(|g| {
                g.set_active(Tsv::Models, &name, true)?;
                g.set_active(Tsv::Roster, &name, true)
            });
            if let Err(err) = r {
                results.push(fail_row(&name, Json::from(format!("io: {err}"))));
                continue;
            }
        }
        let body = obj(vec![
            ("name", Json::from(name.as_str())),
            ("model", Json::from(model.as_str())),
            ("permission_mode", Json::from(mode.as_str())),
            ("effort", Json::from(effort.as_str())),
            ("cli", Json::from(cli.as_str())),
            ("hidden", Json::Bool(hidden)),
            ("lang", Json::from(lang.as_str())),
        ]);
        let mut out: Option<Option<Json>> = None;
        env.with_start(&mut |ctx, host| {
            out = Some(start_session(ctx, host, &lang, &body));
        });
        let r = match out.flatten() {
            Some(r) => r,
            None => obj(vec![
                ("ok", Json::Bool(false)),
                (
                    "error",
                    Json::from(
                        "ucli: Python'a bırakılmalıydı (durum yarışı) / ucli must go via Python",
                    ),
                ),
            ]),
        };
        if r.get("ok").is_some_and(Json::truthy) {
            results.push(row(&name, "started"));
        } else {
            results.push(fail_row(
                &name,
                r.get("error").cloned().unwrap_or(Json::Null),
            ));
        }
    }
    let count = |st: &str| {
        Json::Int(
            results
                .iter()
                .filter(|r| r.get("status").and_then(Json::as_str) == Some(st))
                .count() as i64,
        )
    };
    let started = count("started");
    let already = count("already_running");
    let failed = count("failed");
    Resumed::Reply(obj(vec![
        ("ok", Json::Bool(true)),
        ("results", Json::Array(results)),
        ("started", started),
        ("already_running", already),
        ("failed", failed),
        ("mirrors", Json::Array(vec![])),
        ("mirrors_opened", Json::Int(0)),
        ("mirrors_already_open", Json::Int(0)),
        ("mirrors_failed", Json::Int(0)),
        ("mirrors_skipped", Json::Int(0)),
    ]))
}

/// 863: aynı türev taban + aynı (boş olmayan) cwd'de snapshot'tan SONRA açılmış canlı oturum var mı.
fn superseded(prefix: &str, cwd: &str, live: &[(&str, &str)]) -> bool {
    !cwd.is_empty()
        && live
            .iter()
            .any(|(ln, lc)| *lc == cwd && derived_name(ln).map(|d| d.0) == Some(prefix))
}
