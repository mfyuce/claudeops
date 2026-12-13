//! Loopback upstream'e tek bayt göndermeden önce portu KİMİN dinlediğini denetler (güvenlik incelemesi 8 Ara, V1).
//!
//! copsd upstream'e ön kapı gizlisini, panel token'ını ve çerezleri gönderir. Hedef port boşken (ör. Python yeniden başlarken)
//! makinedeki başka bir hesap portu alabilir. [`Guard::connect`] bağlanır, `/proc/net/tcp{,6}`'da bağlantıyı kabul eden
//! dinleyicinin uid'ine bakar ve yalnız bizim uid'imizi ya da root'u kabul eder; dinleyici bulunamaz ya da tablo
//! okunamazsa bağlantı yine reddedilir (kapalı yön). Denetim `connect`ten SONRA yapılır: o ana dek veri gitmemiştir.
//! Pencereyi daraltır, kapatmaz (kalıcı çözüm Unix soketi). Loopback olmayan hedefte denetim yapılmaz.
//!
//! Maliyet: çekirdek dinleyicileri tablonun BAŞINA yazar; ilk LISTEN olmayan satırda durulur, tam adres eşleşmesinde
//! hemen dönülür (bütün tabloyu okumak yüklü makinede on milisaniyeyi geçer).

