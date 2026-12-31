//! Which sessions of a bot's connection are forks of its conversation.
//!
//! A fork runs in the bot's process under the bot's identity, but the bot's mail, wakes and
//! interruptions belong to the main conversation only. The actor writes this record; the
//! manager and the MCP channel read it.

use std::collections::HashSet;

use parking_lot::Mutex;

#[derive(Default)]
pub(super) struct BotForks(Mutex<Forks>);

#[derive(Default)]
struct Forks {
    sessions: HashSet<String>,
    /// The conversation of a `session/fork` that the program has not answered yet.
    source: Option<String>,
}

impl BotForks {
    pub(super) fn start(&self, source: &str) {
        self.0.lock().source = Some(source.to_owned());
    }

    /// The program answered: `fork` is the new session, or `None` after a refusal.
    pub(super) fn answered(&self, fork: Option<&str>) {
        let mut forks = self.0.lock();
        forks.source = None;
        forks.sessions.extend(fork.map(str::to_owned));
    }

    pub(super) fn contains(&self, session: &str) -> bool {
        self.0.lock().sessions.contains(session)
    }

    /// The same for a session that calls a tool. The program can start the tools of a fork
    /// before it answers with the id, so until then every other session counts as the fork.
    pub(super) fn calls_from(&self, session: &str) -> bool {
        let forks = self.0.lock();
        forks.sessions.contains(session)
            || forks
                .source
                .as_deref()
                .is_some_and(|source| source != session)
    }
}
