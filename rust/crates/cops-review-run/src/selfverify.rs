//! D5: self doğrulama (Python `web_review.py` 2877-3085: `self_verify`, `_self_verify_run`, `_self_verify_fail`,
//! `self_verify_running`, `verify_busy`, `recover_self_verify`). Reviewer'ın KENDİ salt-okunur doğrulayıcı süreci (varsayılan
//! `claude -p` Sonnet; codex/evren/agy seçilebilir) bulguları `verify_sent` -> `verified|refuted|unclear` yapar; süreç düşerse ya da
//! karar eksikse `new`e döner (en çok `VERIFY_MAX_TRIES`, sonra `unclear`). Süreç `ReviewEnv::spawn_piped` ile açılır (testte
//! YALNIZ sahte ikili); iş parçacığına geçen her şey `Sync` (docs/rs-c9.md §4).
use crate::argv::clean_env;
use crate::argv::MASK_ERR_PREFIX;
use crate::fsx;
use crate::job::{agy_home_path, JobHost};
use crate::runner::{lock, Probe, Runner};
use crate::secret::Secret;
use crate::text::tail;
use crate::verify::{
    verify_agy_slot, verify_argv, verify_model, verify_provider, verify_unmasked, VerifyCfg,
};
use cops_review_core::agy::agy_allow_list;
use cops_review_core::flow::{
    apply_verdicts, build_self_verify_prompt, text_hash, VERIFY_MAX_TRIES,
};
use cops_review_core::parse::{scan_verdicts, VERDICT_REASON_MAX};
use cops_review_core::py;
use cops_state::json::{Json, Map};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Uzak doğrulamanın `verify_session` değeri (Python `REMOTE_VERIFY_SESSION`; uzak kol D9, burada yalnız `recover`).
pub const REMOTE_VERIFY_SESSION: &str = "remote";

/// `_SELF_VERIFY` (proje -> canlı iş parçacığı bayrağı) ve `_SELF_VERIFY_RESERVED`.
#[derive(Default)]
pub(crate) struct SvState {
    pub(crate) threads: HashMap<String, Arc<AtomicBool>>,
    pub(crate) reserved: HashSet<String>,
}

/// Doğrulama ayarı (`steward.Config`in okunan alanları + `lang`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SelfVerifyCfg {
    pub verify: VerifyCfg,
    /// `getattr(cfg, "lang", "tr")`.
    pub lang: String,
}

/// `self_verify` dönüşü (Python sözlüğü). `done`: eşzamanlı kipte uygulanan karar kimlikleri.
#[derive(Debug, Default)]
pub struct VerifyResult {
    pub ok: bool,
    pub code: Option<String>,
    pub error: Option<String>,
    pub project: String,
    pub session: String,
    pub findings: Vec<String>,
    pub done: Vec<String>,
    pub handle: Option<JoinHandle<()>>,
}

impl VerifyResult {
    fn err(code: Option<&str>, msg: String) -> VerifyResult {
        VerifyResult {
            error: Some(msg),
            code: code.map(str::to_string),
            ..Default::default()
        }
    }
}

/// İş parçacığı bitince bayrağı kaldırır (panikte de).
pub(crate) struct Finish(pub(crate) Arc<AtomicBool>);
impl Drop for Finish {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Python `OSError` alt sınıfı repr'i (`FileNotFoundError(2, 'No such file or directory')`).
pub fn os_repr(e: &std::io::Error) -> String {
    let Some(n) = e.raw_os_error() else {
        return format!("OSError({:?})", e.to_string());
    };
    let full = e.to_string();
    let msg = full
        .strip_suffix(&format!(" (os error {n})"))
        .unwrap_or(&full);
    let cls = match n {
        2 => "FileNotFoundError",
        13 => "PermissionError",
        17 => "FileExistsError",
        20 => "NotADirectoryError",
        21 => "IsADirectoryError",
        _ => "OSError",
    };
    format!("{cls}({n}, {})", py::repr(&Json::Str(msg.to_string())))
}

pub(crate) fn runtime_repr(msg: &str) -> String {
    format!("RuntimeError({})", py::repr(&Json::Str(msg.to_string())))
}

/// `verify_argv` hatasının Python `repr`i: maske hataları `OSError`, gerisi `RuntimeError`.
fn verify_repr(msg: &str) -> String {
    if msg.starts_with(MASK_ERR_PREFIX) {
        format!("OSError({})", py::repr(&Json::Str(msg.to_string())))
    } else {
        runtime_repr(msg)
    }
}

enum Comm {
    Done(Option<i64>, String),
    TimedOut,
}

fn read_all<R: Read + Send + 'static>(r: Option<R>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = r {
            let _ = r.read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    rx
}

