//! C8d dilim 28: `run_tour(items)` (beyne tur prompt'u gönderme) ve `brain_restart_for_stuck_input`. Beyin AÇMA/DURDURMA (spawn/kill: C5b/C5c),
//! araçsız-beyin kurtarma, madde zenginleştirme (kart/belge başı/son konuşma) ve generic iş listesi [`TourPorts`] ile enjekte edilir (sahte
//! kapı); prompt kurma, benzer cevaplar, tur dosyası + budama, state ve olay burada Python ile aynı. `items=None` (elle tur) kolu: [`crate::manualtour`].
use crate::localsess::Local;
use crate::storewrite::StoreWriter;
use cops_state::Json;
use cops_steward_core::types::Config;
use serde_json::{json, Map, Value};
use std::path::Path;

type Doc = Map<String, Value>;

/// Dış bağımlılıklar (sahte ya da gerçek bağ).
pub trait TourPorts {
    /// `brain_start(cfg)`: `{ok, started?, ...}`.
    fn brain_start(&mut self) -> Value;
    /// `_brain_notools_recover(cfg)`: `None` = müdahale yok.
    fn notools_recover(&mut self) -> Option<Value>;
    /// `_enrich_item(it, projects, world)`.
    fn enrich(&mut self, item: &Doc) -> Doc;
    /// `_attach_backlog(it, projects)` (yalnız generic kimlik).
    fn attach_backlog(&mut self, _item: &mut Doc) {}
    /// `_waiting_refusal([_running(brain)], sid, "brain_restart")`.
    fn waiting_refusal(&mut self) -> Option<Value> {
        None
    }
    /// `_act("stop", brain_name)`: `{ok, ...}`.
    fn stop_brain(&mut self) -> Value;
}

fn log(store: &StoreWriter, ev: &str, f: Vec<(&str, Json)>, now: f64) {
    store.log(ev, f, now);
}

