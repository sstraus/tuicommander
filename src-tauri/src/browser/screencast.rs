//! Screencast relay with end-to-end backpressure. One actor per tab owns the
//! flow: at most ONE frame is out at the UI (delivered, not yet drawn); CDP
//! `screencastFrameAck` is sent only after the UI reports `drawn(seq)`; frames
//! that arrive meanwhile keep only the newest (latest wins, dropped ones are
//! acked at once so Chrome never stalls); a hidden tab stops the screencast.
use std::future::Future;
use tokio::sync::mpsc;

/// Binary frame header: `seq`, `width`, `height` as three little-endian u32,
/// then the JPEG bytes. One message per frame, never base64.
pub(crate) const FRAME_HEADER_LEN: usize = 12;

/// The tab's canvas in CSS pixels plus the display's device pixel ratio.
/// A zero width or height means hidden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Viewport {
    pub width: u32,
    pub height: u32,
    pub dpr: f64,
}

impl Viewport {
    fn hidden(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// A frame as CDP delivered it.
pub(crate) struct RawFrame {
    pub session_id: i64,
    pub jpeg: Vec<u8>,
}

/// A frame as the UI receives it. `seq` grows by one per delivered frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frame {
    pub seq: u32,
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
}

impl Frame {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FRAME_HEADER_LEN + self.jpeg.len());
        for field in [self.seq, self.width, self.height] {
            out.extend_from_slice(&field.to_le_bytes());
        }
        out.extend_from_slice(&self.jpeg);
        out
    }
}

/// Pixel size from the JPEG start-of-frame marker.
pub(crate) fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    while at + 9 < jpeg.len() {
        if jpeg[at] != 0xFF {
            return None;
        }
        let marker = jpeg[at + 1];
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let height = u16::from_be_bytes([jpeg[at + 5], jpeg[at + 6]]);
            let width = u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]]);
            return Some((u32::from(width), u32::from(height)));
        }
        at += 2 + usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
    }
    None
}

/// What the relay needs from one CDP target.
pub(crate) trait ScreencastPort: Send + 'static {
    /// Once per target, before the first `start`: enables focus emulation
    /// (S0: a non-focused target sends no frames) and begins listening.
    fn attach(&mut self) -> impl Future<Output = Result<(), String>> + Send;
    /// Sizes the page for `viewport` and (re)starts the screencast.
    fn start(&mut self, viewport: Viewport) -> impl Future<Output = Result<(), String>> + Send;
    fn stop(&mut self) -> impl Future<Output = Result<(), String>> + Send;
    fn ack(&mut self, session_id: i64) -> impl Future<Output = Result<(), String>> + Send;
}

pub(crate) type FrameSink = mpsc::UnboundedSender<Frame>;
pub(crate) type WeakFrameSink = mpsc::WeakUnboundedSender<Frame>;

pub(crate) enum Msg {
    Frame(RawFrame),
    Drawn(u32),
    Viewport(Viewport),
    Attach(FrameSink),
    Detach(FrameSink),
    Release,
    Stop,
    #[cfg(test)]
    Sync(tokio::sync::oneshot::Sender<()>),
}

/// Handle to a tab's relay actor.
#[derive(Clone)]
pub(crate) struct Relay(mpsc::UnboundedSender<Msg>);

impl Relay {
    pub(crate) fn frame(&self, frame: RawFrame) {
        let _ = self.0.send(Msg::Frame(frame));
    }
    pub(crate) fn drawn(&self, seq: u32) {
        let _ = self.0.send(Msg::Drawn(seq));
    }
    pub(crate) fn viewport(&self, viewport: Viewport) {
        let _ = self.0.send(Msg::Viewport(viewport));
    }
    /// A new consumer replaces the old one and triggers a fresh frame.
    pub(crate) fn attach(&self, sink: FrameSink) {
        let _ = self.0.send(Msg::Attach(sink));
    }
    /// The consumer left: the stream stops until someone attaches again.
    pub(crate) fn detach(&self, sink: FrameSink) {
        let _ = self.0.send(Msg::Detach(sink));
    }
    /// Drops the current consumer (explicit unsubscribe): its channel closes.
    pub(crate) fn release(&self) {
        let _ = self.0.send(Msg::Release);
    }
    pub(crate) fn stop(&self) {
        let _ = self.0.send(Msg::Stop);
    }
    #[cfg(test)]
    pub(crate) async fn sync(&self) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let _ = self.0.send(Msg::Sync(tx));
        let _ = rx.await;
    }
}

