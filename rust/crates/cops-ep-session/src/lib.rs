//! C5b/C5c oturum yaşam döngüsü: KARAR çekirdeği (planlayıcı). Gerçek `spawn_session`, `kill_session_and_parent`, trust diyaloğu,
//! guard kilidi ve bekleme döngüleri BURADA YOK: planlayıcı, uygulayıcının sırayla yapacağı çağrıları (`Call`) ve yanıtı üretir;
//! uygulayıcı (cops-providers + copsd) ayrı iş. 6 Ara rs-prov: planlayıcılar yazıldı (start/stop/close/retire); bağ yok (C0 + C3 + C5a 7 gün).
//! Sözleşme: docs/rs-ep-session.md.
use cops_ep_term::resolve::{find_for_action_with, Found, Live, Probe};
use cops_state::instances::Instances;
use cops_state::roster::{ProjectState, Roster, Tsv, PROVIDERS};
use cops_state::{pycompat, Json, Map, StateDocs};

/// Taramadan canlı süreç (`find_sessions(measure_cpu=False)` alanlarının kullanılanı).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Proc {
    pub name: String,
    pub base: String,
    pub pid: u32,
    pub cwd: String,
    pub cli: String,
    /// Canlı sürecin transkript kimliği (`Session.sid`; boş olabilir).
    pub sid: String,
    /// Canlı sürecin argv'sinden model (`Session.model`).
    pub model: String,
}

/// Uygulayıcının SIRAYLA yapacağı yan etki (Y6 çağrı günlüğü: iki dilde aynı sıra).
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// `spawn_session(**kw)`: alanlar Python anahtar adlarıyla, değerler `str()` biçiminde (`None`, `False`).
    Spawn(Vec<(String, String)>),
    /// `kill_session_and_parent(pid, grace=KILL_GRACE_SECONDS, name=...)` (YALNIZ tam çözülmüş hedef; `pkill`/süreç ağacı YOK).
    Kill { pid: u32, name: String },
    /// `web_agents.parent_closed(ad)` (ucli çocuk ajanları).
    ParentClosed(String),
    /// `tmux_send_keys(name, payload)` + `tmux_submit_pending` (handover/compact mesajı; `payload` = `provider.prepare_input(mesaj)`).
    SendKeys { name: String, text: String },
}

pub struct Ctx<'a> {
    pub docs: &'a StateDocs,
    pub lang: &'a str,
    pub running: &'a [Proc],
    /// `detect_display()` (spawn çağrısına geçer).
    pub display: &'a str,
    /// Sağlayıcı bilgisi (çağıranda): varsayılan model ve effort.
    pub default_model: &'a dyn Fn(&str) -> String,
    pub default_effort: &'a dyn Fn(&str) -> String,
    /// `resolved_model_for(get_provider(cli), stored)` (kayıtlı model sağlayıcıca tazelenir).
    pub resolved_model: &'a dyn Fn(&str, &str) -> String,
    /// Yerel takvim günü `%Y%m%d` (`_generate_new_chat_name`).
    pub today: &'a str,
    /// `is_tmux_backed(pid)`.
    pub tmux_backed: &'a dyn Fn(u32) -> bool,
    /// `tmux_host_pane(pid, name)`: süreç başka bir oturumun pane'indeyse o oturumun adı.
    pub host_session: &'a dyn Fn(u32, &str) -> Option<String>,
    /// `get_provider(cli).has_conversation()`.
    pub has_conversation: &'a dyn Fn(&str) -> bool,
    /// `open_dialog_reason(cli, cwd, sid, pid)` ("" = diyalog yok).
    pub open_dialog: &'a dyn Fn(&Proc) -> String,
    /// `get_provider(cli).compact_command()`.
    pub compact_command: &'a dyn Fn(&str) -> Option<String>,
    /// `jsonl_path_for(cwd, sid)` bir dosya veriyor mu.
    pub has_jsonl: &'a dyn Fn(&str, &str) -> bool,
    /// `get_provider(cli).permission_modes()[0]`.
    pub first_permission_mode: &'a dyn Fn(&str) -> String,
    /// `get_provider(cli).prepare_input(metin)`.
    pub prepare_input: &'a dyn Fn(&str, &str) -> String,
    /// `HANDOVER_MSG_DEFAULT` / `_EN` (lang'a göre).
    pub handover_message: &'a dyn Fn(&str) -> String,
}

