//! C8d dilim 31: kota bekçisi DURUM MAKİNESİ (`web_steward._quota_poll/_quota_stop/_quota_reopen_check/_quota_idle_alarm/_quota_restore/
//! quota_tick`, TBD#116): kullanım okuması -> `quota::decide` -> seviye yükselişinde kapatma (`shutdown` devirle, `stop` HARD) -> `ok` iken
//! kapattığımız kimlikleri yeniden açma -> boşta kapasite alarmı; durum `steward/quota.json`. Saf karar `cops-steward-core::quota`; kullanım
//! okuma, kimlik/ayar listesi, kapatma/durdurma, ayar yazma, bildirim ve sayımlar [`QuotaPorts`] ile enjekte edilir (sahte kapı, gerçek süreç/ağ
//! yok). Python'da arka plan iş parçacığı; burada eşzamanlı. Anahtar KAPALI.
use crate::storewrite::StoreWriter;
use cops_state::Json;
use cops_steward_core::quota::{self, Decision, Tz, Usage};
use serde_json::{json, Map, Value};
use std::path::Path;

type Doc = Map<String, Value>;

/// py `QUOTA_COLD_REOPEN_SECONDS`.
pub const QUOTA_COLD_REOPEN_SECONDS: f64 = 2.0 * 3600.0;
/// py `DEFAULT_POLL_MINUTES`.
pub const DEFAULT_POLL_MINUTES: f64 = 10.0;

/// py `QUOTA_RESTORE_SECONDS`: servis açılışında bu kadar taze kayıtlı karar (ya da iki yoklama aralığı) geçerli sayılır.
pub const QUOTA_RESTORE_SECONDS: f64 = 3600.0;

/// Kapatma turunda bir kimlik.
#[derive(Debug, Clone)]
pub struct Steward {
    pub sid: String,
    pub enabled: bool,
    pub reviewer: bool,
    /// `quota_scoped(cfg)`: beyin ucli'de (yalnız sayaçlı claude oturumları tutulur)
    pub scoped: bool,
}

/// Sert kapatmada durdurulabilecek oturum.
#[derive(Debug, Clone)]
pub struct Cand {
    pub name: String,
    /// onay/girdi kutusunda bekliyorsa neden ("" = beklemiyor)
    pub waiting_for: String,
    /// yerel değilse host adı
    pub host: String,
}

/// `shutdown_start(sid)`'in `_quota_stop` açısından sonucu (py: dönen sözlük ya da istisna).
///
/// Python `_quota_stop` her kimliği `try/except Exception` içinde işler: `shutdown_start` istisna verirse `diag_log("steward_quota_stop_failed")`
/// yazılır ve O KİMLİK İÇİN kalan adımlar (geri açma listesine yazma, `closed_at`, sert durdurma) ATLANIR; döngü sonraki kimlikle sürer,
/// sondaki `quota_stop`/`quota_hard_stop` günlüğü + telefon bildirimi yine gider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShutdownOutcome {
    /// Python bir sözlük döndürürdü (`started`/`already`): akış sürer.
    Done,
    /// Python istisna verirdi (bilinmeyen/geçersiz kimlik, kilit, bozuk `shutdown` kaydı, ayar yazılamıyor): kimlik ATLANIR.
    Raised(String),
    /// Rust cevaplayamadı AMA Python başarılı olurdu (bozuk durum/ayar dosyası, ayardan düşmüş kimlik): kapatma YAZILMADI, akış
    /// Python'daki gibi sürer (geri açma listesi + sert durdurma); çağıran Python'a devredip kapatmayı tamamlamalıdır.
    Unanswered(String),
}

pub trait QuotaPorts {
    /// `quota_read_usage()`: `None` = okunamadı (karar değişmez).
    fn read_usage(&mut self, now: f64) -> Option<Usage>;
    /// `quota_config()` (`steward_quota` ayarı).
    fn config(&mut self) -> Doc;
    /// `steward_ids()` + `steward_config(sid)` (okunamayan kimlik atlanır).
    fn stewards(&mut self) -> Vec<Steward>;
    /// `shutdown_start(sid)`.
    fn shutdown_start(&mut self, sid: &str) -> ShutdownOutcome;
    /// Sert kapatma adayları: scoped ise yalnız sayaçlı claude + kendi oturumları (beyin hariç), değilse kendi oturumları + beyin.
    fn hard_candidates(&mut self, s: &Steward) -> Vec<Cand>;
    /// `_apply(Action("stop", name, "quota-hard"))`.
    fn stop_session(&mut self, sid: &str, name: &str) -> Result<(), String>;
    /// `steward_config(sid).enabled`.
    fn is_enabled(&mut self, sid: &str) -> bool;
    /// `save_settings({"steward"|"stewards": {...: {"enabled": "on"}}})`.
    fn enable_steward(&mut self, sid: &str) -> Result<(), String>;
    /// `notify_phone(text)`.
    fn notify_phone(&mut self, text: &str);
    /// Boşta alarm girdileri: (açık değnekçi, çalışan oturum, açık TODO'lu aktif proje); `Err` = okunamadı.
    fn idle_inputs(&mut self) -> Result<(i64, i64, i64), String>;
}

