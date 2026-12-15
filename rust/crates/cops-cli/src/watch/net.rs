//! `cops watch` gerçek ağ kapıları: `HttpGet`/`HttpPost` (loopback HTTP, `cops_loopback::Client::request_token`) ve `WsConnect`
//! (`tungstenite`, `/ws/term`). Hepsi YALNIZ 127.0.0.1; her bağlantıda dinleyici `cops_proxy::upstream_guard::Guard` ile
//! doğrulanır ve doğrulanmadan hiçbir bayt (token dahil) gönderilmez. Token argv/hata metnine girmez.
//! Hata metinleri Python'a (`urllib`/`websockets`) eşlenir: reddedilen bağlantı ve zaman aşımı (tests/watch_net_parity.rs).
use super::clients::{HttpPost, POST_CONTENT_TYPE};
use super::size::NetErr;
use super::transport::{
    HttpGet, Recv, WsConn, WsConnect, WsExc, WS_CLOSE_TIMEOUT_SECONDS, WS_MAX_MESSAGE_BYTES,
};
use cops_loopback::{Client, Error};
use cops_proxy::upstream_guard::Guard;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{client::IntoClientRequest, Message, WebSocket};

/// `HOST:PORT` (Python URL'leri hep `127.0.0.1`).
fn parse_url(url: &str) -> Option<(SocketAddr, String)> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("ws://"))?;
    let (hp, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let addr: SocketAddr = hp.parse().ok()?;
    Some((addr, path.to_string()))
}

fn io_text(s: &str) -> String {
    // Python: `URLError.reason` / `OSError` metni
    if s.contains("connection refused") {
        "[Errno 111] Connection refused".into()
    } else if s.contains("zaman aşımı") {
        "timed out".into()
    } else {
        s.to_string()
    }
}

fn net_err(e: Error) -> NetErr {
    NetErr::Other(match e {
        Error::Io(s) => io_text(&s),
        other => other.to_string(),
    })
}

pub struct LoopbackHttp {
    pub guard: Guard,
}

impl LoopbackHttp {
    pub fn system() -> Self {
        Self {
            guard: Guard::system(),
        }
    }

    fn call(
        &self,
        method: &str,
        url: &str,
        token: &str,
        ct: Option<&str>,
        body: Option<&[u8]>,
        timeout: f64,
    ) -> Result<Vec<u8>, NetErr> {
        let (addr, path) = parse_url(url).ok_or_else(|| NetErr::Other("geçersiz url".into()))?;
        let mut c = Client::new(addr, "/yok");
        c.guard = self.guard.clone();
        c.timeout = Duration::from_secs_f64(timeout.max(0.001));
        match c.request_token(token, method, &path, ct, body) {
            Ok(r) if (200..300).contains(&r.status) => Ok(r.body),
            Ok(r) => Err(NetErr::Http(r.status)),
            Err(e) => Err(net_err(e)),
        }
    }
}

impl HttpGet for LoopbackHttp {
    fn get(&self, url: &str, token: &str, timeout: f64) -> Result<Vec<u8>, NetErr> {
        self.call("GET", url, token, None, None, timeout)
    }
}

impl HttpPost for LoopbackHttp {
    fn post(&self, url: &str, token: &str, body: &[u8], timeout: f64) -> Result<Vec<u8>, NetErr> {
        self.call(
            "POST",
            url,
            token,
            Some(POST_CONTENT_TYPE),
            Some(body),
            timeout,
        )
    }
}

/// `websockets.sync.client.connect(..., open_timeout=20, close_timeout=1, max_size=16 MiB, ping_interval=None)`.
pub struct TungsteniteConnect {
    pub guard: Guard,
    pub open_timeout: Duration,
}

impl TungsteniteConnect {
    pub fn system() -> Self {
        Self {
            guard: Guard::system(),
            open_timeout: Duration::from_secs(20),
        }
    }
}

