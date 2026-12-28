//! Sağlayıcı argv kurucuları (Python `web_review.py` 88-300, 376-390): süreç açmaz; dosya sistemine yalnız `realpath` ve
//! `mask_jail` (yasak yol taraması) bakar.
//! Anahtar değerleri argv'ye ASLA girmez (yalnız ortam; bkz. `secret`).
use crate::secret::{EnvPairs, Secret};
use cops_providers::oneshot::{build_chat_argv, ChatArgv};
use cops_review_core::py;
use cops_review_core::targets::{is_forbidden_name, FORBIDDEN_PATHS};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub const EVREN_MAX_STEPS: i64 = 200;
pub const EVREN_MAX_IO_MIB: i64 = 2048;
pub const WALL_WRAP_MARGIN_SECS: i64 = 600;
pub const REVIEW_ENV_PREFIXES: [&str; 4] = ["CLAUDE", "GEMINI", "ANTIGRAVITY", "ANTHROPIC"];

/// Python `COPILOT_DENY`: kabuk TÜMDEN kapalı (`shell` her komutu kapsar, ret her izinden önceliklidir; yol kuralı kabuk
/// komutlarına uygulanmadığından `head .env` yasak yolu okurdu).
pub const COPILOT_DENY: [&str; 2] = ["write", "shell"];

/// `COPILOT_DENY` + yerleşik okuma araçlarında yasak yol retleri (`read(desen)`).
pub fn copilot_deny() -> Vec<String> {
    COPILOT_DENY
        .iter()
        .map(|d| d.to_string())
        .chain(FORBIDDEN_PATHS.iter().map(|p| format!("read({p})")))
        .collect()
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

/// bwrap her bağlamada mountinfo'yu yeniden okur (karesel): ölçüm 900 maske ~0,7 sn, 2000 maske ~17 sn.
pub const MASK_MAX: usize = 2000;
/// `mask_jail` hata iletisinin öneki (Python'da bu hatalar `OSError`).
pub const MASK_ERR_PREFIX: &str = "agy kafesi: ";

/// `cwd` altında `FORBIDDEN_PATHS`e uyan (dosyalar, dizinler): gerçek yollar, iç içe olanlar elenmiş (Python
/// `forbidden_mounts`). Eşleşen dizin bütün maskelenir, içine inilmez. Symlink'te bağ adı YA DA hedef adı uyuyorsa hedef
/// maskelenir (hedef `cwd` dışında olsa da). `protect` (agy HOME'u, ikilisi) ile `cwd`yi içeren yol maskelenmez, yoksa koşu
/// başlamazdı. `.git` taranmaz: dal adı "token" geçen ref'ler maskelenince git bozulurdu.
pub fn forbidden_mounts(cwd: &str, protect: &[&str]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let root = PathBuf::from(realpath(cwd));
    let skip: Vec<PathBuf> = protect.iter().map(|x| PathBuf::from(realpath(x))).collect();
    let keep: Vec<&PathBuf> = std::iter::once(&root).chain(&skip).collect();
    let (mut files, mut dirs) = (BTreeSet::new(), BTreeSet::new());
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        // okunamayan dizini aynı kullanıcıyla koşan agy de okuyamaz
        let Ok(entries) =
            std::fs::read_dir(&dir).and_then(|it| it.collect::<std::io::Result<Vec<_>>>())
        else {
            continue;
        };
        for e in entries {
            let (path, name) = (e.path(), e.file_name());
            if skip.contains(&path) || name == ".git" {
                continue;
            }
            let Ok(kind) = e.file_type() else {
                continue;
            };
            let link = kind.is_symlink();
            // kopuk bağ: maskelenecek hedef yok
            let real = if link {
                std::fs::canonicalize(&path).ok()
            } else {
                Some(path.clone())
            };
            let isdir = if link {
                real.as_ref().is_some_and(|r| r.is_dir())
            } else {
                kind.is_dir()
            };
            let forbidden = |n: &OsStr| is_forbidden_name(&n.to_string_lossy());
            let hit = forbidden(&name)
                || (link
                    && real
                        .as_ref()
                        .and_then(|r| r.file_name())
                        .is_some_and(forbidden));
            let kept = real
                .as_ref()
                .is_some_and(|r| keep.iter().any(|k| k.starts_with(r)));
            if hit && !kept {
                if let Some(r) = real.filter(|r| r.exists()) {
                    if isdir {
                        dirs.insert(r);
                    } else {
                        files.insert(r);
                    }
                }
            } else if isdir && !link {
                stack.push(path);
            }
        }
    }
    let covered = |x: &Path| x.ancestors().skip(1).any(|d| dirs.contains(d));
    // Python `sorted(str)`: bayt sırası (`Path` sıralaması bileşen bazlıdır, farklı olur)
    let pick = |set: &BTreeSet<PathBuf>| {
        let mut v: Vec<PathBuf> = set.iter().filter(|x| !covered(x)).cloned().collect();
        v.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
        v
    };
    (pick(&files), pick(&dirs))
}

/// `bwrap_jail` argv'sine yasak yol maskelerini ekler (Python `mask_jail`): dosya -> `/dev/null` (okuma "Permission denied"),
/// dizin -> boş salt okunur tmpfs. Başlatmadan hemen önce çağrılır. SINIRLAR: taramadan sonra oluşan dosya, `cwd` dışındaki
/// yollar (yalnız symlink hedefi kapsanır), sabit bağın uyumsuz adlı kopyası ve git geçmişi maskelenmez. `Err` = maskesiz
/// KOŞULMAZ (`MASK_MAX` aşımı; ayrıca argv `String` olduğundan UTF-8 olmayan yasak yol: Python maskeler, burada koşu hata verir).
pub fn mask_jail(argv: &[String], home: &str, cwd: &str) -> Result<Vec<String>, String> {
    let split = argv
        .iter()
        .position(|a| a == "--")
        .and_then(|i| argv.get(i + 1).map(|bin| (i, bin)));
    let Some((i, bin)) = split else {
        return Err(format!(
            "{MASK_ERR_PREFIX}argv'de `--` yok; maskesiz başlatılmadı"
        ));
    };
    let (files, dirs) = forbidden_mounts(cwd, &[home, bin]);
    let n = files.len() + dirs.len();
    if n > MASK_MAX {
        return Err(format!(
            "{MASK_ERR_PREFIX}{n} yasak yol var, sınır {MASK_MAX}; maskesiz başlatılmadı"
        ));
    }
    let utf8 = |p: PathBuf| {
        p.into_os_string().into_string().map_err(|_| {
            format!(
                "{MASK_ERR_PREFIX}UTF-8 olmayan yasak yol maskelenemiyor; maskesiz başlatılmadı"
            )
        })
    };
    let mut out = argv[..i].to_vec();
    for f in files {
        out.extend([s("--ro-bind"), s("/dev/null"), utf8(f)?]);
    }
    for d in dirs {
        let d = utf8(d)?;
        out.extend([s("--tmpfs"), d.clone(), s("--remount-ro"), d]);
    }
    out.extend_from_slice(&argv[i..]);
    Ok(out)
}

/// Python `os.path.realpath` (katı değil): var olan önek symlink'leri çözülür, kalan bileşenler sözcüksel eklenir.
pub fn realpath(p: &str) -> String {
    use std::path::Component;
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
