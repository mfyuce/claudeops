//! Gerçek [`V1Host`] (B2 planlayıcısının dış dünyası): oturum çözümü `cops-ep-term::resolve` (`lang=en`), gönderim `Pane`,
//! bekleme [`PaneTurnIo`] + `cops-turns`, oturum başına kilit. Ayrıca `GET /v1/models` uygun-oturum listesi.
//! Bağ yok: üretimde `Live`/`Pane`/tarama çağıranda kurulur (sonraki dilim).

use crate::chat::{Sess, V1Host};
use crate::real_turn::PaneTurnIo;
use crate::{OWNED_BY, TIMEOUT_SECS};
use cops_ep_term::resolve::{term_resolve, Live as TLive, Probe};
use cops_providers::tui::Pane;
use cops_providers::{Cli, Live, LiveSnapshot};
use cops_state::{Json, Map};
use cops_turns::{wait_for_reply, WaitOpts};
use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex};

/// `find_sessions(measure_cpu=False)` + `/proc` bağımsız olgular. `scan` her çağrıda taze tarama (Python gibi).
pub trait V1Env: Send + Sync {
    fn scan(&self) -> Result<Vec<cops_procscan::Session>, String>;
    fn registered(&self, name: &str) -> bool;
    fn tmux_backed(&self, pid: u32) -> bool;
    fn has_session(&self, name: &str) -> bool;
    /// `open_dialog_reason(s, strict=True)`; boş = tuş basılabilir.
    fn open_dialog(&self, s: &cops_procscan::Session) -> String;
    /// Turda keşfedilen konuşma kimliğini ada kaydeder; varsayılan: kayıt yok.
    fn remember_live_sid(&self, _name: &str, _sid: &str) {}
}

/// Ada göre canlı oturumun diyalog denetimi; oturum bulunamaz/tarama olmazsa "unknown" (kapalı taraf).
pub fn blocked_reason(env: &dyn V1Env, name: &str) -> String {
    match env.scan() {
        Ok(all) => match all.iter().find(|s| s.name == name) {
            Some(s) => env.open_dialog(s),
            None => "unknown".into(),
        },
        Err(_) => "unknown".into(),
    }
}

/// Taranmış listeyi [`Probe`] olarak sunar (tek tarama; cwd/sid aynı taramadan okunur).
struct Scanned<'a> {
    env: &'a dyn V1Env,
    sessions: &'a [cops_procscan::Session],
}

impl Probe for Scanned<'_> {
    fn sessions(&self) -> Result<Vec<TLive>, String> {
        Ok(self
            .sessions
            .iter()
            .map(|s| TLive {
                name: s.name.clone(),
                pid: s.pid,
                cli: s.cli.clone(),
            })
            .collect())
    }
    fn registered(&self, name: &str) -> bool {
        self.env.registered(name)
    }
    fn tmux_backed(&self, pid: u32) -> bool {
        self.env.tmux_backed(pid)
    }
    fn has_session(&self, name: &str) -> bool {
        self.env.has_session(name)
    }
}

/// `_V1_SESSION_LOCKS`: ada göre karşılıklı dışlama; farklı adlar birbirini beklemez. Koruyucu kilidin iç durumunu
/// `Arc` ile tutar (`'static`).
#[derive(Default, Clone)]
pub struct NameLocks(Arc<LockState>);

#[derive(Default)]
struct LockState {
    held: Mutex<BTreeSet<String>>,
    cv: Condvar,
}

pub struct NameGuard {
    state: Arc<LockState>,
    name: String,
}

impl NameLocks {
    pub fn acquire(&self, name: &str) -> NameGuard {
        let st = &self.0;
        let mut held = st.held.lock().unwrap_or_else(|p| p.into_inner());
        while held.contains(name) {
            held = st.cv.wait(held).unwrap_or_else(|p| p.into_inner());
        }
        held.insert(name.to_string());
        NameGuard {
            state: Arc::clone(st),
            name: name.to_string(),
        }
    }
}

impl Drop for NameGuard {
    fn drop(&mut self) {
        let mut held = self.state.held.lock().unwrap_or_else(|p| p.into_inner());
        held.remove(&self.name);
        self.state.cv.notify_all();
    }
}