/// `Popen.communicate(timeout)`: stdout+stderr eşzamanlı okunur (boru kilitlenmesi yok); zaman aşımında `kill` (yalnız doğrudan
/// çocuk, Python gibi) + en çok 10 sn artık okuma.
fn communicate(mut child: Child, timeout: Duration) -> Comm {
    let (rx_o, rx_e) = (read_all(child.stdout.take()), read_all(child.stderr.take()));
    let deadline = Instant::now() + timeout;
    let left = |d: Instant| d.saturating_duration_since(Instant::now());
    let out = rx_o.recv_timeout(left(deadline));
    let err = rx_e.recv_timeout(left(deadline));
    let rc = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => break None,
        }
    };
    match (out, err, rc) {
        (Ok(o), Ok(_e), Some(st)) => {
            use std::os::unix::process::ExitStatusExt;
            let code = st
                .code()
                .map(i64::from)
                .or_else(|| st.signal().map(|s| -i64::from(s)));
            Comm::Done(code, String::from_utf8_lossy(&o).into_owned())
        }
        _ => {
            // Gerekçeli istisna (rust/clippy.toml): `child` bu iş parçacığının `spawn_piped` ile açtığı VE henüz `wait` ile
            // biçilmemiş çocuğu; `Child::kill` yalnız o sürece gider (Python `proc.kill()`): grup, PID taraması, `pkill` YOK.
            #[allow(clippy::disallowed_methods)]
            let _ = child.kill();
            let _ = child.wait();
            // torun süreç boruyu tutuyorsa sonsuza dek asılma (Python `communicate(timeout=10)`)
            let _ = rx_o.recv_timeout(Duration::from_secs(10));
            let _ = rx_e.recv_timeout(Duration::from_secs(1));
            Comm::TimedOut
        }
    }
}

impl Runner {
    /// `self_verify_running`.
    pub fn self_verify_running(&self, project: &str) -> bool {
        let mut g = lock(&self.sv);
        if !g.reserved.is_empty() && (project.is_empty() || g.reserved.contains(project)) {
            return true;
        }
        g.threads.retain(|_, f| !f.load(Ordering::SeqCst));
        if project.is_empty() {
            !g.threads.is_empty()
        } else {
            g.threads.contains_key(project)
        }
    }

