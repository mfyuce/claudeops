//! Canlı geçiş testleri için varsayılan koruması: boş geçici HOME, yani hiçbir dosya geri yazılmaz.

use cops_providers::claude_defaults::{preserved, Preserved};
use cops_providers::probe::Paths;
use cops_providers::tui::Pane;

pub fn guarded<T>(pane: &dyn Pane, run: impl FnOnce(&Preserved<'_>) -> T) -> T {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().to_str().unwrap().to_string();
    let paths = Paths {
        claudeops_dir: format!("{home}/.claude/claudeops"),
        repo_dir: String::new(),
        home: home.clone(),
    };
    let out = run(&preserved(pane, &paths));
    std::fs::remove_dir_all(home).ok();
    out
}