/// Süreçler arası yarım: `<dir>/<sha256(ad) hex>.lock` üzerinde `flock` (0600, `O_NOFOLLOW`, kendi uid'imize ait dosya).
/// Python `/v1` turu bu kilidi ALMAZ (TBD#529 (a)); iki Rust süreci (copsd + ikinci örnek) aynı pane'e birlikte yazmaz.
/// Alınamazsa (zaman aşımı, bağlantı, sahip uyuşmazlığı) yalnız süreç içi kilitle sürülür (açık yönde kalır: kilit
/// dizini yazılamaz diye `/v1` kapanmasın); `None` döner.
pub fn cross_process_lock(dir: &str, name: &str) -> Option<cops_providers::real::lock::FileLock> {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(name.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let path = format!("{dir}/{hex}");
    // tur 180 sn sürebilir: bekleyen ikinci istek bir tam turu bekleyebilmeli
    let wait = std::time::Duration::from_secs(u64::from(TIMEOUT_SECS) + 30);
    cops_providers::real::lock::FileLock::acquire(&path, "/", wait).ok()
}

pub struct RealV1Host<'a, P: Pane> {
    pub env: &'a dyn V1Env,
    pub pane: &'a P,
    pub live: &'a Live<'a>,
    pub locks: &'a NameLocks,
    /// Süreçler arası kilit dizini (`<CLAUDEOPS_DIR>/v1_locks`); `None` = yalnız süreç içi kilit.
    pub lock_dir: Option<&'a str>,
    /// `secrets.token_hex(12)` ve `time.time()` çağıranda (gerçek rastgelelik/saat).
    pub new_id: &'a dyn Fn() -> String,
    pub now: &'a dyn Fn() -> i64,
}

impl<P: Pane> RealV1Host<'_, P> {
    /// `_v1_eligible_sessions`: çalışan + tmux'lu + konuşma sürdüren sağlayıcı.
    fn eligible(&self) -> Vec<cops_procscan::Session> {
        let Ok(all) = self.env.scan() else {
            return vec![];
        };
        all.into_iter()
            .filter(|s| self.env.tmux_backed(s.pid) && Cli::parse(&s.cli).has_conversation())
            .collect()
    }

    /// `_v1_models`: ada göre sıralı, tekil.
    pub fn models(&self) -> Json {
        let names: BTreeSet<String> = self.eligible().into_iter().map(|s| s.name).collect();
        let data: Vec<Json> = names
            .into_iter()
            .map(|n| {
                let mut m = Map::new();
                m.insert("id".into(), Json::from(n));
                m.insert("object".into(), Json::from("model"));
                m.insert("created".into(), Json::from(0));
                m.insert("owned_by".into(), Json::from(OWNED_BY));
                Json::Object(m)
            })
            .collect();
        let mut out = Map::new();
        out.insert("object".into(), Json::from("list"));
        out.insert("data".into(), Json::Array(data));
        Json::Object(out)
    }

    fn io<'b>(&'b self, s: &'b Sess, snap: Option<&'b LiveSnapshot>) -> PaneTurnIo<'b, P> {
        let mut io = PaneTurnIo::new(
            self.pane,
            self.live,
            Cli::parse(&s.cli),
            &s.name,
            &s.cwd,
            snap,
            None,
        );
        io.env = Some(self.env);
        io
    }
}

