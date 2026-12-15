use cops_proxy::upstream_guard::Guard;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Gövde üst sınırı (panel indirme parçası 150 MB + pay).
pub const MAX_BODY: usize = 400 * 1024 * 1024;
const MAX_HEAD: usize = 64 * 1024;

/// Hata metinlerinde TOKEN ASLA yer almaz (yalnız sabit/ağ açıklamaları).
#[derive(Debug)]
pub enum Error {
    NotLoopback,
    Token,
    Refused(String),
    Io(String),
    Protocol(&'static str),
    TooBig,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotLoopback => write!(f, "adres loopback değil"),
            Error::Token => write!(f, "token dosyası okunamadı/boş"),
            Error::Refused(s) => write!(f, "dinleyici doğrulanamadı: {s}"),
            Error::Io(s) => write!(f, "{s}"),
            Error::Protocol(s) => write!(f, "{s}"),
            Error::TooBig => write!(f, "gövde sınırı aşıldı"),
        }
    }
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

pub struct Client {
    pub addr: SocketAddr,
    pub token_file: PathBuf,
    pub guard: Guard,
    pub timeout: Duration,
}

/// Python `urllib.parse.urlencode` (quote_plus).
pub fn urlencode(pairs: &[(&str, &str)]) -> String {
    let q = |s: &str| {
        let mut o = String::new();
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                    o.push(b as char)
                }
                b' ' => o.push('+'),
                _ => o.push_str(&format!("%{b:02X}")),
            }
        }
        o
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", q(k), q(v)))
        .collect::<Vec<_>>()
        .join("&")
}

impl Client {
    pub fn new(addr: SocketAddr, token_file: impl Into<PathBuf>) -> Self {
        Client {
            addr,
            token_file: token_file.into(),
            guard: Guard::system(),
            timeout: Duration::from_secs(90),
        }
    }

    fn token(&self) -> Result<String, Error> {
        let t = std::fs::read_to_string(&self.token_file).map_err(|_| Error::Token)?;
        let t = t.trim().to_string();
        if t.is_empty() || t.bytes().any(|b| !(0x21..=0x7e).contains(&b)) {
            return Err(Error::Token);
        }
        Ok(t)
    }

    /// `path_query` `/` ile başlar. `json`: gövde (POST). Hiçbir bayt, dinleyici doğrulanmadan gönderilmez.
    pub fn request(
        &self,
        method: &str,
        path_query: &str,
        json: Option<&[u8]>,
    ) -> Result<Response, Error> {
        self.request_with(method, path_query, json.map(|_| "application/json"), json)
    }

