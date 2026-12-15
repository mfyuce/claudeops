//! `cops-rs`: claudeops CLI'ın Rust ikilisi (strangler, docs/rs-cli.md).
//!
//! Rust'ın işlediği komutlar: `front status|on|off` ([`front`]), `list`/`ls` ([`list`]), `self` ([`selfcmd`]) ve
//! [`Simple`]deki salt okurlar. Geri kalan her
//! şey (bilinmeyen komut, `--version`, `-h`, Rust'ın taklit etmediği argüman biçimleri ve şüpheli tarama) [`delegate`] ile Python `py/cops`a AYNEN devredilir.

// Ders H5: üretim yolunda panik yok (testler hariç).
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod argp;
pub mod cache_cmd;
pub mod chat_mirror_cmd;
pub mod cleanup_backups_cmd;
pub mod config_cmd;
pub mod db_cmd;
pub mod delegate;
pub mod front;
pub mod label_cmd;
pub mod label_write_cmd;
pub mod list;
pub mod mcp_steward_cmd;
pub mod memory_backup_cmd;
pub mod panel_api;
pub mod periodic_cmd;
pub mod pyenv;
pub mod routing_cmd;
pub mod selfcmd;
pub mod steward_cmd;
pub mod steward_cmd_answer;
pub mod steward_cmd_b;
pub mod steward_cmd_cards;
pub mod steward_cmd_config;
pub mod steward_cmd_e;
pub mod steward_cmd_e2;
pub mod steward_cmd_e3;
pub mod steward_cmd_idea;
pub mod steward_cmd_ident;
pub mod steward_cmd_import;
pub mod steward_cmd_jobs;
pub mod steward_cmd_kinds;
pub mod steward_cmd_owned;
pub mod steward_cmd_panelcli;
pub mod steward_cmd_panic;
pub mod steward_cmd_quota;
pub mod steward_cmd_set;
pub mod steward_cmd_review;
pub mod steward_cmd_toggle;
pub mod steward_cmd_up;
pub mod stuck_cmd;
pub mod token_cmd;
pub mod ucli_cost_cmd;
pub mod ucli_push_cmd;
pub mod usage_cmd;
pub mod watch;

use std::ffi::OsString;

/// Yönlendirme kararı.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// `front ...`
    Front(argp::FrontArgs),
    /// `list ...` / `ls ...` (taramaya göre yine devredilebilir)
    List(argp::ListArgs),
    /// `self`
    SelfCmd,
    /// `chat-mirror <uzak>` (yalnız Rust'ta)
    ChatMirror(String),
    /// CLI-1 salt okur komutlar (docs/rust-cli-inventory.md); koşucu `main.rs`. Rust "devret" derse Python'a gider.
    Simple(Simple),
    /// `watch ...` (CLI-3 `cops watch`; yalnız `front_cli_watch` dosyası varsa Rust koşar, yoksa `main.rs` Python'a devreder)
    Watch(watch::cmd::WatchArgs),
    /// `mcp-steward [--port N] [--steward SID]`: stdio MCP sunucusu (akışlı; `Simple` gibi tamponlanmaz)
    McpSteward(mcp_steward_cmd::McpArgs),
    /// Python'a (neden tanı içindir)
    Delegate(&'static str),
}

/// CLI-1 komutları (yalnız tam bilinen argüman biçimi; gerisi Python'a).
#[derive(Debug, Clone, PartialEq)]
pub enum Simple {
    /// `config`
    Config,
    /// `cache [--days N] [--top K] [--ttl SEC] [--project T] [--exclude-remote]`
    Cache(cache_cmd::CacheArgs),
    /// `usage [ad...] [--json] [--top N]` (yalnız varsayılan kip)
    Usage(usage_cmd::UsageArgs),
    /// `ucli-cost [--json] [--window DK] [--by-session]`
    UcliCost(ucli_cost_cmd::CostArgs),
    /// `routing show`
    RoutingShow,
    /// `stuck [--no-cpu] [--base AD]` (yalnız listeleme; `--recover` Python'da)
    Stuck(stuck_cmd::StuckArgs),
    /// `db [status]`, `db export [--out ABS]`
    Db(db_cmd::DbArgs),
    /// `periodic handover|handback|owners|rust-run` (C7; yalnız Rust'ta)
    Periodic(periodic_cmd::PeriodicArgs),
    /// `memory-backup [--apply] [--dry-run] [--only AD,AD]` (CLI-4; `--mark-public`/`--legacy-repo` Python'da)
    MemoryBackup(memory_backup_cmd::MbArgs),
    /// `cleanup-backups [--keep N]` (CLI-4; yalnız dry-run, `--apply` Python'da); değer = keep
    CleanupBackups(i64),
    /// `label`, `label NAME`, `label --find X`, `label defs` (CLI-2; yazan kipler Python'da)
    Label(label_cmd::LabelArgs),
    /// `label NAME +x -y`, `label defs add|rm ...` (CLI-2; yerel `labels.json` yazar, panele istek yok)
    LabelWrite(label_write_cmd::WriteArgs),
    /// `steward questions|ideas|log|persona|dry-report` (CLI-2 dilim A; yazan/kimlikli kipler Python'da)
    Steward(steward_cmd::StewardArgs, Option<String>),
    /// `ucli-push HOST --session S [--dir D] [--filename F] [--binary B] [--port N] [--dry-run]` (CLI-2; ağ: yalnız 127.0.0.1)
    UcliPush(ucli_push_cmd::PushArgs),
    /// `token rotate [--apply] [--show-address]`, `token redact LOG...` (TBD#510 a; yalnız Rust'ta)
    Token(token_cmd::TokenArgs),
}

