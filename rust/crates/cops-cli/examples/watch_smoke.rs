//! Yalnız test düzeneği: `cops watch` Rust `run`ını doğrudan çağırır (Route::Watch bağı copsdev'in). Kullanım:
//! `watch_smoke <claudeops_dir> <port> <hedef> [seçenekler...]`.
use cops_cli::watch::cmd::{parse_watch, run, Parsed};
use std::ffi::OsString;

fn main() {
    let a: Vec<OsString> = std::env::args_os().skip(1).collect();
    let dir = a[0].to_string_lossy().to_string();
    let rest: Vec<OsString> = a[1..].to_vec();
    match parse_watch(&rest) {
        Parsed::Watch(w) => std::process::exit(run(&w, &dir)),
        Parsed::Delegate(why) => {
            eprintln!("devredilir: {why}");
            std::process::exit(64);
        }
    }
}
