//! `run_job` argv planı (Python `web_review.py` 1489-1630, süreç başlatmadan ÖNCEki saf kısım): mod başına argv + ortam eki.
//! Dosya/dizin KURMA (`agy_home`, `claude_cfg`, `.claude.json` güveni, `makedirs`) D4'te; burada yalnız yollar ve değerler.
use crate::argv::{
    agy_argv, bwrap_jail, claude_argv, codex_argv, copilot_argv, effective_wall_secs, evren_argv,
    pstrip, realpath, AgyEffort, EvrenArgv,
};
use crate::secret::{EnvPairs, Secret};
use cops_review_core::agy::agy_allow_list;
use cops_review_core::paths::{draft_path, draft_prompt_suffix, partial_path};
use cops_review_core::targets::{ReviewTarget, ANTHROPIC_ENDPOINT, UCLI_MODES};

pub const SCRIPT_CALLS_PER_SCRIPT: i64 = 7;

/// `steward.Config` bütçe alanları (Python `getattr(cfg, ad, varsayılan)` varsayılanları `Default`ta).
#[derive(Debug, Clone, PartialEq)]
pub struct BudgetCfg {
    pub review_max_context_kib: i64,
    pub review_max_read_kib: i64,
    pub review_evren_script: String,
    pub review_max_compactions: i64,
    pub review_max_tool_calls: i64,
    /// None = Python `None` (varsayılan 900).
    pub review_max_wall_secs: Option<i64>,
    /// None = varsayılan 300.
    pub review_request_timeout_secs: Option<i64>,
    pub review_timeout_minutes: f64,
    /// None = varsayılan 32768.
    pub review_max_output_tokens: Option<i64>,
    pub review_evren_effort: String,
}

impl Default for BudgetCfg {
    fn default() -> Self {
        BudgetCfg {
            review_max_context_kib: 0,
            review_max_read_kib: 0,
            review_evren_script: String::new(),
            review_max_compactions: 24,
            review_max_tool_calls: 30,
            review_max_wall_secs: Some(900),
            review_request_timeout_secs: Some(300),
            review_timeout_minutes: 45.0,
            review_max_output_tokens: Some(32768),
            review_evren_effort: "medium".into(),
        }
    }
}

