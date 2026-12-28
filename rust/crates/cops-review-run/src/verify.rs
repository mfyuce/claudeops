//! Doğrulayıcı seçimi ve argv (Python `web_review.py` 2877-2982).
use crate::argv::{
    agy_argv, bwrap_jail, claude_argv, codex_argv, crc32, evren_argv, mask_jail, pstrip, realpath,
    EvrenArgv,
};
use crate::job::{agy_env, agy_home_path, JobHost};
use crate::secret::{EnvPairs, Secret};
use cops_review_core::agy::agy_allow_list;

pub const VERIFY_PROVIDERS: [&str; 4] = ["claude", "codex", "evren", "agy"];
pub const VERIFY_AGY_SLOT: i64 = 100;
pub const SELF_VERIFY_MODEL: &str = "claude-sonnet-5-5";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VerifyCfg {
    pub review_verify_provider: String,
    pub review_verify_model: String,
    pub review_claude_effort: String,
    pub review_codex_effort: String,
    pub review_agy_allow: String,
    pub review_agy_jail: bool,
    /// `review_<mod>_models` (yalnız codex/evren/agy okunur; claude sabit model).
    pub review_codex_models: String,
    pub review_evren_models: String,
    pub review_agy_models: String,
}

/// Doğrulama HOME'u proje klasörüne göre ayrılır: `100 + crc32(realpath(cwd)) % 1000`.
pub fn verify_agy_slot(cwd: &str) -> i64 {
    VERIFY_AGY_SLOT + (crc32(realpath(cwd).as_bytes()) % 1000) as i64
}

pub fn verify_provider(cfg: &VerifyCfg) -> String {
    let v = pstrip(&cfg.review_verify_provider).to_lowercase();
    if VERIFY_PROVIDERS.contains(&v.as_str()) {
        v
    } else {
        "claude".into()
    }
}

pub fn verify_model(cfg: &VerifyCfg) -> String {
    let m = pstrip(&cfg.review_verify_model);
    if !m.is_empty() {
        return m.to_string();
    }
    let prov = verify_provider(cfg);
    let list = match prov.as_str() {
        "claude" => return SELF_VERIFY_MODEL.into(),
        "codex" => &cfg.review_codex_models,
        "evren" => &cfg.review_evren_models,
        _ => &cfg.review_agy_models,
    };
    let first = list.split(',').map(pstrip).find(|x| !x.is_empty());
    match first {
        Some(f) => f.split('@').next().unwrap_or("").to_string(),
        None => String::new(),
    }
}

/// Doğrulayıcı agy ve kafes YOK (izin listesi boş, ayar kapalı ya da bwrap yok): yasak yollar açık.
pub fn verify_unmasked(cfg: &VerifyCfg, bwrap: Option<&str>) -> bool {
    verify_provider(cfg) == "agy"
        && (agy_allow_list(&cfg.review_agy_allow).is_empty()
            || !cfg.review_agy_jail
            || bwrap.is_none())
}

/// `verify_argv`: (argv, ortam eki). `host.ucli_key` boşsa evren için `Evren API anahtarı yok`. agy kafesliyse yasak yollar
/// maskelenir (`mask_jail`, hatası `Err`); kafessizse `review_agy_unmasked` olayını çağıran yazar (`verify_unmasked`).
pub fn verify_argv(
    cfg: &VerifyCfg,
    cwd: &str,
    prompt: &str,
    host: &JobHost<'_>,
) -> Result<(Vec<String>, EnvPairs), String> {
    let prov = verify_provider(cfg);
    let model = verify_model(cfg);
    let mut env: EnvPairs = vec![("DISABLE_AUTOUPDATER".into(), Secret::new("1"))];
    match prov.as_str() {
        "codex" => {
            let bin = (host.resolved_binary)("codex");
            Ok((
                codex_argv(&bin, cwd, &model, &cfg.review_codex_effort, prompt),
                env,
            ))
        }
        "evren" => {
            if host.ucli_key.is_empty() {
                return Err("Evren API anahtarı yok".into());
            }
            env.push(("UCLI_API_KEY".into(), host.ucli_key.clone()));
            let argv = evren_argv(&EvrenArgv {
                binary: host.ucli_binary,
                cwd,
                model: &model,
                prompt,
                endpoint: host.endpoint,
                supports_io: false,
                live_flags: &[],
                budget_flags: &[],
                create_dir: "",
            });
            Ok((argv, env))
        }
        "agy" => {
            let bin = (host.resolved_binary)("agy");
            let mut argv = agy_argv(&bin, &model, prompt, host.agy);
            let allow = agy_allow_list(&cfg.review_agy_allow);
            if !allow.is_empty() {
                let home = agy_home_path(host.root, verify_agy_slot(cwd));
                env.extend(agy_env(host, &home));
                if cfg.review_agy_jail {
                    if let Some(bw) = host.bwrap {
                        argv = mask_jail(&bwrap_jail(&argv, &home, bw), &home, cwd)?;
                    }
                }
            }
            Ok((argv, env))
        }
        _ => {
            let bin = (host.resolved_binary)("claude");
            let eff = if cfg.review_claude_effort.is_empty() {
                "low"
            } else {
                &cfg.review_claude_effort
            };
            Ok((claude_argv(&bin, &model, eff, prompt, false), env))
        }
    }
}