/// Planlayıcı çıktısı: sırayla yapılacak çağrılar + (başarı varsayımıyla) yanıt. Dosya yazımları (TSV `#`) planlayıcıda YAPILIR
/// (C5a ile aynı kilit), süreç yan etkileri yalnız `calls`ta.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub calls: Vec<Call>,
    pub reply: Json,
    pub implemented: bool,
    /// Planlayıcının önden yazdığı kaydın geri alma tarifi (adopt: Python kaydı açılıştan SONRA yazar; açılış başarısızsa
    /// uygulayıcı geri alır, böylece dosya bayt-eşliği korunur ama başarısız açılış kayıt bırakmaz).
    pub undo: Option<Undo>,
}

/// Önden yazılan kaydın geri alınışı.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undo {
    /// `Instances` kaydı (`forget_instance`).
    Instance(String),
    /// roster.tsv + models.tsv'ye eklenen iki satır.
    Roster(String),
}

impl Plan {
    pub(crate) fn done(reply: Json, calls: Vec<Call>) -> Plan {
        Plan {
            calls,
            reply,
            implemented: true,
            undo: None,
        }
    }
    pub(crate) fn stop(reply: Json) -> Plan {
        Plan::done(reply, vec![])
    }
}

mod diag;
mod exec;
pub use exec::kill_word;
pub mod graphical;
pub mod handover_apply;
pub mod ho_stop;
pub mod kill;
pub mod layout;
mod ops;
pub mod real_env;
pub mod real_host;
pub mod resume;
pub mod save;
pub mod send_gate;
pub mod trust;
pub use diag::{plan_diag_ask, Asked, DiagEnv};
pub use exec::{
    apply_adopt, apply_diag_ask, apply_lifecycle_kills, apply_reopen, apply_start, apply_stop,
    Applied, Host, KillResult, Opened, SpawnErr,
};
pub use ops::{adopt_cli, new_chat_cli, plan_adopt, plan_compact, plan_handover, plan_new_chat};
pub use resume::{parse_saved_at, snapshot_resume, start_session, ResumeEnv, Resumed, SavedAt};
pub use save::{snapshot_save, transcript_model_effort, SaveEnv, Saved};

pub(crate) fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

pub(crate) fn ok() -> Json {
    obj(vec![("ok", Json::Bool(true))])
}

pub(crate) fn io_err(e: impl std::fmt::Display) -> Plan {
    Plan::stop(obj(vec![
        ("ok", Json::Bool(false)),
        ("error", Json::from(format!("io: {e}"))),
    ]))
}

/// `_err(lang, key, **kw)`.
pub(crate) fn err(c: &Ctx, key: &str, args: &[(&str, &str)]) -> Json {
    err_in(c.lang, key, args)
}

/// `_err` dil adıyla (uygulayıcı `Ctx` taşımaz).
pub(crate) fn err_in(lang: &str, key: &str, args: &[(&str, &str)]) -> Json {
    cops_ep_registry::err::err(lang, key, args).unwrap_or_else(|e| {
        obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from(format!("{e:?}"))),
        ])
    })
}

/// `str(data.get(key, ""))`, ardından `.strip()` için çağıran `pycompat::strip` kullanır.
pub(crate) fn field(body: &Json, key: &str) -> String {
    match body.get(key) {
        None => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(v) => pycompat::repr(v),
    }
}

pub(crate) fn flag(body: &Json, key: &str) -> bool {
    match body.get(key) {
        None | Some(Json::Null) | Some(Json::Bool(false)) => false,
        Some(Json::Bool(true)) => true,
        Some(Json::Str(s)) => !s.is_empty(),
        Some(Json::Array(a)) => !a.is_empty(),
        Some(Json::Object(o)) => !o.is_empty(),
        Some(v) => pycompat::repr(v) != "0" && pycompat::repr(v) != "0.0",
    }
}