/// Starts the actor. `make` receives the relay handle so the port can feed
/// CDP frames back into it.
pub(crate) fn spawn<P: ScreencastPort>(make: impl FnOnce(Relay) -> P) -> Relay {
    let (tx, rx) = mpsc::unbounded_channel();
    let relay = Relay(tx);
    let port = make(relay.clone());
    tokio::spawn(run(port, rx));
    relay
}

#[derive(Default)]
struct Flow {
    /// The canvas the UI wants; `None` while hidden.
    wanted: Option<Viewport>,
    /// The viewport the screencast runs for; `None` while stopped.
    running: Option<Viewport>,
    seq: u32,
    /// `(seq, CDP session id)` of the delivered, not yet drawn frame.
    in_flight: Option<(u32, i64)>,
    pending: Option<RawFrame>,
    sink: Option<FrameSink>,
}

impl Flow {
    async fn deliver<P: ScreencastPort>(&mut self, port: &mut P, raw: RawFrame) {
        let (width, height) = jpeg_size(&raw.jpeg).unwrap_or((0, 0));
        self.seq += 1;
        let frame = Frame {
            seq: self.seq,
            width,
            height,
            jpeg: raw.jpeg,
        };
        if self
            .sink
            .as_ref()
            .is_some_and(|sink| sink.send(frame).is_ok())
        {
            self.in_flight = Some((self.seq, raw.session_id));
        } else {
            // The consumer is gone: free Chrome and stop streaming.
            let _ = port.ack(raw.session_id).await;
            self.sink = None;
            self.reconcile(port).await;
        }
    }

    async fn restart<P: ScreencastPort>(&mut self, port: &mut P, viewport: Viewport) {
        self.in_flight = None;
        self.pending = None;
        if self.running.take().is_some()
            && let Err(error) = port.stop().await
        {
            tracing::warn!(%error, "browser: could not stop the previous screencast");
        }
        match port.start(viewport).await {
            Ok(()) => self.running = Some(viewport),
            Err(error) => {
                tracing::warn!(%error, ?viewport, "browser: could not apply the screencast viewport")
            }
        }
    }

    /// The stream runs only while a consumer is attached and the tab is visible.
    async fn reconcile<P: ScreencastPort>(&mut self, port: &mut P) {
        let target = self.wanted.filter(|_| self.sink.is_some());
        if target == self.running {
            return;
        }
        match target {
            Some(viewport) => self.restart(port, viewport).await,
            None => {
                self.running = None;
                self.in_flight = None;
                self.pending = None;
                let _ = port.stop().await;
            }
        }
    }
}

async fn run<P: ScreencastPort>(mut port: P, mut inbox: mpsc::UnboundedReceiver<Msg>) {
    if port.attach().await.is_err() {
        return;
    }
    let mut flow = Flow::default();
    while let Some(msg) = inbox.recv().await {
        match msg {
            Msg::Frame(raw) if flow.running.is_none() => drop(raw),
            Msg::Frame(raw) if flow.in_flight.is_none() => flow.deliver(&mut port, raw).await,
            Msg::Frame(raw) => {
                if let Some(dropped) = flow.pending.replace(raw) {
                    let _ = port.ack(dropped.session_id).await;
                }
            }
            Msg::Drawn(seq) => {
                // Cumulative: drawn(n) covers every seq <= n. A drawn older than
                // the frame out now is stale.
                if let Some((_, session_id)) = flow.in_flight.filter(|(out, _)| *out <= seq) {
                    flow.in_flight = None;
                    let _ = port.ack(session_id).await;
                    if let Some(next) = flow.pending.take() {
                        flow.deliver(&mut port, next).await;
                    }
                }
            }
            Msg::Viewport(viewport) => {
                flow.wanted = (!viewport.hidden()).then_some(viewport);
                flow.reconcile(&mut port).await;
            }
            Msg::Attach(sink) => {
                let replaced = flow.sink.replace(sink).is_some();
                if let Some(viewport) = flow.wanted.filter(|_| replaced && flow.running.is_some()) {
                    // A static page sends no frames: restart to get a fresh one.
                    flow.restart(&mut port, viewport).await;
                } else {
                    flow.reconcile(&mut port).await;
                }
            }
            Msg::Detach(sink) => {
                // Only the current consumer may detach; a late one must not kill its successor.
                if flow.sink.as_ref().is_some_and(|s| s.same_channel(&sink)) {
                    flow.sink = None;
                    flow.reconcile(&mut port).await;
                }
            }
            Msg::Release => {
                flow.sink = None;
                flow.reconcile(&mut port).await;
            }
            Msg::Stop => break,
            #[cfg(test)]
            Msg::Sync(done) => {
                let _ = done.send(());
            }
        }
    }
    let _ = port.stop().await;
}

#[cfg(test)]
#[path = "screencast_tests.rs"]
mod tests;
