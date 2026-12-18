//! Reaps a headless browser that a crashed TUIC run left holding the shared
//! profile. A dead owner's stale lock is left to Chromium, as Design Mode does.
use std::path::Path;
#[cfg(any(unix, test))]
use tuic_ipc::paths::CanonicalPath as _;

#[cfg(any(unix, test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReapPlan {
    Nothing,
    Terminate(u32),
}

/// `lock` is the `SingletonLock` link target, `<host>-<pid>`. A live pid is ours
/// only when its argv names this profile: after a reboot the pid may belong to
/// an unrelated process, which must never be signalled.
#[cfg(any(unix, test))]
pub(crate) fn plan(
    lock: Option<&str>,
    hostname: &str,
    argv_of: impl Fn(u32) -> Option<Vec<String>>,
    profile: &Path,
) -> ReapPlan {
    let Some((host, pid)) = lock.and_then(|lock| lock.rsplit_once('-')) else {
        return ReapPlan::Nothing;
    };
    let Some(pid) = pid
        .parse::<u32>()
        .ok()
        .filter(|pid| *pid > 0 && i32::try_from(*pid).is_ok())
    else {
        return ReapPlan::Nothing;
    };
    if host != hostname {
        return ReapPlan::Nothing;
    }
    let owns = argv_of(pid).is_some_and(|argv| {
        argv.iter().enumerate().any(|(index, arg)| {
            let value = arg.strip_prefix("--user-data-dir=").or_else(|| {
                (arg == "--user-data-dir")
                    .then(|| argv.get(index + 1).map(String::as_str))
                    .flatten()
            });
            value.is_some_and(|value| same_path(Path::new(value), profile))
        })
    });
    if owns {
        ReapPlan::Terminate(pid)
    } else {
        ReapPlan::Nothing
    }
}

#[cfg(any(unix, test))]
fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || matches!((left.canonicalize_verbatim(), right.canonicalize_verbatim()), (Ok(l), Ok(r)) if l == r)
}

/// Terminates the orphan owning `profile`; true when one was ended.
#[cfg(unix)]
pub(crate) async fn reap(profile: &Path) -> bool {
    use std::time::Duration;

    let Ok(lock) = std::fs::read_link(profile.join("SingletonLock")) else {
        return false;
    };
    let mut host = [0u8; 256];
    // SAFETY: gethostname writes at most the length of this initialized buffer.
    if unsafe { libc::gethostname(host.as_mut_ptr().cast(), host.len()) } != 0 {
        return false;
    }
    let end = host.iter().position(|b| *b == 0).unwrap_or(host.len());
    let hostname = String::from_utf8_lossy(&host[..end]).into_owned();
    let ReapPlan::Terminate(pid) = plan(
        lock.to_str(),
        &hostname,
        crate::process_env::read_process_argv,
        profile,
    ) else {
        return false;
    };
    let pid = pid as libc::pid_t;
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        // SAFETY: pid was proven to run this profile's browser just above.
        unsafe { libc::kill(pid, signal) };
        for _ in 0..50 {
            // SAFETY: signal zero only observes the process.
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    false
}

// DEFERRED (2026-11-29) — Windows exposes no owner pid in the profile's lockfile, so an
// orphan headless browser there is not reaped; a second launch then fails with the usual
// launch error. Needs a process scan by --user-data-dir; unmeasured on Windows (S0).
#[cfg(not(unix))]
pub(crate) async fn reap(_profile: &Path) -> bool {
    false
}