pub(crate) fn pyb(b: bool) -> String {
    if b { "True" } else { "False" }.to_string()
}

/// `find_for_action` sondaki kancası: yalnız tarama + `instances.json` kaydı (tmux soruları öldürme çözümünde kullanılmaz).
struct ScanProbe<'a> {
    docs: &'a StateDocs,
    running: &'a [Proc],
}

impl Probe for ScanProbe<'_> {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(self
            .running
            .iter()
            .map(|p| Live {
                name: p.name.clone(),
                pid: p.pid,
                cli: p.cli.clone(),
            })
            .collect())
    }
    fn registered(&self, name: &str) -> bool {
        Instances::new(self.docs).get(name).is_some()
    }
    fn tmux_backed(&self, _pid: u32) -> bool {
        true
    }
    fn has_session(&self, _name: &str) -> bool {
        true
    }
}

/// `_find_running_for_action(name)`. Çok kullanıcı kipinde (taban ad düşüşü yok) çağıran `base_fallback=false` ile ayrı çağırmalı;
/// planlayıcılar tek kullanıcı davranışını (Python varsayılanı) planlar.
pub(crate) fn resolve(c: &Ctx, name: &str) -> Found {
    find_for_action_with(
        &ScanProbe {
            docs: c.docs,
            running: c.running,
        },
        name,
        true,
    )
    .unwrap_or(Found::None)
}

pub(crate) fn candidates(procs: &[Live]) -> String {
    procs
        .iter()
        .map(|s| s.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Çözülen hedeflerin (pid, ad) listesi; `Err` = belirsiz.
pub(crate) fn targets(f: &Found) -> Vec<Live> {
    match f {
        Found::Exact(v) => v.clone(),
        Found::UniqueBase(s) => vec![s.clone()],
        Found::Ambiguous(_) | Found::None => vec![],
    }
}

pub(crate) fn kills(procs: &[Live], parent_closed: bool) -> Vec<Call> {
    let mut v: Vec<Call> = procs
        .iter()
        .map(|s| Call::Kill {
            pid: s.pid,
            name: s.name.clone(),
        })
        .collect();
    if parent_closed {
        v.extend(procs.iter().map(|s| Call::ParentClosed(s.name.clone())));
    }
    v
}

/// `POST /api/start` (`_start`; ucli maliyet payı, ucli `fresh` arşivi, güven diyaloğu, bekleme, `cli_opts` doğrulaması ve
/// `mark_started` uygulayıcıda). Yanıtın `kind` alanı `spawn_session` sonucudur: planlayıcı `"new"` varsayar, uygulayıcı doldurur.
pub fn plan_start(c: &Ctx, body: &Json) -> Plan {
    let name = field(body, "name");
    let fleet = match Roster::new(c.docs).fleet_status() {
        Ok(f) => f,
        Err(e) => return io_err(e),
    };
    let info = fleet.get(&name);
    let rec = if info.is_some() {
        None
    } else {
        Instances::new(c.docs).get(&name)
    };
    if rec.is_none() && !info.is_some_and(|i| i.state == ProjectState::Active) {
        return Plan::stop(err(c, "not_active", &[("name", &name)]));
    }
    let rs = |k: &str| {
        rec.as_ref()
            .and_then(|r| r.get(k))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string()
    };
    let (src_cwd, src_model, src_cli) = match info {
        Some(i) => (i.cwd.clone(), i.model.clone(), i.cli.clone()),
        None => (rs("cwd"), rs("model"), rs("cli")),
    };
    let want_cli = pycompat::strip(&field(body, "cli")).to_string();
    let chosen_cli = if PROVIDERS.contains(&want_cli.as_str()) {
        want_cli
    } else {
        src_cli.clone()
    };
    if c.running.iter().any(|s| s.name == name) {
        return Plan::stop(err(c, "already_running", &[("name", &name)]));
    }
    let fallback = if chosen_cli == src_cli {
        (c.resolved_model)(&chosen_cli, &src_model)
    } else {
        (c.default_model)(&chosen_cli)
    };
    let model = pycompat::strip(&field(body, "model")).to_string();
    let chosen_model = if model.is_empty() { fallback } else { model };
    let mode = pycompat::strip(&field(body, "permission_mode")).to_string();
    let chosen_mode = if !mode.is_empty() {
        mode
    } else {
        Some(rs("permission_mode"))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "auto".into())
    };
    let effort = pycompat::strip(&field(body, "effort")).to_string();
    let chosen_effort = if !effort.is_empty() {
        effort
    } else {
        Some(rs("effort"))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| (c.default_effort)(&chosen_cli))
    };
    let kv = |k: &str, v: String| (k.to_string(), v);
    let spawn = Call::Spawn(vec![
        kv("name", name),
        kv("cwd", src_cwd),
        kv("model", chosen_model),
        kv("display", c.display.to_string()),
        kv("permission_mode", chosen_mode),
        kv("effort", chosen_effort),
        kv("force_new", pyb(flag(body, "fresh"))),
        kv("cli", chosen_cli),
        kv("hidden", pyb(flag(body, "hidden"))),
        kv("cli_opts", "None".into()),
    ]);
    Plan::done(
        obj(vec![("ok", Json::Bool(true)), ("kind", Json::from("new"))]),
        vec![spawn],
    )
}

