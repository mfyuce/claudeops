//! `GET /api/term/chat` yerel dalı (web.py `_term_chat`, Sohbet sekmesi): son kullanıcı/asistan çifti ya da (`mode=full`)
//! `since`ten sonraki tüm geçmiş, DİSKTEKİ transkriptten. Salt okuma. Oturum çözümü `_files_resolve`: canlı süreç (tam ad,
//! sonra kayıtsız tekil taban ad), yoksa roster/instance kaydı (durmuş oturum; konuşma ADINDAN). Uzak `host` dalı
//! `cops-ep-hosts` vekilinde (ikinci aday). Anahtar `front_term_chat`, varsayılan KAPALI; çok kullanıcıda yok.
use crate::routes::RouteCtx;
use crate::term_window::ScanProbe;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_term::err::{err, Key};
use cops_providers::pyjson::Py;
use cops_providers::real::scan::scan_config;
use cops_providers::{Cli, Live, Settings};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_proxy::routes::RouteTable;
use cops_session_svc::SessionSvc;
use cops_state::instances::Instances;
use cops_state::roster::Roster;
use cops_state::{pycompat, Json, Map};
use std::sync::Arc;

pub const PATH: &str = "/api/term/chat";
/// Durum dizininde bu dosya varsa (açılışta) uç Rust'ta. VARSAYILAN KAPALI.
pub const ACTIVATION_FILE: &str = "front_term_chat";

/// Çözülen oturum (`_files_resolve`in `Session`ı; durmuş kayıtta `running == false`).
struct Target {
    cwd: String,
    cli: String,
    sid: Option<String>,
    running: bool,
}

/// `Ok(Ok(hedef))`, `Ok(Err(hata gövdesi))`; dış `Err` = Rust cevaplayamıyor (tarama/roster okunamadı, eksik kayıt).
fn resolve(svc: &SessionSvc, name: &str, en: bool) -> Result<Result<Target, Json>, String> {
    let scan =
        cops_procscan::find_sessions(&scan_config(svc.rt.paths()), cops_procscan::CpuMode::Skip);
    if let Some(e) = scan.diag.proc_root_error {
        return Err(format!("süreç tablosu okunamadı: {e}"));
    }
    let (ambiguous, procs) = ScanProbe {
        sessions: &scan.sessions,
        instances: Instances::new(&svc.docs),
    }
    .find(name)?;
    if ambiguous {
        let c: Vec<&str> = procs.iter().map(|s| s.name.as_str()).collect();
        return Ok(Err(err(en, Key::AmbiguousName, name, &c.join(", "))));
    }
    if let Some(s) = procs.first() {
        return Ok(Ok(Target {
            cwd: s.cwd.clone(),
            cli: s.cli.clone(),
            sid: s.sid.clone(),
            running: true,
        }));
    }
    // Salt okuma görünümü: roster okuması DB aynasını güncellemesin.
    let docs = svc.docs.read_only_view();
    let fleet = Roster::new(&docs)
        .fleet_status()
        .map_err(|e| e.to_string())?;
    let (cwd, cli) = if let Some(p) = fleet.get(name) {
        (p.cwd.clone(), p.cli.clone())
    } else {
        match Instances::new(&svc.docs).get(name) {
            Some(v) if v.truthy() => {
                let field = |k: &str| v.get(k).and_then(Json::as_str).map(String::from);
                match (field("cwd"), field("cli")) {
                    (Some(cwd), Some(cli)) => (cwd, cli),
                    _ => return Err(format!("{name}: instance kaydında cwd/cli yok")),
                }
            }
            _ => return Ok(Err(err(en, Key::NotRunning, name, ""))),
        }
    };
    Ok(Ok(Target {
        cwd,
        cli,
        sid: None,
        running: false,
    }))
}

fn py_json(v: &Py) -> Json {
    match v {
        Py::Str(s) => Json::Str(s.clone()),
        other => Json::parse(&other.to_value().to_string()).unwrap_or(Json::Null),
    }
}

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

