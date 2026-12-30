//! C5b/C5c ikinci kısım: handover/compact (canlı oturuma mesaj), new-chat (yeni türev ad + açılış) ve adopt (devral: öldür + başka adla aç).
//! Saf karar; tmux gönderimi, bekleme ve ucli/`cli_opts` doğrulaması uygulayıcıda. `cli_opts` kapsam DIŞI (gövdede varsa yok sayılır).
use crate::{candidates, err, field, io_err, obj, pyb, resolve, targets, Call, Ctx, Plan, Proc};
use cops_ep_term::resolve::Found;
use cops_state::instances::{
    auto_name, derived_name, infer_blueprint, Instances, Launch, NewInstance,
};
use cops_state::roster::{blueprint_cwds, known_names, normpath, Roster, Tsv, PROVIDERS};
use cops_state::{pycompat, Json};

fn name_re(n: &str) -> bool {
    cops_state::roster::valid_project_name(n)
}

/// Python `_nested_refusal`: ad-hedefli eylem içeride elle açılmış CLI'de yapılmaz (kabuğa/başka oturuma yazardı).
#[allow(clippy::result_large_err)]
fn nested_refusal(c: &Ctx, pid: u32, name: &str) -> Result<(), Plan> {
    let Some(session) = (c.host_session)(pid, name) else {
        return Ok(());
    };
    let mut reply = err(
        c,
        "nested_unsupported",
        &[("name", name), ("session", &session)],
    );
    if let Json::Object(m) = &mut reply {
        m.insert("code".into(), Json::from("nested_unsupported"));
    }
    Err(Plan::stop(reply))
}

/// `_handover`ın planlama öncesi kısmı: hedef çözümü, kapılar, mesaj ve açık diyalog denetimi. `Ok((hedef, mesaj))` ya da hazır
/// yanıtlı `Plan`. `refused(ad, neden)`: açık diyalog nedeniyle ret (Python `diag_log("handover_refused_dialog")` yeri; planlayıcı
/// günlük yazmaz, uygulayıcı bu kancaya bağlar).
#[allow(clippy::result_large_err)] // Err = hazır yanıtlı planlayıcı çıktısı (tek seferlik, sıcak yol değil)
pub(crate) fn handover_target(
    c: &Ctx,
    body: &Json,
    extra: &str,
    lock: &mut dyn FnMut(&str) -> bool,
    refused: &mut dyn FnMut(&str, &str),
) -> Result<(Proc, String), Plan> {
    let name = field(body, "name");
    let found = resolve(c, &name);
    if crate::flag(body, "exact") && !matches!(found, Found::Exact(_)) {
        return Err(Plan::stop(obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("no_exact_match")),
        ])));
    }
    let procs = match &found {
        Found::None => return Err(Plan::stop(err(c, "not_running", &[("name", &name)]))),
        Found::Ambiguous(p) => {
            return Err(Plan::stop(err(
                c,
                "ambiguous_name",
                &[("name", &name), ("candidates", &candidates(p))],
            )))
        }
        f => targets(f),
    };
    let first = match c.running.iter().find(|p| p.pid == procs[0].pid) {
        Some(p) => p,
        None => return Err(Plan::stop(err(c, "not_running", &[("name", &name)]))),
    };
    let name = first.name.clone();
    nested_refusal(c, first.pid, &name)?;
    if !(c.tmux_backed)(first.pid) {
        return Err(Plan::stop(err(c, "not_tmux_backed", &[("name", &name)])));
    }
    if !(c.has_conversation)(&first.cli) {
        return Err(Plan::stop(err(c, "no_conversation", &[("name", &name)])));
    }
    let mut message = (c.handover_message)(c.lang);
    if !extra.is_empty() {
        message = format!("{message}\n\n{extra}");
    }
    if !lock(&name) {
        return Err(Plan::stop(err(c, "send_busy", &[("name", &name)])));
    }
    let reason = (c.open_dialog)(first);
    if !reason.is_empty() {
        refused(&name, &reason);
        return Err(Plan::stop(err(c, "question_open", &[("name", &name)])));
    }
    Ok((first.clone(), message))
}