/// ucli bayrak desteği (`binary_supports_flag`, önbellekli `--help`) ve Evren `reasoning_effort_for` kancaları.
pub trait UcliProbe: Sync {
    fn supports(&self, flag: &str) -> bool;
    fn reasoning_effort(&self, model: &str, level: &str) -> Option<String>;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Budget {
    pub flags: Vec<String>,
    /// İstemin sonuna eklenecek taslak yönergesi (`--allow-create-dir` destekleniyorsa).
    pub prompt_suffix: String,
    pub create_dir: String,
}

fn tail_chars(s: &str, cut: usize) -> &str {
    let n = s.chars().count();
    let keep = n.saturating_sub(cut);
    match s.char_indices().nth(keep) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `run_job` 1526-1598: ucli (evren/anthropic) bütçe bayrakları.
pub fn ucli_budget(
    cfg: &BudgetCfg,
    probe: &dyn UcliProbe,
    rpath: &str,
    target: &ReviewTarget,
    lang: &str,
) -> Budget {
    let mut b: Vec<String> = Vec::new();
    for (flag, val) in [
        ("--max-context-kib", cfg.review_max_context_kib),
        ("--max-read-kib", cfg.review_max_read_kib),
    ] {
        if val > 0 && probe.supports(flag) {
            let v = if flag == "--max-read-kib" {
                val.min(1024)
            } else {
                val
            };
            b.extend([flag.to_string(), v.to_string()]);
        }
    }
    let script_on = pstrip(&cfg.review_evren_script).to_lowercase() == "read"
        && probe.supports("--allow-script");
    for (flag, raw, dflt) in [
        ("--max-compactions", cfg.review_max_compactions, 24),
        ("--max-tool-calls", cfg.review_max_tool_calls, 30),
    ] {
        if probe.supports(flag) {
            let mut v = 1.max(if raw == 0 { dflt } else { raw });
            if flag == "--max-tool-calls" && script_on {
                v *= SCRIPT_CALLS_PER_SCRIPT;
            }
            b.extend([flag.to_string(), v.to_string()]);
        }
    }
    for (flag, raw, dflt) in [
        ("--max-wall-secs", cfg.review_max_wall_secs, 900),
        (
            "--request-timeout-secs",
            cfg.review_request_timeout_secs,
            300,
        ),
    ] {
        let mut v = raw.unwrap_or(dflt);
        if flag == "--max-wall-secs" {
            v = effective_wall_secs(v, cfg.review_timeout_minutes);
        }
        if v > 0 && probe.supports(flag) {
            b.extend([flag.to_string(), v.to_string()]);
        }
    }
    let mot = cfg.review_max_output_tokens.unwrap_or(32768);
    if mot > 0 && probe.supports("--max-output-tokens") {
        b.extend(["--max-output-tokens".to_string(), mot.to_string()]);
    }
    if script_on {
        b.push("--allow-script=read".into());
    }
    let mut create_dir = String::new();
    let mut suffix = String::new();
    let stem = tail_chars(rpath, 3);
    if probe.supports("--usage-log") {
        b.extend(["--usage-log".to_string(), format!("{stem}.usage.jsonl")]);
    }
    if probe.supports("--status-path") {
        b.extend([
            "--status-path".to_string(),
            realpath(&format!("{stem}.status.json")),
        ]);
    }
    if probe.supports("--effort") {
        let level = if target.effort.is_empty() {
            pstrip(&cfg.review_evren_effort)
        } else {
            pstrip(&target.effort)
        };
        let eff = if target.mode == "anthropic" {
            ["low", "medium", "high", "xhigh", "max"]
                .contains(&level)
                .then(|| level.to_string())
        } else if !level.is_empty() && level.to_lowercase() != "off" {
            probe.reasoning_effort(&target.model, level)
        } else {
            None
        };
        if let Some(e) = eff.filter(|e| !e.is_empty()) {
            b.extend(["--effort".to_string(), e]);
        }
    }
    if probe.supports("--partial-file") {
        b.extend(["--partial-file".to_string(), realpath(&partial_path(rpath))]);
    }
    if probe.supports("--allow-create-dir") {
        create_dir = match rpath.rfind('/') {
            Some(0) => "/".to_string(),
            Some(i) => rpath[..i].to_string(),
            None => String::new(),
        };
        suffix = draft_prompt_suffix(&draft_path(rpath), lang);
    }
    if target.mode == "anthropic" {
        b.extend(["--provider".to_string(), "anthropic-messages".to_string()]);
    }
    Budget {
        flags: b,
        prompt_suffix: suffix,
        create_dir,
    }
}

/// Mod başına ayar alanları (`getattr(cfg, ...)` değerleri, Python varsayılanları çağıranda çözülmüş).
#[derive(Debug, Clone, PartialEq)]
pub struct JobCfg {
    pub budget: BudgetCfg,
    pub review_claude_effort: String,
    pub review_codex_effort: String,
    pub review_copilot_effort: String,
    pub claude_is_subscription: bool,
    pub review_agy_allow: String,
    pub review_agy_jail: bool,
}

/// Dış dünya (çözülmüş ikililer, anahtarlar, yollar). Hepsi `Sync`: koşu iş parçacığına verilir.
pub struct JobHost<'a> {
    /// `settings.resolved_binary(cli)` (claude/codex/copilot/agy).
    pub resolved_binary: &'a (dyn Fn(&str) -> String + Sync),
    /// `ucli_client.resolve_binary(ucli_bin)`.
    pub ucli_binary: &'a str,
    pub probe: &'a dyn UcliProbe,
    /// Evren uç noktası (`up.endpoint()`).
    pub endpoint: &'a str,
    /// Çözülmüş anahtar (`api_key` parametresi ya da dosya/ayar); boş = yok.
    pub ucli_key: &'a Secret,
    pub anthropic_key: &'a Secret,
    pub anthropic_key_file: &'a str,
    pub agy_models: &'a [String],
    pub agy: &'a dyn AgyEffort,
    pub bwrap: Option<&'a str>,
    /// `<kimlik kökü>` (`p.root`).
    pub root: &'a str,
    /// `~/.rustup` altında `toolchains` varsa o yol (`agy_shared_env`).
    pub rustup_home: Option<&'a str>,
    /// Varsayılan agy günlük dizini (`AGY_LOG_DIR`).
    pub agy_log_dir: &'a str,
    pub real_agy_log_dir: &'a str,
}

pub struct JobInput<'a> {
    pub cfg: &'a JobCfg,
    pub cwd: &'a str,
    pub target: &'a ReviewTarget,
    /// `build_review_prompt` çıktısı (taslak yönergesi EKLENMEMİŞ).
    pub prompt: &'a str,
    pub rpath: &'a str,
    pub lang: &'a str,
    pub slot: i64,
}

/// `run_job`un süreç öncesi kararı.
#[derive(Debug, Clone, PartialEq)]
pub struct JobArgv {
    pub argv: Vec<String>,
    /// İstem (ucli'de taslak yönergesi eklenmiş olabilir).
    pub prompt: String,
    pub env_extra: EnvPairs,
    pub agy_home: Option<String>,
    /// Dolu = argv bwrap kafesinde (agy HOME'u): başlatmadan hemen önce yasak yollar maskelenir (`mask_jail`).
    pub jail_home: String,
    pub agy_log_dir: String,
}

/// agy yuva HOME'u (`agy_home` yolu; dizini KURMAZ).
pub fn agy_home_path(root: &str, slot: i64) -> String {
    if slot <= 0 {
        format!("{root}/agy_home")
    } else {
        format!("{root}/agy_home_{slot}")
    }
}

