//! Sağlayıcı argv kurucuları (Python `web_review.py` 88-300, 376-390): saf işlevler, süreç/dosya YOK.
//! Anahtar değerleri argv'ye ASLA girmez (yalnız ortam; bkz. `secret`).
use crate::secret::{EnvPairs, Secret};
use cops_providers::oneshot::{build_chat_argv, ChatArgv};
use cops_review_core::py;
use cops_review_core::targets::FORBIDDEN_PATHS;

pub const EVREN_MAX_STEPS: i64 = 200;
pub const EVREN_MAX_IO_MIB: i64 = 2048;
pub const WALL_WRAP_MARGIN_SECS: i64 = 600;
pub const REVIEW_ENV_PREFIXES: [&str; 4] = ["CLAUDE", "GEMINI", "ANTIGRAVITY", "ANTHROPIC"];

pub const COPILOT_ALLOW_SHELL: [&str; 5] = ["ls", "grep", "head", "tail", "wc"];
pub const COPILOT_DENY_SHELL: [&str; 29] = [
    "rm", "mv", "cp", "curl", "wget", "sed", "find", "sh", "bash", "zsh", "python", "python3",
    "tee", "awk", "perl", "ruby", "node", "xargs", "env", "nc", "ssh", "scp", "dd", "chmod",
    "chown", "ln", "touch", "mkdir", "rmdir",
];
/// `COPILOT_DENY_SHELL`in `truncate` ve `git ...` kuyruğu (Python tuple'ının devamı).
pub const COPILOT_DENY_SHELL_TAIL: [&str; 8] = [
    "truncate",
    "git push",
    "git commit",
    "git checkout",
    "git apply",
    "git reset",
    "git clean",
    "git stash",
];

/// `COPILOT_DENY_SHELL` tam sırası (Python tuple'ı: ... rmdir, truncate, git push ... git stash, git add).
pub fn copilot_deny_shell() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = COPILOT_DENY_SHELL.to_vec();
    v.extend(COPILOT_DENY_SHELL_TAIL);
    v.push("git add");
    v
}

/// `COPILOT_DENY`: `write` + `shell(<komut>)` listesi.
pub fn copilot_deny() -> Vec<String> {
    let mut v = vec!["write".to_string()];
    v.extend(
        copilot_deny_shell()
            .into_iter()
            .map(|c| format!("shell({c})")),
    );
    v
}

/// `--max-wall-secs` koşu zaman aşımının `WALL_WRAP_MARGIN_SECS` altında tutulur; 0 (kapalı) aynen kalır.
pub fn effective_wall_secs(wall: i64, timeout_minutes: f64) -> i64 {
    if wall <= 0 {
        return wall;
    }
    // Python `int(float(x or 0) * 60)`: sıfıra doğru kırpar.
    let tsec = (timeout_minutes * 60.0) as i64;
    if tsec <= 0 {
        return wall;
    }
    let cap = tsec - WALL_WRAP_MARGIN_SECS.min(tsec.div_euclid(3));
    60.max(wall.min(cap))
}

/// `clean_env`: `base` (ana sürecin ortamı) eksi oturum kimliği önekleri, üstüne `extra` (yerinde güncelle / sona ekle).
pub fn clean_env(base: &[(String, String)], extra: &EnvPairs) -> EnvPairs {
    let mut env: EnvPairs = base
        .iter()
        .filter(|(k, _)| !REVIEW_ENV_PREFIXES.iter().any(|p| k.starts_with(p)))
        .map(|(k, v)| (k.clone(), Secret::new(v.clone())))
        .collect();
    for (k, v) in extra {
        match env.iter_mut().find(|(ek, _)| ek == k) {
            Some(slot) => slot.1 = v.clone(),
            None => env.push((k.clone(), v.clone())),
        }
    }
    env
}

fn s(x: &str) -> String {
    x.to_string()
}

/// `claude -p <prompt> --model M [--effort E] [--output-format json] ... ` salt okunur (prompt konumsal ilk argüman).
pub fn claude_argv(
    binary: &str,
    model: &str,
    effort: &str,
    prompt: &str,
    json_out: bool,
) -> Vec<String> {
    let mut argv = vec![s(binary), s("-p"), s(prompt), s("--model"), s(model)];
    if !effort.is_empty() {
        argv.extend([s("--effort"), s(effort)]);
    }
    if json_out {
        argv.extend([s("--output-format"), s("json")]);
    }
    let deny: Vec<String> = FORBIDDEN_PATHS
        .iter()
        .map(|p| format!("Read(**/{p})"))
        .chain(FORBIDDEN_PATHS.iter().map(|p| format!("Bash(*{p}*)")))
        .collect();
    argv.extend([
        s("--tools"),
        s("default"),
        s("--permission-mode"),
        s("dontAsk"),
        s("--settings"),
        // Python `json.dumps` (varsayılan ayraçlar).
        s(r#"{"claudeMdExcludes": ["**/CLAUDE.md"], "autoMemoryEnabled": false}"#),
        s("--allowedTools"),
        s("Read"),
        s("Grep"),
        s("Glob"),
        s("Bash(ls:*)"),
        s("Bash(wc:*)"),
        s("Bash(head:*)"),
        s("--disallowedTools"),
    ]);
    argv.extend(deny);
    argv.extend([s("Edit"), s("Write"), s("NotebookEdit")]);
    argv
}

/// `codex exec -s read-only ... -C <cwd> -m M [-c model_reasoning_effort=E] <prompt>`.
pub fn codex_argv(binary: &str, cwd: &str, model: &str, effort: &str, prompt: &str) -> Vec<String> {
    let mut argv = vec![
        s(binary),
        s("exec"),
        s("-s"),
        s("read-only"),
        s("--skip-git-repo-check"),
        s("-C"),
        s(cwd),
        s("-m"),
        s(model),
    ];
    if !effort.is_empty() {
        argv.extend([s("-c"), format!("model_reasoning_effort={effort}")]);
    }
    argv.push(s(prompt));
    argv
}

pub fn copilot_argv(binary: &str, model: &str, effort: &str, prompt: &str) -> Vec<String> {
    let mut argv = vec![
        s(binary),
        s("-p"),
        s(prompt),
        s("-s"),
        s("--model"),
        s(model),
        s("--no-ask-user"),
        s("--disable-client-telemetry"),
    ];
    if !effort.is_empty() {
        argv.extend([s("--reasoning-effort"), s(effort)]);
    }
    for c in COPILOT_ALLOW_SHELL {
        argv.extend([s("--allow-tool"), format!("shell({c})")]);
    }
    for d in copilot_deny() {
        argv.extend([s("--deny-tool"), d]);
    }
    argv
}

/// `evren_argv` girdisi (ucli `chat`, `--allow-*` YOK; anahtar yalnız ortamda).
#[derive(Debug, Clone, Copy)]
pub struct EvrenArgv<'a> {
    pub binary: &'a str,
    pub cwd: &'a str,
    pub model: &'a str,
    pub prompt: &'a str,
    pub endpoint: &'a str,
    pub supports_io: bool,
    pub live_flags: &'a [String],
    pub budget_flags: &'a [String],
    pub create_dir: &'a str,
}

