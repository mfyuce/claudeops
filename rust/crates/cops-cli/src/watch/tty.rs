//! `watch.py` `Keys`: stdin'i cbreak'e alır (yankı kapalı, ISIG açık), `set_passthrough` ham geçiş kipi, `poll` bloklamadan
//! okur ve UTF-8'i artımlı çözer (yarım karakter atılmaz, geçersiz bayt düşer). TTY değilse hiçbir şey yapmaz.
//! Python ile birebir (tests/watch_tty_parity.rs, gerçek pty).
use std::os::fd::RawFd;

/// Artımlı UTF-8 çözücü (`codecs.getincrementaldecoder("utf-8")(errors="ignore")`).
#[derive(Default)]
pub struct Utf8Ignore {
    pending: Vec<u8>,
}

impl Utf8Ignore {
    pub fn decode(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        let mut start = 0;
        loop {
            match std::str::from_utf8(&self.pending[start..]) {
                Ok(s) => {
                    out.push_str(s);
                    start = self.pending.len();
                    break;
                }
                Err(e) => {
                    let ok = start + e.valid_up_to();
                    if let Ok(s) = std::str::from_utf8(&self.pending[start..ok]) {
                        out.push_str(s);
                    }
                    match e.error_len() {
                        Some(n) => start = ok + n, // geçersiz bayt(lar): at
                        None => {
                            start = ok; // eksik kuyruk: sonraki okumayı bekle
                            break;
                        }
                    }
                }
            }
        }
        self.pending.drain(..start);
        out
    }
}

pub struct Keys {
    fd: Option<RawFd>,
    saved: Option<libc::termios>,
    cbreak: Option<libc::termios>,
    decoder: Utf8Ignore,
}

fn getattr(fd: RawFd) -> Option<libc::termios> {
    // SAFETY: sıfırlı termios yazılacak bir yapıdır; tcgetattr yalnız onu doldurur.
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: geçerli işaretçi, fd'yi çağıran verir.
    (unsafe { libc::tcgetattr(fd, &mut t) } == 0).then_some(t)
}

fn setattr(fd: RawFd, when: libc::c_int, t: &libc::termios) -> bool {
    // SAFETY: `t` geçerli bir termios.
    unsafe { libc::tcsetattr(fd, when, t) == 0 }
}

impl Keys {
    /// `__enter__`: `fd` bir TTY ise cbreak'e geçer; değilse (ya da hata olursa) etkisizdir.
    pub fn enter(fd: RawFd) -> Self {
        let mut k = Keys {
            fd: None,
            saved: None,
            cbreak: None,
            decoder: Utf8Ignore::default(),
        };
        // SAFETY: isatty yan etkisiz.
        if unsafe { libc::isatty(fd) } != 1 {
            return k;
        }
        let Some(saved) = getattr(fd) else { return k };
        // tty.setcbreak: ECHO ve ICANON kapalı, VMIN=1, VTIME=0, TCSAFLUSH.
        let mut cb = saved;
        cb.c_lflag &= !(libc::ECHO | libc::ICANON);
        cb.c_cc[libc::VMIN] = 1;
        cb.c_cc[libc::VTIME] = 0;
        if !setattr(fd, libc::TCSAFLUSH, &cb) {
            return k;
        }
        let Some(now) = getattr(fd) else { return k };
        k.fd = Some(fd);
        k.saved = Some(saved);
        k.cbreak = Some(now);
        k
    }

    pub fn active(&self) -> bool {
        self.fd.is_some()
    }

    /// Ham geçiş: sürücünün tuş yorumlarını (sinyaller, IXON/IXOFF, CR dönüşümü, IEXTEN) kapatır; `false` cbreak'e döner.
    pub fn set_passthrough(&mut self, on: bool) {
        let (Some(fd), Some(cb)) = (self.fd, self.cbreak) else {
            return;
        };
        let mut a = cb;
        if on {
            a.c_iflag &= !(libc::ICRNL | libc::INLCR | libc::IGNCR | libc::IXON | libc::IXOFF);
            a.c_lflag &= !(libc::ISIG | libc::IEXTEN);
        }
        setattr(fd, libc::TCSADRAIN, &a);
    }

    /// Bekleyen baytları bloklamadan okur ve çözer.
    pub fn poll(&mut self) -> String {
        let Some(fd) = self.fd else {
            return String::new();
        };
        let mut out: Vec<u8> = Vec::new();
        loop {
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: tek pollfd, sıfır zaman aşımı.
            let r = unsafe { libc::poll(&mut p, 1, 0) };
            if r <= 0 || p.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) == 0 {
                break;
            }
            let mut buf = [0u8; 64];
            // SAFETY: buf 64 bayt.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        if out.is_empty() {
            String::new()
        } else {
            self.decoder.decode(&out)
        }
    }
}

impl Drop for Keys {
    /// `__exit__`: özgün nitelikleri geri koyar.
    fn drop(&mut self) {
        if let (Some(fd), Some(s)) = (self.fd, self.saved) {
            setattr(fd, libc::TCSADRAIN, &s);
        }
    }
}
