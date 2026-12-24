//! Ölçüm aracı (salt okur): /proc taramalarının bedeli (süre + okuma sistem çağrısı). `cargo run --release -p cops-procscan --example scan_bench`
use cops_procscan::mirrors::running_mirrors;
use cops_procscan::procfs::ProcFs;
use cops_procscan::{find_sessions, Config, CpuMode};
use std::time::Instant;

fn syscr() -> u64 {
    std::fs::read_to_string("/proc/self/io")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("syscr: ")?.trim().parse().ok())
        .unwrap()
}

fn measure<R>(label: &str, n: u32, f: impl Fn() -> R) {
    f();
    let (s0, t0) = (syscr(), Instant::now());
    for _ in 0..n {
        std::hint::black_box(f());
    }
    let el = t0.elapsed();
    println!(
        "{label:34} {:8.2} ms/çağrı  {:7} read/çağrı",
        el.as_secs_f64() * 1000.0 / f64::from(n),
        (syscr() - s0) / u64::from(n)
    );
}

fn main() {
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    let cfg = Config::for_dirs(&home, &home.join(".claude/claudeops"));
    let pf = ProcFs::new(&cfg.proc_root, cfg.uid);
    measure("own_processes (status+stat)", 10, || pf.own_processes().len());
    measure("own_processes + cmdline hepsi", 10, || {
        pf.own_processes().iter().map(|p| p.cmdline().len()).sum::<usize>()
    });
    measure("running_mirrors", 10, || running_mirrors(&cfg).len());
    measure("ÖNCE: find_sessions + gnome taraması", 10, || {
        let n = find_sessions(&cfg, CpuMode::Skip).sessions.len();
        let g = pf
            .own_processes()
            .iter()
            .find(|p| p.cmdline().iter().any(|a| a.contains("gnome-terminal-server")))
            .map(|p| p.pid());
        (n, g)
    });
    measure("SONRA: find_sessions (gnome dahil)", 10, || {
        let s = find_sessions(&cfg, CpuMode::Skip);
        (s.sessions.len(), s.gnome_terminal)
    });
    let cache = cops_procscan::ScanCache::default();
    measure("SONRA+önbellek: find_sessions_cached", 10, || {
        let s = cops_procscan::find_sessions_cached(&cfg, CpuMode::Skip, Some(&cache));
        (s.sessions.len(), s.gnome_terminal)
    });
    measure("find_sessions(Skip)", 10, || {
        find_sessions(&cfg, CpuMode::Skip).sessions.len()
    });
}
