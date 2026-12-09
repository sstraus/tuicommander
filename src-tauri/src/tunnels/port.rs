use std::net::SocketAddr;
use tokio::net::TcpListener;

/// Check if a local port is available by attempting to bind on 127.0.0.1.
/// Returns Ok(()) if available, Err(message) explaining why not.
pub async fn check_local_port(port: u16) -> Result<(), String> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    match TcpListener::bind(addr).await {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(format!(
            "local port {port} requires elevated privileges (ports < 1024 need root)"
        )),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            Err(format!("local port {port} is already in use"))
        }
        Err(e) => Err(format!("local port {port} unavailable: {e}")),
    }
}

/// True when `argv` is an ssh started by TUICommander: the binary is named
/// `ssh` and the arguments carry the control path option every tunnel ssh gets.
/// A user's own `ssh -L` on the same port has neither a marker nor our socket.
#[cfg(unix)]
fn is_tunnel_ssh(argv: &[String]) -> bool {
    argv.first().is_some_and(|binary| binary.ends_with("ssh"))
        && argv
            .iter()
            .skip(1)
            .any(|word| word == super::command::CONTROL_PATH_OPTION)
}

/// Whether `pid` is one of our tunnel `ssh` processes, read natively (a sandboxed
/// host refuses to exec `ps`, and there the old check read "not ssh" for
/// everything and the orphan survived). An unreadable argv is *not* ours: never
/// signal a process whose ownership cannot be established.
#[cfg(unix)]
fn is_tunnel_ssh_process(pid: u32) -> bool {
    tuic_core::process_info::info(pid)
        .and_then(|process| process.argv.ok())
        .is_some_and(|argv| is_tunnel_ssh(&argv))
}

/// Kill orphaned TUICommander tunnel SSH processes holding a local port.
/// Uses `lsof` to find PIDs, then verifies each is one of our `ssh` tunnels
/// (natively, see [`is_tunnel_ssh_process`]) before sending SIGTERM.
#[cfg(unix)]
pub async fn kill_ssh_on_port(port: u16) {
    let output = tokio::process::Command::new("lsof")
        .args(["-ti", &format!("tcp:{port}"), "-sTCP:LISTEN"])
        .output()
        .await;

    let Ok(output) = output else { return };
    terminate_tunnel_ssh_pids(&String::from_utf8_lossy(&output.stdout));
}

/// SIGTERM every pid in `lsof -t` output that is one of our tunnel `ssh`
/// processes; anything else holding the port is left alone. Returns the pids
/// signalled.
#[cfg(unix)]
fn terminate_tunnel_ssh_pids(lsof_pids: &str) -> Vec<u32> {
    lsof_pids
        .split_whitespace()
        .filter_map(|pid| pid.parse::<u32>().ok())
        .filter(|&pid| is_tunnel_ssh_process(pid))
        .filter(|&pid| tuic_core::process_info::terminate(pid))
        .collect()
}

/// Find a free port on 127.0.0.1 by letting the OS assign one.
/// Returns the assigned port number.
pub async fn find_free_port() -> std::io::Result<u16> {
    let addr: SocketAddr = ([127, 0, 0, 1], 0).into();
    let listener = TcpListener::bind(addr).await?;
    Ok(listener.local_addr()?.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a user's own `ssh -L` (or any `*ssh`) on the port being killed
    // because only the binary name was checked (review #174, 3204-df21).
    #[cfg(unix)]
    #[test]
    fn is_tunnel_ssh_requires_the_tuic_control_path() {
        use crate::tunnels::{command::build_ssh_args, profile::TunnelProfile};
        let profile = TunnelProfile::new("p", "h", "u");
        let mut ours = vec!["/usr/bin/ssh".to_string()];
        ours.extend(build_ssh_args(&profile));
        let words =
            |line: &str| -> Vec<String> { line.split_whitespace().map(str::to_string).collect() };
        assert!(is_tunnel_ssh(&ours));
        assert!(!is_tunnel_ssh(&words("/usr/bin/ssh -N -L 9000:r:1 u@h")));
        assert!(!is_tunnel_ssh(&words(
            "/opt/other -o ControlPath=~/.ssh/tuic-%C"
        )));
        assert!(!is_tunnel_ssh(&[]));
    }

    // Catches: a process whose argv cannot be read being signalled (ownership unknown),
    // or a pid that no longer exists being treated as ours.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_or_missing_process_is_never_ours() {
        assert!(!is_tunnel_ssh_process(u32::MAX - 1));
        // pid 1 belongs to another user: its argv is PermissionDenied for us.
        if tuic_core::process_info::info(1).is_some_and(|p| p.argv.is_err()) {
            assert!(!is_tunnel_ssh_process(1));
        }
    }

    /// The positive half: one of our tunnel `ssh` processes among the port's holders
    /// is terminated; a user's own `ssh` (no marker), a non-ssh holder and junk lines
    /// are not. The `ssh` is the identity probe installed under that name (a copied
    /// system binary would be SIGKILLed by the sandbox), blocked reading a pipe nobody
    /// writes.
    #[cfg(unix)]
    #[test]
    fn only_our_tunnel_ssh_holding_the_port_is_terminated() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let spawn = |name: &str, marked: bool| {
            let probe = tuic_test_support::install_identity_probe(dir.path(), name);
            let mut command = std::process::Command::new(probe);
            if marked {
                command.arg(super::super::command::CONTROL_PATH_OPTION);
            }
            command
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("spawn the identity probe")
        };
        let mut ours = spawn("ssh", true);
        let mut users_own = spawn("ssh", false);
        let mut other = spawn("not-an-ssh-daemon", true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !is_tunnel_ssh_process(ours.id()) {
            assert!(
                std::time::Instant::now() < deadline,
                "the ssh probe never showed up"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let signalled = terminate_tunnel_ssh_pids(&format!(
            "{}\n{}\n{}\nnot-a-pid\n",
            ours.id(),
            users_own.id(),
            other.id()
        ));

        assert_eq!(signalled, vec![ours.id()]);
        let status = ours.wait().expect("reap the ssh probe");
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGTERM), "{status:?}");
        for survivor in [&mut users_own, &mut other] {
            assert!(
                matches!(survivor.try_wait(), Ok(None)),
                "a holder that is not our tunnel ssh must survive"
            );
            let _ = survivor.kill();
            let _ = survivor.wait();
        }
    }

    #[tokio::test]
    async fn check_local_port_returns_err_when_bound() {
        let addr: SocketAddr = ([127, 0, 0, 1], 0).into();
        let listener = TcpListener::bind(addr).await.unwrap();
        let port = listener.local_addr().unwrap().port();

        assert!(check_local_port(port).await.is_err());
    }

    #[tokio::test]
    async fn check_local_port_returns_ok_for_free_port() {
        // Catches: an available bind being reported as occupied. Let the OS
        // choose the free port inside the check, rather than release one first.
        assert_eq!(check_local_port(0).await, Ok(()));
    }

    #[tokio::test]
    async fn find_free_port_returns_valid_port() {
        let port = find_free_port().await.unwrap();
        assert!(port > 0);
    }

    #[tokio::test]
    async fn find_free_port_returns_different_ports() {
        let port1 = find_free_port().await.unwrap();
        let port2 = find_free_port().await.unwrap();
        assert_ne!(port1, port2);
    }
}