/// Hedef çözümü + belirsizlik hatası; `Ok(hedefler)` (boş olabilir) ya da `Err(hata yanıtı)`.
pub(crate) fn resolve_targets(c: &Ctx, name: &str) -> Result<Vec<Live>, Json> {
    match resolve(c, name) {
        Found::Ambiguous(p) => Err(err(
            c,
            "ambiguous_name",
            &[("name", name), ("candidates", &candidates(&p))],
        )),
        f => Ok(targets(&f)),
    }
}

/// `_find_running_for_action(name)` + ilk hedef (salt okuma uçları: `/api/live-model`, `/api/live-effort`): çalışan süreç ya da
/// `not_running` / `ambiguous_name` yanıtı.
pub fn resolve_running(c: &Ctx, name: &str) -> Result<Proc, Json> {
    let gone = || err(c, "not_running", &[("name", name)]);
    let targets = resolve_targets(c, name)?;
    let first = targets.first().ok_or_else(gone)?;
    c.running
        .iter()
        .find(|p| p.pid == first.pid)
        .cloned()
        .ok_or_else(gone)
}

/// `POST /api/stop` düz kol (`_stop`; `ho:true`/`force` ayrımı ve `human_stop_with_ho` çağıranda).
pub fn plan_stop(c: &Ctx, body: &Json) -> Plan {
    let name = field(body, "name");
    let exact = flag(body, "exact");
    let found = resolve(c, &name);
    if exact && !matches!(found, Found::Exact(_)) {
        return Plan::stop(obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("no_exact_match")),
        ]));
    }
    match &found {
        Found::None => return Plan::stop(err(c, "not_running", &[("name", &name)])),
        Found::Ambiguous(p) => {
            return Plan::stop(err(
                c,
                "ambiguous_name",
                &[("name", &name), ("candidates", &candidates(p))],
            ))
        }
        _ => {}
    }
    let procs = targets(&found);
    let results: Vec<Json> = procs.iter().map(|_| Json::from("killed")).collect();
    Plan::done(
        obj(vec![
            ("ok", Json::Bool(true)),
            ("result", Json::Array(results)),
        ]),
        kills(&procs, true),
    )
}

/// `_stop_instance`: instance'ın kapalı/emekli hali yok; öldür (süreç yoksa no-op), sonra `parent_closed` (ucli çocukları durur).
fn stop_instance(c: &Ctx, name: &str) -> Plan {
    match resolve_targets(c, name) {
        Err(e) => Plan::stop(e),
        Ok(procs) => Plan::done(
            obj(vec![
                ("ok", Json::Bool(true)),
                ("instance", Json::Bool(true)),
            ]),
            kills(&procs, true),
        ),
    }
}

