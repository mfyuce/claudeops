//! C6c yazan uçlar (dalga 4 dilim 3): `POST /api/agents/send|stop` (`cops-ep-agents` A1 planlayıcıları + [`RealAgentOps`],
//! `docs/rs-proc.md`). AYRI etkinleştirme dosyası [`ACTIVATION_FILE`] (durum dizini; açılışta bakılır, varsayılan KAPALI), yalnız
//! tek kullanıcıda ve `web.token` + oturum çekirdeği varken. `start` KAYDEDİLMEZ (ucli maliyet payı Python'da, #529).
//!
//! Kimlik [`crate::agents_hook`] ile aynı ([`resolve_caller`]): panel token'ı -> insan; `Bearer <ajan token'ı>` -> üst oturum,
//! yalnız KENDİ çocukları (başkasınınki 404); ikisi de değilse 401. Kimlik gövdeye bakılmadan ÖNCE denetlenir; kimlik bilgisi
//! hiç taşımayan isteğin gövdesi okunmaz.
//!
//! Python'a BIRAKILANLAR (gövde aynen, hiçbir yan etki yapılmadan): nesne olarak ayrıştırılamayan gövde (yanıtı Python verir);
//! süreç taraması başarısız; adı `<üst>_aj<n>` biçiminde OLMAYAN kayıtlı çocuğun durdurulması (Python `parent_closed` onu üst
//! oturum sayıp kendi çocuklarını ve token'ını da kapatır; Rust'ta etkin karşılığı yok).
//!
//! Durdurma yalnız `cops_ep_session::apply_stop(exact)` yolundan (kilit içinde yeniden çözüm; `pkill`/süreç ağacı yok).
//! Başarısız ya da sonucu doğrulanamayan durdurma çocuğu "stopped" işaretlemez: Python'dan KASITLI fark, `no_exact_match`
//! sonrası tarama başarısızsa Python "gitti" sayar, burada son bilinen liste geçerlidir (502).
//! Geri dönüş: `front_force_proxy` dosyasına yolları yaz + SIGHUP (ya da etkinleştirme dosyasını sil + yeniden başlat).
use crate::agents_hook::{real_env, respond, scan_names};
use crate::routes::RouteCtx;
use crate::session_hook::{fail, MAX_JSON_BODY_BYTES};
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_agents::real_env::RealAgentsEnv;
use cops_ep_agents::real_ops::RealAgentOps;
use cops_ep_agents::{
    dispatch_post, resolve_caller, AgentOps, AgentsEnv, Caller, Credentials, Ctx, Question, Reply,
    BAD_TOKEN,
};
use cops_ep_session::Proc;
use cops_procscan::{owner_dialog, transcript};
use cops_providers::pyjson::Py;
use cops_providers::real::agents::AgentRegistry;
use cops_providers::settings::Settings;
use cops_providers::ChatTurn;
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_session_svc::SessionSvc;
use cops_state::{pycompat, Json};
use std::cell::Cell;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// Durum dizininde bu dosya varsa `send` ve `stop` Rust'ta (okuma anahtarı `front_agents_local`den bağımsız).
pub const ACTIVATION_FILE: &str = "front_agents_write";
pub const SEND_PATH: &str = "/api/agents/send";
pub const STOP_PATH: &str = "/api/agents/stop";
/// Oturum kilidi beklemesi (60 sn) + öldürme süresi (10 sn) + tarama payı: varsayılan 60 sn süren işi 503 ile keserdi.
const TIMEOUT: Duration = Duration::from_secs(120);

/// Canlı oturum adları; `Err` = keşif başarısız.
type ScanFn = Box<dyn Fn() -> Result<HashSet<String>, String> + Send + Sync>;
/// Yan etkileri kurar ve geri çağrıya verir (gerçek: `SessionSvc::with_ctx` içindeki `RealHost`; testte sahte).
type WithOps = Box<dyn Fn(&mut dyn FnMut(&dyn AgentOps)) + Send + Sync>;

/// Tek isteğin ortamı: `running()` ilk çağrıda baştaki (başarılı) taramayı verir, sonrakilerde yeniden tarar; yeniden tarama
/// başarısızsa son bilinen liste kalır (keşif hatası "oturum gitti" sayılmaz). Gerisi [`RealAgentsEnv`].
struct ScannedEnv<'a> {
    env: &'a RealAgentsEnv,
    scan: &'a ScanFn,
    known: HashSet<String>,
    used: Cell<bool>,
}

