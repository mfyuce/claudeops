//! copsd ikilisi: bkz. kütüphane belgesi (`lib.rs`).
use std::process::ExitCode;

fn main() -> std::io::Result<ExitCode> {
    // `--help`/`--version` ve PATH temizliği: tokio iş parçacıklarından ÖNCE
    if let Some(code) = copsd::process_prelude("copsd", &format!("copsd {}", copsd::GIT_SHA)) {
        return Ok(code);
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(copsd::run())?;
    Ok(ExitCode::SUCCESS)
}