/// Close/retire ortak başı: `Ok(hedefler)` ya da erken yanıt.
#[allow(clippy::result_large_err)] // Plan (undo alanıyla) büyük; Err yolu nadir, kutulamak çağıranları bozar
fn lifecycle(c: &Ctx, name: &str, retire: bool) -> Result<Vec<Live>, Plan> {
    let fleet = Roster::new(c.docs).fleet_status().map_err(io_err)?;
    let Some(info) = fleet.get(name) else {
        if Instances::new(c.docs).get(name).is_some() {
            return Err(stop_instance(c, name));
        }
        return Err(Plan::stop(err(c, "undefined", &[("name", name)])));
    };
    if retire {
        if info.state == ProjectState::Retired {
            return Err(Plan::stop(err(c, "already_retired", &[("name", name)])));
        }
    } else {
        match info.state {
            ProjectState::Closed => {
                return Err(Plan::stop(err(c, "already_closed", &[("name", name)])))
            }
            ProjectState::Retired => {
                return Err(Plan::stop(err(
                    c,
                    "retired_needs_reactivate",
                    &[("name", name)],
                )))
            }
            ProjectState::Active => {}
        }
    }
    resolve_targets(c, name).map_err(Plan::stop)
}

/// `_close_project`/`_retire` kayıt yazımı (TSV `#`, tek kilit; Python `_roster_lock`): `retire` iki TSV, değilse yalnız models.tsv.
#[allow(clippy::result_large_err)] // Plan büyük; Err yolu nadir (lifecycle ile aynı gerekçe)
fn write_lifecycle(c: &Ctx, name: &str, retire: bool) -> Result<(), Plan> {
    let roster = Roster::new(c.docs);
    roster
        .lock()
        .and_then(|g| {
            g.set_active(Tsv::Models, name, false)?;
            if retire {
                g.set_active(Tsv::Roster, name, false)?;
            }
            Ok(())
        })
        .map_err(io_err)
}

/// Close/retire planı. `write`: kayıt yazımı planlayıcıda mı (C5a/parite biçimi) yoksa çağıranda mı ([`commit_lifecycle`]; canlı
/// uç: Python `_retire`/`_close_project` önce süreçleri öldürür, kilit alınamazsa kayıt DEĞİŞMEZ). Dönüş: plan + yazım hâlâ
/// yapılacak mı (hata/instance kolunda `false`).
fn lifecycle_plan(c: &Ctx, body: &Json, retire: bool, write: bool) -> (Plan, bool) {
    let name = field(body, "name");
    let procs = match lifecycle(c, &name, retire) {
        Ok(p) => p,
        Err(plan) => return (plan, false),
    };
    // ad kayıtsız instance: `lifecycle` zaten `stop_instance` planını döndürdü (Err kolu)
    if write {
        if let Err(plan) = write_lifecycle(c, &name, retire) {
            return (plan, false);
        }
    }
    (Plan::done(ok(), kills(&procs, true)), !write)
}

/// `POST /api/close` (`_close_project`: hafif kapat = `models.tsv` yorumu, roster AKTİF kalır).
pub fn plan_close(c: &Ctx, body: &Json) -> Plan {
    lifecycle_plan(c, body, false, true).0
}

/// `POST /api/retire` süreç kolu (`_retire`: öldür + iki TSV yorumu). C5a `retire_idle` yalnız süreçsiz hali.
pub fn plan_retire(c: &Ctx, body: &Json) -> Plan {
    lifecycle_plan(c, body, true, true).0
}

/// Canlı uç için [`plan_close`]: kayıt YAZILMAZ; `true` = süreçler öldürüldükten sonra [`commit_lifecycle`] çağrılmalı.
pub fn plan_close_deferred(c: &Ctx, body: &Json) -> (Plan, bool) {
    lifecycle_plan(c, body, false, false)
}

/// Canlı uç için [`plan_retire`] (bkz. [`plan_close_deferred`]).
pub fn plan_retire_deferred(c: &Ctx, body: &Json) -> (Plan, bool) {
    lifecycle_plan(c, body, true, false)
}

/// Ertelenmiş close/retire kayıt yazımı; hata yanıtı `Err`.
pub fn commit_lifecycle(c: &Ctx, name: &str, retire: bool) -> Result<(), Json> {
    write_lifecycle(c, name, retire).map_err(|p| p.reply)
}
