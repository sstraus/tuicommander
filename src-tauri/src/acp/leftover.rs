//! Ends the commands that an ACP program leaves behind when its connection ends.
//!
//! A program runs a background command in a process group of its own. The SDK
//! signals only the group of the program, and it kills that group as soon as the
//! program exits. A program that exits without waiting for its commands, for
//! example an adapter in front of another CLI, therefore leaves them running
//! with no parent. After that nothing connects them to TUICommander, so they are
//! collected before the connection ends and signalled after it.

use super::AcpConnectionId;

/// Names the connection in the environment of the program that TUICommander
/// starts for it. The SDK does not tell the PID of that program.
pub(super) const CONNECTION_ENV: &str = "TUIC_ACP_CONNECTION";

pub(super) fn connection_env_value(connection_id: AcpConnectionId) -> String {
    connection_id.0.to_string()
}

#[cfg(unix)]
pub(super) use unix::Commands;

#[cfg(unix)]
mod unix {
    use std::time::{Duration, SystemTime};

    use tuic_core::process_env::read_process_env_var;
    use tuic_core::process_info::{self, NativeProcessSource, ProcessSource as _};

    use super::{AcpConnectionId, CONNECTION_ENV, connection_env_value};

    /// How long a command has to end after `SIGTERM` before `SIGKILL`.
    const TERMINATE_GRACE: Duration = Duration::from_millis(500);
    const POLL: Duration = Duration::from_millis(25);

    /// The live descendants of one program, each with its start time: a PID
    /// alone can belong to another process by the time it is signalled.
    pub(in crate::acp) struct Commands(Vec<(u32, SystemTime)>);

    impl Commands {
        /// Collect them while the program of this connection still runs. Only a
        /// direct child of TUICommander that carries this connection's id counts
        /// as the program.
        pub(in crate::acp) fn of(connection_id: AcpConnectionId) -> Self {
            let expected = connection_env_value(connection_id);
            let Some(program) = process_info::children(std::process::id())
                .unwrap_or_default()
                .into_iter()
                .find(|&pid| {
                    read_process_env_var(pid, CONNECTION_ENV).as_deref() == Some(expected.as_str())
                })
            else {
                return Self::not_collected(&expected, "agent process not found");
            };
            let Some(parents) = crate::pty::process_parent_map() else {
                return Self::not_collected(&expected, "process list not readable");
            };
            Self(
                crate::pty::descendants_from_parent_map(&parents, program)
                    .into_iter()
                    .filter_map(|pid| Some((pid, NativeProcessSource.start_time(pid)?)))
                    .collect(),
            )
        }

        /// Says that a command can stay alive after this connection.
        fn not_collected(connection_id: &str, reason: &str) -> Self {
            tracing::warn!(
                source = "acp",
                connection_id,
                reason,
                "Commands of the agent are not cleaned up"
            );
            Self(Vec::new())
        }

        /// End those that outlived the program.
        pub(in crate::acp) async fn end(mut self) {
            self.keep_running();
            if self.0.is_empty() {
                return;
            }
            tracing::info!(
                source = "acp",
                count = self.0.len(),
                "Ending commands that the agent left running"
            );
            self.signal(libc::SIGTERM);
            let deadline = tokio::time::Instant::now() + TERMINATE_GRACE;
            while tokio::time::Instant::now() < deadline {
                tokio::time::sleep(POLL).await;
                self.keep_running();
                if self.0.is_empty() {
                    return;
                }
            }
            self.signal(libc::SIGKILL);
        }

        fn keep_running(&mut self) {
            self.0
                .retain(|&(pid, started)| NativeProcessSource.start_time(pid) == Some(started));
        }

        fn signal(&self, signal: libc::c_int) {
            for &(pid, started) in &self.0 {
                if NativeProcessSource.start_time(pid) == Some(started) {
                    process_info::signal(pid, signal);
                }
            }
        }
    }
}

/// Windows reports no start time for a process, so none can be verified there.
#[cfg(not(unix))]
pub(super) struct Commands;

#[cfg(not(unix))]
impl Commands {
    pub(super) fn of(_connection_id: AcpConnectionId) -> Self {
        Self
    }

    pub(super) async fn end(self) {}
}