impl AgentsEnv for ScannedEnv<'_> {
    fn settings(&self) -> Settings {
        self.env.settings()
    }
    fn registry(&self) -> &AgentRegistry {
        self.env.registry()
    }
    fn running(&self) -> HashSet<String> {
        if self.used.replace(true) {
            (self.scan)().unwrap_or_else(|_| self.known.clone())
        } else {
            self.known.clone()
        }
    }
    fn now(&self) -> f64 {
        self.env.now()
    }
    fn status_file(&self, cwd: &str, name: &str) -> Option<Py> {
        self.env.status_file(cwd, name)
    }
    fn history(&self, cwd: &str, name: &str) -> Vec<ChatTurn> {
        self.env.history(cwd, name)
    }
    fn usage_log(&self, name: &str) -> String {
        self.env.usage_log(name)
    }
    fn pending_question(&self, name: &str) -> Option<Question> {
        self.env.pending_question(name)
    }
    fn live_models(&self) -> Vec<String> {
        self.env.live_models()
    }
    fn start_block(&self, settings: &Settings, service: &str, model: &str) -> Vec<(String, Json)> {
        self.env.start_block(settings, service, model)
    }
}

struct Inner {
    env: RealAgentsEnv,
    token: cops_auth::Token,
    scan: ScanFn,
    with_ops: WithOps,
}

pub struct AgentsWriteHook {
    inner: Arc<Inner>,
}

/// `open_dialog_reason(.., strict=True)`: transkript var ama açılamıyorsa "unreadable" (kapalı yön).
fn dialog_reason(cfg: &cops_procscan::Config, p: &Proc) -> String {
    let sid = Some(p.sid.as_str()).filter(|s| !s.is_empty());
    let reason = owner_dialog::open_dialog_reason(cfg, &p.cli, &p.cwd, sid, p.pid);
    if !reason.is_empty() || p.cli != "claude" {
        return reason;
    }
    match transcript::jsonl_path_for(cfg, &p.cwd, sid) {
        Some(path) if std::fs::File::open(&path).is_err() => "unreadable".into(),
        _ => reason,
    }
}

/// Gerçek yan etkiler: `/api/stop` ile aynı `RealHost` (kilit, tarama, öldürme tek kopya) + `/ws` uyandırması.
fn real_ops(svc: Arc<SessionSvc>, wake: Arc<dyn WakeSink>) -> WithOps {
    Box::new(move |f: &mut dyn FnMut(&dyn AgentOps)| {
        let cfg = cops_providers::real::scan::scan_config(svc.rt.paths());
        // Python `ops.send/stop` dil vermez: `tr`.
        svc.with_ctx("tr", &mut |_ctx, host| {
            let ops = RealAgentOps::new(host, svc.tmux.clone())
                .with_open_dialog(|p| dialog_reason(&cfg, p))
                .with_notify(|| wake.wake())
                .with_diag(|event, fields| {
                    let fields: Vec<(&str, serde_json::Value)> = fields
                        .iter()
                        .map(|(k, v)| (*k, serde_json::Value::from(v.as_str())))
                        .collect();
                    svc.rt.diag.log(event, &fields);
                });
            f(&ops);
        });
    })
}

impl Inner {
    /// Python `do_POST` sırası: kimlik (401) -> gövde sınırı (400) -> ayrıştırma -> uç. `None` = Python'a bırak (yan etki yok).
    fn serve(&self, req: &RouteRequest) -> Option<RouteResponse> {
        let auth = req.view.header("authorization");
        let creds = Credentials {
            cookie_principal: false, // çok kullanıcıda bu yol kaydedilmez
            panel_token_ok: self.token.authorized(&req.view.raw_query, auth),
            authorization: auth,
        };
        let Some(caller) = resolve_caller(&creds, self.env.registry()) else {
            return Some(closing(fail(401, BAD_TOKEN)));
        };
        let Ok(bytes) = &req.body else {
            return Some(closing(fail(
                400,
                "geçersiz/aşırı büyük istek gövdesi / invalid or oversized request body",
            )));
        };
        let body = std::str::from_utf8(bytes)
            .ok()
            .and_then(Py::parse)
            .filter(Py::is_object)?;
        self.run(&req.view.path, &body, caller).map(respond)
    }