/// `POST /api/handover` (`_handover`; model/effort düşürme `apply_handover_downgrades`, gönderim doğrulaması ve
/// `dismiss_stray_dialog` uygulayıcıda: `handover_apply::apply_handover`). `exact`: uzak değnekçi, yalnız tam ad.
pub fn plan_handover(c: &Ctx, body: &Json, extra: &str) -> Plan {
    match handover_target(c, body, extra, &mut |_| true, &mut |_, _| {}) {
        Err(plan) => plan,
        Ok((first, message)) => {
            let text = (c.prepare_input)(&first.cli, &message);
            Plan::done(
                super::ok(),
                vec![Call::SendKeys {
                    name: first.name,
                    text,
                }],
            )
        }
    }
}

/// `_compact`ın planlama öncesi kısmı (jsonl denetimi HARİÇ): hedef çözümü, fleet bilgisi, `/compact` desteği.
pub(crate) struct CompactTarget {
    pub proc: Proc,
    pub name: String,
    pub cli: String,
    pub cwd: String,
    pub command: String,
}

#[allow(clippy::result_large_err)]
pub(crate) fn compact_target(c: &Ctx, body: &Json) -> Result<CompactTarget, Plan> {
    let name = field(body, "name");
    let found = resolve(c, &name);
    let procs = match &found {
        Found::None => return Err(Plan::stop(err(c, "not_running", &[("name", &name)]))),
        Found::Ambiguous(p) => {
            return Err(Plan::stop(err(
                c,
                "ambiguous_name",
                &[("name", &name), ("candidates", &candidates(p))],
            )))
        }
        f => targets(f),
    };
    let Some(first) = c.running.iter().find(|p| p.pid == procs[0].pid) else {
        return Err(Plan::stop(err(c, "not_running", &[("name", &name)])));
    };
    let name = first.name.clone();
    nested_refusal(c, first.pid, &name)?;
    let fleet = match Roster::new(c.docs).fleet_status() {
        Ok(f) => f,
        Err(e) => return Err(io_err(e)),
    };
    let info = fleet.get(&name);
    let cli = info.map_or(first.cli.clone(), |i| i.cli.clone());
    let Some(command) = (c.compact_command)(&cli) else {
        return Err(Plan::stop(err(
            c,
            "compact_unsupported_cli",
            &[("name", &name)],
        )));
    };
    let cwd = info.map_or(first.cwd.clone(), |i| i.cwd.clone());
    Ok(CompactTarget {
        proc: first.clone(),
        name,
        cli,
        cwd,
        command,
    })
}

/// `POST /api/compact` (`_compact`; `/compact` tamamlanma beklemesi (transkriptte `isCompactSummary`) uygulayıcıda:
/// `handover_apply::apply_compact`).
pub fn plan_compact(c: &Ctx, body: &Json) -> Plan {
    let t = match compact_target(c, body) {
        Ok(t) => t,
        Err(plan) => return plan,
    };
    if !(c.has_jsonl)(&t.cwd, &t.proc.sid) {
        return Plan::stop(err(c, "compact_no_jsonl", &[("name", &t.name)]));
    }
    if !(c.open_dialog)(&t.proc).is_empty() {
        return Plan::stop(err(c, "question_open", &[("name", &t.name)]));
    }
    Plan::done(
        super::ok(),
        vec![Call::SendKeys {
            name: t.name,
            text: t.command,
        }],
    )
}

/// `_new_chat_source`: (blueprint, önek, cwd, cli, model).
type Src = (Option<String>, String, String, String, String);

