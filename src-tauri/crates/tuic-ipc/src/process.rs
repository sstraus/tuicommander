//! The only place that creates a child-process `Command`. Clippy
//! `disallowed-methods` rejects `std::process::Command::new` and
//! `tokio::process::Command::new` everywhere else.
//!
//! On Windows a console program started by a process without a console (the
//! desktop app, a detached runner, a browser native-messaging host) gets a new
//! console window. Each `git rev-parse` on a tab switch then flashes a window.
//! [`background_command`] sets `CREATE_NO_WINDOW` so the child runs without
//! one. On every other platform the builders are a plain `Command::new`.

use std::ffi::OsStr;
use std::process::Command;

/// A command for a non-interactive child: no console window on Windows. Use this one.
///
/// A later `creation_flags` call replaces the flag, so a caller that sets its
/// own flags must include `CREATE_NO_WINDOW` again.
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = plain(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// The async form of [`background_command`].
#[cfg(feature = "tokio")]
pub fn background_tokio_command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    tokio::process::Command::from(background_command(program))
}

/// A command that keeps the default console behaviour: on Windows the child
/// shares the caller's console, or opens its own window when the caller has
/// none. Use it only for a child that must show a window (a terminal or an
/// editor the user opens) or that must share the terminal of a console
/// program (the `tuic` CLI). Every caller states why.
pub fn console_command(program: impl AsRef<OsStr>) -> Command {
    plain(program)
}

#[allow(clippy::disallowed_methods)]
fn plain(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

/// Resolve a Windows system executable independently of the shell PATH.
pub fn system32_exe(exe: &str) -> String {
    if cfg!(windows) {
        // No quoting: `SystemRoot` holds no spaces, and a quoted first token
        // makes `cmd /C` apply its own quote-stripping rule to the whole line.
        format!(
            "{}\\System32\\{exe}",
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string())
        )
    } else {
        exe.to_string()
    }
}