/// py `run_tour(items, cfg=, world=)`. `send(yerel, ad, metin)` = `_send(s.name, s.cli, message)`.
#[allow(clippy::too_many_arguments)]
pub fn run_tour(
    ports: &mut dyn TourPorts,
    local: &mut dyn Local,
    store: &StoreWriter,
    cfg: &Config,
    items: &[Doc],
    send: &mut dyn FnMut(&mut dyn Local, &str, &str) -> bool,
    now: f64,
) -> Value {
    let res = ports.brain_start();
    if !res.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
        return res;
    }
    if res.get("started") == Some(&Value::Bool(false)) {
        if let Some(rb) = ports.notools_recover() {
            if !rb.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
                return rb;
            }
        }
    }
    let brain = cfg.brain_name.as_str();
    let reachable = match local.session(brain) {
        Some(s) => local.tmux_backed(s.pid),
        None => false,
    };
    if !reachable {
        return json!({"ok": false, "error": "brain session not reachable"});
    }
    if let Some((reason, res)) = crate::localsess::dialog_refusal(local, brain) {
        log(
            store,
            "send_refused_dialog",
            vec![
                ("name", Json::from(brain)),
                ("reason", Json::from(reason.as_str())),
            ],
            now,
        );
        return res;
    }
    let mut enriched: Vec<Doc> = items.iter().map(|it| ports.enrich(it)).collect();
    let questions = store.reader().questions(&cfg.sid).unwrap_or_default();
    let answered: Vec<cops_steward_core::types::Question> = questions
        .iter()
        .filter(|q| q.status == "answered")
        .cloned()
        .collect();
    for it in enriched.iter_mut() {
        let kind = it.get("kind").and_then(Value::as_str).unwrap_or("");
        let text = it
            .get("text")
            .filter(|v| cops_steward_core::pyc::truthy(v))
            .map(cops_steward_core::pyc::str_of);
        if matches!(kind, "routine" | "blocked" | "ask") && text.is_some() && !answered.is_empty() {
            let name = it
                .get("name")
                .map(cops_steward_core::pyc::str_of)
                .unwrap_or_default();
            let project = if name != "-" { name.as_str() } else { "" };
            let id = it
                .get("id")
                .filter(|v| cops_steward_core::pyc::truthy(v))
                .map(cops_steward_core::pyc::str_of)
                .unwrap_or_default();
            let sims = cops_steward_core::questions::similar_answers(
                text.as_deref().unwrap_or(""),
                &answered,
                project,
                &id,
                6,
            );
            if !sims.is_empty() {
                it.insert(
                    "similar".into(),
                    Value::Array(sims.iter().map(|q| json!({"project": q.project, "text": q.text, "answer": q.answer})).collect()),
                );
            }
        }
    }
    if cops_steward_core::generic::is_generic(cfg) {
        for it in enriched.iter_mut() {
            ports.attach_backlog(it);
        }
    }
    let open = cops_steward_core::questions::open_questions(&questions);
    let eng: Vec<cops_steward_core::types::Question> =
        cops_steward_core::tbd::engine_view(&questions_owned(&open))
            .into_iter()
            .cloned()
            .collect();
    let prompt = match cops_steward_core::prompts::build_tour_prompt(
        &enriched,
        &cfg.lang,
        &eng,
        Some(now),
        now,
    ) {
        Ok(p) => p,
        Err(e) => return json!({"ok": false, "error": format!("{e:?}")}),
    };
    let workspace = store.root().join("workspace");
    let (message, file) = deliver(&prompt, &workspace, now, &cfg.lang);
    if !send(local, brain, &message) {
        return json!({"ok": false, "error": "send failed"});
    }
    let _ = store.edit_state(|st| {
        st.insert("last_tour".into(), json!(now));
        st.insert("last_tour_sent".into(), json!(now));
    });
    let mut f: Vec<(&str, Json)> = vec![
        ("items", Json::from(enriched.len() as i64)),
        ("chars", Json::from(prompt.chars().count() as i64)),
    ];
    if !file.is_empty() {
        f.push(("file", Json::from(file.as_str())));
    }
    log(store, "tour", f, now);
    json!({"ok": true, "items": enriched.len(), "chars": prompt.chars().count()})
}

fn questions_owned(
    v: &[&cops_steward_core::types::Question],
) -> Vec<cops_steward_core::types::Question> {
    v.iter().map(|q| (*q).clone()).collect()
}

/// py `tour_delivery` G/Ç: uzun tur `<workspace>/tours/tour-<ts>.md`; yazılamazsa tur mesajda gömülü.
fn deliver(prompt: &str, workspace: &Path, now: f64, lang: &str) -> (String, String) {
    let Ok(d) =
        cops_steward_core::tour::tour_delivery(prompt, &workspace.to_string_lossy(), now, lang)
    else {
        return (prompt.to_string(), String::new());
    };
    if d.path.is_empty() {
        return (d.message, String::new());
    }
    let wrote = std::fs::create_dir_all(&d.dir).and_then(|_| std::fs::write(&d.path, prompt));
    if wrote.is_err() {
        return (prompt.to_string(), String::new());
    }
    let names: Vec<String> = std::fs::read_dir(&d.dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    for old in cops_steward_core::tour::tour_prune(&names) {
        let _ = std::fs::remove_file(Path::new(&d.dir).join(old));
    }
    (d.message, d.path)
}

/// py `brain_restart_for_stuck_input(cfg)`: beyin bir kutuda beklemiyorsa durdur, sonra aç.
pub fn brain_restart_for_stuck_input(
    ports: &mut dyn TourPorts,
    sleep: &mut dyn FnMut(f64),
) -> Value {
    if let Some(r) = ports.waiting_refusal() {
        return r;
    }
    let stop = ports.stop_brain();
    if !stop.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
        return stop;
    }
    sleep(3.0);
    ports.brain_start()
}