/// `_term_chat(name, lang, mode, since)`.
fn chat(svc: &SessionSvc, name: &str, en: bool, full: bool, since: i64) -> Result<Json, String> {
    let t = match resolve(svc, name, en)? {
        Ok(t) => t,
        Err(e) => return Ok(e),
    };
    let paths = svc.rt.paths();
    let settings =
        Settings::from_json(&std::fs::read_to_string(paths.settings_json()).unwrap_or_default());
    let probe = svc.rt.probe();
    let live = Live {
        settings: &settings,
        paths,
        probe: &probe,
        clock: svc.rt.clock(),
    };
    let cli = Cli::parse(&t.cli);
    let mut sid = t.sid;
    if !t.running && sid.is_none() {
        sid = live.sid_for_stopped_session(cli, &t.cwd, name, &svc.rt.meta);
    }
    let unsupported = || {
        obj(vec![
            ("ok", Json::Bool(true)),
            ("supported", Json::Bool(false)),
        ])
    };
    if full {
        let Some(turns) = live.full_history(cli, &t.cwd, sid.as_deref()) else {
            return Ok(unsupported());
        };
        let total = turns.len();
        let start = usize::try_from(since)
            .ok()
            .filter(|s| *s <= total)
            .unwrap_or(0);
        let messages = turns[start..]
            .iter()
            .map(|m| obj(vec![("role", py_json(&m.role)), ("text", py_json(&m.text))]))
            .collect();
        return Ok(obj(vec![
            ("ok", Json::Bool(true)),
            ("supported", Json::Bool(true)),
            ("messages", Json::Array(messages)),
            ("total", Json::Int(total as i64)),
        ]));
    }
    let Some(x) = live.last_exchange(cli, &t.cwd, sid.as_deref()) else {
        return Ok(unsupported());
    };
    Ok(obj(vec![
        ("ok", Json::Bool(true)),
        ("supported", Json::Bool(true)),
        ("user", py_json(&x.user)),
        ("assistant", py_json(&x.assistant)),
    ]))
}

pub struct ChatHook(Arc<SessionSvc>);

fn respond(status: u16, v: &Json) -> RouteResponse {
    let mut r = cops_ep_state::json_response(v);
    r.status = status;
    r
}

impl RouteHook for ChatHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET"
            && view.path == PATH
            && cops_ep_state::local_host(&view.raw_query)
            && !view
                .headers
                .iter()
                .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd")))
        .then_some(64 * 1024)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass: çağrılmaz
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let svc = self.0.clone();
        Box::pin(async move {
            let q = |k: &str| cops_auth::query_param(&view.raw_query, k).unwrap_or_default();
            let name = pycompat::strip(&q("name")).to_string();
            let en = q("lang") == "en";
            let full = q("mode") == "full";
            let since = pycompat::parse_int(&q("since")).map_or(0, |n| n.saturating_i64());
            if name.is_empty() {
                return Some(respond(400, &err(en, Key::NameRequired, "", "")));
            }
            let done =
                tokio::task::spawn_blocking(move || chat(&svc, &name, en, full, since)).await;
            match done {
                Ok(Ok(v)) => Some(respond(200, &v)),
                Ok(Err(e)) => {
                    eprintln!("copsd: {PATH}: Python'a: {e}");
                    None
                }
                Err(e) => {
                    eprintln!("copsd: {PATH}: görev düştü: {e}");
                    Some(RouteResponse::error(500, "internal error"))
                }
            }
        })
    }
}

/// `register_hosts`tan ÖNCE çağrılır (uzak dal `get_also` ile ardından gelir).
pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    if !ctx.state_dir.join(ACTIVATION_FILE).is_file() {
        return;
    }
    let refuse = |why: &str| eprintln!("copsd: GET {PATH} Python'da: {why}");
    if ctx.multi_user {
        return refuse("yerel uç yetki kancası takılı");
    }
    match ctx.shared_session_svc() {
        Ok(svc) => {
            table.get(PATH, Arc::new(ChatHook(svc)));
            eprintln!("copsd: GET {PATH} (yerel) Rust'ta");
        }
        Err(why) => refuse(why),
    }
}
