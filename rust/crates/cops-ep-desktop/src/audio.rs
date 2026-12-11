//! C6d ses akışı (`audio_stream.py`): `GET /api/audio/state` ve `GET /api/audio/live.mp3` (`parec <varsayılan çıkış>.monitor |
//! ffmpeg -> mp3`). Bağlantı başına bir boru hattı, dinleyen yoksa süreç yok; dinleyici sınırı 2, en çok 6 saat. Alt süreçler
//! BU süreçten doğar (`kill_on_drop`): istemci kopunca gövde düşer, pompa görevi biter, boru hattı kapanır (PID/ağaç öldürme YOK).
//! Yalnız yerel makine, tek kullanıcı; varsayılan KAPALI ([`ACTIVATION_FILE`]).
use crate::json_err;
use bytes::Bytes;
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{
    RouteHook, RouteRequest, RouteResponse, StreamGetHook, StreamGetStart, StreamResponse,
};
use cops_state::{Json, Map};
use http_body_util::channel::Channel;
use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};
use tokio::process::{Child, ChildStdout, Command};

pub const ACTIVATION_FILE: &str = "front_audio_local";
pub const STATE_PATH: &str = "/api/audio/state";
pub const LIVE_PATH: &str = "/api/audio/live.mp3";
pub const MAX_LISTENERS: usize = 2;
pub const MAX_SECONDS: u64 = 6 * 3600;
const CHUNK: usize = 4096;
const BITRATE: &str = "64k";
pub const TOOLS: [&str; 3] = ["pactl", "parec", "ffmpeg"];

/// Ses kaynağı: araç denetimi, varsayılan çıkış, boru hattı. Üretim [`SystemAudio`]; testler sahte.
pub trait Backend: Send + Sync {
    /// Bulunamayan araçlar (`audio_stream.missing_tools`).
    fn missing(&self) -> Vec<String>;
    /// Varsayılan çıkışın monitör adı; yoksa `""`. Bloklayabilir (alt süreç).
    fn default_monitor(&self) -> BoxFut<'_, String>;
    /// Boru hattını açar; okuyucu düşünce süreçler ölür.
    fn open(&self, source: &str) -> io::Result<Pipeline>;
}

/// MP3 baytlarını veren okuyucu + onu besleyen süreçler (düşünce `kill_on_drop` öldürür).
pub struct Pipeline {
    out: Box<dyn AsyncRead + Send + Unpin>,
    _children: Vec<Child>,
}

impl Pipeline {
    pub fn new(out: Box<dyn AsyncRead + Send + Unpin>, children: Vec<Child>) -> Pipeline {
        Pipeline {
            out,
            _children: children,
        }
    }
}

impl AsyncRead for Pipeline {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.out).poll_read(cx, buf)
    }
}

pub struct SystemAudio;

fn which(tool: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| {
            let f = d.join(tool);
            std::fs::metadata(&f).is_ok_and(|m| {
                use std::os::unix::fs::PermissionsExt;
                m.is_file() && m.permissions().mode() & 0o111 != 0
            })
        })
    })
}

impl Backend for SystemAudio {
    fn missing(&self) -> Vec<String> {
        TOOLS
            .iter()
            .filter(|t| !which(t))
            .map(|t| t.to_string())
            .collect()
    }

    fn default_monitor(&self) -> BoxFut<'_, String> {
        Box::pin(async {
            let run = Command::new("pactl")
                .arg("get-default-sink")
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .output();
            let Ok(Ok(o)) = tokio::time::timeout(Duration::from_secs(5), run).await else {
                return String::new();
            };
            let sink = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if o.status.success() && !sink.is_empty() {
                format!("{sink}.monitor")
            } else {
                String::new()
            }
        })
    }

    fn open(&self, source: &str) -> io::Result<Pipeline> {
        let mut rec = Command::new("parec")
            .args([
                "-d",
                source,
                "--format=s16le",
                "--rate=44100",
                "--channels=2",
                "--latency-msec=100",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let pcm: ChildStdout = rec.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let pcm: Stdio = pcm.try_into()?;
        let mut enc = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "quiet",
                "-f",
                "s16le",
                "-ar",
                "44100",
                "-ac",
                "2",
                "-i",
                "-",
                "-c:a",
                "libmp3lame",
                "-b:a",
                BITRATE,
                "-flush_packets",
                "1",
                "-f",
                "mp3",
                "-",
            ])
            .stdin(pcm)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let out = enc.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        Ok(Pipeline::new(Box::new(out), vec![enc, rec]))
    }
}