    /// Canlı doğrulama iş parçacığı olan projeler (açık koşu bekçisi).
    pub fn self_verify_projects(&self) -> Vec<String> {
        let g = lock(&self.sv);
        let mut v: Vec<String> = g
            .threads
            .iter()
            .filter(|(_, f)| !f.load(Ordering::SeqCst))
            .map(|(k, _)| k.clone())
            .chain(g.reserved.iter().cloned())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// `verify_busy`: doğrulayıcı başlatılamıyorsa nedeni ("" = serbest). Evren hep TEK iş.
    pub fn verify_busy(&self, cfg: &VerifyCfg) -> String {
        if verify_provider(cfg) == "evren"
            && self.running_keys().iter().any(|k| k.contains("|evren/"))
        {
            return "an Evren review is running (Evren runs one job at a time)".into();
        }
        if verify_model(cfg).is_empty() {
            return format!(
                "no verifier model for {} (set review_verify_model)",
                verify_provider(cfg)
            );
        }
        String::new()
    }

    /// `_self_verify_fail`: çalışmayan/eksik doğrulama: bulgu `new`e döner (`verify_tries`+1); hak bitince `unclear`.
    pub fn self_verify_fail(&self, fids: &[String], reason: &str, now: f64, session: &str) {
        let Ok(_g) = self.store.lock() else {
            return;
        };
        let Ok(mut data) = self.store.load_findings() else {
            return;
        };
        for fid in fids {
            let Some(rec) = data.get_mut(fid).and_then(Json::as_object_mut) else {
                continue;
            };
            if !py::is_str(rec.get("state"), "verify_sent")
                || !py::is_str(rec.get("verify_session"), session)
            {
                continue;
            }
            let tries = py::num(rec.get("verify_tries")).trunc() as i64 + 1;
            if tries >= VERIFY_MAX_TRIES {
                let text = format!("otomatik doğrulama {tries} denemede sonuç vermedi: {reason}");
                rec.insert("state".into(), "unclear".into());
                rec.insert("verdict".into(), py::head(&text, VERDICT_REASON_MAX).into());
                rec.insert("verdict_at".into(), Json::Float(now));
                rec.insert("verify_tries".into(), Json::Int(tries));
            } else {
                rec.insert("state".into(), "new".into());
                rec.insert("verify_tries".into(), Json::Int(tries));
            }
        }
        let _ = self.store.save_findings(data);
    }

    /// `recover_self_verify`: servis yeniden başlayınca canlı iş parçacığı olmayan `verify_sent` (self/remote) bulgular `new`e döner.
    pub fn recover_self_verify(&self) -> usize {
        let live: HashSet<String> = lock(&self.sv)
            .threads
            .iter()
            .filter(|(_, f)| !f.load(Ordering::SeqCst))
            .map(|(k, _)| k.clone())
            .collect();
        let stuck_of = |session: &str| -> Vec<String> {
            self.store
                .load_findings()
                .unwrap_or_default()
                .iter()
                .filter(|(_, v)| {
                    py::is_str(v.get("state"), "verify_sent")
                        && py::is_str(v.get("verify_session"), session)
                        && !matches!(v.get("project"), Some(Json::Str(p)) if live.contains(p))
                })
                .map(|(k, _)| k.clone())
                .collect()
        };
        let stuck = stuck_of("self");
        if !stuck.is_empty() {
            self.self_verify_fail(&stuck, "yeniden başlatma", self.env.now(), "self");
        }
        let rstuck = stuck_of(REMOTE_VERIFY_SESSION);
        if !rstuck.is_empty() {
            self.self_verify_fail(
                &rstuck,
                "yeniden başlatma",
                self.env.now(),
                REMOTE_VERIFY_SESSION,
            );
        }
        stuck.len() + rstuck.len()
    }

    /// `verify_argv` + yan etkiler (agy izole HOME) + temiz ortam. `Err` = Python istisnasının `repr`i.
    fn verify_command(
        &self,
        cfg: &SelfVerifyCfg,
        cwd: &str,
        rows: &[Map],
    ) -> Result<(Vec<String>, crate::secret::EnvPairs), String> {
        let prompt =
            build_self_verify_prompt(rows, &cfg.lang).map_err(|e| format!("KeyError({e})"))?;
        let settings = self.env.settings();
        let prov = verify_provider(&cfg.verify);
        let ucli_bin = if prov == "evren" {
            settings.ucli_binary()
        } else {
            String::new()
        };
        let probe = Probe {
            s: settings,
            bin: &ucli_bin,
        };
        let resolve = |cli: &str| settings.resolved_binary(cli);
        let endpoint = if prov == "evren" {
            settings.ucli_endpoint()
        } else {
            String::new()
        };
        let ucli_key = if prov == "evren" {
            self.env.ucli_key()
        } else {
            Secret::new("")
        };
        let empty = Secret::new("");
        let akf = self.env.anthropic_key_file();
        let root = self.store.paths.root.to_string_lossy().into_owned();
        let home = self.env.real_home();
        let rustup = format!("{home}/.rustup");
        let rustup_home = Path::new(&format!("{rustup}/toolchains"))
            .is_dir()
            .then_some(rustup);
        let agy_log_dir = self.env.agy_log_dir();
        let bwrap = if prov == "agy" && cfg.verify.review_agy_jail {
            settings.bwrap()
        } else {
            None
        };
        let host = JobHost {
            resolved_binary: &resolve,
            ucli_binary: &ucli_bin,
            probe: &probe,
            endpoint: &endpoint,
            ucli_key: &ucli_key,
            anthropic_key: &empty,
            anthropic_key_file: &akf,
            agy_models: &[],
            agy: settings.agy_effort(),
            bwrap: bwrap.as_deref(),
            root: &root,
            rustup_home: rustup_home.as_deref(),
            agy_log_dir: &agy_log_dir,
            real_agy_log_dir: &agy_log_dir,
        };
        let (argv, extra) =
            verify_argv(&cfg.verify, cwd, &prompt, &host).map_err(|e| verify_repr(&e))?;
        if prov == "agy" {
            let allow = agy_allow_list(&cfg.verify.review_agy_allow);
            if !allow.is_empty() {
                let slot = verify_agy_slot(cwd);
                fsx::agy_home(&root, cwd, &allow, &home, slot, self.env.now())
                    .map_err(|e| os_repr(&e))?;
                debug_assert_eq!(
                    agy_home_path(&root, slot),
                    format!("{root}/agy_home_{slot}")
                );
            }
        }
        if verify_unmasked(&cfg.verify, bwrap.as_deref()) {
            // kafes yok: yasak yollar açık
            settings.log_event(
                &root,
                "review_agy_unmasked",
                vec![
                    ("project".into(), cwd.into()),
                    ("model".into(), verify_model(&cfg.verify).into()),
                ],
            );
        }
        Ok((argv, clean_env(&settings.base_env(), &extra)))
    }

    /// `_self_verify_run`: uygulanan karar kimlikleri.
    fn self_verify_run(
        &self,
        cfg: &SelfVerifyCfg,
        project: &str,
        rows: &[Map],
        cwd: &str,
    ) -> Vec<String> {
        let root = self.store.paths.root.to_string_lossy().into_owned();
        let fids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.get("id").and_then(Json::as_str).map(str::to_string))
            .collect();
        let log_failed = |err: &str| {
            self.env.settings().log_event(
                &root,
                "review_self_verify_failed",
                vec![
                    ("project".into(), project.into()),
                    ("error".into(), tail(err, &[]).into()),
                ],
            );
        };
        let started = (|| -> Result<Child, String> {
            let (argv, env) = self.verify_command(cfg, cwd, rows)?;
            self.env
                .spawn_piped(&argv, cwd, &env)
                .map_err(|e| os_repr(&e))
        })();
        let child = match started {
            Ok(c) => c,
            Err(e) => {
                log_failed(&e);
                self.self_verify_fail(&fids, "başlatılamadı", self.env.now(), "self");
                return Vec::new();
            }
        };
        let out = match communicate(child, self.env.verify_timeout()) {
            Comm::TimedOut => {
                self.self_verify_fail(&fids, "zaman aşımı", self.env.now(), "self");
                return Vec::new();
            }
            Comm::Done(Some(rc), _) if rc != 0 => {
                self.self_verify_fail(&fids, &format!("rc={rc}"), self.env.now(), "self");
                return Vec::new();
            }
            Comm::Done(_, out) => out,
        };
        let apply = || -> Result<Vec<String>, String> {
            let wanted: HashSet<&String> = fids.iter().collect();
            let verdicts: Vec<_> = scan_verdicts(&out)
                .into_iter()
                .filter(|v| wanted.contains(&v.fid))
                .collect();
            let h = text_hash(&out);
            let _g = self.store.lock().map_err(|e| format!("{e:?}"))?;
            let mut cur = self.store.load_findings().map_err(|e| format!("{e:?}"))?;
            let done = apply_verdicts(
                &mut cur,
                project,
                &verdicts,
                &h,
                "self",
                self.env.now(),
                &verify_model(&cfg.verify),
                "",
            );
            if !done.is_empty() {
                self.store
                    .save_findings(cur)
                    .map_err(|e| format!("{e:?}"))?;
            }
            Ok(done)
        };
        let done = match apply() {
            Ok(d) => d,
            Err(e) => {
                log_failed(&e);
                self.self_verify_fail(&fids, "karar uygulanamadı", self.env.now(), "self");
                return Vec::new();
            }
        };
        let missing: Vec<String> = fids.iter().filter(|f| !done.contains(f)).cloned().collect();
        if !missing.is_empty() {
            self.self_verify_fail(&missing, "kararsız/eksik çıktı", self.env.now(), "self");
        }
        if !done.is_empty() {
            self.env.settings().log_event(
                &root,
                "review_verdicts",
                vec![
                    ("project".into(), project.into()),
                    ("session".into(), "self".into()),
                    (
                        "findings".into(),
                        Json::Array(done.iter().map(|d| Json::Str(d.clone())).collect()),
                    ),
                ],
            );
        }
        done
    }