/// `args`: program adından SONRAKİ argümanlar.
pub fn route(args: &[OsString]) -> Route {
    match args.first().and_then(|a| a.to_str()) {
        Some("front") => match argp::parse_front(&args[1..]) {
            argp::Parsed::Front(f) => Route::Front(f),
            argp::Parsed::Delegate(why) => Route::Delegate(why),
        },
        Some("list" | "ls") => match argp::parse_list(&args[1..]) {
            Ok(a) => Route::List(a),
            Err(why) => Route::Delegate(why),
        },
        // bash `cmd_self` yalnız $1'e bakar: fazladan argüman yok sayılır.
        Some("self") => Route::SelfCmd,
        Some("watch") => match watch::cmd::parse_watch(&args[1..]) {
            watch::cmd::Parsed::Watch(w) => Route::Watch(w),
            watch::cmd::Parsed::Delegate(why) => Route::Delegate(why),
        },
        Some("chat-mirror") => match args[1..] {
            [ref remote] if remote.to_str().is_some_and(|r| r.contains(':')) => {
                Route::ChatMirror(remote.to_string_lossy().into_owned())
            }
            _ => Route::Delegate("chat-mirror: tek argüman (rclone uzak kökü) gerekir"),
        },
        Some("cache") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| cache_cmd::parse(&v)) {
                Some(c) => Route::Simple(Simple::Cache(c)),
                None => Route::Delegate("cache: Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("usage") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| usage_cmd::parse(&v)) {
                Some(u) => Route::Simple(Simple::Usage(u)),
                None => Route::Delegate("usage: Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("ucli-cost") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| ucli_cost_cmd::parse(&v)) {
                Some(c) => Route::Simple(Simple::UcliCost(c)),
                None => Route::Delegate("ucli-cost: Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("db") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| db_cmd::parse(&v)) {
                Some(d) => Route::Simple(Simple::Db(d)),
                None => Route::Delegate("db: Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("stuck") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| stuck_cmd::parse(&v)) {
                Some(a) => Route::Simple(Simple::Stuck(a)),
                None => Route::Delegate("stuck: --recover ya da Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("periodic") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| periodic_cmd::parse(&v)) {
                Some(p) => Route::Simple(Simple::Periodic(p)),
                None => Route::Delegate("periodic: Python alt komutu"),
            }
        }
        Some("memory-backup") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| memory_backup_cmd::parse(&v)) {
                Some(m) => Route::Simple(Simple::MemoryBackup(m)),
                None => Route::Delegate(
                    "memory-backup: Python kipi ya da Rust'un bilmediği argüman biçimi",
                ),
            }
        }
        Some("cleanup-backups") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| cleanup_backups_cmd::parse(&v)) {
                Some(k) => Route::Simple(Simple::CleanupBackups(k)),
                None => Route::Delegate(
                    "cleanup-backups: --apply ya da Rust'un bilmediği argüman biçimi",
                ),
            }
        }
        Some("label") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.as_ref().and_then(|v| label_cmd::parse(v)) {
                Some(l) => Route::Simple(Simple::Label(l)),
                None => match strs.and_then(|v| label_write_cmd::parse(&v)) {
                    Some(w) => Route::Simple(Simple::LabelWrite(w)),
                    None => Route::Delegate("label: Rust'un bilmediği argüman biçimi"),
                },
            }
        }
        Some("steward") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| steward_cmd::parse_sid(&v)) {
                Some((s, sid)) => Route::Simple(Simple::Steward(s, sid)),
                None => Route::Delegate("steward: Rust'un bilmediği alt komut/argüman biçimi"),
            }
        }
        Some("ucli-push") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| ucli_push_cmd::parse(&v)) {
                Some(p) => Route::Simple(Simple::UcliPush(p)),
                None => Route::Delegate("ucli-push: Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("token") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| token_cmd::parse(&v)) {
                Some(t) => Route::Simple(Simple::Token(t)),
                None => Route::Delegate("token: Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("mcp-steward") => {
            let strs: Option<Vec<String>> = args[1..]
                .iter()
                .map(|a| a.to_str().map(str::to_string))
                .collect();
            match strs.and_then(|v| mcp_steward_cmd::parse(&v)) {
                Some(m) => Route::McpSteward(m),
                None => Route::Delegate("mcp-steward: Rust'un bilmediği argüman biçimi"),
            }
        }
        Some("routing") if args.len() == 2 && args[1] == "show" => {
            Route::Simple(Simple::RoutingShow)
        }
        Some("config") if args.len() == 1 => Route::Simple(Simple::Config),
        _ => Route::Delegate("Rust'ta yok"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(v: &[&str]) -> Route {
        route(&v.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn routing() {
        assert!(matches!(r(&["front", "status"]), Route::Front(_)));
        assert_eq!(r(&["self", "x"]), Route::SelfCmd);
        assert_eq!(r(&["chat-mirror", "g:m"]), Route::ChatMirror("g:m".into()));
        assert!(matches!(r(&["chat-mirror", "/yol"]), Route::Delegate(_)));
        assert_eq!(r(&["config"]), Route::Simple(Simple::Config));
        assert!(matches!(
            r(&["usage", "a", "--json"]),
            Route::Simple(Simple::Usage(_))
        ));
        assert!(matches!(r(&["usage", "--day"]), Route::Delegate(_)));
        assert!(matches!(
            r(&["token", "rotate", "--apply"]),
            Route::Simple(Simple::Token(_))
        ));
        assert!(matches!(r(&["token", "rotate", "--x"]), Route::Delegate(_)));
        assert!(matches!(r(&["stuck"]), Route::Simple(Simple::Stuck(_))));
        assert!(matches!(r(&["stuck", "--recover"]), Route::Delegate(_)));
        assert!(matches!(
            r(&["memory-backup", "--apply"]),
            Route::Simple(Simple::MemoryBackup(_))
        ));
        assert!(matches!(
            r(&["memory-backup", "--mark-public", "x"]),
            Route::Delegate(_)
        ));
        assert!(matches!(r(&["memory-backup", "-h"]), Route::Delegate(_)));
        assert!(matches!(
            r(&["cleanup-backups", "--keep=2"]),
            Route::Simple(Simple::CleanupBackups(2))
        ));
        assert!(matches!(
            r(&["steward", "questions", "--all"]),
            Route::Simple(Simple::Steward(_, None))
        ));
        assert!(matches!(
            r(&["steward", "-s", "iso", "questions"]),
            Route::Simple(Simple::Steward(_, Some(_)))
        ));
        assert!(matches!(
            r(&["steward", "-s", "Bad", "questions"]),
            Route::Delegate(_)
        ));
        assert!(matches!(r(&["steward"]), Route::Delegate(_)));
        assert!(matches!(
            r(&["steward", "answer", "q", "x"]),
            Route::Delegate(_)
        ));
        assert!(matches!(
            r(&["cleanup-backups", "--apply"]),
            Route::Delegate(_)
        ));
        assert!(matches!(r(&["label"]), Route::Simple(Simple::Label(_))));
        assert!(matches!(
            r(&["label", "x", "+y"]),
            Route::Simple(Simple::LabelWrite(_))
        ));
        assert!(matches!(r(&["label", "x", "y"]), Route::Delegate(_)));
        assert!(matches!(r(&["list"]), Route::List(_)));
        assert!(matches!(r(&["ls", "--json"]), Route::List(a) if a.json));
        for v in [
            &[][..],
            &["list", "-h"],
            &["ls", "x"],
            &["List"],
            &["config", "-h"],
            &["config", "x"],
            &["--version"],
            &["-h"],
            &["front"],
            &["Front", "status"],
            &["--", "front", "status"],
        ] {
            assert!(matches!(r(v), Route::Delegate(_)), "{v:?}");
        }
    }
}
