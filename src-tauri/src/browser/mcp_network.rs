//! The page's network requests as the agent sees them: url, status, timing and
//! size, in a ring like the console. Fed by the Network domain.
use std::collections::VecDeque;

const KEEP: usize = 300;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Request {
    pub id: String,
    pub method: String,
    pub url: String,
    pub status: Option<i64>,
    pub mime: Option<String>,
    pub bytes: Option<u64>,
    pub started: f64,
    pub ms: Option<u64>,
    pub failed: bool,
}

#[derive(Default)]
pub(crate) struct Ring(VecDeque<Request>);

impl Ring {
    pub(crate) fn started(&mut self, id: &str, method: &str, url: &str, at: f64) {
        self.0.push_back(Request {
            id: id.into(),
            method: method.into(),
            url: url.into(),
            status: None,
            mime: None,
            bytes: None,
            started: at,
            ms: None,
            failed: false,
        });
        while self.0.len() > KEEP {
            self.0.pop_front();
        }
    }

    fn find(&mut self, id: &str) -> Option<&mut Request> {
        self.0.iter_mut().rev().find(|r| r.id == id)
    }

    pub(crate) fn responded(&mut self, id: &str, status: i64, mime: &str) {
        if let Some(r) = self.find(id) {
            r.status = Some(status);
            r.mime = Some(mime.into());
        }
    }

    /// `at` and `started` are the browser's monotonic seconds.
    pub(crate) fn finished(&mut self, id: &str, bytes: f64, at: f64, failed: bool) {
        if let Some(r) = self.find(id) {
            r.bytes = Some(bytes.max(0.0) as u64);
            r.ms = Some(((at - r.started).max(0.0) * 1000.0) as u64);
            r.failed = failed;
        }
    }

    /// The newest `limit` requests, oldest first.
    pub(crate) fn last(&self, limit: usize) -> Vec<&Request> {
        let skip = self.0.len().saturating_sub(limit);
        self.0.iter().skip(skip).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a response or timing attached to the wrong request when ids interleave.
    #[test]
    fn updates_follow_the_request_id() {
        let mut ring = Ring::default();
        ring.started("a", "GET", "http://x/a", 1.0);
        ring.started("b", "POST", "http://x/b", 1.5);
        ring.responded("b", 201, "application/json");
        ring.finished("a", 120.0, 1.25, false);
        let all = ring.last(10);
        assert_eq!(
            (all[0].status, all[0].bytes, all[0].ms),
            (None, Some(120), Some(250))
        );
        assert_eq!(
            (all[1].status, all[1].mime.as_deref()),
            (Some(201), Some("application/json"))
        );
    }

    // Catches: the ring growing without bound on a chatty page, or limit returning the oldest entries.
    #[test]
    fn the_ring_is_bounded_and_limit_returns_the_newest() {
        let mut ring = Ring::default();
        for n in 0..(KEEP + 50) {
            ring.started(&n.to_string(), "GET", &format!("http://x/{n}"), 0.0);
        }
        assert_eq!(ring.0.len(), KEEP);
        let last = ring.last(2);
        assert_eq!(last[1].url, format!("http://x/{}", KEEP + 49));
        assert_eq!(last.len(), 2);
    }
}
