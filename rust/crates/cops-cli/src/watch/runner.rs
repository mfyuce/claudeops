//! `watch.py` denetleyici döngü: `_quit_requested`, `_wait_with_ticks`, `watch_loop` ve `quiet_terminal`in günlük sınırlayıcısı.
//! Python ile birebir (tests/watch_loop_parity.rs). Üreteç (`frames()`) yerine geri çağırmalı `FrameSource::run` kullanılır:
//! döngüden `break` = kaynağın `stop` işlevinin true dönmesi (yerel `brk` bayrağı), kaynak bağlantıyı kendi kapatır.
use super::input::{InputController, TICK_SECONDS};
use super::keys::{wants_dismiss, wants_quit};
use super::text::Backoff;
use super::transport::{RestTransport, TransportError, WsTransport};
use super::view::Viewer;
use serde_json::{json, Value};
use std::cell::Cell;
use std::io::Write;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const REST_FALLBACK_SECONDS: f64 = 60.0;

/// `threading.Event` (yalnız set/is_set).
#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// `transport.frames(stop, tick)` + `transport.name`.
pub trait FrameSource {
    fn name(&self) -> &'static str;
    fn run(
        &self,
        stop: &dyn Fn() -> bool,
        tick: &dyn Fn() -> f64,
        on_item: &mut dyn FnMut(Option<Value>),
    ) -> Result<(), TransportError>;
}

impl FrameSource for WsTransport<'_> {
    fn name(&self) -> &'static str {
        "ws"
    }
    fn run(
        &self,
        stop: &dyn Fn() -> bool,
        tick: &dyn Fn() -> f64,
        on_item: &mut dyn FnMut(Option<Value>),
    ) -> Result<(), TransportError> {
        WsTransport::run(self, stop, tick, on_item)
    }
}

impl FrameSource for RestTransport<'_> {
    fn name(&self) -> &'static str {
        "rest"
    }
    fn run(
        &self,
        stop: &dyn Fn() -> bool,
        tick: &dyn Fn() -> f64,
        on_item: &mut dyn FnMut(Option<Value>),
    ) -> Result<(), TransportError> {
        RestTransport::run(self, stop, tick, on_item)
    }
}

/// `diag_log(event, **fields)`.
pub type Diag<'a> = &'a dyn Fn(&str, &[(&str, Value)]);

/// Döngünün dokunduğu her şey: görüntüleyici, tuş okuyucu (`keys.poll`), girdi denetleyicisi, durdurma bayrağı.
pub struct Io<'a, 'c, W: Write> {
    pub viewer: &'a mut Viewer<'c, W>,
    pub poll: Option<&'a mut dyn FnMut() -> String>,
    pub controller: Option<&'a mut InputController<'c>>,
    pub stop: &'a Stop,
    /// Bağlam rozetini besleyen iş parçacığının sonucu (Python'da iş parçacığı `viewer.context_text`i doğrudan yazar).
    pub shared_context: Option<Arc<std::sync::Mutex<String>>>,
    tick: Rc<Cell<f64>>,
}

impl<'a, 'c, W: Write> Io<'a, 'c, W> {
    pub fn new(
        viewer: &'a mut Viewer<'c, W>,
        poll: Option<&'a mut dyn FnMut() -> String>,
        controller: Option<&'a mut InputController<'c>>,
        stop: &'a Stop,
    ) -> Self {
        let t = controller
            .as_ref()
            .map_or(TICK_SECONDS, |c| c.tick_seconds());
        Self {
            viewer,
            poll,
            controller,
            stop,
            shared_context: None,
            tick: Rc::new(Cell::new(t)),
        }
    }

    fn sync_tick(&self) {
        if let Some(c) = self.controller.as_ref() {
            self.tick.set(c.tick_seconds());
        }
    }

    /// `_quit_requested`.
    pub fn quit_requested(&mut self) -> bool {
        if let Some(poll) = self.poll.as_mut() {
            let chunk = poll();
            if let Some(c) = self.controller.as_mut() {
                if c.handle(self.viewer, &chunk) {
                    self.stop.set();
                }
            } else if wants_quit(&chunk) {
                self.stop.set();
            } else if wants_dismiss(&chunk) {
                self.viewer.dismiss_popup();
            }
            self.sync_tick();
        }
        self.stop.is_set()
    }

    /// `viewer.render()`; girdi çubuğu (Python `viewer.overlay = controller.bar`) çizimden hemen önce hesaplanır.
    pub fn render(&mut self) {
        if let Some(c) = &self.shared_context {
            self.viewer.context_text = c.lock().unwrap_or_else(|e| e.into_inner()).clone();
        }
        if let Some(c) = self.controller.as_mut() {
            let cols = self.viewer.screen.size().0;
            self.viewer.overlay_text = c.bar(&*self.viewer, cols);
            self.tick.set(c.tick_seconds());
        }
        self.viewer.render();
    }

    fn tick_seconds(&self) -> f64 {
        self.tick.get()
    }
}

/// `_wait_with_ticks`.
pub fn wait_with_ticks<W: Write>(
    io: &mut Io<'_, '_, W>,
    seconds: f64,
    clock: &dyn Fn() -> f64,
    sleep: &dyn Fn(f64),
) {
    let end = clock() + seconds;
    while !io.quit_requested() && !io.viewer.screen.dead {
        let remaining = end - clock();
        if remaining <= 0.0 {
            break;
        }
        io.viewer.set_retry_in(Some(remaining));
        io.render();
        let t = if io.controller.is_some() {
            io.tick_seconds()
        } else {
            TICK_SECONDS
        };
        sleep(t.min(remaining));
    }
    io.viewer.set_retry_in(None);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Auto,
    Ws,
    Rest,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "auto" => Some(Mode::Auto),
            "ws" => Some(Mode::Ws),
            "rest" => Some(Mode::Rest),
            _ => None,
        }
    }
}