    /// `self_verify`: `rows`u (verify_candidates çıktısı) reviewer'ın KENDİ salt-okunur doğrulayıcı sürecine doğrulatır.
    /// `cwd` = `review_cwd(project)` (çağıran çözer). Proje başına tek canlı doğrulama. `background`: iş parçacığında koşar.
    pub fn self_verify(
        self: &Arc<Self>,
        cfg: &SelfVerifyCfg,
        project: &str,
        cwd: &str,
        rows: &[Map],
        background: bool,
    ) -> VerifyResult {
        let project = py::strip(project).to_string();
        if rows.is_empty() {
            return VerifyResult::err(None, "no findings to verify".into());
        }
        if cwd.is_empty() || !Path::new(cwd).is_dir() {
            return VerifyResult::err(
                Some("no_cwd"),
                format!(
                    "project {} has no local folder to verify against",
                    py::repr(&Json::Str(project.clone()))
                ),
            );
        }
        {
            // denetle + yer ayır TEK kilitte (iki eşzamanlı çağrı aynı projede iki doğrulama başlatamaz)
            let mut g = lock(&self.sv);
            let alive = g
                .threads
                .get(&project)
                .is_some_and(|f| !f.load(Ordering::SeqCst));
            if g.reserved.contains(&project) || alive {
                return VerifyResult::err(
                    Some("already_running"),
                    format!(
                        "a verification for {} is already running",
                        py::repr(&Json::Str(project.clone()))
                    ),
                );
            }
            g.reserved.insert(project.clone());
        }
        let res = self.self_verify_reserved(cfg, &project, cwd, rows, background);
        lock(&self.sv).reserved.remove(&project);
        res
    }