/// py `_QUOTA` (bellek) + dosya.
#[derive(Debug, Default)]
pub struct QuotaGuard {
    pub at: f64,
    pub usage: Option<Usage>,
    pub decision: Option<Decision>,
    pub stopped: bool,
    pub level: i64,
    pub closed: Vec<String>,
    pub closed_at: f64,
    pub ok_polls: i64,
    pub idle_alarm_at: f64,
    pub loaded: bool,
}

fn level_of(action: &str) -> i64 {
    match action {
        "shutdown" => 1,
        "stop" => 2,
        _ => 0,
    }
}

fn jnum(v: Option<f64>) -> Json {
    v.map_or(Json::Null, Json::from)
}

fn g(v: Option<f64>) -> String {
    // py f-string `{x}`: float repr ("40.0"), None -> "None"
    v.map_or("None".to_string(), |x| {
        cops_steward_core::pyc::str_of(&json!(x))
    })
}

impl QuotaGuard {
    /// py `_quota_save` (`steward/quota.json`, 0600).
    fn save(&self, state_dir: &Path) {
        let usage = self.usage.as_ref().map(|u| {
            json!({"week_pct": u.week_pct, "fable_pct": u.fable_pct, "session_pct": u.session_pct, "reset_ts": u.reset_ts})
        });
        let dec = self
            .decision
            .as_ref()
            .map(|d| json!({"action": d.action, "cap": d.cap, "reason": d.reason}));
        let v = json!({"at": self.at, "usage": usage, "decision": dec, "stopped": self.stopped,
            "closed": self.closed, "closed_at": self.closed_at});
        let _ = StoreWriter::new(state_dir, "default").save_root_json("quota.json", &v);
    }

    /// py `_quota_forget_closed`: kip kapandı; `closed` listesi ve seviye unutulur (kip haftalar sonra açılınca bayat listedeki,
    /// sahibin kapalı tuttuğu kimlik AÇILMASIN). Dosyaya yalnız silinecek bir şey varsa yazılır.
    fn forget_closed(&mut self, state_dir: &Path, cfg: &Doc, now: f64) {
        self.restore(state_dir, cfg, now);
        self.decision = None;
        if self.closed.is_empty() && self.closed_at == 0.0 && self.level == 0 {
            return;
        }
        self.closed.clear();
        self.closed_at = 0.0;
        self.level = 0;
        self.stopped = false;
        self.ok_polls = 0;
        self.save(state_dir);
    }