    fn run(&self, path: &str, body: &Py, caller: Caller) -> Option<Reply> {
        if path == STOP_PATH && self.closes_family(body) {
            eprintln!("copsd: {STOP_PATH} Python'da: hedef çocuk adı biçiminde değil");
            return None;
        }
        let known = match (self.scan)() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("copsd: {path} Python'da: süreç taraması başarısız: {e}");
                return None;
            }
        };
        let env = ScannedEnv {
            env: &self.env,
            scan: &self.scan,
            known,
            used: Cell::new(false),
        };
        let mut out: Option<Reply> = None;
        (self.with_ops)(&mut |ops| {
            out = Some(dispatch_post(
                &Ctx { env: &env },
                ops,
                path,
                body,
                Some(caller.clone()),
            ));
        });
        out
    }

    /// Kayıtlı ama adı çocuk biçiminde olmayan hedef: Python `parent_closed` onu üst sayar (bkz. modül belgesi).
    fn closes_family(&self, body: &Py) -> bool {
        let Some(Py::Str(name)) = body.get("name") else {
            return false;
        };
        let name = pycompat::strip(name);
        !cops_providers::ucli::is_child_name(name) && self.env.registry().get_child(name).is_some()
    }
}

/// Gövdesi okunmamış olabilecek ret: bağlantı kapanır (kalan gövde sonraki istek sanılmasın).
fn closing(mut r: RouteResponse) -> RouteResponse {
    r.headers.push(("Connection".into(), "close".into()));
    r
}

impl RouteHook for AgentsWriteHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        if view.method != "POST" || ![SEND_PATH, STOP_PATH].contains(&view.path.as_str()) {
            return None;
        }
        // Kimlik bilgisi hiç yoksa gövde belleğe alınmaz (sınır 0): kanca 401 verir.
        let creds = view
            .header("authorization")
            .is_some_and(|a| a.starts_with("Bearer "))
            || cops_auth::query_param(&view.raw_query, "token").is_some();
        Some(if creds { MAX_JSON_BODY_BYTES } else { 0 })
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        // `may_pass_body` açık: vekil `handle_or_pass_body` çağırır; buraya gelinmez.
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        // `host=`/gövdedeki `host` yok sayılır: bu aile Python'da da yalnız yerel (`HOST_ROUTED_PATHS` dışı).
        let inner = self.inner.clone();
        Box::pin(async move {
            // Panik Python'a DÜŞMEZ: yan etki yarıda kalmış olabilir, aynı istek ikinci kez işlenmesin.
            tokio::task::spawn_blocking(move || inner.serve(&req))
                .await
                .unwrap_or_else(|_| Some(RouteResponse::error(500, "internal error")))
        })
    }

    fn timeout(&self) -> Duration {
        TIMEOUT
    }
}

/// Kayıt: etkinleştirme dosyası + tek kullanıcı + `web.token` + oturum çekirdeği.
pub fn register(table: &mut cops_proxy::routes::RouteTable, ctx: &RouteCtx) {
    if !ctx.state_dir.join(ACTIVATION_FILE).is_file() {
        return;
    }
    let refuse = |why: &str| eprintln!("copsd: POST /api/agents/send|stop Python'da: {why}");
    if ctx.multi_user {
        return refuse("yerel uç yetki kancası takılı");
    }
    let token = cops_auth::Token::from_file(&ctx.ws.token_file);
    if token.is_empty() {
        return refuse("web.token yok");
    }
    let svc = match ctx.shared_session_svc() {
        Ok(s) => s,
        Err(why) => return refuse(why),
    };
    let paths = svc.rt.paths().clone();
    let hook = Arc::new(AgentsWriteHook {
        inner: Arc::new(Inner {
            env: real_env(svc.clone(), Box::new(HashSet::new)), // tarama `ScannedEnv`den gelir
            token,
            scan: Box::new(move || scan_names(&paths)),
            with_ops: real_ops(svc, ctx.wake.clone()),
        }),
    });
    for p in [SEND_PATH, STOP_PATH] {
        table.own_auth("POST", p, hook.clone());
    }
    eprintln!("copsd: POST /api/agents/send|stop Rust'ta");
}

#[cfg(test)]
mod tests {
    use super::*;
    use cops_ep_agents::StopErr;
    use cops_proxy::gate::BodyError;
    use std::net::{IpAddr, Ipv4Addr};
    use std::path::Path;
    use std::sync::Mutex;

