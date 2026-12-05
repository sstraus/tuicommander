//! The one open request of a kind a page can have at a time (a JS dialog, a
//! file chooser): it gets an id, and only that id may answer it.
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct Pending<T> {
    prefix: &'static str,
    seq: AtomicU64,
    current: Mutex<Option<(String, T)>>,
}

impl<T> Pending<T> {
    pub(crate) fn new(prefix: &'static str) -> Self {
        Self {
            prefix,
            seq: AtomicU64::new(0),
            current: Mutex::new(None),
        }
    }

    /// Records a new open request, replacing a stale one.
    pub(crate) fn open(&self, value: T) -> String {
        let id = format!(
            "{}{}",
            self.prefix,
            self.seq.fetch_add(1, Ordering::SeqCst) + 1
        );
        *self.current.lock().unwrap() = Some((id.clone(), value));
        id
    }

    /// Takes the request `id` names; `None` for a stale or unknown id.
    pub(crate) fn take(&self, id: &str) -> Option<T> {
        let mut current = self.current.lock().unwrap();
        if current.as_ref().is_some_and(|(open, _)| open == id) {
            return current.take().map(|(_, value)| value);
        }
        None
    }

    /// The id of the open request, if any.
    pub(crate) fn current_id(&self) -> Option<String> {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .map(|(id, _)| id.clone())
    }

    /// The request ended on its own (the tab closed the dialog): its id, if any was open.
    pub(crate) fn clear(&self) -> Option<String> {
        self.current.lock().unwrap().take().map(|(id, _)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a late answer to a dialog that already closed answering the NEXT dialog.
    #[test]
    fn only_the_open_request_can_be_answered_and_only_once() {
        let pending = Pending::new("d");
        let first = pending.open(1);
        assert_eq!(pending.take("nope"), None);
        assert_eq!(pending.take(&first), Some(1));
        assert_eq!(pending.take(&first), None, "answered once");
        let second = pending.open(2);
        assert_ne!(first, second);
        assert_eq!(
            pending.take(&first),
            None,
            "a stale id must not answer the new request"
        );
        assert_eq!(pending.take(&second), Some(2));
    }

    // Catches: a dialog the page closed itself staying on screen (no dismissal event id).
    #[test]
    fn clear_reports_the_dismissed_id_once() {
        let pending = Pending::new("d");
        assert_eq!(pending.clear(), None);
        let id = pending.open(());
        assert_eq!(pending.clear(), Some(id));
        assert_eq!(pending.clear(), None);
    }
}
