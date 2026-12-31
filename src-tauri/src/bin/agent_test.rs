//! Dedicated desktop verification executable. Never replaces the daily binary.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Retain the launcher's slot through supervisor death, but never pass it to
    // terminal children: they can outlive this desktop process.
    #[cfg(unix)]
    if let Some(descriptor) = std::env::var_os("TUIC_AGENT_TEST_LOCK_FD") {
        let descriptor: i32 = descriptor
            .to_str()
            .expect("agent-test lock descriptor must be UTF-8")
            .parse()
            .expect("agent-test lock descriptor must be an integer");
        // SAFETY: fcntl operates on the inherited descriptor without taking ownership.
        assert!(
            unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) } != -1,
            "agent-test lock descriptor: {}",
            std::io::Error::last_os_error()
        );
    }
    tuicommander_lib::run_agent_test(tauri::generate_context!())
}
