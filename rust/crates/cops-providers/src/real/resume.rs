//! Cevabı yazılmış askıdaki koşunun sürdürülmesi (`ucli_client.ucli_resume_approval`, C6c dilim 2).
//!
//! Argv KAYIT DEFTERİNDEN gelir (`begin_resume`), istekten değil; sürdürmeyi başlatan bu çağrı `suspended -> resuming`
//! geçişini kilit altında atomik yaptığı için aynı onay iki kez sürdürülmez. Çocuk yeni süreç grubunda koşar, toplam
//! süre sınırında yalnız KENDİ grubu öldürülür. API anahtarı yalnız çocuğun ortamındadır; hata metnine ve kayda
//! girmez. Hiçbir yolda panik/istisna yok: her hata `{"ok": false, "error": ..}` sözlüğüdür.
//!
//! Python'dan bilinçli farklar (belirsizlikte kapalı yön): çıktı akışı 16 MiB ile sınırlı (aşarsa `done` + hata);
//! stdout JSON ama nesne değilse Python `AttributeError` fırlatıp kaydı `resuming`de bırakırdı, burada `bad output`.

use crate::approval;
use crate::oneshot::{decode_text, is_api_key_env_name, redact};
use crate::probe::Diag;
use crate::pyfmt::{float_repr, py_str_repr, strip};
use crate::pyjson::Py;
use crate::real::approval::{ApprovalError, ApprovalStore};
use crate::real::oneshot::{ApiKey, OUTPUT_MAX_BYTES};
use crate::real::process::{self, Capture, RunError, Spec};
use crate::real::{oserr, Env};
use crate::spawn_exec::DiagSink;
use serde_json::json;
use std::time::Duration;

/// `ucli_resume_approval(timeout=1800.0)`.
pub const RESUME_TIMEOUT: f64 = 1800.0;
const DEFAULT_KEY_ENV: &str = "UCLI_API_KEY";

pub struct ResumeRunner<'a> {
    /// Çocuk süreçlerin ortamı (Python `os.environ`).
    pub env: &'a Env,
    pub approvals: &'a ApprovalStore,
    pub diag: &'a dyn DiagSink,
}

fn text(s: &str) -> Py {
    Py::Str(s.to_string())
}

fn fail(error: &str) -> Py {
    Py::Object(vec![
        ("ok".into(), Py::Bool(false)),
        ("error".into(), text(error)),
    ])
}

fn cut(s: String, n: usize) -> String {
    s.chars().take(n).collect()
}

