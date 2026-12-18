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

/// True when `command_line` is an ssh started by TUICommander: the binary is
/// named `ssh` and carries the control path option every tunnel ssh gets.
/// A user's own `ssh -L` on the same port has neither a marker nor our socket.
#[cfg(unix)]
fn is_tunnel_ssh(command_line: &str) -> bool {
    let mut words = command_line.split_whitespace();
    words.next().is_some_and(|binary| binary.ends_with("ssh"))
        && words.any(|word| word == super::command::CONTROL_PATH_OPTION)
}

/// Kill orphaned TUICommander tunnel SSH processes holding a local port.
/// Uses `lsof` to find PIDs, then verifies each natively (see
/// [`is_our_tunnel_ssh`]) is one of our `ssh` tunnels before sending SIGTERM.
#[cfg(unix)]
pub async fn kill_ssh_on_port(port: u16) {
    let output = tuic_ipc::process::background_tokio_command("lsof")
        .args(["-ti", &format!("tcp:{port}"), "-sTCP:LISTEN"])
        .output()
        .await;

    let Ok(output) = output else { return };
    terminate_ssh_pids(&String::from_utf8_lossy(&output.stdout));
}

/// SIGTERM every pid in `lsof -t` output that is one of our tunnel `ssh`
/// processes; anything else holding the port is left alone. Returns the pids signalled.
#[cfg(unix)]
fn terminate_ssh_pids(lsof_pids: &str) -> Vec<u32> {
    lsof_pids
        .split_whitespace()
        .filter_map(|pid| pid.parse::<u32>().ok())
        .filter(|&pid| is_our_tunnel_ssh(pid))
        .filter(|&pid| tuic_core::process_info::terminate(pid))
        .collect()
}

/// Whether `pid` runs an `ssh` binary, by executable path or kernel name.
/// Replaces `ps -p <pid> -o comm=`, which a sandboxed host refuses to exec —
/// there the check read "not ssh" for everything and the orphan survived.
#[cfg(unix)]
fn is_ssh_process(pid: u32) -> bool {
    // The executable path when it is readable; the kernel name only as a fallback. On
    // macOS `comm` is cut at 16 bytes, so `xxxxxxxxxxxxxssh-agent-helper` reads
    // `xxxxxxxxxxxxxssh`: trusting it over a readable path would SIGTERM an unrelated listener.
    match tuic_core::process_info::exe(pid) {
        Some(exe) => names_ssh(&exe.to_string_lossy()),
        None => tuic_core::process_info::info(pid).is_some_and(|process| names_ssh(&process.comm)),
    }
}

/// Whether `pid` is an `ssh` binary whose argv carries our tunnel control path.
/// Unreadable argv is not ours: the port is left to its unknown owner.
#[cfg(unix)]
fn is_our_tunnel_ssh(pid: u32) -> bool {
    is_ssh_process(pid)
        && tuic_core::process_info::info(pid)
            .and_then(|process| process.argv.ok())
            .is_some_and(|argv| is_tunnel_ssh(&argv.join(" ")))
}

/// The `ends_with("ssh")` rule the `ps comm` check applied.
#[cfg(unix)]
fn names_ssh(name: &str) -> bool {
    name.trim().ends_with("ssh")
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
        let ours = build_ssh_args(&profile).join(" ");
        assert!(is_tunnel_ssh(&format!("/usr/bin/{ours}")));
        assert!(!is_tunnel_ssh("/usr/bin/ssh -N -L 9000:r:1 u@h"));
        assert!(!is_tunnel_ssh("/opt/other -o ControlPath=~/.ssh/tuic-%C"));
    }

    #[cfg(unix)]
    #[test]
    fn ssh_detection_reads_the_process_natively() {
        assert!(names_ssh("/usr/bin/ssh"));
        assert!(names_ssh("ssh"));
        assert!(!names_ssh("/bin/sleep"));
        let mut sleeper = tuic_ipc::process::background_command("/bin/sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let is_ssh = is_ssh_process(sleeper.id());
        let _ = sleeper.kill();
        let _ = sleeper.wait();
        assert!(!is_ssh, "a sleep is not an ssh");
    }

    /// The positive half: our tunnel `ssh` among the port's holders is
    /// terminated; a user's `ssh` without our control path, a non-ssh holder
    /// and junk lines are not. The `ssh` is the
    /// identity probe installed under that name (a copied system binary would
    /// be SIGKILLed by the sandbox), blocked reading a pipe nobody writes.
    #[cfg(unix)]
    #[test]
    fn an_ssh_holding_the_port_is_terminated_and_nothing_else() {
        let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let spawn = |name: &str, args: &[&str]| {
            let probe = tuic_test_support::install_identity_probe(dir.path(), name);
            tuic_ipc::process::background_command(probe)
                .args(args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("spawn the identity probe")
        };
        let control = super::super::command::CONTROL_PATH_OPTION;
        let mut ssh = spawn("ssh", &["-N", "-o", control]);
        let mut users_ssh = spawn("user/ssh", &["-N", "-L", "9000:r:1"]);
        let mut other = spawn("not-an-ssh-daemon", &[]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !is_our_tunnel_ssh(ssh.id()) {
            assert!(
                std::time::Instant::now() < deadline,
                "the ssh probe never showed up"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let signalled = terminate_ssh_pids(&format!(
            "{}\n{}\n{}\nnot-a-pid\n",
            ssh.id(),
            users_ssh.id(),
            other.id()
        ));

        assert_eq!(signalled, vec![ssh.id()]);
        let status = ssh.wait().expect("reap the ssh probe");
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGTERM), "{status:?}");
        assert!(
            matches!(other.try_wait(), Ok(None)),
            "a non-ssh holder must survive"
        );
        assert!(
            matches!(users_ssh.try_wait(), Ok(None)),
            "a user's own ssh must survive"
        );
        for mut child in [other, users_ssh] {
            let _ = child.kill();
            let _ = child.wait();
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
