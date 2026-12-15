//! C8d dilim 40: `ProcFsTree` (gerçek `cops-procscan::ProcFs`) SAHTE `/proc` kökünde: yalnız DOĞRUDAN çocuklar, başka kullanıcının
//! süreci görünmez, `create_time` = `btime + starttime / CLK_TCK`, uzun `comm` cmdline ile tamamlanır.
use cops_steward_engine::tickside::{bg_shells, ProcFsTree, ProcTree};
use std::path::Path;

fn proc(root: &Path, pid: u32, comm: &str, ppid: u32, start: u64, uid: u32, argv: &[&str]) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("status"),
        format!("Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
    )
    .unwrap();
    std::fs::write(
        d.join("stat"),
        format!("{pid} ({comm}) S {ppid} 1 1 0 -1 0 0 0 0 0 30 40 0 0 20 0 1 0 {start} 0 0"),
    )
    .unwrap();
    let mut raw: Vec<u8> = Vec::new();
    for a in argv {
        raw.extend_from_slice(a.as_bytes());
        raw.push(0);
    }
    std::fs::write(d.join("cmdline"), raw).unwrap();
}

#[test]
fn procfs_tree_lists_own_direct_children() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    std::fs::write(r.join("stat"), "cpu  1 2 3\nbtime 1700000000\n").unwrap();
    let snap = "source /h/.claude/shell-snapshots/s.sh && eval 'sleep 1'";
    proc(r, 100, "claude", 1, 10, 1000, &["claude"]);
    proc(r, 101, "bash", 100, 500, 1000, &["bash", "-c", snap]);
    proc(r, 102, "node", 100, 600, 1000, &["node", "mcp.js"]);
    proc(r, 103, "bash", 100, 700, 2000, &["bash", "-c", snap]); // başka kullanıcı: görünmez
    proc(
        r,
        104,
        "a-very-long-she",
        100,
        800,
        1000,
        &["/usr/bin/a-very-long-shell", "-c", snap],
    );
    proc(r, 105, "bash", 101, 900, 1000, &["bash", "-c", snap]); // torun: doğrudan çocuk DEĞİL
    proc(r, 200, "bash", 1, 50, 1000, &["bash", "-c", snap]);
    let mut t = ProcFsTree::new(r, 1000, 100);
    let kids = t.children(100).unwrap();
    let names: Vec<_> = kids.iter().map(|k| k.name.clone().unwrap()).collect();
    assert_eq!(names, ["bash", "node", "a-very-long-shell"]);
    assert_eq!(kids[0].create_time, Some(1700000005.0));
    assert_eq!(kids[0].argv.as_ref().unwrap()[2], snap);
    assert!(t.children(999).unwrap().is_empty());
    // bg_shells: yalnız `bash` (shell-snapshots) bulunur; `a-very-long-shell` SHELL_COMMS'ta değil
    assert_eq!(
        bg_shells(&mut t, 100, 1700000100.0),
        vec![("sleep 1".to_string(), 95.0)]
    );
    // kök okunamıyorsa Err -> bg_shells boş
    let mut gone = ProcFsTree::new(&r.join("yok"), 1000, 100);
    assert!(gone.children(100).is_err());
    assert!(bg_shells(&mut gone, 100, 0.0).is_empty());
}