pub(crate) fn agy_env(host: &JobHost<'_>, home: &str) -> EnvPairs {
    let mut env: EnvPairs = vec![
        ("HOME".into(), Secret::new(home)),
        ("TMPDIR".into(), Secret::new(format!("{home}/tmp"))),
    ];
    if let Some(r) = host.rustup_home {
        env.push(("RUSTUP_HOME".into(), Secret::new(r)));
    }
    env
}

fn eff_or(target: &ReviewTarget, cfg_val: &str) -> String {
    if target.effort.is_empty() {
        cfg_val.to_string()
    } else {
        target.effort.clone()
    }
}

/// Uzak olmayan yerel koşunun argv'si + ortam eki; hata metinleri Python `RuntimeError` iletileriyle aynıdır.
pub fn plan_job_argv(inp: &JobInput<'_>, host: &JobHost<'_>) -> Result<JobArgv, String> {
    let t = inp.target;
    let cfg = inp.cfg;
    let mut prompt = inp.prompt.to_string();
    let mut env: EnvPairs = Vec::new();
    let mut home_out = None;
    let mut jail_home = String::new();
    let mut agy_log_dir = host.agy_log_dir.to_string();
    let argv: Vec<String>;
    if UCLI_MODES.contains(&t.mode.as_str()) {
        let probe = host.probe;
        let sup = probe.supports("--max-io-mib");
        let live_flags: Vec<String> = ["--stream", "--show-reasoning"]
            .iter()
            .filter(|f| probe.supports(f))
            .map(|f| f.to_string())
            .collect();
        let b = ucli_budget(&cfg.budget, probe, inp.rpath, t, inp.lang);
        prompt.push_str(&b.prompt_suffix);
        let (ep, key) = if t.mode == "anthropic" {
            if host.anthropic_key.is_empty() {
                return Err(format!(
                    "Anthropic review anahtarı yok: {}",
                    host.anthropic_key_file
                ));
            }
            (ANTHROPIC_ENDPOINT, host.anthropic_key)
        } else {
            if host.ucli_key.is_empty() {
                return Err("Evren API anahtarı yok".into());
            }
            (host.endpoint, host.ucli_key)
        };
        argv = evren_argv(&EvrenArgv {
            binary: host.ucli_binary,
            cwd: inp.cwd,
            model: &t.model,
            prompt: &prompt,
            endpoint: ep,
            supports_io: sup,
            live_flags: &live_flags,
            budget_flags: &b.flags,
            create_dir: &b.create_dir,
        });
        env.push(("UCLI_API_KEY".into(), key.clone()));
    } else if t.mode == "claude" {
        let bin = (host.resolved_binary)("claude");
        argv = claude_argv(
            &bin,
            &t.model,
            &eff_or(t, &cfg.review_claude_effort),
            &prompt,
            true,
        );
        if cfg.claude_is_subscription {
            env.push(("DISABLE_AUTOUPDATER".into(), Secret::new("1")));
        } else {
            if host.anthropic_key.is_empty() {
                return Err(format!(
                    "Anthropic review anahtarı yok: {} (600) oluştur",
                    host.anthropic_key_file
                ));
            }
            env.push(("ANTHROPIC_API_KEY".into(), host.anthropic_key.clone()));
            env.push((
                "CLAUDE_CONFIG_DIR".into(),
                Secret::new(format!("{}/claude_cfg", host.root)),
            ));
            env.push(("DISABLE_AUTOUPDATER".into(), Secret::new("1")));
        }
    } else if t.mode == "codex" {
        let bin = (host.resolved_binary)("codex");
        argv = codex_argv(
            &bin,
            inp.cwd,
            &t.model,
            &eff_or(t, &cfg.review_codex_effort),
            &prompt,
        );
    } else if t.mode == "copilot" {
        let bin = (host.resolved_binary)("copilot");
        argv = copilot_argv(
            &bin,
            &t.model,
            &eff_or(t, &cfg.review_copilot_effort),
            &prompt,
        );
    } else if t.mode == "agy" {
        if !host.agy_models.iter().any(|m| m == &t.model) {
            return Err(format!("agy model listesinde yok: {}", t.model));
        }
        let bin = (host.resolved_binary)("agy");
        let mut a = agy_argv(&bin, &t.model, &prompt, host.agy);
        let allow = agy_allow_list(&cfg.review_agy_allow);
        if !allow.is_empty() {
            let home = agy_home_path(host.root, inp.slot);
            env = agy_env(host, &home);
            if cfg.review_agy_jail {
                if let Some(bw) = host.bwrap {
                    a = bwrap_jail(&a, &home, bw);
                    jail_home = home.clone();
                }
            }
            if agy_log_dir == host.real_agy_log_dir {
                agy_log_dir = format!("{home}/.gemini/antigravity-cli/log");
            }
            home_out = Some(home);
        }
        argv = a;
    } else {
        return Err(format!("bilinmeyen mod: {}", t.mode));
    }
    Ok(JobArgv {
        argv,
        prompt,
        env_extra: env,
        agy_home: home_out,
        jail_home,
        agy_log_dir,
    })
}