fn new_chat_source(c: &Ctx, name: &str) -> Result<Option<Src>, std::io::Error> {
    let fleet = Roster::new(c.docs).fleet_status()?;
    let rec = if fleet.contains_key(name) {
        None
    } else {
        Instances::new(c.docs).get(name)
    };
    if let Some(r) = rec {
        let s = |k: &str| r.get(k).and_then(Json::as_str).unwrap_or("").to_string();
        let bp = r
            .get("blueprint")
            .and_then(Json::as_str)
            .filter(|b| !b.is_empty());
        if let Some(info) = bp.and_then(|b| fleet.get(b)) {
            let b = bp.unwrap_or_default().to_string();
            return Ok(Some((
                Some(b.clone()),
                b,
                info.cwd.clone(),
                info.cli.clone(),
                info.model.clone(),
            )));
        }
        let prefix = cops_procscan::session::base_name(name);
        let prefix = if prefix.is_empty() { name } else { prefix };
        return Ok(Some((
            bp.map(String::from),
            prefix.to_string(),
            s("cwd"),
            s("cli"),
            s("model"),
        )));
    }
    let Some(info) = fleet.get(name) else {
        return Ok(None);
    };
    if derived_name(name).is_some() {
        let cwds = blueprint_cwds(&fleet);
        if let Some(bp) = infer_blueprint(name, &info.cwd, &cwds) {
            if let Some(b) = fleet.get(&bp) {
                return Ok(Some((
                    Some(bp.clone()),
                    bp,
                    b.cwd.clone(),
                    b.cli.clone(),
                    b.model.clone(),
                )));
            }
        }
        let prefix = cops_procscan::session::base_name(name);
        let prefix = if prefix.is_empty() { name } else { prefix };
        return Ok(Some((
            None,
            prefix.to_string(),
            info.cwd.clone(),
            info.cli.clone(),
            info.model.clone(),
        )));
    }
    Ok(Some((
        Some(name.into()),
        name.into(),
        info.cwd.clone(),
        info.cli.clone(),
        info.model.clone(),
    )))
}

pub(crate) fn known(c: &Ctx) -> Result<std::collections::HashSet<String>, std::io::Error> {
    let running: Vec<(String, String)> = c
        .running
        .iter()
        .map(|p| (p.name.clone(), p.base.clone()))
        .collect();
    known_names(c.docs, &running)
}