    /// `sha256("child-owner")`: `p` üst oturumunun ajan token'ı.
    const OWNER_SHA: &str = "ed66eada3c0f720b71635dd9f286221eac41c91b635e9e9e5b3e5e8d124db995";
    const PANEL: Option<&str> = Some("Bearer panel-secret");
    const AGENT: Option<&str> = Some("Bearer child-owner");

    type Calls = Arc<Mutex<Vec<String>>>;

    struct FakeOps {
        calls: Calls,
        stop: Result<(), StopErr>,
    }

    impl AgentOps for FakeOps {
        fn send(&self, name: &str, text: &str) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("send {name} {text}"));
            Ok(())
        }
        fn stop(&self, name: &str) -> Result<(), StopErr> {
            self.calls.lock().unwrap().push(format!("stop {name}"));
            self.stop.clone()
        }
        fn notify_status_changed(&self) {
            self.calls.lock().unwrap().push("notify".into());
        }
    }

    /// Sıradaki tarama sonuçları (sonuncusu kalır); `None` = keşif hatası.
    type Scans = Vec<Option<Vec<&'static str>>>;

    fn hook(dir: &Path, scans: Scans, stop: Result<(), StopErr>) -> (AgentsWriteHook, Calls) {
        let env = crate::agents_hook::tests::test_env(dir);
        std::fs::write(
            ledger(dir),
            format!(
                r#"{{"parents": {{"p": {{"seq": 1, "sha256": "{OWNER_SHA}"}}}}, "children": {{
                "p_aj1": {{"parent": "p", "status": "running", "created": 1, "cwd": "/yok"}},
                "q_aj1": {{"parent": "q", "status": "running", "created": 1, "cwd": "/yok"}},
                "elle": {{"parent": "p", "status": "running", "created": 1, "cwd": "/yok"}}}}}}"#
            ),
        )
        .unwrap();
        let calls = Calls::default();
        let ops = FakeOps {
            calls: calls.clone(),
            stop,
        };
        let scans = Mutex::new(scans);
        let scan: ScanFn = Box::new(move || {
            let mut s = scans.lock().unwrap();
            let next = if s.len() > 1 {
                s.remove(0)
            } else {
                s[0].clone()
            };
            next.map(|v| v.into_iter().map(String::from).collect())
                .ok_or_else(|| "proc".to_string())
        });
        let with_ops: WithOps =
            Box::new(move |f: &mut dyn FnMut(&dyn AgentOps)| f(&ops as &dyn AgentOps));
        let inner = Arc::new(Inner {
            env,
            token: cops_auth::Token::new("panel-secret"),
            scan,
            with_ops,
        });
        (AgentsWriteHook { inner }, calls)
    }

    fn ledger(dir: &Path) -> std::path::PathBuf {
        dir.join("state").join("ucli_agents.json")
    }

    fn all() -> Scans {
        vec![Some(vec!["p", "p_aj1", "q_aj1", "elle"])]
    }

    fn view(path: &str, auth: Option<&str>) -> RequestView {
        RequestView {
            method: "POST".into(),
            path: path.into(),
            raw_query: String::new(),
            headers: auth
                .map(|a| vec![("authorization".to_string(), a.to_string())])
                .unwrap_or_default(),
            client_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            peer_loopback: true,
        }
    }

    fn post(h: &AgentsWriteHook, path: &str, auth: Option<&str>, body: &str) -> Option<u16> {
        let req = RouteRequest {
            view: view(path, auth),
            body: Ok(body.as_bytes().to_vec().into()),
            https: false,
        };
        h.inner.serve(&req).map(|r| r.status)
    }

    #[test]
    fn claims_only_send_and_stop_and_skips_anonymous_bodies() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = hook(d.path(), all(), Ok(()));
        for p in [SEND_PATH, STOP_PATH] {
            assert_eq!(h.route(&view(p, PANEL)), Some(MAX_JSON_BODY_BYTES));
            assert_eq!(h.route(&view(p, None)), Some(0));
            let mut q = view(p, None);
            q.raw_query = "token=x".into();
            assert_eq!(h.route(&q), Some(MAX_JSON_BODY_BYTES));
            q.method = "GET".into();
            assert_eq!(h.route(&q), None);
        }
        for p in ["/api/agents/start", "/api/agents/models", "/api/stop"] {
            assert_eq!(h.route(&view(p, PANEL)), None, "{p}");
        }
    }

    #[test]
    fn identity_comes_first_and_scopes_agents_to_their_children() {
        let d = tempfile::tempdir().unwrap();
        let (h, calls) = hook(d.path(), all(), Ok(()));
        let body = r#"{"name": "p_aj1", "text": "x"}"#;
        for auth in [None, Some("Bearer nope"), Some("Bearer "), Some("child-owner")] {
            assert_eq!(post(&h, SEND_PATH, auth, body), Some(401), "{auth:?}");
            assert_eq!(post(&h, STOP_PATH, auth, "bozuk{"), Some(401), "{auth:?}");
        }
        // gövde okunamadı: kimliksiz 401, kimlikli 400
        for (auth, status) in [(None, 401), (PANEL, 400)] {
            let req = RouteRequest {
                view: view(STOP_PATH, auth),
                body: Err(BodyError::TooLarge),
                https: false,
            };
            assert_eq!(h.inner.serve(&req).unwrap().status, status);
        }
        // başkasının çocuğu: 404, yan etki yok
        let foreign = r#"{"name": "q_aj1", "text": "x"}"#;
        assert_eq!(post(&h, SEND_PATH, AGENT, foreign), Some(404));
        assert_eq!(post(&h, STOP_PATH, AGENT, foreign), Some(404));
        assert!(calls.lock().unwrap().is_empty());
        // kendi çocuğu
        assert_eq!(post(&h, SEND_PATH, AGENT, body), Some(200));
        assert_eq!(*calls.lock().unwrap(), ["send p_aj1 x", "notify"]);
        // ayar kapalı
        std::fs::write(
            d.path().join("state/settings.json"),
            r#"{"ucli_agents": "off"}"#,
        )
        .unwrap();
        assert_eq!(post(&h, STOP_PATH, PANEL, body), Some(403));
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    fn status_of(dir: &Path, name: &str) -> String {
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(ledger(dir)).unwrap()).unwrap();
        v["children"][name]["status"].as_str().unwrap().to_string()
    }

    const STOP_CHILD: &str = r#"{"name": "p_aj1"}"#;

    #[test]
    fn only_a_confirmed_stop_marks_the_child() {
        let gone = || Err(StopErr::Failed("no_exact_match".into()));
        let after = |second: Option<Vec<&'static str>>| vec![Some(vec!["p", "p_aj1"]), second];
        for (scans, stop, status, marked) in [
            (all(), Ok(()), 200, "stopped"),
            (all(), Err(StopErr::NotRunning), 200, "stopped"),
            (all(), Err(StopErr::Failed("x".into())), 502, "running"),
            (all(), gone(), 502, "running"),
            (after(Some(vec!["p"])), gone(), 200, "stopped"),
            // yeniden tarama başarısız: "gitti" sayılmaz
            (after(None), gone(), 502, "running"),
        ] {
            let d = tempfile::tempdir().unwrap();
            let what = format!("{scans:?} {stop:?}");
            let (h, calls) = hook(d.path(), scans, stop);
            assert_eq!(post(&h, STOP_PATH, PANEL, STOP_CHILD), Some(status), "{what}");
            assert_eq!(status_of(d.path(), "p_aj1"), marked, "{what}");
            assert_eq!(calls.lock().unwrap()[0], "stop p_aj1", "{what}");
        }
    }

    #[test]
    fn uncertain_requests_go_to_python_without_side_effects() {
        let d = tempfile::tempdir().unwrap();
        let (h, calls) = hook(d.path(), all(), Ok(()));
        let before = std::fs::read(ledger(d.path())).unwrap();
        for b in ["", "bozuk{", "[]", "null"] {
            assert_eq!(post(&h, STOP_PATH, PANEL, b), None, "{b}");
        }
        // kayıtlı ama adı çocuk biçiminde değil: yalnız durdurma Python'da
        assert_eq!(post(&h, STOP_PATH, PANEL, r#"{"name": " elle "}"#), None);
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(std::fs::read(ledger(d.path())).unwrap(), before);
        // keşif hatası: hiçbir çocuk işaretlenmez
        let (h, calls) = hook(d.path(), vec![None], Ok(()));
        assert_eq!(post(&h, STOP_PATH, PANEL, STOP_CHILD), None);
        assert_eq!(
            post(&h, SEND_PATH, PANEL, r#"{"name": "p_aj1", "text": "x"}"#),
            None
        );
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(status_of(d.path(), "p_aj1"), "running");
    }
}
