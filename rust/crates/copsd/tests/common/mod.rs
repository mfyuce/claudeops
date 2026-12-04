//! İkiliyi başlatan sınamaların ortak yardımcısı. "Porta bağlanılıyor" yetmez: `free_port` ile `bind` arasında portu başka
//! bir sınama kapabilir ve bağlantıyı ONUN süreci tutar; dinleyenin BU süreç olduğu `/proc`tan doğrulanır, değilse yeni port.
use std::io::Read;
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Vekillenen istek 502 alsın diye kapalı üst port: 1 numaralı porta sınama süreçleri bağlanamaz, sonradan kapılmaz.
#[allow(dead_code)]
pub const CLOSED_PORT: u16 = 1;

pub struct Proc(pub Child);

impl Drop for Proc {
    fn drop(&mut self) {
        // Yalnız testin kendi başlattığı copsd çocuğu.
        #[allow(clippy::disallowed_methods)]
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// `cmd(port)` ile başlatır ve süreç dinleyene dek bekler. Seçilen port arada kapılıp süreç çıkarsa yeni portla dener.
pub fn spawn_listening(cmd: impl Fn(u16) -> Command) -> (Proc, u16) {
    let mut last = String::new();
    for _ in 0..3 {
        let port = free_port();
        match try_listen(cmd(port), port) {
            Ok(p) => return (p, port),
            Err(e) => last = e,
        }
    }
    panic!("copsd açılmadı: {last}");
}

/// Süreç dinlemeden çıkarsa `Err` (çıkış durumu + borulanmışsa stderr); yaşadığı hâlde açılmazsa panik.
pub fn try_listen(mut c: Command, port: u16) -> Result<Proc, String> {
    let mut p = Proc(c.stdout(Stdio::null()).spawn().unwrap());
    // stderr boru dolup süreci kilitlemesin: ayrı iş parçacığında okunur
    let mut err = p.0.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = pipe.read_to_string(&mut s);
            s
        })
    });
    let t = Instant::now();
    loop {
        let up = listens(p.0.id(), port);
        if let Some(st) = p.0.try_wait().unwrap() {
            let err = err.take().and_then(|h| h.join().ok()).unwrap_or_default();
            return Err(format!("{st}: {err}"));
        }
        if up {
            return Ok(p);
        }
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "copsd 60 sn içinde dinlemedi"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `127.0.0.1:port`u dinleyen soket `pid`in açık dosyalarından biri mi (`/proc/net/tcp`: durum `0A` = LISTEN).
pub fn listens(pid: u32, port: u16) -> bool {
    let table = std::fs::read_to_string("/proc/net/tcp").unwrap();
    let local = format!(":{port:04X}");
    let sockets: Vec<String> = table
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() > 9 && f[1].ends_with(&local) && f[3] == "0A")
                .then(|| format!("socket:[{}]", f[9]))
        })
        .collect();
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    fds.flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .any(|l| sockets.iter().any(|s| l.as_os_str() == s.as_str()))
}