    /// [`Client::request`]in genel hali: gövde (JSON ya da ikili) ve `Content-Type` çağıranın. Gövde varsa `content_type` de verilmeli
    /// (`None` iken başlık yazılmaz); `Content-Length` hep gövdeden. Başlıkta CR/LF/denetim karakteri reddedilir.
    pub fn request_with(
        &self,
        method: &str,
        path_query: &str,
        content_type: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<Response, Error> {
        if content_type.is_some_and(|c| c.bytes().any(|b| b < 0x20 || b == 0x7f)) {
            return Err(Error::Protocol("geçersiz içerik türü"));
        }
        let token = self.token()?;
        self.request_token(&token, method, path_query, content_type, body)
    }

    /// [`Client::request_with`] ama token ÇAĞIRANDAN (token dosyası okunmaz): `cops watch` token'ı kendi okur ve hata metni üretir.
    /// Aynı doğrulamalar: loopback, yol, başlık; hiçbir bayt dinleyici doğrulanmadan gitmez. Token yalnız görünür ASCII olabilir.
    pub fn request_token(
        &self,
        token: &str,
        method: &str,
        path_query: &str,
        content_type: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<Response, Error> {
        if content_type.is_some_and(|c| c.bytes().any(|b| b < 0x20 || b == 0x7f)) {
            return Err(Error::Protocol("geçersiz içerik türü"));
        }
        if token.is_empty() || token.bytes().any(|b| !(0x21..=0x7e).contains(&b)) {
            return Err(Error::Token);
        }
        let json = body;
        if !self.addr.ip().to_canonical().is_loopback() {
            return Err(Error::NotLoopback);
        }
        if !path_query.starts_with('/') || path_query.bytes().any(|b| b <= 0x20 || b == 0x7f) {
            return Err(Error::Protocol("geçersiz yol"));
        }
        let deadline = Instant::now() + self.timeout;
        let mut s = TcpStream::connect_timeout(&self.addr, self.timeout)
            .map_err(|e| Error::Io(format!("bağlanılamadı: {}", e.kind())))?;
        self.guard
            .check(self.addr)
            .map_err(|e| Error::Refused(e.to_string()))?;
        let _ = s.set_nodelay(true);
        let mut head = format!("{method} {path_query} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\nAccept: */*\r\n", self.addr);
        if let Some(b) = json {
            if let Some(ct) = content_type {
                head += &format!("Content-Type: {ct}\r\n");
            }
            head += &format!("Content-Length: {}\r\n", b.len());
        }
        head += "\r\n";
        let io = |e: std::io::Error| Error::Io(format!("g/ç hatası: {}", e.kind()));
        s.set_write_timeout(Some(self.timeout)).map_err(io)?;
        s.write_all(head.as_bytes()).map_err(io)?;
        if let Some(b) = json {
            s.write_all(b).map_err(io)?;
        }
        read_response(&mut s, deadline)
    }
}

fn read_some(s: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> Result<usize, Error> {
    let left = deadline
        .checked_duration_since(Instant::now())
        .ok_or_else(|| Error::Io("zaman aşımı".into()))?;
    s.set_read_timeout(Some(left.max(Duration::from_millis(1))))
        .map_err(|e| Error::Io(e.kind().to_string()))?;
    s.read(buf).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
            Error::Io("zaman aşımı".into())
        }
        k => Error::Io(format!("okuma hatası: {k}")),
    })
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn read_response(s: &mut TcpStream, deadline: Instant) -> Result<Response, Error> {
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 16384];
    let end = loop {
        if let Some(p) = find(&buf, b"\r\n\r\n") {
            break p;
        }
        if buf.len() > MAX_HEAD {
            return Err(Error::Protocol("başlık çok büyük"));
        }
        let n = read_some(s, &mut tmp, deadline)?;
        if n == 0 {
            return Err(Error::Protocol("bağlantı başlıktan önce kapandı"));
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or(Error::Protocol("durum satırı"))?;
    let (mut clen, mut chunked) = (None::<usize>, false);
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        if k == "content-length" {
            clen = Some(v.parse().map_err(|_| Error::Protocol("content-length"))?);
        } else if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    let mut rest = buf[end + 4..].to_vec();
    let mut fill = |rest: &mut Vec<u8>| -> Result<bool, Error> {
        let n = read_some(s, &mut tmp, deadline)?;
        rest.extend_from_slice(&tmp[..n]);
        Ok(n > 0)
    };
    if chunked {
        let mut body = Vec::new();
        loop {
            let nl = loop {
                if let Some(p) = find(&rest, b"\r\n") {
                    break p;
                }
                if !fill(&mut rest)? {
                    return Err(Error::Protocol("kesik parça"));
                }
            };
            let sz = usize::from_str_radix(
                String::from_utf8_lossy(&rest[..nl])
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim(),
                16,
            )
            .map_err(|_| Error::Protocol("parça boyutu"))?;
            rest.drain(..nl + 2);
            if sz == 0 {
                break;
            }
            if body.len() + sz > MAX_BODY {
                return Err(Error::TooBig);
            }
            while rest.len() < sz + 2 {
                if !fill(&mut rest)? {
                    return Err(Error::Protocol("kesik parça"));
                }
            }
            body.extend_from_slice(&rest[..sz]);
            rest.drain(..sz + 2);
        }
        return Ok(Response { status, body });
    }
    match clen {
        Some(n) if n > MAX_BODY => Err(Error::TooBig),
        Some(n) => {
            while rest.len() < n {
                if !fill(&mut rest)? {
                    return Err(Error::Protocol("gövde kesik"));
                }
            }
            rest.truncate(n);
            Ok(Response { status, body: rest })
        }
        None => {
            while fill(&mut rest)? {
                if rest.len() > MAX_BODY {
                    return Err(Error::TooBig);
                }
            }
            Ok(Response { status, body: rest })
        }
    }
}
