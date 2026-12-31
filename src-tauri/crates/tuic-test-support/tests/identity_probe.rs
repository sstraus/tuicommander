// The identity probe `build.rs` compiles, and `install_identity_probe`: the
// stand-in tests exec wherever they need a process with a specific name.

use std::io::{Read, Write};
#[cfg(unix)]
use std::path::Path;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::Child;
use std::process::Stdio;

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir_in(tuic_test_support::test_temp_root()).unwrap()
}

/// A probe that stays alive blocked on its open stdin, as the tests use it. Unix only, like the
/// tests that use it: on Windows they are compiled out and `-D warnings` rejects the dead helper.
#[cfg(unix)]
fn spawn_blocked(exe: &Path) -> Child {
    with_stall_note(&format!("spawn {}", exe.display()), || {
        tuic_ipc::process::background_command(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    })
}

#[cfg(unix)]
fn reap(mut child: Child) {
    with_stall_note(&format!("kill and reap owned pid {}", child.id()), || {
        let _ = child.kill();
        let _ = child.wait();
    });
}

#[test]
fn the_built_probe_exists_outside_any_test_dir() {
    let bin = tuic_test_support::identity_probe_bin();
    assert!(bin.is_file(), "{} was not built", bin.display());
    assert!(
        bin.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("tuic-identity-probe"),
        "{}",
        bin.display()
    );
}

#[test]
fn print_mode_prints_its_words_and_exits_zero() {
    let dir = scratch();
    let exe = tuic_test_support::install_identity_probe(dir.path(), "tool");
    let out = tuic_ipc::process::background_command(&exe)
        .args(["--print", "tuic-native-fixture", "two"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    assert_eq!(out.stdout, b"tuic-native-fixture two\n");
    assert_eq!(out.stderr, [] as [u8; 0]);
}

#[test]
fn default_mode_copies_stdin_to_stdout_until_eof() {
    let dir = scratch();
    let exe = tuic_test_support::install_identity_probe(dir.path(), "cat-like");
    let mut child = tuic_ipc::process::background_command(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let payload: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
    let mut stdin = child.stdin.take().unwrap();
    let writer = {
        let payload = payload.clone();
        std::thread::spawn(move || stdin.write_all(&payload).unwrap())
    };
    let mut echoed = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut echoed)
        .unwrap();
    writer.join().unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(echoed, payload, "stdin must come back byte for byte");
}

#[test]
fn default_mode_stays_alive_while_stdin_is_open() {
    let dir = scratch();
    let exe = tuic_test_support::install_identity_probe(dir.path(), "daemon");
    let mut child = tuic_ipc::process::background_command(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        child.try_wait().unwrap().is_none(),
        "the probe exited with its stdin still open"
    );
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success(), "EOF on stdin exits 0");
}

/// The reason the probe exists: a relocated Apple platform binary is
/// SIGKILLed on exec in the agent sandbox. The probe, copied anywhere under
/// any name, must exit on its own terms — never by a signal.
#[cfg(unix)]
#[test]
fn an_installed_copy_runs_under_any_name_without_being_killed() {
    use std::os::unix::process::ExitStatusExt;
    let dir = scratch();
    for name in ["claude", "bash", "codex", "git", "direnv", "tuic-remote"] {
        let exe = tuic_test_support::install_identity_probe(dir.path(), name);
        let status = with_stall_note(&format!("run {} --print", exe.display()), || {
            tuic_test_support::probe_stall_phase(&format!("status: spawn {}", exe.display()));
            let mut child = tuic_ipc::process::background_command(&exe)
                .arg("--print")
                .spawn()
                .unwrap();
            tuic_test_support::probe_stall_phase(&format!(
                "status: wait for child pid={}",
                child.id()
            ));
            let status = child.wait().unwrap();
            tuic_test_support::probe_stall_phase("status: wait complete");
            status
        });
        assert_eq!(status.signal(), None, "{name} was killed: {status:?}");
        assert!(status.success(), "{name}: {status:?}");
    }
}

/// Report the operation that has not returned, without attributing its cause.
#[cfg(unix)]
fn with_stall_note<T>(phase: &str, operation: impl FnOnce() -> T) -> T {
    tuic_test_support::probe_stall_phase(phase);
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    let phase = phase.to_owned();
    let note = std::thread::spawn(move || {
        if matches!(
            waiting.recv_timeout(std::time::Duration::from_secs(20)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            eprintln!("identity probe operation has not returned after 20 s: {phase}");
        }
    });
    let result = operation();
    drop(done);
    note.join().unwrap();
    tuic_test_support::probe_stall_phase("operation: complete");
    result
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn canonical(path: &Path) -> PathBuf {
    tuic_ipc::paths::canonical_path(path).unwrap()
}

/// What production identity detection reads (`proc_pidpath` on macOS,
/// `/proc/<pid>/exe` on Linux) is the installed path itself — the property a
/// symlink, a script or `exec -a` does not have.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn the_os_reports_the_installed_path_as_the_process_executable() {
    let dir = scratch();
    let exe = tuic_test_support::install_identity_probe(dir.path(), "pi/tool");
    let child = spawn_blocked(&exe);
    let reported = tuic_core::process_info::exe(child.id());
    let pid = child.id();
    reap(child);
    assert_eq!(
        reported.as_deref().map(canonical),
        Some(canonical(&exe)),
        "pid {pid}"
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn ps_output(ps: &Path, args: &[&str]) -> std::process::Output {
    with_stall_note(&format!("output {} {args:?}", ps.display()), || {
        tuic_test_support::probe_stall_phase("output: spawn with piped stdout/stderr");
        let child = tuic_ipc::process::background_command(ps)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        tuic_test_support::probe_stall_phase(&format!(
            "output: collect/wait for child pid={}",
            child.id()
        ));
        let output = child.wait_with_output().unwrap();
        tuic_test_support::probe_stall_phase("output: collect/wait complete");
        output
    })
}

/// Installed as `ps`, the probe answers `-p <pid> -o comm=` with the pid's
/// executable path, no header — what `remote_deploy`'s `verified_kill` reads.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn ps_personality_reports_a_live_pid_s_executable() {
    let dir = scratch();
    let ps = tuic_test_support::install_identity_probe(dir.path(), "bin/ps");
    let target = tuic_test_support::install_identity_probe(dir.path(), "tuic-remote");
    let child = spawn_blocked(&target);
    let pid = child.id().to_string();
    let spaced = ps_output(&ps, &["-p", &pid, "-o", "comm="]);
    let joined = ps_output(&ps, &[&format!("-p{pid}"), "-ocomm="]);
    let flag = ps_output(
        tuic_test_support::identity_probe_bin(),
        &["--ps", "-p", &pid, "-o", "comm="],
    );
    reap(child);
    for out in [&spaced, &joined, &flag] {
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(text.lines().count(), 1, "one line, no header: {text:?}");
        let printed = PathBuf::from(text.trim());
        assert_eq!(printed.file_name().unwrap(), "tuic-remote");
        // The shell code keeps only `${C##*/}`; the whole path must match too.
        assert_eq!(canonical(&printed), canonical(&target));
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn ps_personality_fails_for_a_gone_pid_and_rejects_unknown_options() {
    let dir = scratch();
    let ps = tuic_test_support::install_identity_probe(dir.path(), "ps");
    let target = tuic_test_support::install_identity_probe(dir.path(), "gone");
    let child = spawn_blocked(&target);
    let pid = child.id().to_string();
    reap(child);
    let gone = ps_output(&ps, &["-p", &pid, "-o", "comm="]);
    assert_eq!(gone.status.code(), Some(1), "{gone:?}");
    assert_eq!(gone.stdout, [] as [u8; 0]);

    for args in [
        &["-ax"][..],
        &["-p", "1", "-o", "pid="][..],
        &["-p", "x", "-o", "comm="][..],
        &["-o", "comm="][..],
        &["-p"][..],
    ] {
        let out = ps_output(&ps, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

/// Under its own name the probe is NOT `ps`: `-p` is just stdin-echo input
/// it ignores, so a test cannot get the ps personality by accident.
#[test]
fn only_the_name_ps_or_the_flag_selects_the_ps_personality() {
    let dir = scratch();
    let exe = tuic_test_support::install_identity_probe(dir.path(), "psx");
    let out = tuic_ipc::process::background_command(&exe)
        .args(["-p", "1", "-o", "comm="])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        out.stdout.is_empty(),
        "echo mode with empty stdin prints nothing"
    );
}