pub struct AudioHooks {
    pub backend: Arc<dyn Backend>,
    listeners: Arc<AtomicUsize>,
    pub max_seconds: u64,
}

impl AudioHooks {
    pub fn new(backend: Arc<dyn Backend>) -> Arc<AudioHooks> {
        Arc::new(AudioHooks {
            backend,
            listeners: Arc::new(AtomicUsize::new(0)),
            max_seconds: MAX_SECONDS,
        })
    }
}

/// `GET /api/audio/state`.
pub struct StateHook(pub Arc<AudioHooks>);
/// `GET /api/audio/live.mp3`.
pub struct LiveHook(pub Arc<AudioHooks>);

impl RouteHook for StateHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == STATE_PATH).then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async move {
            let miss = self.0.backend.missing();
            let source = if miss.is_empty() {
                self.0.backend.default_monitor().await
            } else {
                String::new()
            };
            let mut m = Map::new();
            m.insert("ok".into(), Json::Bool(true));
            m.insert("available".into(), Json::Bool(miss.is_empty()));
            m.insert(
                "missing".into(),
                Json::Array(miss.into_iter().map(Json::Str).collect()),
            );
            m.insert(
                "listeners".into(),
                Json::from(self.0.listeners.load(Ordering::SeqCst) as i64),
            );
            m.insert("max_listeners".into(), Json::from(MAX_LISTENERS as i64));
            m.insert("source".into(), Json::Str(source));
            cops_ep_state::json_response(&Json::Object(m))
        })
    }
}

/// Dinleyici sayacı: düşünce azalır.
struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        let _ = self
            .0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_sub(1))
            });
    }
}

impl StreamGetHook for LiveHook {
    fn route(&self, view: &RequestView) -> bool {
        view.method == "GET" && view.path == LIVE_PATH
    }

    fn open(&self, _view: RequestView) -> BoxFut<'_, StreamGetStart> {
        Box::pin(async move {
            let h = &self.0;
            let miss = h.backend.missing();
            if !miss.is_empty() {
                return StreamGetStart::Respond(json_err(
                    503,
                    &format!("audio tools missing: {}", miss.join(", ")),
                ));
            }
            let source = h.backend.default_monitor().await;
            if source.is_empty() {
                return StreamGetStart::Respond(json_err(503, "no default audio output"));
            }
            // `_acquire`: sınır denetimi + artış tek adımda.
            let took = h
                .listeners
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    (n < MAX_LISTENERS).then_some(n + 1)
                })
                .is_ok();
            if !took {
                return StreamGetStart::Respond(json_err(429, "too many listeners"));
            }
            let slot = Slot(h.listeners.clone());
            let mut pipe = match h.backend.open(&source) {
                Ok(p) => p,
                Err(_) => return StreamGetStart::Respond(json_err(500, "internal error")),
            };
            let (tx, body) = Channel::<Bytes>::new(4);
            let max = Duration::from_secs(h.max_seconds);
            tokio::spawn(async move {
                let _slot = slot;
                let deadline = tokio::time::Instant::now() + max;
                let mut tx = tx;
                let mut buf = [0u8; CHUNK];
                loop {
                    match tokio::time::timeout_at(deadline, pipe.read(&mut buf)).await {
                        Ok(Ok(n)) if n > 0 => {
                            if tx
                                .send_data(Bytes::copy_from_slice(&buf[..n]))
                                .await
                                .is_err()
                            {
                                break; // istemci koptu
                            }
                        }
                        _ => break, // EOF, hata ya da süre doldu
                    }
                }
                // `pipe` düşer: parec/ffmpeg ölür.
            });
            StreamGetStart::Stream(StreamResponse {
                status: 200,
                headers: vec![
                    ("Content-Type".into(), "audio/mpeg".into()),
                    ("Cache-Control".into(), "no-store".into()),
                ],
                body,
            })
        })
    }
}