fn exc(type_name: &str, msg: impl Into<String>) -> WsExc {
    WsExc {
        status: None,
        type_name: type_name.into(),
        msg: msg.into(),
    }
}

fn io_exc(e: &std::io::Error) -> WsExc {
    use std::io::ErrorKind::*;
    match e.kind() {
        ConnectionRefused => exc("ConnectionRefusedError", "[Errno 111] Connection refused"),
        TimedOut | WouldBlock => exc("TimeoutError", "timed out"),
        PermissionDenied => exc("PermissionError", e.to_string()),
        _ => exc("OSError", e.to_string()),
    }
}

fn ws_exc(e: &tungstenite::Error) -> WsExc {
    match e {
        tungstenite::Error::Http(r) => WsExc {
            status: Some(i64::from(r.status().as_u16())),
            type_name: "InvalidStatus".into(),
            msg: format!(
                "server rejected WebSocket connection: HTTP {}",
                r.status().as_u16()
            ),
        },
        tungstenite::Error::Io(e) => io_exc(e),
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => exc(
            "ConnectionClosedOK",
            "received 1000 (OK); then sent 1000 (OK)",
        ),
        other => exc("InvalidHandshake", other.to_string()),
    }
}

impl WsConnect for TungsteniteConnect {
    fn connect(&self, url: &str, auth_header: &str) -> Result<Box<dyn WsConn>, WsExc> {
        let (addr, _) = parse_url(url).ok_or_else(|| exc("InvalidURI", url))?;
        let stream =
            TcpStream::connect_timeout(&addr, self.open_timeout).map_err(|e| io_exc(&e))?;
        // Doğrulama el sıkışmadan ÖNCE: başlıkta token var.
        self.guard
            .check(addr)
            .map_err(|e| exc("PermissionError", e.to_string()))?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(self.open_timeout));
        let _ = stream.set_write_timeout(Some(self.open_timeout));
        let mut req = url.into_client_request().map_err(|e| ws_exc(&e))?;
        let hv = tungstenite::http::HeaderValue::from_str(auth_header)
            .map_err(|_| exc("InvalidHeaderValue", "Authorization"))?;
        req.headers_mut()
            .insert(tungstenite::http::header::AUTHORIZATION, hv);
        let cfg = WebSocketConfig::default()
            .max_message_size(Some(WS_MAX_MESSAGE_BYTES as usize))
            .max_frame_size(Some(WS_MAX_MESSAGE_BYTES as usize));
        let reader = stream.try_clone().map_err(|e| io_exc(&e))?;
        let (ws, _resp) = tungstenite::client::client_with_config(req, stream, Some(cfg)).map_err(
            |e| match e {
                tungstenite::HandshakeError::Failure(e) => ws_exc(&e),
                tungstenite::HandshakeError::Interrupted(_) => exc("TimeoutError", "timed out"),
            },
        )?;
        Ok(Box::new(TungsteniteConn {
            ws,
            sock: reader,
            closed: false,
        }))
    }
}

struct TungsteniteConn {
    ws: WebSocket<TcpStream>,
    sock: TcpStream,
    closed: bool,
}

impl WsConn for TungsteniteConn {
    fn recv(&mut self, timeout: f64) -> Recv {
        let _ = self
            .sock
            .set_read_timeout(Some(Duration::from_secs_f64(timeout.max(0.001))));
        loop {
            match self.ws.read() {
                Ok(Message::Text(t)) => return Recv::Msg(t.as_bytes().to_vec()),
                Ok(Message::Binary(b)) => return Recv::Msg(b.to_vec()),
                Ok(_) => continue, // ping/pong/close çerçeveleri tungstenite'ta işlenir
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Recv::Timeout
                }
                Err(e) => return Recv::Err(ws_exc(&e)),
            }
        }
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        let t = Duration::from_secs_f64(WS_CLOSE_TIMEOUT_SECONDS);
        let _ = self.sock.set_write_timeout(Some(t));
        let _ = self.sock.set_read_timeout(Some(t));
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
    }
}
