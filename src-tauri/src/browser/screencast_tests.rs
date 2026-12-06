use super::*;
use futures_util::future::lazy;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Attach(u8),
    Start(Viewport),
    Stop,
    Ack(i64),
}

type Log = Arc<Mutex<Vec<Call>>>;

struct FakePort {
    target: u8,
    log: Log,
}

impl ScreencastPort for FakePort {
    fn attach(&mut self) -> impl Future<Output = Result<(), String>> + Send {
        lazy(move |_| {
            self.log.lock().unwrap().push(Call::Attach(self.target));
            Ok(())
        })
    }
    fn start(&mut self, viewport: Viewport) -> impl Future<Output = Result<(), String>> + Send {
        lazy(move |_| {
            self.log.lock().unwrap().push(Call::Start(viewport));
            Ok(())
        })
    }
    fn stop(&mut self) -> impl Future<Output = Result<(), String>> + Send {
        lazy(move |_| {
            self.log.lock().unwrap().push(Call::Stop);
            Ok(())
        })
    }
    fn ack(&mut self, session_id: i64) -> impl Future<Output = Result<(), String>> + Send {
        lazy(move |_| {
            self.log.lock().unwrap().push(Call::Ack(session_id));
            Ok(())
        })
    }
}

const VIEW: Viewport = Viewport {
    width: 800,
    height: 600,
    dpr: 2.0,
};

fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8];
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes
}

fn raw(session_id: i64) -> RawFrame {
    RawFrame {
        session_id,
        jpeg: jpeg(1600, 1200),
    }
}

async fn tab(target: u8, log: &Log) -> (Relay, mpsc::UnboundedReceiver<Frame>) {
    let log = log.clone();
    let relay = spawn(move |_| FakePort { target, log });
    let (sink, frames) = mpsc::unbounded_channel();
    relay.attach(sink);
    relay.viewport(VIEW);
    relay.sync().await;
    (relay, frames)
}

fn acks(log: &Log) -> Vec<i64> {
    log.lock()
        .unwrap()
        .iter()
        .filter_map(|c| {
            if let Call::Ack(id) = c {
                Some(*id)
            } else {
                None
            }
        })
        .collect()
}

// Catches: two frames out at once (the second delivered before the first is drawn).
#[tokio::test]
async fn only_one_frame_is_out_until_it_is_drawn() {
    let log = Log::default();
    let (relay, mut frames) = tab(1, &log).await;
    relay.frame(raw(10));
    relay.frame(raw(11));
    relay.sync().await;
    assert_eq!(frames.try_recv().unwrap().seq, 1);
    assert!(
        frames.try_recv().is_err(),
        "the second frame must wait for drawn(1)"
    );
}

// Catches: acking when the frame is delivered instead of when the UI drew it.
#[tokio::test]
async fn ack_waits_for_drawn() {
    let log = Log::default();
    let (relay, mut frames) = tab(1, &log).await;
    relay.frame(raw(10));
    relay.sync().await;
    let frame = frames.try_recv().unwrap();
    assert!(acks(&log).is_empty(), "ack before drawn");
    relay.drawn(frame.seq);
    relay.sync().await;
    assert_eq!(acks(&log), vec![10]);
}

// Catches: a stale frame drawn after a newer one (replacement ignored, FIFO queue).
#[tokio::test]
async fn the_newest_pending_frame_wins_and_dropped_ones_are_acked() {
    let log = Log::default();
    let (relay, mut frames) = tab(1, &log).await;
    for id in [10, 11, 12] {
        relay.frame(raw(id));
    }
    relay.drawn(1);
    relay.sync().await;
    assert_eq!(frames.try_recv().unwrap().seq, 1);
    let next = frames.try_recv().unwrap();
    assert_eq!(next.seq, 2, "the delivered one is the newest, session 12");
    assert!(
        frames.try_recv().is_err(),
        "frame 11 was replaced and never drawn"
    );
    assert_eq!(
        acks(&log),
        vec![11, 10],
        "dropped frame acked at once, drawn one on drawn"
    );
    relay.drawn(2);
    relay.sync().await;
    assert_eq!(acks(&log), vec![11, 10, 12]);
}

// Catches: a drawn older than the frame now out acking (and releasing) it.
#[tokio::test]
async fn a_drawn_older_than_the_frame_out_does_not_ack_it() {
    let log = Log::default();
    let (relay, mut frames) = tab(1, &log).await;
    relay.frame(raw(10));
    relay.sync().await;
    let _ = frames.try_recv().unwrap();
    relay.drawn(0);
    relay.sync().await;
    assert_eq!(acks(&log), [] as [i64; 0]);
}

// Catches: drawn(n) acking only seq == n, so a UI that skipped an undecodable frame stalls.
#[tokio::test]
async fn drawn_is_cumulative() {
    let log = Log::default();
    let (relay, mut frames) = tab(1, &log).await;
    relay.frame(raw(10));
    relay.sync().await;
    let _ = frames.try_recv().unwrap();
    relay.drawn(5);
    relay.sync().await;
    assert_eq!(acks(&log), vec![10]);
}

