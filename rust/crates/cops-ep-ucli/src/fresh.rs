//! `GET /api/ucli/freshness` ve `GET /api/uzakgoz/freshness` (`py/claudeops/ucli_freshness.py`): `bin/<ad>` kaynak depodan
//! gerideyse uyarı. Saf: dosya/ortam/`git` olguları [`UcliEnv`]den.

use crate::{obj, ok_reply, Ctx, Reply, UcliEnv};
use cops_state::pycompat::strip;
use cops_state::Json;

/// `freshness(bin_path, src_dir, label, installer)`.
fn freshness(
    env: &dyn UcliEnv,
    bin_var: &str,
    src_var: &str,
    default_bin: &str,
    default_src: &str,
    label: &str,
    installer: &str,
) -> Result<Json, crate::Raised> {
    let bin_path = env
        .env_var(bin_var)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default_bin.to_string());
    let src = env
        .env_var(src_var)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default_src.to_string());
    let mut built = String::new();
    if let Some(text) = env.read_info(&format!("{bin_path}.info"))? {
        // `ln.strip()`; `k, sep, v = partition("=")`; son değer kazanır (sözlük)
        for ln in text.lines() {
            let ln = strip(ln);
            if let Some((k, v)) = ln.split_once('=') {
                if !strip(k).is_empty() && strip(k) == "source_git" {
                    built = strip(v).to_string();
                }
            }
        }
    }
    if built == "-" {
        built = String::new();
    }
    let build = |behind: Json, head: &str, message: String, stale: bool| {
        obj(vec![
            ("ok", Json::Bool(true)),
            ("stale", Json::Bool(stale)),
            ("behind", behind),
            ("built", Json::from(built.clone())),
            ("head", Json::from(head)),
            ("message", Json::from(message)),
        ])
    };
    if built.is_empty() {
        return Ok(build(
            Json::Int(0),
            "",
            format!("bin/{label}.info yok ya da source_git yok: ikili kaynaktan ayrisik olabilir ({installer})"),
            false,
        ));
    }
    if src.is_empty() || !env.is_dir(&src) {
        return Ok(build(Json::Int(0), "", String::new(), false));
    }
    let head = env
        .git(&src, &["rev-parse", "--short", "HEAD"])
        .unwrap_or_default();
    if head.is_empty() || head == built {
        return Ok(build(Json::Int(0), &head, String::new(), false));
    }
    let n = env
        .git(&src, &["rev-list", "--count", &format!("{built}..HEAD")])
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0".into());
    let behind = cops_state::pycompat::parse_int(&n).map_or(Json::Int(0), |p| p.to_json());
    let positive = match &behind {
        Json::Int(i) => *i > 0,
        Json::BigInt(s) => !s.starts_with('-'),
        _ => false,
    };
    if positive {
        let shown = match &behind {
            Json::Int(i) => i.to_string(),
            Json::BigInt(s) => s.clone(),
            _ => String::new(),
        };
        return Ok(build(
            behind,
            &head,
            format!(
                "bin/{label} {shown} commit geride (derlenen {built}, HEAD {head}): {installer}"
            ),
            true,
        ));
    }
    Ok(build(behind, &head, String::new(), false))
}

/// `GET /api/ucli/freshness`.
pub fn plan_freshness(ctx: &Ctx<'_>) -> Reply {
    let env = ctx.env;
    let bin = format!("{}/ucli", env.bin_dir());
    let src = format!("{}/work/projects/tmp/unified-cli", env.home_dir());
    match freshness(
        env,
        "UCLI_BIN",
        "UNIFIED_CLI_DIR",
        &bin,
        &src,
        "ucli",
        "scripts/install-ucli.sh release --build",
    ) {
        Ok(b) => ok_reply(b),
        Err(r) => crate::raised(r),
    }
}

/// `GET /api/uzakgoz/freshness`.
pub fn plan_uzakgoz_freshness(ctx: &Ctx<'_>) -> Reply {
    let env = ctx.env;
    let bin = format!("{}/uzakgoz", env.bin_dir());
    let src = format!("{}/work/projects/tmp/uzakgoz", env.home_dir());
    match freshness(
        env,
        "UZAKGOZ_BIN",
        "UZAKGOZ_DIR",
        &bin,
        &src,
        "uzakgoz",
        "scripts/install-uzakgoz.sh --build",
    ) {
        Ok(b) => ok_reply(b),
        Err(r) => crate::raised(r),
    }
}