impl ResumeRunner<'_> {
    /// `ucli_resume_approval`: sonuç kayda yazılır (bitti `done`, yine askıya düştü `suspended`, hata `done` + error).
    pub fn resume(
        &self,
        run_key: &str,
        approval_id: &str,
        timeout: f64,
        api_key: Option<&ApiKey>,
    ) -> Py {
        match self.resume_inner(run_key, approval_id, timeout, api_key) {
            Ok(v) => v,
            Err(e) => {
                let error = cut(format!("{}: {}", e.class, e.text), 200);
                self.diag.log(&Diag {
                    event: "ucli_approval_record_failed",
                    fields: vec![("run_key", json!(run_key)), ("error", json!(error))],
                });
                fail(&cut(
                    format!("approval record not written: {}", e.text),
                    300,
                ))
            }
        }
    }

    fn resume_inner(
        &self,
        run_key: &str,
        approval_id: &str,
        timeout: f64,
        api_key: Option<&ApiKey>,
    ) -> Result<Py, ApprovalError> {
        let Some(argv) = self.approvals.begin_resume(run_key)? else {
            return Ok(fail("run is not suspended"));
        };
        // yalnız sonuç yazımı düşebilir: süreç çalıştı, aynı onay yeniden sürdürülmesin
        self.run(run_key, approval_id, argv, timeout, api_key)
            .inspect_err(|_| self.approvals.mark_consumed(run_key))
    }

    fn done_error(&self, run_key: &str, error: String) -> Result<(), ApprovalError> {
        let result = Py::Object(vec![("error".into(), Py::Str(error))]);
        self.approvals
            .set_result(run_key, "done", &result)
            .map(drop)
    }

    fn run(
        &self,
        run_key: &str,
        approval_id: &str,
        mut argv: Vec<String>,
        timeout: f64,
        api_key: Option<&ApiKey>,
    ) -> Result<Py, ApprovalError> {
        let key_env = match argv.iter().position(|a| a == "--api-key-env") {
            Some(i) => argv.get(i + 1).cloned().unwrap_or_default(),
            None => DEFAULT_KEY_ENV.to_string(),
        };
        argv.push("--resume-approval".into());
        argv.push(approval_id.to_string());
        let (env, secret) = match api_key {
            Some(_) if !is_api_key_env_name(&key_env) => {
                let e = format!(
                    "UcliError: invalid api_key_env name: {}",
                    py_str_repr(&key_env)
                );
                self.done_error(run_key, cut(e, 300))?;
                return Ok(fail("resume failed"));
            }
            Some(key) => (
                self.env.with_var(&key_env, key.expose()),
                Some(key.expose().to_string()),
            ),
            None => (self.env.clone(), self.env.get(&key_env)),
        };
        let spec = Spec {
            argv: &argv,
            cwd: None,
            env: &env,
            timeout: Duration::try_from_secs_f64(timeout).unwrap_or(Duration::from_secs(1800)),
            stdout: Capture::Bounded(OUTPUT_MAX_BYTES),
            stderr: Capture::Bounded(OUTPUT_MAX_BYTES),
        };
        let out = match process::run(&spec) {
            Ok(out) => out,
            Err(e) => {
                let program = argv.first().map(String::as_str).unwrap_or("");
                let msg = match e {
                    RunError::Timeout => {
                        let cmd = Py::Array(argv.iter().map(|a| text(a)).collect()).py_repr();
                        format!(
                            "TimeoutExpired: Command '{}' timed out after {} seconds",
                            cmd,
                            float_repr(timeout)
                        )
                    }
                    RunError::Overflow => "OSError: ucli çıktısı sınırı aştı".to_string(),
                    RunError::Spawn(e) | RunError::Io(e) => {
                        format!("{}: {}", oserr::class_name(&e), oserr::text(&e, program))
                    }
                };
                self.done_error(run_key, cut(msg, 300))?;
                return Ok(fail("resume failed"));
            }
        };
        let (Some(stdout), Some(stderr)) = (decode_text(out.stdout), decode_text(out.stderr))
        else {
            self.done_error(
                run_key,
                "UnicodeDecodeError: ucli output was not UTF-8".into(),
            )?;
            return Ok(fail("resume failed"));
        };
        if out.code == 75 {
            if let Some(id) = approval::parse_suspended(&stdout) {
                let result = Py::Object(vec![
                    ("status".into(), text("suspended")),
                    ("approval_id".into(), Py::Str(id.clone())),
                ]);
                self.approvals.set_result(run_key, "suspended", &result)?;
                return Ok(Py::Object(vec![
                    ("ok".into(), Py::Bool(true)),
                    ("status".into(), text("suspended")),
                    ("approval_id".into(), Py::Str(id)),
                ]));
            }
        }
        if out.code != 0 {
            let err = redact(strip(&stderr), secret.as_deref());
            let err = if err.is_empty() {
                format!("ucli exit={}", out.code)
            } else {
                err
            };
            self.done_error(run_key, err)?;
            return Ok(fail("ucli failed"));
        }
        let value = Py::parse(&stdout).filter(Py::is_object);
        let Some(value) = value else {
            self.done_error(run_key, "ucli output was not JSON".into())?;
            return Ok(fail("bad output"));
        };
        let field = |k: &str| match value.get(k).filter(|v| v.truthy()) {
            Some(v) => Py::Str(v.py_str()),
            None => text(""),
        };
        let result = Py::Object(vec![
            ("answer".into(), field("answer")),
            ("error".into(), field("error")),
        ]);
        self.approvals.set_result(run_key, "done", &result)?;
        Ok(Py::Object(vec![
            ("ok".into(), Py::Bool(true)),
            ("status".into(), text("done")),
        ]))
    }
}