    /// py `_quota_restore`: açılışta son seviyeyi belleğe al (yinelenen kapatma/ntfy olmasın); TAZE kaydın kararı da
    /// yüklenir (drain ilk yoklamaya kadar kalkmasın). Yalnız bir kez.
    pub fn restore(&mut self, state_dir: &Path, cfg: &Doc, now: f64) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let path = state_dir.join("steward").join("quota.json");
        let Some(saved) = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return;
        };
        let act = saved
            .pointer("/decision/action")
            .and_then(Value::as_str)
            .unwrap_or("ok");
        self.level = level_of(act);
        self.stopped = self.level > 0;
        self.closed = saved
            .get("closed")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(cops_steward_core::pyc::str_of).collect())
            .unwrap_or_default();
        self.closed_at = saved
            .get("closed_at")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let poll = cfg
            .get("poll_minutes")
            .and_then(cops_steward_core::pyc::to_float)
            .unwrap_or(0.0);
        let age = now - saved.get("at").and_then(Value::as_f64).unwrap_or(0.0);
        let dec = saved.get("decision").and_then(Value::as_object);
        if let Some(d) = dec.filter(|d| !d.is_empty()) {
            if self.decision.is_none()
                && (0.0..QUOTA_RESTORE_SECONDS.max(120.0 * poll)).contains(&age)
            {
                self.decision = Some(Decision {
                    action: act.to_string(),
                    cap: d.get("cap").and_then(Value::as_f64),
                    reason: d
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
    }

    fn log(state_dir: &Path, sid: &str, ev: &str, f: Vec<(&str, Json)>, now: f64) {
        StoreWriter::new(state_dir, sid).log(ev, f, now);
    }

    /// py `_quota_stop(reason, hard)`.
    pub fn stop(
        &mut self,
        state_dir: &Path,
        ports: &mut dyn QuotaPorts,
        reason: &str,
        hard: bool,
        now: f64,
    ) {
        for s in ports.stewards() {
            if !s.enabled || s.reviewer {
                continue;
            }
            if s.scoped {
                if hard {
                    self.hard_stop(state_dir, ports, &s, now);
                }
                Self::log(
                    state_dir,
                    &s.sid,
                    "quota_scoped",
                    vec![("hard", Json::from(hard)), ("reason", Json::from(reason))],
                    now,
                );
                continue;
            }
            if let ShutdownOutcome::Raised(_) = ports.shutdown_start(&s.sid) {
                continue; // py: `except Exception: diag_log(...)`: bu kimliğin kalanı atlanır
            }
            // py `_mark_human_off(sid, off=False)`: kimliği BU kez bekçi kapattı
            let _ = StoreWriter::new(state_dir, &s.sid).mark_human_off(false, now);
            if !self.closed.contains(&s.sid) {
                self.closed.push(s.sid.clone());
            }
            if self.closed_at == 0.0 {
                self.closed_at = now;
            }
            if hard {
                self.hard_stop(state_dir, ports, &s, now);
            }
        }
        Self::log(
            state_dir,
            "default",
            if hard {
                "quota_hard_stop"
            } else {
                "quota_stop"
            },
            vec![("reason", Json::from(reason))],
            now,
        );
        let how = if hard {
            "HARD kapanma"
        } else {
            "devirli kapatma başladı"
        };
        ports.notify_phone(&format!(
            "Kota bekçisi: {how} ({reason}). Açmak için: py/cops steward up"
        ));
    }

    fn hard_stop(&mut self, state_dir: &Path, ports: &mut dyn QuotaPorts, s: &Steward, now: f64) {
        for c in ports.hard_candidates(s) {
            if !c.waiting_for.is_empty() {
                let mut f: Vec<(&str, Json)> = vec![
                    ("name", Json::from(c.name.as_str())),
                    ("reason", Json::from(c.waiting_for.as_str())),
                ];
                if !c.host.is_empty() {
                    f.push(("host", Json::from(c.host.as_str())));
                }
                Self::log(state_dir, &s.sid, "quota_stop_skipped_waiting", f, now);
                continue;
            }
            let _ = ports.stop_session(&s.sid, &c.name);
        }
    }

    /// py `_quota_reopen_check`: karar `ok` iken kapattığımız kimlikleri geri aç. Açılanlar döner.
    fn reopen_check(
        &mut self,
        state_dir: &Path,
        ports: &mut dyn QuotaPorts,
        d: &Decision,
        u: &Usage,
        now: f64,
    ) -> Vec<String> {
        if d.action != "ok" {
            self.ok_polls = 0;
            return vec![];
        }
        self.ok_polls += 1;
        let closed = self.closed.clone();
        if closed.is_empty() || !quota::reopen_ready(self.closed_at, self.ok_polls, now) {
            return vec![];
        }
        let gap_s = (now - self.closed_at).max(0.0);
        let mut reopened: Vec<String> = vec![];
        let mut dropped: Vec<String> = vec![];
        for sid in &closed {
            if ports.is_enabled(sid) {
                reopened.push(sid.clone());
                continue;
            }
            match StoreWriter::new(state_dir, sid).reader().state(sid) {
                Err(_) => continue, // durum okunamadı: insanın kararı bilinmiyor, açılmaz
                Ok(st)
                    if st
                        .get("human_off")
                        .is_some_and(cops_steward_core::pyc::truthy) =>
                {
                    // kota kapattıktan sonra insan da kapattı: açılmaz, listeden düşer
                    dropped.push(sid.clone());
                    Self::log(
                        state_dir,
                        "default",
                        "quota_reopen_skipped",
                        vec![
                            ("sid", Json::from(sid.as_str())),
                            ("reason", Json::from("human_off")),
                        ],
                        now,
                    );
                    continue;
                }
                Ok(_) => {}
            }
            if ports.enable_steward(sid).is_err() {
                continue;
            }
            reopened.push(sid.clone());
            Self::log(
                state_dir,
                "default",
                "quota_reopen",
                vec![
                    ("sid", Json::from(sid.as_str())),
                    ("used", jnum(u.week_pct)),
                    ("gap_min", Json::from((gap_s / 60.0).floor() as i64)),
                    ("cold", Json::from(gap_s < QUOTA_COLD_REOPEN_SECONDS)),
                ],
                now,
            );
        }
        if !reopened.is_empty() && gap_s < QUOTA_COLD_REOPEN_SECONDS {
            ports.notify_phone(&format!(
                "Kota bekçisi: {} kimlik {} dk sonra yeniden açıldı (soğuk açılış, önbellek yeniden yazılır). Kapanış/açılış döngüsü olabilir: eşik/budget_pct'e bak.",
                reopened.len(),
                (gap_s / 60.0).floor() as i64
            ));
        }
        self.closed
            .retain(|s| !reopened.contains(s) && !dropped.contains(s));
        if self.closed.is_empty() {
            self.closed_at = 0.0;
        }
        self.save(state_dir);
        if !reopened.is_empty() {
            ports.notify_phone(&format!(
                "Kota bekçisi: kullanım düştü (%{}), kapatılan değnekçiler yeniden açıldı: {}",
                g(u.week_pct),
                reopened.join(", ")
            ));
        }
        reopened
    }

    /// py `_quota_idle_alarm`.
    fn idle_alarm(
        &mut self,
        state_dir: &Path,
        ports: &mut dyn QuotaPorts,
        u: &Usage,
        now: f64,
    ) -> bool {
        let Ok((enabled, running, open)) = ports.idle_inputs() else {
            return false;
        };
        if !quota::idle_capacity_alarm(u.week_pct, enabled, running, open, self.idle_alarm_at, now)
        {
            return false;
        }
        self.idle_alarm_at = now;
        ports.notify_phone(&format!(
            "Boşta kapasite: haftalık kullanım %{}, açık TODO'lu {open} aktif proje var ama {enabled} değnekçi açık, {running} oturum çalışıyor. Açmak için: py/cops steward up",
            g(u.week_pct)
        ));
        Self::log(
            state_dir,
            "default",
            "idle_capacity_alarm",
            vec![
                ("used", jnum(u.week_pct)),
                ("open_projects", Json::from(open)),
                ("stewards", Json::from(enabled)),
                ("running", Json::from(running)),
            ],
            now,
        );
        true
    }

    /// py `_quota_poll`.
    pub fn poll(&mut self, state_dir: &Path, ports: &mut dyn QuotaPorts, now: f64) {
        let Some(u) = ports.read_usage(now) else {
            return;
        };
        let cfg = ports.config();
        let Ok(d) = quota::decide(&cfg, Some(&u), now, Tz::local()) else {
            return;
        };
        let prev = self.decision.clone();
        self.usage = Some(u.clone());
        self.decision = Some(d.clone());
        if prev.as_ref().is_none_or(|p| p.action != d.action) {
            Self::log(
                state_dir,
                "default",
                "quota_decision",
                vec![
                    ("action", Json::from(d.action.as_str())),
                    ("used", jnum(u.week_pct)),
                    ("cap", jnum(d.cap)),
                    ("reason", Json::from(d.reason.as_str())),
                    ("session_pct", jnum(u.session_pct)),
                    ("fable_pct", jnum(u.fable_pct)),
                    ("reset_ts", jnum(u.reset_ts)),
                ],
                now,
            );
        }
        let lvl = level_of(&d.action);
        let go = lvl > self.level;
        if go || lvl == 0 {
            self.level = lvl;
        }
        self.stopped = lvl > 0;
        self.save(state_dir);
        if go {
            self.stop(state_dir, ports, &d.reason, lvl == 2, now);
            self.save(state_dir);
        }
        self.reopen_check(state_dir, ports, &d, &u, now);
        self.idle_alarm(state_dir, ports, &u, now);
    }

    /// py `quota_tick`: mod kapalıysa karar silinir; aksi halde aralıkta bir yoklama. `true` = yoklandı.
    pub fn tick(&mut self, state_dir: &Path, ports: &mut dyn QuotaPorts, now: f64) -> bool {
        let cfg = ports.config();
        let mode = cfg
            .get("mode")
            .filter(|v| cops_steward_core::pyc::truthy(v))
            .map(cops_steward_core::pyc::str_of);
        if !matches!(mode.as_deref(), Some("manual" | "auto")) {
            self.forget_closed(state_dir, &cfg, now);
            return false;
        }
        self.restore(state_dir, &cfg, now);
        let poll = cfg
            .get("poll_minutes")
            .filter(|v| cops_steward_core::pyc::truthy(v))
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            })
            .map(|m| m.max(1.0))
            .unwrap_or(DEFAULT_POLL_MINUTES);
        if now - self.at < poll * 60.0 {
            return false;
        }
        self.at = now;
        self.poll(state_dir, ports, now);
        true
    }
}