pub fn evren_argv(a: &EvrenArgv<'_>) -> Vec<String> {
    let mut extra: Vec<String> = Vec::new();
    if a.supports_io {
        extra.extend([s("--max-io-mib"), EVREN_MAX_IO_MIB.to_string()]);
    }
    extra.extend(a.budget_flags.iter().cloned());
    extra.extend(a.live_flags.iter().cloned());
    if !a.create_dir.is_empty() {
        extra.extend([s("--allow-create-dir"), s(a.create_dir)]);
    }
    let mut argv = build_chat_argv(&ChatArgv {
        binary: a.binary,
        root: a.cwd,
        repl: false,
        session: None,
        model: Some(a.model),
        endpoint: Some(a.endpoint),
        api_key_env: "UCLI_API_KEY",
        with_mcp: false,
        max_steps: Some(EVREN_MAX_STEPS),
        extra_args: &extra,
    });
    argv.push(s(a.prompt));
    argv
}

/// agy effort kancası (Python `AgyProvider.model_effort_levels` / `resolve_effort`).
pub trait AgyEffort: Sync {
    fn model_effort_levels(&self, model: &str) -> Vec<String>;
    fn resolve_effort(&self, model: &str, requested: &str) -> String;
}

/// `agy --print=<prompt> --model M [--effort E] --mode plan` (effort yalnız gemini + kademeli modelde).
pub fn agy_argv(binary: &str, model: &str, prompt: &str, provider: &dyn AgyEffort) -> Vec<String> {
    let mut argv = vec![
        s(binary),
        format!("--print={prompt}"),
        s("--model"),
        s(model),
    ];
    if model.starts_with("gemini") && !provider.model_effort_levels(model).is_empty() {
        let eff = provider.resolve_effort(model, "high");
        if !eff.is_empty() {
            argv.extend([s("--effort"), eff]);
        }
    }
    argv.extend([s("--mode"), s("plan")]);
    argv
}

/// bwrap kafesi: dosya sistemi salt okunur, yalnız izole agy HOME'u yazılabilir.
pub fn bwrap_jail(argv: &[String], home: &str, bwrap: &str) -> Vec<String> {
    let mut out: Vec<String> = [
        bwrap,
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--bind",
        home,
        home,
        "--unshare-pid",
        "--new-session",
        "--die-with-parent",
        "--",
    ]
    .iter()
    .map(|x| s(x))
    .collect();
    out.push(argv.first().cloned().unwrap_or_default());
    out.push(s("--dangerously-skip-permissions"));
    out.extend(argv.iter().skip(1).cloned());
    out
}

/// Python `os.path.realpath` (katı değil): var olan önek symlink'leri çözülür, kalan bileşenler sözcüksel eklenir.
pub fn realpath(p: &str) -> String {
    use std::path::{Component, PathBuf};
    let abs = if p.starts_with('/') {
        PathBuf::from(p)
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut resolved = PathBuf::from("/");
    let mut comps: Vec<std::ffi::OsString> = abs
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_os_string()),
            Component::ParentDir => Some("..".into()),
            _ => None,
        })
        .collect();
    comps.reverse();
    let mut links = 0;
    while let Some(c) = comps.pop() {
        if c == ".." {
            resolved.pop();
            continue;
        }
        let next = resolved.join(&c);
        match std::fs::symlink_metadata(&next) {
            Ok(m) if m.file_type().is_symlink() && links < 40 => {
                links += 1;
                if let Ok(t) = std::fs::read_link(&next) {
                    if t.is_absolute() {
                        resolved = PathBuf::from("/");
                    }
                    let mut tc: Vec<std::ffi::OsString> = t
                        .components()
                        .filter_map(|c| match c {
                            Component::Normal(n) => Some(n.to_os_string()),
                            Component::ParentDir => Some("..".into()),
                            _ => None,
                        })
                        .collect();
                    tc.reverse();
                    comps.extend(tc);
                    continue;
                }
                resolved = next;
            }
            _ => resolved = next,
        }
    }
    resolved.to_string_lossy().into_owned()
}

/// `zlib.crc32` (IEEE).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Python `str.strip()` + boş değil denetimi için kısayol.
pub(crate) fn pstrip(x: &str) -> &str {
    py::strip(x)
}