// Catches: the stream running with nobody listening, or not resuming with a fresh frame.
#[tokio::test]
async fn the_stream_runs_only_while_a_consumer_is_attached() {
    let log = Log::default();
    let (relay, _frames) = tab(1, &log).await;
    let (sink, mut fresh) = mpsc::unbounded_channel();
    relay.attach(sink.clone());
    relay.detach(sink.clone());
    relay.sync().await;
    assert_eq!(log.lock().unwrap().last(), Some(&Call::Stop));
    relay.attach(sink);
    relay.frame(raw(30));
    relay.sync().await;
    assert_eq!(fresh.try_recv().unwrap().seq, 1);
}

// Catches: a late detach of a replaced consumer stopping its successor's stream.
#[tokio::test]
async fn a_stale_detach_does_not_stop_the_new_consumer() {
    let log = Log::default();
    let (relay, _first) = tab(1, &log).await;
    let (old, _old_rx) = mpsc::unbounded_channel();
    relay.attach(old.clone());
    let (new, mut new_rx) = mpsc::unbounded_channel();
    relay.attach(new);
    relay.detach(old);
    relay.frame(raw(40));
    relay.sync().await;
    assert!(new_rx.try_recv().is_ok());
    assert_ne!(log.lock().unwrap().last(), Some(&Call::Stop));
}

// Catches: the stream continuing while the tab is hidden, then not restarting on show.
#[tokio::test]
async fn hiding_stops_the_stream_and_showing_restarts_with_the_current_viewport() {
    let log = Log::default();
    let (relay, mut frames) = tab(1, &log).await;
    relay.viewport(Viewport {
        width: 0,
        height: 0,
        dpr: 2.0,
    });
    relay.frame(raw(10));
    relay.sync().await;
    assert!(
        frames.try_recv().is_err(),
        "a frame that raced the stop must be dropped"
    );
    let wide = Viewport {
        width: 1024,
        height: 768,
        dpr: 1.0,
    };
    relay.viewport(wide);
    relay.sync().await;
    let calls = log.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![
            Call::Attach(1),
            Call::Start(VIEW),
            Call::Stop,
            Call::Start(wide)
        ]
    );
}

// Catches: starting a second cast over the old one, leaving its capture bounds in use.
#[tokio::test]
async fn a_visible_resize_stops_the_old_cast_before_starting_at_the_new_size() {
    let log = Log::default();
    let (relay, _frames) = tab(1, &log).await;
    let narrow = Viewport { width: 500, ..VIEW };
    relay.viewport(narrow);
    relay.sync().await;
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            Call::Attach(1),
            Call::Start(VIEW),
            Call::Stop,
            Call::Start(narrow)
        ]
    );
}

// Catches: a resize to the same size restarting the screencast (frame churn on every layout pass).
#[tokio::test]
async fn an_unchanged_viewport_does_not_restart() {
    let log = Log::default();
    let (relay, _frames) = tab(1, &log).await;
    relay.viewport(VIEW);
    relay.sync().await;
    assert_eq!(
        log.lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Call::Start(_)))
            .count(),
        1
    );
}

// Catches: focus emulation enabled once per browser instead of once per attached target.
#[tokio::test]
async fn every_target_enables_focus_emulation_before_its_first_start() {
    let log = Log::default();
    let (_a, _fa) = tab(1, &log).await;
    let (_b, _fb) = tab(2, &log).await;
    let calls = log.lock().unwrap().clone();
    let attach = |t| calls.iter().position(|c| *c == Call::Attach(t)).unwrap();
    let first_start = calls
        .iter()
        .position(|c| matches!(c, Call::Start(_)))
        .unwrap();
    assert!(attach(1) < first_start);
    assert!(calls.contains(&Call::Attach(2)));
}

// Catches: a new consumer on a static page waiting forever for a frame.
#[tokio::test]
async fn a_new_consumer_restarts_the_screencast() {
    let log = Log::default();
    let (relay, _old) = tab(1, &log).await;
    let (sink, mut fresh) = mpsc::unbounded_channel();
    relay.attach(sink);
    relay.frame(raw(20));
    relay.sync().await;
    assert_eq!(
        log.lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Call::Start(_)))
            .count(),
        2
    );
    assert_eq!(fresh.try_recv().unwrap().seq, 1);
}

// Catches: a header that disagrees with the JPEG, or a wrong field order the UI cannot parse.
#[test]
fn a_frame_encodes_as_seq_width_height_then_jpeg() {
    let frame = Frame {
        seq: 7,
        width: 1600,
        height: 1200,
        jpeg: jpeg(1600, 1200),
    };
    let bytes = frame.encode();
    let field = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
    assert_eq!((field(0), field(1), field(2)), (7, 1600, 1200));
    assert_eq!(&bytes[FRAME_HEADER_LEN..], &frame.jpeg[..]);
    assert_eq!(jpeg_size(&frame.jpeg), Some((1600, 1200)));
    assert_eq!(jpeg_size(b"not a jpeg"), None);
}
