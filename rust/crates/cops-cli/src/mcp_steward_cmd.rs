//! `cops mcp-steward [--port N] [--steward SID]` (Python `commands/mcp_steward.py` `register/run/run_server`): değnekçi beyninin
//! MCP stdio sunucusu. Protokol döngüsü ve 19 araç `cops_steward_engine::mcpsteward` (parite orada); bu dosya yalnız komutu
//! bağlar: argüman ayrıştırma, gerçek [`Panel`] (`panel_api`, yalnız 127.0.0.1, token YALNIZ `web.token` dosyasından, argv'ye
//! girmez), beyin nabzı (`brainws::touch_brain_mcp`) ve stderr günlüğü. Anahtar KAPALI: `route` bunu `Route::McpSteward` yapar
//! ama canlı beyin hâlâ `py/cops mcp-steward`i çağırır (`mcpsteward::default_spec`); komutu Rust'a çevirmek copsdev'in spec kararı.
//!
//! Python'a devir YALNIZ başlamadan önce: `=` biçimli/kısaltılmış/yinelenen seçenek, `-` ile başlayan değer, fazla konumsal,
//! geçersiz port/kimlik (kullanım ve hata metni argparse'ın). Başladıktan sonra devir olamaz (stdout'a bayt gitti): panel
//! hataları `ApiError` metniyle araç sonucuna yazılır. Bilinçli sapma: `panel_api::call`ın "Python farklı sonuçlanabilir" (`Err`)
//! dalları burada `bad response from claudeops panel: <neden>` metnine çevrilir (Python metni taşınamaz).

use crate::panel_api::{self, Api};
use crate::pyenv::{join, Roots};
use cops_state::steward_settings::valid_steward_id;
use cops_steward_engine::{brainws, mcpsteward};
use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

pub const DEFAULT_PORT: u16 = mcpsteward::DEFAULT_PORT;
/// py `mcp_queue._api` varsayılan `timeout`.
pub const API_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpArgs {
    pub port: u16,
    pub steward: String,
}

/// `args`: `mcp-steward`dan SONRAKİ argümanlar. `None` = Python'a devret.
pub fn parse(args: &[String]) -> Option<McpArgs> {
    let (mut port, mut steward): (Option<u16>, Option<String>) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next()?;
        if v.is_empty() || v.starts_with('-') {
            return None;
        }
        match a.as_str() {
            "--port" if port.is_none() => {
                if !v.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let n: u32 = v.parse().ok()?;
                if !(1..=65535).contains(&n) {
                    return None;
                }
                port = Some(u16::try_from(n).ok()?);
            }
            "--steward" if steward.is_none() => {
                if !valid_steward_id(v) {
                    return None;
                }
                steward = Some(v.clone());
            }
            _ => return None,
        }
    }
    Some(McpArgs {
        port: port.unwrap_or(DEFAULT_PORT),
        steward: steward.unwrap_or_else(|| "default".into()),
    })
}

/// Gerçek panel istemcisi (py `mcp_queue._api`): GET `panel_api::call`, yazanlar `call_once` (istek gittikten sonra yeniden yok).
pub struct RealPanel {
    pub port: u16,
    pub token_file: String,
    pub timeout: Duration,
}

impl mcpsteward::Panel for RealPanel {
    fn api(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        let tf = Path::new(&self.token_file);
        let r = if method == "GET" {
            panel_api::call(
                self.port,
                tf,
                &self.token_file,
                method,
                path,
                body,
                self.timeout,
            )
        } else {
            panel_api::call_once(
                self.port,
                tf,
                &self.token_file,
                method,
                path,
                body,
                self.timeout,
            )
        };
        match r {
            Ok(Api::Reply(j)) => serde_json::from_str(&j.to_compact())
                .map_err(|e| format!("bad response from claudeops panel: {e}")),
            Ok(Api::Err(m)) => Err(m),
            Err(why) => Err(format!("bad response from claudeops panel: {why}")),
        }
    }
}

