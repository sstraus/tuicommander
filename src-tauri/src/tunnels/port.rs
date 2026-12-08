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
/// Uses `lsof` to find PIDs, then verifies each is one of our `ssh` tunnels before sending SIGTERM.
#[cfg(unix)]
pub async fn kill_ssh_on_port(port: u16) {
    let output = tokio::process::Command::new("lsof")
        .args(["-ti", &format!("tcp:{port}"), "-sTCP:LISTEN"])
        .output()
        .await;

    let Ok(output) = output else { return };
    let pids = String::from_utf8_lossy(&output.stdout);
    for pid_str in pids.split_whitespace() {
        let Ok(pid) = pid_str.parse::<i32>() else {
            continue;
        };
        let ps = tokio::process::Command::new("ps")
            .args(["-p", pid_str, "-o", "command="])
            .output()
            .await;
        let is_ours = ps
            .as_ref()
            .map(|o| is_tunnel_ssh(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or(false);
        if is_ours {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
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