use hyper::Uri;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioIo;
use std::future::Future;
use std::io::{BufRead, BufReader, Error, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::net::TcpStream;

/// `/proc/net/tcp` adres alanı (`0100007F:1F90`): çekirdek her 32 bitlik sözcüğü konak bayt sırasıyla yazar.
pub fn parse_hex_addr(s: &str) -> Option<(IpAddr, u16)> {
    let (ip, port) = s.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let word = |w: &str| u32::from_str_radix(w, 16).ok().map(u32::to_ne_bytes);
    match ip.len() {
        8 => Some((IpAddr::V4(Ipv4Addr::from(word(ip)?)), port)),
        32 => {
            let mut b = [0u8; 16];
            for i in 0..4 {
                b[i * 4..i * 4 + 4].copy_from_slice(&word(ip.get(i * 8..i * 8 + 8)?)?);
            }
            Some((IpAddr::V6(Ipv6Addr::from(b)), port))
        }
        _ => None,
    }
}

/// `local` dinleyicisi `a`'ya gelen bağlantıyı kabul edebilir mi.
pub fn accepts(local: IpAddr, a: IpAddr) -> bool {
    let a = a.to_canonical();
    match local {
        IpAddr::V4(l) => l.is_unspecified() || IpAddr::V4(l) == a,
        IpAddr::V6(l) => {
            l.is_unspecified() || IpAddr::V6(l) == a || IpAddr::V6(l).to_canonical() == a
        }
    }
}

/// `a`'ya gelen bağlantıyı alacak dinleyicinin uid'i; çekirdeğin seçim sırasıyla: tam adres, aynı ailenin jokeri, `[::]`.
/// Dinleyici yoksa `Ok(None)`.
fn listener_uid(proc_root: &Path, a: SocketAddr) -> std::io::Result<Option<u32>> {
    let want = a.ip().to_canonical();
    let files: &[&str] = if want.is_ipv4() {
        &["net/tcp", "net/tcp6"]
    } else {
        &["net/tcp6"]
    };
    let mut wildcard = None;
    for f in files {
        let file = match std::fs::File::open(proc_root.join(f)) {
            Ok(file) => file,
            // IPv6'sız çekirdekte `net/tcp6` yoktur.
            Err(e) if e.kind() == ErrorKind::NotFound && *f == "net/tcp6" => continue,
            Err(e) => return Err(e),
        };
        for line in BufReader::with_capacity(4096, file).lines().skip(1) {
            let line = line?;
            let mut c = line.split_whitespace();
            let (local, state, uid) = (c.nth(1), c.nth(1), c.nth(3));
            if state != Some("0A") {
                break;
            }
            let Some((ip, port)) = local.and_then(parse_hex_addr) else {
                continue;
            };
            if port != a.port() || !accepts(ip, want) {
                continue;
            }
            let Some(uid) = uid.and_then(|u| u.parse::<u32>().ok()) else {
                continue;
            };
            if ip.to_canonical() == want {
                return Ok(Some(uid));
            }
            wildcard = wildcard.or(Some(uid));
        }
        if wildcard.is_some() {
            break;
        }
    }
    Ok(wildcard)
}

/// `peer` (gelen bağlantının İSTEMCİ ucu, `ip:port`) soketinin sahibi uid: `/proc/net/tcp{,6}`te YEREL adresi `peer` olan satır.
/// Bulunamazsa `Ok(None)`.
fn socket_owner_uid(proc_root: &Path, peer: SocketAddr) -> std::io::Result<Option<u32>> {
    let want = peer.ip().to_canonical();
    let files: &[&str] = if want.is_ipv4() {
        &["net/tcp", "net/tcp6"]
    } else {
        &["net/tcp6"]
    };
    for f in files {
        let file = match std::fs::File::open(proc_root.join(f)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound && *f == "net/tcp6" => continue,
            Err(e) => return Err(e),
        };
        for line in BufReader::with_capacity(8192, file).lines().skip(1) {
            let line = line?;
            let mut c = line.split_whitespace();
            let (local, state, uid) = (c.nth(1), c.nth(1), c.nth(3));
            if state != Some("01") {
                continue;
            }
            let Some((ip, port)) = local.and_then(parse_hex_addr) else {
                continue;
            };
            if port == peer.port() && ip.to_canonical() == want {
                return Ok(uid.and_then(|u| u.parse::<u32>().ok()));
            }
        }
    }
    Ok(None)
}

/// Denetim ayarı. [`Guard::system`] gerçek makine; alanlar testte değiştirilir.
#[derive(Clone, Debug)]
pub struct Guard {
    pub proc_root: PathBuf,
    /// Güvenilen uid (root ayrıca güvenilir). `None` = kendi uid'imiz okunamadı: loopback bağlantısı kurulmaz.
    pub uid: Option<u32>,
}

impl Guard {
    pub fn system() -> Self {
        // `/proc/self`in sahibi etkin uid'dir.
        let uid = std::fs::metadata("/proc/self").ok().map(|m| m.uid());
        Guard {
            proc_root: PathBuf::from("/proc"),
            uid,
        }
    }

    /// `a` dinleyicisine veri gönderilebilir mi.
    pub fn check(&self, a: SocketAddr) -> std::io::Result<()> {
        if !a.ip().to_canonical().is_loopback() {
            return Ok(());
        }
        let refuse = |why: String| {
            eprintln!("upstream {a} reddedildi: {why}");
            Err(Error::new(ErrorKind::PermissionDenied, why))
        };
        let Some(me) = self.uid else {
            return refuse("kendi uid'imiz okunamadı".into());
        };
        match listener_uid(&self.proc_root, a) {
            Ok(Some(u)) if u == me || u == 0 => Ok(()),
            Ok(Some(u)) => refuse(format!("portu başka kullanıcı dinliyor (uid {u})")),
            Ok(None) => refuse("dinleyen soket doğrulanamadı".into()),
            Err(e) => refuse(format!("soket tablosu okunamadı: {e}")),
        }
    }

    /// GELEN bağlantının istemcisi güvenilir mi (iç uç, B3b-2): eş loopback olmalı ve soketinin sahibi bizim uid'imiz ya da root.
    /// Soket bulunamaz/tablo okunamaz = RED (kapalı yön).
    pub fn check_peer(&self, peer: SocketAddr) -> std::io::Result<()> {
        let refuse = |why: String| {
            eprintln!("iç uç eşi {peer} reddedildi: {why}");
            Err(Error::new(ErrorKind::PermissionDenied, why))
        };
        if !peer.ip().to_canonical().is_loopback() {
            return refuse("eş loopback değil".into());
        }
        let Some(me) = self.uid else {
            return refuse("kendi uid'imiz okunamadı".into());
        };
        match socket_owner_uid(&self.proc_root, peer) {
            Ok(Some(u)) if u == me || u == 0 => Ok(()),
            Ok(Some(u)) => refuse(format!("eş başka kullanıcı (uid {u})")),
            Ok(None) => refuse("eş soketi doğrulanamadı".into()),
            Err(e) => refuse(format!("soket tablosu okunamadı: {e}")),
        }
    }

    async fn verify(&self, s: &TcpStream) -> std::io::Result<()> {
        let peer = s.peer_addr()?;
        if !peer.ip().to_canonical().is_loopback() {
            return Ok(());
        }
        let g = self.clone();
        tokio::task::spawn_blocking(move || g.check(peer))
            .await
            .map_err(Error::other)?
    }

    /// Bağlan ve dinleyiciyi doğrula; doğrulanmayan bağlantı hiçbir bayt gönderilmeden kapatılır.
    pub async fn connect(&self, a: SocketAddr) -> std::io::Result<TcpStream> {
        let s = TcpStream::connect(a).await?;
        self.verify(&s).await?;
        Ok(s)
    }
}

/// `hyper` istemcisi için [`Guard`]lı HTTP bağlayıcısı.
#[derive(Clone)]
pub struct Connector {
    inner: HttpConnector,
    guard: Guard,
}

impl Connector {
    pub fn new(guard: Guard) -> Self {
        Connector {
            inner: HttpConnector::new(),
            guard,
        }
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

impl tower_service::Service<Uri> for Connector {
    type Response = TokioIo<TcpStream>;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, BoxError>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), BoxError>> {
        self.inner.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let connecting = self.inner.call(uri);
        let guard = self.guard.clone();
        Box::pin(async move {
            let io = connecting.await?;
            guard.verify(io.inner()).await?;
            Ok(io)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use http_body_util::Empty;
    use hyper_util::client::legacy::Client;
    use hyper_util::rt::TokioExecutor;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    fn hex(ip: &str) -> String {
        let word = |b: &[u8]| format!("{:08X}", u32::from_ne_bytes([b[0], b[1], b[2], b[3]]));
        match ip.parse::<IpAddr>().unwrap() {
            IpAddr::V4(v) => word(&v.octets()),
            IpAddr::V6(v) => v.octets().chunks(4).map(word).collect(),
        }
    }

    fn table(rows: &[(&str, u16, &str, u32)]) -> String {
        let mut t = String::from("  sl  local_address rem_address   st\n");
        for (ip, port, st, uid) in rows {
            t += &format!(
                "   0: {}:{port:04X} 00000000:0000 {st} 00000000:00000000 00:00000000 00000000  {uid}        0 42 1\n",
                hex(ip)
            );
        }
        t
    }

    fn fake(tcp: &[(&str, u16, &str, u32)], tcp6: &[(&str, u16, &str, u32)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("net")).unwrap();
        std::fs::write(d.path().join("net/tcp"), table(tcp)).unwrap();
        std::fs::write(d.path().join("net/tcp6"), table(tcp6)).unwrap();
        d
    }

    fn check(d: &tempfile::TempDir, a: &str) -> bool {
        let g = Guard {
            proc_root: d.path().into(),
            uid: Some(1000),
        };
        g.check(a.parse().unwrap()).is_ok()
    }

    #[test]
    fn only_our_or_root_listener_is_accepted() {
        for (uid, ok) in [(1000, true), (0, true), (1001, false)] {
            let d = fake(&[("127.0.0.1", 28765, "0A", uid)], &[]);
            assert_eq!(check(&d, "127.0.0.1:28765"), ok, "uid {uid}");
        }
        // dinleyici yok; yalnız kurulu bağlantı satırı dinleyici sayılmaz
        let d = fake(&[("127.0.0.1", 28765, "01", 1000)], &[]);
        assert!(!check(&d, "127.0.0.1:28765"));
        // loopback olmayan hedef denetlenmez
        assert!(check(&d, "192.0.2.1:28765"));
    }

    #[test]
    fn exact_address_wins_over_wildcard() {
        let d = fake(
            &[("0.0.0.0", 80, "0A", 1001), ("127.0.0.1", 80, "0A", 1000)],
            &[],
        );
        assert!(check(&d, "127.0.0.1:80"));
        // yabancının `[::]` (v6-only olabilir) dinleyicisi bizim IPv4 dinleyicimizi düşürmez
        let d = fake(&[("0.0.0.0", 80, "0A", 1000)], &[("::", 80, "0A", 1001)]);
        assert!(check(&d, "127.0.0.1:80"));
        // IPv4'te hiç dinleyici yoksa `[::]` belirleyicidir
        let d = fake(&[], &[("::", 80, "0A", 1001)]);
        assert!(!check(&d, "127.0.0.1:80"));
        assert!(!check(&d, "[::1]:80"));
        let d = fake(&[], &[("::1", 80, "0A", 1000)]);
        assert!(check(&d, "[::1]:80"));
    }

    fn peer_row(ip: &str, port: u16, st: &str, uid: u32) -> tempfile::TempDir {
        fake(&[("127.0.0.1", 8765, "0A", 1000), (ip, port, st, uid)], &[])
    }

    fn peer_ok(d: &tempfile::TempDir, a: &str) -> bool {
        let g = Guard {
            proc_root: d.path().into(),
            uid: Some(1000),
        };
        g.check_peer(a.parse().unwrap()).is_ok()
    }

    #[test]
    fn inbound_peer_must_be_our_uid_or_root_and_known() {
        for (uid, ok) in [(1000, true), (0, true), (1001, false)] {
            let d = peer_row("127.0.0.1", 40000, "01", uid);
            assert_eq!(peer_ok(&d, "127.0.0.1:40000"), ok, "uid {uid}");
        }
        // soket tabloda yok (başka port), dinleyici satırı eş sayılmaz, kurulu olmayan durum sayılmaz
        let d = peer_row("127.0.0.1", 40000, "01", 1000);
        assert!(!peer_ok(&d, "127.0.0.1:40001"));
        assert!(!peer_ok(&d, "127.0.0.1:8765"));
        let d = peer_row("127.0.0.1", 40000, "06", 1000);
        assert!(!peer_ok(&d, "127.0.0.1:40000"));
        // loopback olmayan eş her zaman reddedilir
        let d = peer_row("192.0.2.9", 40000, "01", 1000);
        assert!(!peer_ok(&d, "192.0.2.9:40000"));
        // tablo okunamıyor ya da kendi uid'imiz yok: kapalı yön
        let d = tempfile::tempdir().unwrap();
        assert!(!peer_ok(&d, "127.0.0.1:40000"));
        let d = peer_row("127.0.0.1", 40000, "01", 1000);
        let g = Guard {
            proc_root: d.path().into(),
            uid: None,
        };
        assert!(g.check_peer("127.0.0.1:40000".parse().unwrap()).is_err());
    }

    #[test]
    fn unreadable_table_is_refused() {
        let d = tempfile::tempdir().unwrap();
        assert!(!check(&d, "127.0.0.1:28765"));
        let g = Guard {
            uid: None,
            ..Guard::system()
        };
        assert!(g.check("127.0.0.1:28765".parse().unwrap()).is_err());
    }

    /// Gerçek `/proc` + gerçek soket: yabancı sayılan dinleyiciye istek başarısız olur ve ona HİÇ bayt gitmez.
    #[tokio::test]
    async fn no_byte_reaches_a_foreign_listener() {
        let me = Guard::system().uid.unwrap();
        if me == 0 {
            return;
        }
        for (trusted, ok) in [(me, true), (me + 1, false)] {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let a = l.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut s, _) = l.accept().await.unwrap();
                let mut buf = [0u8; 64];
                s.read(&mut buf).await.unwrap_or(0)
            });
            let guard = Guard {
                uid: Some(trusted),
                ..Guard::system()
            };
            let client: Client<_, Empty<Bytes>> = Client::builder(TokioExecutor::new())
                .pool_max_idle_per_host(0)
                .build(Connector::new(guard));
            let req = hyper::Request::get(format!("http://{a}/"))
                .header("authorization", "Bearer gizli")
                .body(Empty::new())
                .unwrap();
            let call = tokio::spawn(async move { client.request(req).await.map(|_| ()) });
            assert_eq!(server.await.unwrap() > 0, ok, "trusted {trusted}");
            // sunucu yanıt yazmadan kapattığı için iki durumda da istek hata verir
            assert!(call.await.unwrap().is_err());
        }
    }
}
