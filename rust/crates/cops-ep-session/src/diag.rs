//! `POST /api/diag/ask` (W76, `web._diag_ask`): tanılama bulgusunu seçilen CLI ile YENİ, blueprint'siz bir fleet oturumunda sorar.
//! Python ile bire bir: ad `diag<gün>[_N]` (`_generate_new_chat_name("diag")`), instance kaydı (`origin=diag`, blueprint YOK, cwd =
//! `REPO_DIR`, model/effort sağlayıcı varsayılanı, izin kipi = sağlayıcının İLK kipi), açılış isteminde canlı durum (web pid/uptime,
//! gnome-terminal-server, penceresiz oturumlar, son 10 tanılama satırı) ve kullanıcı sorusu. Açılış `apply_diag_ask` (new-chat ile aynı
//! kilitli yol, farklı hata politikası: bkz. `exec::reopen`).
//!
//! `_diag_ask` `_new_chat`i ÇAĞIRMAZ (ayrı işlev: kendi ad üretimi, kendi spawn çağrısı, `prompt`); yalnız `_generate_new_chat_name`,
//! `record_instance`, `guard_lock`, `spawn_session` ve `_wait_stable` ortaktır, bunlar new-chat uygulayıcısından yeniden kullanılır.
//!
//! Python'a BIRAKILAN (yan etkiden ÖNCE): ucli açılışı (maliyet payı süreç başına, `ucli_cost` iki defter tavanı aşabilir) ve
//! instance kaydı yazılamayan durum. Uzak `host` yok: `/api/diag/ask` Python'da host-routed DEĞİL, gövdedeki `host` yok sayılır.
//! `cli_opts` okunmaz (Python `_diag_ask` da okumaz).
use crate::ops::{known, spawn_kv};
use crate::{field, obj, pyb, Ctx, Plan};
use cops_state::instances::{Instances, Launch, NewInstance, DIAG_PREFIX};
use cops_state::roster::{DEFAULT_CLI, PROVIDERS};
use cops_state::{pycompat, Json};

/// `_diag_status` + `diag_log_tail` + `paths.REPO_DIR` (planlayıcının dış dünyadan okuduğu her şey).
pub trait DiagEnv {
    /// `paths.REPO_DIR`.
    fn repo_dir(&self) -> String;
    /// `status["web_pid"]`.
    fn web_pid(&self) -> i64;
    /// `status["web_uptime_seconds"]`.
    fn web_uptime_seconds(&self) -> i64;
    /// `status["gt"]`: `(pid, uptime_seconds)`; `None` = gnome-terminal-server yok.
    fn gnome_terminal(&self) -> Option<(i64, i64)>;
    /// `status["windowless"]` (`None`/boş = satır yok).
    fn windowless(&self) -> Vec<String>;
    /// `diag_log_tail(n)`.
    fn diag_tail(&self, n: usize) -> Vec<String>;
    /// `handover._defers_first_prompt(cli)` (C5): soru argv yerine açılıştan sonra tmux'tan mı gider
    /// (yalnız claude ve tmux varken). Varsayılan YOK: unutan uygulayıcı metni argv'ye koyardı.
    fn defers_first_prompt(&self, cli: &str) -> bool;
}

/// Planlayıcı sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// Açılış planı (`calls` = tek `Spawn`; instance kaydı YAZILDI).
    Plan(Plan),
    /// Python'a bırak (HİÇBİR yan etki yapılmadı); neden tanılama içindir.
    Defer(&'static str),
}

/// Python `_diag_ask` istemi (satırlar `"\n"` ile birleşir).
fn prompt(env: &dyn DiagEnv, question: &str) -> String {
    let mut lines: Vec<String> = vec![
        "claudeops fleet spawn diagnostic — aşağıdaki canlı durumu incele, olası kök sebebi ve varsa somut bir fix öner:".into(),
        String::new(),
        format!(
            "- web sunucu: pid={} uptime={}s",
            env.web_pid(),
            env.web_uptime_seconds()
        ),
    ];
    match env.gnome_terminal() {
        Some((pid, up)) => lines.push(format!("- gnome-terminal-server: pid={pid} uptime={up}s")),
        None => lines.push("- gnome-terminal-server: çalışmıyor".into()),
    }
    let windowless = env.windowless();
    if !windowless.is_empty() {
        lines.push(format!(
            "- şu an penceresiz (tmux-fallback) çalışan session'lar: {}",
            windowless.join(", ")
        ));
    }
    let recent = env.diag_tail(10);
    if !recent.is_empty() {
        lines.push("- son diag-log kayıtları:".into());
        lines.extend(recent.iter().map(|r| format!("  {r}")));
    }
    lines.push(String::new());
    let q = pycompat::strip(question);
    lines.push(if q.is_empty() {
        "Kullanıcı ek bir soru yazmadı — genel bir teşhis/özet yeterli.".into()
    } else {
        format!("Kullanıcının sorusu: {q}")
    });
    lines.join("\n")
}

/// `POST /api/diag/ask` gövdesi: `cli`, `extra_question` (Python `str(data.get(k, ""))`; `lang` çağıranda).
pub fn plan_diag_ask(c: &Ctx, env: &dyn DiagEnv, body: &Json) -> Asked {
    let want = pycompat::strip(&field(body, "cli")).to_string();
    let cli = if PROVIDERS.contains(&want.as_str()) {
        want
    } else {
        DEFAULT_CLI.to_string()
    };
    if cli == "ucli" {
        return Asked::Defer("ucli açılışı (maliyet payı)");
    }
    let names = match known(c) {
        Ok(k) => k,
        Err(_) => return Asked::Defer("roster okunamadı"),
    };
    let mut new_name = format!("{DIAG_PREFIX}{}", c.today);
    if names.contains(&new_name) {
        let cand = new_name.clone();
        let mut i = 1;
        while names.contains(&format!("{cand}_{i}")) {
            i += 1;
        }
        new_name = format!("{cand}_{i}");
    }
    let model = (c.default_model)(&cli);
    let text = prompt(env, &field(body, "extra_question"));
    let mode = (c.first_permission_mode)(&cli);
    let effort = (c.default_effort)(&cli);
    let cwd = env.repo_dir();
    let rec = Instances::new(c.docs).record(
        &new_name,
        &NewInstance {
            blueprint: None,
            cwd: cwd.clone(),
            origin: "diag".into(),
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
    if rec.is_err() {
        return Asked::Defer("instance kaydı yazılamadı");
    }
    // C5: claude'da soru açılış komutuna girmez; `apply_diag_ask` açılıştan sonra `first_prompt`u tmux'tan yazar.
    let deferred = env.defers_first_prompt(&cli);
    let (argv_prompt, first_prompt) = if deferred {
        ("None".to_string(), Some(text))
    } else {
        (text, None)
    };
    let mut kv = vec![
        ("name", new_name.clone()),
        ("cwd", cwd),
        ("model", model),
        ("display", c.display.to_string()),
        ("permission_mode", mode),
        ("effort", effort),
        ("force_new", pyb(true)),
        ("prompt", argv_prompt),
        ("cli", cli),
    ];
    if let Some(t) = first_prompt {
        kv.push(("first_prompt", t));
    }
    let spawn = spawn_kv(kv);
    Asked::Plan(Plan::done(
        obj(vec![
            ("ok", Json::Bool(true)),
            ("name", Json::from(new_name)),
            ("kind", Json::from("new")),
        ]),
        vec![spawn],
    ))
}