/// `watch_loop`: kendiliğinden ASLA çıkmaz; yalnız `stop` ya da pencerenin kapanması bitirir.
#[allow(clippy::too_many_arguments)]
pub fn watch_loop<W: Write>(
    io: &mut Io<'_, '_, W>,
    ws: Option<&dyn FrameSource>,
    rest: &dyn FrameSource,
    mode: Mode,
    target: &str,
    backoff: &mut Backoff<'_>,
    clock: &dyn Fn() -> f64,
    sleep: &dyn Fn(f64),
    diag: Diag<'_>,
) {
    let mut use_rest_until = 0.0f64;
    while !io.stop.is_set() && !io.viewer.screen.dead {
        let (transport, is_ws): (&dyn FrameSource, bool) = match (mode, ws) {
            (Mode::Rest, _) | (_, None) => (rest, false),
            (Mode::Ws, Some(w)) => (w, true),
            (Mode::Auto, Some(w)) => {
                if clock() < use_rest_until {
                    (rest, false)
                } else {
                    (w, true)
                }
            }
        };
        io.viewer.transport_name = transport.name().into();
        let got_frame = Cell::new(false);
        let brk = Cell::new(false);
        let tick = io.tick.clone();
        let stop = io.stop.clone();
        let res = {
            let stop_fn = || stop.is_set() || brk.get();
            let tick_fn = || tick.get();
            let io_ref = &mut *io;
            let backoff_ref = &mut *backoff;
            let mut on_item = |frame: Option<Value>| {
                if brk.get() {
                    return;
                }
                if io_ref.quit_requested() || io_ref.viewer.screen.dead {
                    brk.set(true);
                    return;
                }
                if let Some(f) = frame {
                    got_frame.set(true);
                    io_ref.viewer.apply_frame(&f);
                    backoff_ref.reset();
                } else {
                    io_ref.viewer.confirm_fresh();
                }
                io_ref.render();
                if !is_ws && mode == Mode::Auto && ws.is_some() && clock() >= use_rest_until {
                    brk.set(true); // REST penceresi doldu: WS'i tekrar dene
                }
            };
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                transport.run(&stop_fn, &tick_fn, &mut on_item)
            }))
        };
        let failure: Option<TransportError> = match res {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e),
            Err(_) => {
                diag(
                    "watch_internal_error",
                    &[("target", json!(target)), ("error", json!("panic"))],
                );
                Some(TransportError::new("iç hata: Panic", false))
            }
        };
        if io.stop.is_set() || io.viewer.screen.dead {
            break;
        }
        let failure = match failure {
            None => {
                if !is_ws && mode == Mode::Auto && ws.is_some() {
                    continue;
                }
                TransportError::new("bağlantı kapandı", false)
            }
            Some(f) => f,
        };
        io.viewer.apply_failure(&failure.detail, failure.auth);
        if is_ws && mode == Mode::Auto && !got_frame.get() && !failure.auth {
            use_rest_until = clock() + REST_FALLBACK_SECONDS;
            continue;
        }
        io.render();
        wait_with_ticks(io, backoff.next(), clock, sleep);
    }
}

/// `_DiagLogHandler`: kütüphane günlük kayıtlarını (WARNING+) terminale değil `diag.log`'a yazar; `MIN_INTERVAL_SECONDS`te en çok bir satır.
pub struct DiagLogHandler {
    target: String,
    last: Option<f64>,
}

pub const DIAG_MIN_INTERVAL_SECONDS: f64 = 5.0;

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl DiagLogHandler {
    pub fn new(target: &str) -> Self {
        Self {
            target: target.into(),
            last: None,
        }
    }

    /// `emit`: yazılacak alanlar ya da `None` (sınırlandı). `exc` = (tür adı, metin).
    pub fn emit(
        &mut self,
        now: f64,
        logger: &str,
        level: &str,
        msg: &str,
        exc: Option<(&str, &str)>,
    ) -> Option<Vec<(&'static str, String)>> {
        if let Some(l) = self.last {
            if now - l < DIAG_MIN_INTERVAL_SECONDS {
                return None;
            }
        }
        self.last = Some(now);
        Some(vec![
            ("target", self.target.clone()),
            ("logger", logger.into()),
            ("level", level.into()),
            ("msg", cut(msg, 200)),
            (
                "error",
                exc.map_or(String::new(), |(t, e)| cut(&format!("{t}: {e}"), 200)),
            ),
        ])
    }
}

/// `quiet_terminal`: blok boyunca iş parçacıklarındaki panikler terminale (stderr) değil `diag.log`'a yazılır
/// (Python `threading.excepthook`). Önceki kanca kapanışta geri konur.
type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send + 'static>;
/// Paylaşılan günlük işlevi (`diag_log`).
pub type SharedDiag = Arc<dyn Fn(&str, &[(&str, Value)]) + Send + Sync>;

pub struct QuietTerminal {
    prev: Option<PanicHook>,
}

impl QuietTerminal {
    pub fn enter(target: &str, diag: SharedDiag) -> Self {
        let prev = std::panic::take_hook();
        let target = target.to_string();
        std::panic::set_hook(Box::new(move |info| {
            let th = std::thread::current();
            diag(
                "watch_thread_error",
                &[
                    ("target", json!(target)),
                    ("thread", json!(th.name().unwrap_or("?"))),
                    ("error", json!(cut(&format!("panic: {info}"), 200))),
                ],
            );
        }));
        Self { prev: Some(prev) }
    }
}

impl Drop for QuietTerminal {
    fn drop(&mut self) {
        if let Some(p) = self.prev.take() {
            std::panic::set_hook(p);
        }
    }
}