impl<P: Pane> V1Host for RealV1Host<'_, P> {
    type Exchange = cops_providers::chat::Exchange;
    type Snap = Option<LiveSnapshot>;

    fn resolve(&self, model: &str) -> Result<Sess, String> {
        let sessions = self.env.scan()?;
        let probe = Scanned {
            env: self.env,
            sessions: &sessions,
        };
        match term_resolve(&probe, model, true)? {
            Err(frame) => Err(frame
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string()),
            Ok(t) => {
                let full = sessions.iter().find(|s| s.name == t.name);
                Ok(Sess {
                    cwd: full.map(|s| s.cwd.clone()).unwrap_or_default(),
                    sid: full.and_then(|s| s.sid.clone()),
                    name: t.name,
                    cli: t.cli,
                })
            }
        }
    }

    fn has_conversation(&self, s: &Sess) -> bool {
        Cli::parse(&s.cli).has_conversation()
    }

    fn baseline(&self, s: &Sess) -> Option<Self::Exchange> {
        self.live
            .last_exchange(Cli::parse(&s.cli), &s.cwd, s.sid.as_deref())
    }

    fn snapshot(&self, s: &Sess) -> Self::Snap {
        self.live
            .snapshot_for_live_sid(Cli::parse(&s.cli), &s.cwd, &|| self.env.scan().ok())
    }

    fn blocked(&self, s: &Sess) -> String {
        blocked_reason(self.env, &s.name)
    }

    fn reply_marker(&self, s: &Sess) -> Option<String> {
        self.live
            .reply_marker_text(Cli::parse(&s.cli), &s.cwd, s.sid.as_deref())
    }

    fn send(&self, s: &Sess, text: &str) -> bool {
        let cli = Cli::parse(&s.cli);
        self.pane
            .send_text(&s.name, &cli.prepare_input(text), cli.input_settle_delay())
            .is_ok()
    }

    fn wait(
        &self,
        s: &Sess,
        baseline: &Self::Exchange,
        snap: Option<&Self::Snap>,
        baseline_marker: Option<String>,
    ) -> Option<String> {
        let cli = Cli::parse(&s.cli);
        let snapshot = snap.and_then(|o| o.as_ref());
        let io = self.io(s, snapshot);
        let opts = WaitOpts {
            pattern: cli.busy_status_pattern().map(String::from),
            sid: s.sid.clone(),
            has_live_snapshot: snapshot.is_some(),
            timeout: f64::from(TIMEOUT_SECS),
            baseline_marker,
            ..WaitOpts::default()
        };
        wait_for_reply(&io, baseline, &opts)
    }

    fn lock(&self, name: &str) -> Box<dyn std::any::Any> {
        // önce süreç içi (aynı süreçteki iş parçacıkları flock'ta boşuna beklemesin), sonra dosya kilidi
        let local = self.locks.acquire(name);
        let file = self.lock_dir.and_then(|d| cross_process_lock(d, name));
        Box::new((local, file))
    }

    fn new_id(&self) -> String {
        (self.new_id)()
    }

    fn now(&self) -> i64 {
        (self.now)()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn cross_process_lock_serialises_same_name_only() {
        let dir = std::env::temp_dir().join(format!("v1lock-{}", std::process::id()));
        let d = dir.to_str().unwrap().to_string();
        // iki AYRI `NameLocks` = iki süreç; yalnız dosya kilidi onları dışlar
        let a = NameLocks::default();
        let g = (a.acquire("s"), cross_process_lock(&d, "s"));
        assert!(g.1.is_some());
        let other = cross_process_lock(&d, "t"); // farklı ad beklemez
        assert!(other.is_some());
        let n = Arc::new(AtomicU32::new(0));
        let (n2, d2) = (Arc::clone(&n), d.clone());
        let t = thread::spawn(move || {
            let b = NameLocks::default();
            let _g = (b.acquire("s"), cross_process_lock(&d2, "s"));
            n2.store(1, Ordering::SeqCst);
        });
        thread::sleep(Duration::from_millis(300));
        assert_eq!(n.load(Ordering::SeqCst), 0, "ikinci süreç beklemeli");
        drop(g);
        t.join().unwrap();
        assert_eq!(n.load(Ordering::SeqCst), 1);
        use std::os::unix::fs::PermissionsExt;
        let f = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_name_serialises_other_names_do_not() {
        let locks = NameLocks::default();
        let g = locks.acquire("a");
        let _other = locks.acquire("b"); // farklı ad beklemez
        let n = Arc::new(AtomicU32::new(0));
        let (l2, n2) = (locks.clone(), Arc::clone(&n));
        let t = thread::spawn(move || {
            let _g = l2.acquire("a");
            n2.store(1, Ordering::SeqCst);
        });
        thread::sleep(Duration::from_millis(80));
        assert_eq!(n.load(Ordering::SeqCst), 0, "ikinci istek beklemeli");
        drop(g);
        t.join().unwrap();
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }
}