    fn self_verify_reserved(
        self: &Arc<Self>,
        cfg: &SelfVerifyCfg,
        project: &str,
        cwd: &str,
        rows: &[Map],
        background: bool,
    ) -> VerifyResult {
        let busy = self.verify_busy(&cfg.verify);
        if !busy.is_empty() {
            return VerifyResult::err(Some("verifier_busy"), busy);
        }
        let want: Vec<String> = rows
            .iter()
            .filter_map(|r| r.get("id").and_then(Json::as_str).map(str::to_string))
            .collect();
        let marked = match self
            .store
            .mark_verify_sent(&want, "self", "", self.env.now())
        {
            Ok(m) => m,
            Err(e) => return VerifyResult::err(None, format!("{e:?}")),
        };
        if marked.is_empty() {
            return VerifyResult::err(None, "no findings in a verifiable state".into());
        }
        let rows: Vec<Map> = rows
            .iter()
            .filter(|r| {
                r.get("id")
                    .and_then(Json::as_str)
                    .is_some_and(|i| marked.iter().any(|m| m == i))
            })
            .cloned()
            .collect();
        let root = self.store.paths.root.to_string_lossy().into_owned();
        self.env.settings().log_event(
            &root,
            "review_verify",
            vec![
                ("project".into(), project.into()),
                ("session".into(), "self".into()),
                (
                    "findings".into(),
                    Json::Array(marked.iter().map(|m| Json::Str(m.clone())).collect()),
                ),
                ("source".into(), "self".into()),
                (
                    "verifier".into(),
                    format!(
                        "{}/{}",
                        verify_provider(&cfg.verify),
                        verify_model(&cfg.verify)
                    )
                    .into(),
                ),
            ],
        );
        let mut res = VerifyResult {
            ok: true,
            project: project.to_string(),
            session: "self".into(),
            findings: marked,
            ..Default::default()
        };
        if background {
            let fin = Arc::new(AtomicBool::new(false));
            lock(&self.sv)
                .threads
                .insert(project.to_string(), fin.clone());
            let (me, cfg2, p2, cwd2) = (
                Arc::clone(self),
                cfg.clone(),
                project.to_string(),
                cwd.to_string(),
            );
            let spawned = std::thread::Builder::new()
                .name(format!("self-verify-{project}"))
                .spawn(move || {
                    let _f = Finish(fin);
                    me.self_verify_run(&cfg2, &p2, &rows, &cwd2);
                });
            match spawned {
                Ok(h) => res.handle = Some(h),
                Err(e) => {
                    lock(&self.sv).threads.remove(project);
                    return VerifyResult::err(None, e.to_string());
                }
            }
        } else {
            res.done = self.self_verify_run(cfg, project, &rows, cwd);
        }
        res
    }
}
