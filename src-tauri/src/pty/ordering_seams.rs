//! Test-only pause points inside the PTY reader and frame ticker.
//!
//! Each point sits where one thread has just released shared state and the
//! other may run. A test arms a point to run the competing step right there, so
//! the interleaving under test is the only one that can happen. A race that
//! happens to come out in order proves nothing.

use std::collections::HashMap;
use std::sync::LazyLock;

use parking_lot::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Point {
    /// The ticker ended a stalled synchronized update and released the vt lock.
    SyncTimeoutFlushed,
    /// The reader told the ticker to stop.
    ReaderStopped,
}

type Seam = Box<dyn FnOnce() + Send>;

static SEAMS: LazyLock<Mutex<HashMap<(Point, String), Seam>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Run `seam` the next time `session_id` reaches `point`, on that thread.
pub(super) fn arm(point: Point, session_id: &str, seam: impl FnOnce() + Send + 'static) {
    SEAMS
        .lock()
        .insert((point, session_id.to_owned()), Box::new(seam));
}

pub(super) fn reach(point: Point, session_id: &str) {
    let seam = SEAMS.lock().remove(&(point, session_id.to_owned()));
    if let Some(seam) = seam {
        seam();
    }
}