pub(crate) fn spawn_kv(pairs: Vec<(&str, String)>) -> Call {
    Call::Spawn(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// `plan_new_chat`ın seçeceği cli, YAN ETKİSİZ (kayıt yazmaz). Kaynak yoksa ya da okunamazsa `None` (planlayıcı zaten hata
/// döner). copsd bağı ucli açılışını planlamadan ÖNCE Python'a bırakmak için kullanır (ucli maliyet payı süreç başına).
pub fn new_chat_cli(c: &Ctx, body: &Json) -> Option<String> {
    let (_, _, _, src_cli, _) = new_chat_source(c, &field(body, "name")).ok()??;
    let want = pycompat::strip(&field(body, "cli")).to_string();
    Some(if PROVIDERS.contains(&want.as_str()) {
        want
    } else {
        src_cli
    })
}

/// `plan_adopt`ın seçeceği cli (çözülen İLK hedefin canlı cli'si), YAN ETKİSİZ. Hedef yoksa/belirsizse `None`.
pub fn adopt_cli(c: &Ctx, body: &Json) -> Option<String> {
    let old = pycompat::strip(&field(body, "old_name")).to_string();
    let first = targets(&resolve(c, &old)).into_iter().next()?;
    c.running
        .iter()
        .find(|p| p.pid == first.pid)
        .map(|p| p.cli.clone())
}

/// `POST /api/new-chat` (`_new_chat`): yeni türev adı üretir, instance kaydını YAZAR (planlayıcıda, ad kilidi çağıranda), sonra açar.
/// Açılış başarısızsa kaydı silmek (`forget_instance`) uygulayıcının işi.
pub fn plan_new_chat(c: &Ctx, body: &Json) -> Plan {
    let base = field(body, "name");
    let src = match new_chat_source(c, &base) {
        Ok(Some(s)) => s,
        Ok(None) => return Plan::stop(err(c, "base_not_in_roster", &[("base", &base)])),
        Err(e) => return io_err(e),
    };
    let (blueprint, prefix, cwd, src_cli, src_model) = src;
    let want = pycompat::strip(&field(body, "cli")).to_string();
    let cli = if PROVIDERS.contains(&want.as_str()) {
        want
    } else {
        src_cli.clone()
    };
    let model = pycompat::strip(&field(body, "model")).to_string();
    let model = if !model.is_empty() {
        model
    } else if cli == src_cli {
        (c.resolved_model)(&cli, &src_model)
    } else {
        (c.default_model)(&cli)
    };
    let mode = pycompat::strip(&field(body, "permission_mode")).to_string();
    let mode = if mode.is_empty() {
        "auto".to_string()
    } else {
        mode
    };
    let effort = pycompat::strip(&field(body, "effort")).to_string();
    let effort = if effort.is_empty() {
        (c.default_effort)(&cli)
    } else {
        effort
    };
    let names = match known(c) {
        Ok(k) => k,
        Err(e) => return io_err(e),
    };
    let mut new_name = format!("{prefix}{}", c.today);
    if names.contains(&new_name) {
        let cand = new_name.clone();
        let mut i = 1;
        while names.contains(&format!("{cand}_{i}")) {
            i += 1;
        }
        new_name = format!("{cand}_{i}");
    }
    let rec = Instances::new(c.docs).record(
        &new_name,
        &NewInstance {
            blueprint,
            cwd: cwd.clone(),
            origin: "new_chat".into(),
            created_at: None,
            launch: Launch {
                cli: cli.clone(),
                model: model.clone(),
                permission_mode: mode.clone(),
                effort: effort.clone(),
                ..Launch::default()
            },
        },
    );
    if let Err(e) = rec {
        return io_err(format!("{e:?}"));
    }
    let spawn = spawn_kv(vec![
        ("name", new_name.clone()),
        ("cwd", cwd),
        ("model", model),
        ("display", c.display.to_string()),
        ("permission_mode", mode),
        ("effort", effort),
        ("force_new", pyb(true)),
        ("cli", cli),
        ("cli_opts", "None".into()),
    ]);
    Plan::done(
        obj(vec![
            ("ok", Json::Bool(true)),
            ("name", Json::from(new_name)),
            ("kind", Json::from("new")),
        ]),
        vec![spawn],
    )
}

/// `POST /api/adopt` (`_adopt`): çalışan (kayıtsız olabilir) oturumu öldürüp `new_name` adıyla yeniden açar. Çağrı sırası:
/// kuru çalıştırma `Spawn(dry_run=True)` (eski oturum ÖLDÜRÜLMEDEN komut kurulumu denenir), `Kill`lar (tam çözülmüş hedef),
/// gerçek `Spawn`. Ölüm sonrası `HANDOVER_KILL_SETTLE_SECONDS` beklemesi, `_recheck_targets` ve açılış doğrulaması uygulayıcıda.
/// Yeniden açılış başarıyla varsayılarak kayıt (instance ya da iki TSV satırı) planlayıcıda YAZILIR; açılış başarısızsa geri alma
/// uygulayıcının işi (Python da kaydı açılıştan SONRA yazar: uygulayıcı başarıdan sonra çağırmalı).
pub fn plan_adopt(c: &Ctx, body: &Json) -> Plan {
    let old = pycompat::strip(&field(body, "old_name")).to_string();
    let nn = pycompat::strip(&field(body, "new_name")).to_string();
    let new_name = if nn.is_empty() { old.clone() } else { nn };
    if new_name != old && !name_re(&new_name) {
        return Plan::stop(err(c, "invalid_name", &[]));
    }
    let found = resolve(c, &old);
    let procs = match &found {
        Found::None => return Plan::stop(err(c, "not_running", &[("name", &old)])),
        Found::Ambiguous(p) => {
            return Plan::stop(err(
                c,
                "ambiguous_name",
                &[("name", &old), ("candidates", &candidates(p))],
            ))
        }
        f => targets(f),
    };
    // shell içinde elle açılmış: kapat+yeniden aç yok; hiçbir şeye dokunmadan (kuru çalıştırmadan da önce)
    for p in &procs {
        if let Err(plan) = nested_refusal(c, p.pid, &p.name) {
            return plan;
        }
    }
    let names = match known(c) {
        Ok(k) => k,
        Err(e) => return io_err(e),
    };
    if new_name != old && names.contains(&new_name) {
        return Plan::stop(err(c, "name_in_use", &[("new_name", &new_name)]));
    }
    let Some(first) = c.running.iter().find(|p| p.pid == procs[0].pid) else {
        return Plan::stop(err(c, "not_running", &[("name", &old)]));
    };
    let cwd = first.cwd.clone();
    let cli = first.cli.clone();
    let model = pycompat::strip(&field(body, "model")).to_string();
    let model = if model.is_empty() {
        (c.resolved_model)(&cli, &first.model)
    } else {
        model
    };
    let mode = pycompat::strip(&field(body, "permission_mode")).to_string();
    let mode = if mode.is_empty() {
        (c.first_permission_mode)(&cli)
    } else {
        mode
    };
    let effort = pycompat::strip(&field(body, "effort")).to_string();
    let effort = if effort.is_empty() {
        (c.default_effort)(&cli)
    } else {
        effort
    };
    let kv = |dry: bool| {
        let mut v = vec![
            ("name", new_name.clone()),
            ("cwd", cwd.clone()),
            ("model", model.clone()),
            ("display", c.display.to_string()),
            ("permission_mode", mode.clone()),
            ("effort", effort.clone()),
            ("force_new", pyb(false)),
            ("cli", cli.clone()),
        ];
        if dry {
            v.push(("dry_run", pyb(true)));
        }
        spawn_kv(v)
    };
    let mut calls = vec![kv(true)];
    calls.extend(crate::kills(&procs, false));
    calls.push(kv(false));
    // yeniden açılış sonrası kayıt (`fleet`/instance'ta yoksa)
    let fleet = match Roster::new(c.docs).fleet_status() {
        Ok(f) => f,
        Err(e) => return io_err(e),
    };
    let inst = Instances::new(c.docs);
    let mut undo = None;
    if !fleet.contains_key(&new_name) && inst.get(&new_name).is_none() {
        let cwds = blueprint_cwds(&fleet);
        let bp = if auto_name(&new_name).is_some() {
            infer_blueprint(&new_name, &cwd, &cwds)
        } else {
            None
        };
        let same = bp
            .as_ref()
            .and_then(|b| cwds.get(b))
            .is_some_and(|b| normpath(b) == normpath(&cwd));
        undo = Some(if same {
            crate::Undo::Instance(new_name.clone())
        } else {
            crate::Undo::Roster(new_name.clone())
        });
        let write = if same {
            inst.record(
                &new_name,
                &NewInstance {
                    blueprint: bp,
                    cwd: cwd.clone(),
                    origin: "adopt".into(),
                    created_at: None,
                    launch: Launch {
                        cli: cli.clone(),
                        model: model.clone(),
                        permission_mode: mode.clone(),
                        effort: effort.clone(),
                        ..Launch::default()
                    },
                },
            )
            .map(|_| ())
            .map_err(|e| std::io::Error::other(format!("{e:?}")))
        } else {
            Roster::new(c.docs).lock().and_then(|g| {
                g.append(Tsv::Roster, &[&new_name, &cwd, &model, &cli])?;
                g.append(Tsv::Models, &[&new_name, &model])
            })
        };
        if let Err(e) = write {
            return io_err(e);
        }
    }
    let mut plan = Plan::done(
        obj(vec![
            ("ok", Json::Bool(true)),
            ("kind", Json::from("new")),
            ("new_name", Json::from(new_name)),
        ]),
        calls,
    );
    plan.undo = undo;
    plan
}