/// Çalıştırma bağlamı (test: sahte panel + geçici dizin; üretim: `Roots` + gerçek stdio).
pub struct Cfg<'a> {
    pub args: &'a McpArgs,
    /// `paths.CLAUDEOPS_DIR`
    pub claudeops_dir: &'a str,
    /// `COPS_NAME` (boş = yok).
    pub cops_name: Option<String>,
    pub pid: u32,
}

/// `steward/` kök dizini altında kimliğin `brain_mcp.json` yolu ve kök dizini (py `steward.paths_for(sid)` + `brain_mcp_path`).
fn brain_files(claudeops_dir: &str, sid: &str) -> Option<(String, String)> {
    let base = join(claudeops_dir, "steward");
    let p = cops_steward_core::identity::paths_for(&base, Some(sid)).ok()?;
    let file = cops_steward_core::gates::brain_mcp_path(&p);
    Some((p.root, file))
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// py `run_server`: stdin kapanana dek. `0` = temiz çıkış.
pub fn run_with<R: BufRead, W: Write, E: Write>(
    cfg: &Cfg,
    panel: &mut dyn mcpsteward::Panel,
    input: R,
    out: &mut W,
    err: &mut E,
) -> i32 {
    let _ = writeln!(
        err,
        "{} starting (pid={}), backing panel at 127.0.0.1:{}",
        mcpsteward::SERVER_NAME,
        cfg.pid,
        cfg.args.port
    );
    let files = brain_files(cfg.claudeops_dir, &cfg.args.steward);
    let mut touch = |kind: &str| {
        if let Some((root, file)) = &files {
            brainws::touch_brain_mcp(Path::new(root), Path::new(file), kind, now());
        }
    };
    let res = {
        let mut log = |m: &str| {
            let _ = writeln!(err, "{m}");
        };
        mcpsteward::run_server(
            input,
            out,
            &cfg.args.steward,
            cfg.cops_name.as_deref(),
            panel,
            &mut touch,
            &mut log,
        )
    };
    match res {
        Ok(()) => {
            let _ = writeln!(err, "stdin closed, exiting");
            0
        }
        Err(e) => {
            let _ = writeln!(err, "{}: {e}", mcpsteward::SERVER_NAME);
            1
        }
    }
}

/// Gerçek stdio ile çalıştır (`main.rs`). Kökler mutlak olmalı; değilse `None` = Python'a devret (hiçbir şey yazılmadı).
pub fn run(args: &McpArgs, roots: &Roots) -> Option<i32> {
    roots.check_absolute().ok()?;
    let cops_name = std::env::var("COPS_NAME").ok().filter(|s| !s.is_empty());
    let cfg = Cfg {
        args,
        claudeops_dir: &roots.claudeops_dir,
        cops_name,
        pid: std::process::id(),
    };
    let mut panel = RealPanel {
        port: args.port,
        token_file: join(&roots.claudeops_dir, "web.token"),
        timeout: API_TIMEOUT,
    };
    let stdin = std::io::stdin();
    let (stdout, stderr) = (std::io::stdout(), std::io::stderr());
    let (mut o, mut e) = (stdout.lock(), stderr.lock());
    Some(run_with(&cfg, &mut panel, stdin.lock(), &mut o, &mut e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Option<McpArgs> {
        parse(&v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn parsing() {
        assert_eq!(
            p(&[]),
            Some(McpArgs {
                port: 8765,
                steward: "default".into()
            })
        );
        assert_eq!(
            p(&["--port", "9000", "--steward", "iso"]).unwrap().port,
            9000
        );
        assert_eq!(p(&["--steward", "iso"]).unwrap().steward, "iso");
        for bad in [
            &["--port"][..],
            &["--port", "0"],
            &["--port", "65536"],
            &["--port", "-1"],
            &["--port", "+5"],
            &["--port=9000"],
            &["--po", "9"],
            &["--port", "1", "--port", "2"],
            &["--steward", "Bad"],
            &["--steward", "-s"],
            &["x"],
            &["--port", "٣"],
        ] {
            assert_eq!(p(bad), None, "{bad:?}");
        }
    }
}
