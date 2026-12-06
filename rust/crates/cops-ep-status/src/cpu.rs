//! Oturum satırlarının CPU yüzdesi istek DIŞINDA ölçülür: istek son ölçümü kullanır, ölçüm eskidiyse arka planda
//! yenilenir (tek uçuş). Python her istekte 300 ms bekler; burada değer en fazla [`MAX_AGE`] kadar eskidir.
//! İlk istek ve uzun aradan sonraki istek senkron ölçer (uydurma sıfır verilmez). Son ölçümden sonra açılan süreç,
//! bir sonraki yenilemeye dek `0.0` görünür. Boştayken hiçbir şey ölçülmez (zamanlayıcı yok).
use cops_procscan::discovery::sample_cpu;
use cops_procscan::procfs::ProcId;
use cops_procscan::session::Session;
use cops_procscan::Config;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Bundan yeni ölçüm yenilenmez.
const REFRESH_AFTER: Duration = Duration::from_secs(1);
/// Bundan eski ölçüm kullanılmaz: istek yeniden ölçer.
const MAX_AGE: Duration = Duration::from_secs(30);

#[derive(Default)]
struct State {
    values: HashMap<ProcId, f64>,
    measured: Option<Instant>,
    running: bool,
}

#[derive(Default)]
pub(crate) struct CpuCache {
    state: Arc<Mutex<State>>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Arka plan ölçümü bitince (panikte de) `running` iner.
struct Running(Arc<Mutex<State>>);
impl Drop for Running {
    fn drop(&mut self) {
        lock(&self.0).running = false;
    }
}

fn store(m: &Mutex<State>, values: HashMap<ProcId, f64>) {
    let mut s = lock(m);
    s.values = values;
    s.measured = Some(Instant::now());
}

fn fill(sessions: &mut [Session], values: &HashMap<ProcId, f64>) {
    for s in sessions {
        s.cpu = s
            .proc_id
            .and_then(|id| values.get(&id).copied())
            .unwrap_or(0.0);
    }
}

impl CpuCache {
    /// `sessions`in `cpu` alanını doldurur. Yalnız ilk/bayat durumda bloklar.
    pub(crate) fn apply(&self, cfg: &Config, sessions: &mut [Session]) {
        let ids: Vec<ProcId> = sessions.iter().filter_map(|s| s.proc_id).collect();
        let age = lock(&self.state).measured.map(|at| at.elapsed());
        match age {
            Some(age) if age < MAX_AGE => {
                if age >= REFRESH_AFTER {
                    self.refresh(cfg.clone(), ids);
                }
            }
            _ => store(&self.state, sample_cpu(cfg, &ids)),
        }
        fill(sessions, &lock(&self.state).values);
    }

    fn refresh(&self, cfg: Config, ids: Vec<ProcId>) {
        if std::mem::replace(&mut lock(&self.state).running, true) {
            return;
        }
        let guard = Running(self.state.clone());
        // iş parçacığı açılamazsa kapanış düşer ve `guard` bayrağı indirir
        let spawned = std::thread::Builder::new()
            .name("status-cpu".into())
            .spawn(move || store(&guard.0, sample_cpu(&cfg, &ids)));
        if let Err(e) = spawned {
            eprintln!("copsd: /api/status CPU ölçümü başlatılamadı: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn stat(root: &Path, ticks: u64, start: u64) {
        let dir = root.join("7");
        std::fs::create_dir_all(&dir).unwrap();
        let uid = rustix_uid();
        std::fs::write(
            dir.join("status"),
            format!("Uid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
        )
        .unwrap();
        // alanlar: pid (comm) state ppid ... utime(14) stime(15) ... starttime(22)
        let line = format!("7 (x) S 1 0 0 0 0 0 0 0 0 0 {ticks} 0 0 0 0 0 1 0 {start} 0 0\n");
        std::fs::write(dir.join("stat"), line).unwrap();
    }

    fn rustix_uid() -> u32 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata("/proc/self").unwrap().uid()
    }

    fn session(start: u64) -> Session {
        Session {
            pid: 7,
            cpu: 99.0,
            proc_id: Some(ProcId {
                pid: 7,
                start_time: start,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn fresh_value_is_reused_without_blocking() {
        let cache = CpuCache::default();
        let id = ProcId {
            pid: 7,
            start_time: 5,
        };
        store(&cache.state, HashMap::from([(id, 12.5)]));
        let cfg = Config::for_dirs(Path::new("/nonexistent"), Path::new("/nonexistent"));
        // aynı pid, başka başlangıç zamanı = başka süreç
        let mut rows = [session(5), session(6)];
        cache.apply(&cfg, &mut rows);
        assert_eq!((rows[0].cpu, rows[1].cpu), (12.5, 0.0));
        assert!(!lock(&cache.state).running);
    }

    #[test]
    fn first_call_measures_and_stale_value_refreshes_in_background() {
        let dir = tempfile::tempdir().unwrap();
        stat(dir.path(), 100, 5);
        let mut cfg = Config::for_dirs(dir.path(), dir.path());
        cfg.proc_root = dir.path().into();
        let cache = CpuCache::default();
        let mut rows = [session(5)];
        cache.apply(&cfg, &mut rows);
        assert_eq!(rows[0].cpu, 0.0);
        assert!(lock(&cache.state).measured.is_some());

        let id = rows[0].proc_id.unwrap();
        {
            let mut s = lock(&cache.state);
            s.values = HashMap::from([(id, 42.0)]);
            s.measured = Instant::now().checked_sub(REFRESH_AFTER);
        }
        let started = Instant::now();
        cache.apply(&cfg, &mut rows);
        assert!(started.elapsed() < cops_procscan::discovery::CPU_SAMPLE);
        assert_eq!(rows[0].cpu, 42.0);
        for _ in 0..500 {
            if !lock(&cache.state).running {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!lock(&cache.state).running);
        assert_eq!(lock(&cache.state).values.get(&id), Some(&0.0));
    }
}
