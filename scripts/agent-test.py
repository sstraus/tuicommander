#!/usr/bin/env python3
"""Build and supervise the isolated macOS desktop verification binary.

Dry runs do not build, create directories, read application config, or launch TUIC.
"""
import argparse
from contextlib import ExitStack, contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parent.parent
BINARY = "tuicommander-agent-test"


def runtime_root() -> Path:
    """Where each instance's socket, pid file and stop FIFO live.

    The host temp dir (the one scripts/with-test-tmp.sh records before it
    points TMPDIR at a long per-run test root), so the socket path stays under
    the macOS Unix socket limit. TUIC_AGENT_TEST_ROOT overrides it.
    """
    override = os.environ.get("TUIC_AGENT_TEST_ROOT")
    if override:
        return Path(override)
    # $TMPDIR is the caller's scratch root (in a sandbox, the only place it may write), so the
    # runtime files live under it, never under a broader host-wide temp dir.
    host = Path(os.environ.get("TUIC_TEST_HOST_TMPDIR") or tempfile.gettempdir())
    return host / "tuic-at"


def instance_lock_path() -> Path:
    """One slot across worktrees, instance names and runtime-root overrides."""
    return Path.home() / "Library/Application Support/com.tuic.commander/agent-test/supervisor.lock"


def write_lock_holder(lock, instance: str, pid: int, started: str) -> None:
    holder = {"instance": instance, "pid": pid, "started": started}
    Path(lock.name).with_suffix(".json").write_text(json.dumps(holder) + "\n")


@contextmanager
def instance_lock(instance: str):
    path = instance_lock_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    # Never unlink the lock: waiters must continue using the same inode.
    with path.open("a") as lock:
        previous = None
        while True:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                try:
                    holder = json.loads(path.with_suffix(".json").read_text())
                    message = (f"instance {holder['instance']}, PID {holder['pid']}, "
                               f"started {holder['started']}")
                except (OSError, ValueError, KeyError, TypeError):
                    message = "holder details pending"
                if message != previous:
                    print(f"agent-test: waiting for machine-wide slot: {message}",
                          file=sys.stderr, flush=True)
                    previous = message
                threading.Event().wait(1)
        started = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        write_lock_holder(lock, instance, os.getpid(), started)
        yield lock, started
        # Closing releases this process's reference, not an inherited desktop reference.


def build_root(root: Path = ROOT) -> Path:
    """Where this checkout's isolated binaries are copied, outside the checkout.

    `<base>/<first 8 hex of sha256(resolved checkout path)>`, so two worktrees never share a
    binary. The base is TUIC_AGENT_TEST_BUILD_ROOT, else `tuic-agent-test` under the host temp
    dir. The OS may purge it; the binary is a rebuild-on-demand artifact.
    """
    override = os.environ.get("TUIC_AGENT_TEST_BUILD_ROOT")
    base = Path(override) if override else (
        Path(os.environ.get("TUIC_TEST_HOST_TMPDIR") or tempfile.gettempdir()) / "tuic-agent-test")
    return base / hashlib.sha256(str(root.resolve()).encode()).hexdigest()[:8]


def build_runner() -> list[str]:
    """Optional build admission wrapper (e.g. a build-slot scheduler), named by TUIC_BUILD_SLOT."""
    slot = os.environ.get("TUIC_BUILD_SLOT")
    return [slot] if slot and Path(slot).is_file() else []


def cargo_path_prefix() -> "str | None":
    """Keep the managed build path when mbx is installed; allow public checkouts without it."""
    shim_dir = Path.home() / "Library/Application Support/mbx/bin"
    return str(shim_dir) if (shim_dir / "cargo").exists() or shutil.which("mbx") else None


def plan(instance: str, port: str | None, speech_output: bool = False,
         ego_executable: str | None = None) -> dict:
    if not re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", instance) or instance == "default":
        raise ValueError("instance must be a non-default lowercase DNS label")
    if port is not None and (not port.isascii() or not port.isdecimal() or not 1024 <= int(port) <= 65535 or int(port) == 9876):
        raise ValueError("port must be in 1024..65535 and must not be 9876")
    if speech_output and not instance.startswith("agent-test-"):
        raise ValueError("speech output requires an agent-test-<name> instance")
    if ego_executable is not None:
        if instance != "agent-test" and not instance.startswith("agent-test-"):
            raise ValueError("--ego-executable requires an agent-test instance")
        launcher = Path(ego_executable).expanduser().resolve()
        if not launcher.is_file() or not os.access(launcher, os.X_OK):
            raise ValueError(f"--ego-executable must name an executable file: {launcher}")
        ego_executable = str(launcher)
    if os.environ.get("CARGO_TARGET_DIR"):
        raise ValueError("unset CARGO_TARGET_DIR; mbx owns the target directory")
    # Short, instance-specific runtime files. The directory takes 8 hex digits
    # of the instance hash: with the full 16 a 49-byte macOS host temp dir puts
    # the socket at exactly the 104-byte SUN_LEN limit.
    digest = hashlib.sha256(instance.encode()).hexdigest()[:16]
    runtime = runtime_root() / digest[:8]
    socket = runtime / f"tuic-mcp-{digest}.sock"
    if len(os.fsencode(socket)) >= 104:
        raise ValueError("runtime socket path exceeds the macOS Unix socket limit; set TUIC_AGENT_TEST_ROOT to a shorter directory")
    executable = build_root() / instance / BINARY
    # The window is never presented: it stays hidden, off Boss's screen (3606).
    # Agents use the instance socket and the served frontend through agent-browser.
    config = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text())
    window = {**config["app"]["windows"][0], "visible": False, "focus": False,
              "focusable": False, "center": False, "alwaysOnTop": False,
              "width": 1400, "height": 900, "minWidth": 390, "minHeight": 420,
              "backgroundThrottling": "disabled"}
    override = {"identifier": "com.tuic.commander.agent-test",
                "productName": "TUICommander Agent Test", "bundle": {"externalBin": []},
                "app": {"windows": [window], "security": {"capabilities": ["default", {
                    "identifier": "agent-test-presentation", "windows": ["main"],
                    "permissions": ["core:window:deny-set-focus", "core:window:deny-show",
                                    "core:window:allow-set-size"]
                }]}}}
    cargo = ["cargo", "build", "--manifest-path", "src-tauri/Cargo.toml", "-p", "tuicommander", "-p", "tuic-bridge", "-p", "tuic-cli", "--bin", BINARY, "--bin", "tuic-bridge", "--bin", "tuic", "--features", "tauri/custom-protocol", "--message-format=json-render-diagnostics"]
    if speech_output:
        cargo[cargo.index("tauri/custom-protocol")] += ",dictation"
    if os.environ.get("AGENT_TEST_HEAP_PROFILE") == "1":
        cargo[cargo.index("--features") + 1] += ",heap-profile"
    return {
        "binary": str(executable),
        "config_dir": str(Path.home() / "Library/Application Support/com.tuic.commander/instances" / instance),
        **({"ego_executable": ego_executable} if ego_executable is not None else {}),
        "listener": f"127.0.0.1:{port or 'auto'} (no port fallback)",
        "socket": str(socket),
        "connect": f"curl --unix-socket '{socket}' http://localhost/health # Agents use this socket; TCP requires Basic auth",
        "pid_file": str(runtime / "desktop.pid"),
        "stop_fifo": str(runtime / "stop.fifo"),
        # Env-independent pointer to stop_fifo: TMPDIR and TUIC_AGENT_TEST_ROOT
        # can differ between the start and the stop shell (3610).
        "stop_link": str(Path.home() / "Library/Application Support/com.tuic.commander/instances" / instance / "agent-test-stop.fifo"),
        "environment": {"TUIC_APP_INSTANCE": instance, "TUIC_PORT": str(int(port)) if port else "auto", "TMPDIR": str(runtime) + "/", "TUIC_AGENT_TEST_SPEECH_OUTPUT": "1" if speech_output else "0",
                        **({"_RJEM_MALLOC_CONF": os.environ.get("_RJEM_MALLOC_CONF", "prof:true,prof_active:false")} if os.environ.get("AGENT_TEST_HEAP_PROFILE") == "1" else {})},
        "cargo": cargo,
        "frontend": ["pnpm", "exec", "vite", "build"],
        "build_environment": {"PATH_prefix": cargo_path_prefix(), "TAURI_CONFIG": json.dumps(override)},
        "launch": [str(executable)],
        "disabled": ["global shortcuts", "microphone" if speech_output else "dictation/microphone", "Telegram", "updater", "global MCP install", "global CLI mutations", "global agent hooks", "deep links", "sleep inhibition"],
    }


def read_health(endpoint: str, unix_socket: str | None = None) -> dict:
    command = ["curl", "--silent", "--fail", "--noproxy", "*", "--max-time", "1"]
    if unix_socket:
        command += ["--unix-socket", unix_socket]
    try:
        result = subprocess.run([*command, endpoint + "/health"], capture_output=True,
                                text=True, timeout=2)
    except (OSError, subprocess.TimeoutExpired):
        return {}
    if result.returncode:
        return {}
    try:
        health = json.loads(result.stdout)
        return health if isinstance(health, dict) else {}
    except json.JSONDecodeError:
        return {}


def port_owner(port: int) -> str:
    try:
        result = subprocess.run(["lsof", "-nP", f"-iTCP:{port}", "-sTCP:LISTEN", "-Fpc"],
                                capture_output=True, text=True, timeout=2)
        owners = ", ".join("PID " + row[1:] if row.startswith("p") else row[1:]
                           for row in result.stdout.splitlines() if row.startswith(("p", "c")))
    except (OSError, subprocess.TimeoutExpired):
        owners = ""
    health = read_health(f"http://127.0.0.1:{port}")
    return f"{owners or 'PID unknown'}; instance {health.get('instance_id', 'unknown')}; socket {health.get('socket_path', 'unknown')}"


def reserve_port(launch: dict) -> socket.socket:
    """Hold the selected port until the app binds it after release."""
    port = launch["environment"]["TUIC_PORT"]
    reservation = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        reservation.bind(("127.0.0.1", 0 if port == "auto" else int(port)))
    except OSError as error:
        reservation.close()
        owner = port_owner(int(port)) if port != "auto" else "no free port available"
        raise RuntimeError(f"refusing port {port}: {owner} ({error})") from error
    selected = reservation.getsockname()[1]
    launch["environment"]["TUIC_PORT"] = str(selected)
    launch["listener"] = f"127.0.0.1:{selected} (no port fallback)"
    return reservation


def wait_ready(launch: dict, child, timeout: float = 60) -> dict:
    """Only the planned Unix socket can prove this instance ready, never TCP alone."""
    deadline = time.monotonic() + timeout
    while child.poll() is None:
        health = read_health("http://localhost", launch["socket"])
        if health.get("ok") is True:
            if Path(health.get("socket_path") or "").resolve() != Path(launch["socket"]).resolve():
                raise RuntimeError(f"agent-test readiness identity mismatch: {health}")
            return health
        if time.monotonic() >= deadline:
            break
        threading.Event().wait(0.1)
    raise RuntimeError(f"agent-test did not become ready on its own socket: {launch['socket']}")


def stop(launch: dict) -> None:
    # No PID signalling from a file: only the live supervisor can stop its child.
    endpoint = launch["stop_link"] if os.path.lexists(launch["stop_link"]) else launch["stop_fifo"]
    try:
        if not stat.S_ISFIFO(os.stat(endpoint).st_mode):
            raise RuntimeError("agent-test stop endpoint is not a FIFO")
        descriptor = os.open(endpoint, os.O_WRONLY | os.O_NONBLOCK)
    except (FileNotFoundError, OSError) as error:
        raise RuntimeError(f"no running agent-test supervisor at this instance ({endpoint})") from error
    try:
        os.write(descriptor, b"stop\n")
    finally:
        os.close(descriptor)
    print("Stop requested for this agent-test instance only")


def check_reused_build(launch: dict, expected: str) -> dict:
    if len(expected) != 64 or any(c not in '0123456789abcdef' for c in expected):
        raise ValueError('reuse requires an explicit lowercase SHA-256')
    directory = Path(launch['binary']).parent
    hashes = {}
    for name in (BINARY, 'tuic-bridge', 'tuic'):
        path = directory/name
        if not path.is_file() or path.is_symlink():
            raise RuntimeError(f'reuse requires the existing regular artifact {name}')
        hashes[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    if hashes[BINARY] != expected:
        raise RuntimeError('existing agent-test binary differs from the expected SHA-256')
    return hashes


def configure_ego(launch: dict) -> None:
    if "ego_executable" not in launch:
        return
    config = Path(launch["config_dir"]) / "config.json"
    expected = Path.home().resolve().joinpath(*config.relative_to(Path.home()).parts)
    if config.resolve() != expected:
        raise ValueError(f"refusing redirected agent-test config path: {config}")
    try:
        document = json.loads(config.read_text(encoding="utf-8"))
    except FileNotFoundError:
        document = {}
    if not isinstance(document, dict):
        raise ValueError(f"agent-test config is not a JSON object: {config}")
    document["ego_executable"] = launch["ego_executable"]
    config.parent.mkdir(parents=True, exist_ok=True)
    # Replace atomically, rather than truncating an existing (possibly hard-linked) file.
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=config.parent,
                                     delete=False) as staged:
        pending = Path(staged.name)
        try:
            json.dump(document, staged, indent=2)
            staged.write("\n")
            staged.close()
            pending.replace(config)
        finally:
            pending.unlink(missing_ok=True)


def start(launch: dict, reuse_sha256=None) -> int:
    if sys.platform != "darwin":
        raise RuntimeError("agent-test is a macOS desktop target")
    # Refuse the daily/main checkout even though this target has its own name.
    if not (ROOT / ".git").is_file():
        raise RuntimeError("run agent-test from a linked worktree, not the daily checkout")
    print(json.dumps({**launch, "status": "building"}, indent=2), flush=True)
    # Build admission must not reserve the machine-wide running-instance slot.
    env = dict(os.environ)
    # rustc can itself embed jemalloc without profiling: diagnostic options
    # belong to the app process, never mbx/rustc or frontend build tools.
    env.pop("_RJEM_MALLOC_CONF", None)
    prefix = launch["build_environment"]["PATH_prefix"]
    if prefix:
        env["PATH"] = prefix + os.pathsep + env.get("PATH", os.defpath)
        if shutil.which("cargo", path=env["PATH"]) != str(Path(prefix) / "cargo"):
            raise RuntimeError("cargo must resolve to the mbx shim")
    if reuse_sha256 is None:
        if prefix:
            subprocess.run(["mbx", "doctor"], env=env, cwd=ROOT, check=True)
        runner = build_runner()
        subprocess.run([*runner, *launch["frontend"]], env=env, cwd=ROOT, check=True)
        # Embedded assets, separate application identity, no dev server or bundle writes.
        env["TAURI_CONFIG"] = launch["build_environment"]["TAURI_CONFIG"]
        # An optional shared build freeze file, named by TUIC_BUILD_FREEZE.
        freeze = Path(os.environ.get("TUIC_BUILD_FREEZE") or os.devnull)
        if freeze.is_file() and "feat-2086" not in freeze.read_text():
            raise RuntimeError("BUILD_FREEZE does not allow feat-2086")
        artifacts = {}
        with subprocess.Popen([*runner, *launch["cargo"]], cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True) as build:
            for line in build.stdout:
                try:
                    message = json.loads(line)
                except json.JSONDecodeError:
                    print(line, end="", file=sys.stderr)
                    continue
                if message.get("reason") == "compiler-artifact" and message.get("executable"):
                    artifacts[message["target"]["name"]] = Path(message["executable"])
                if message.get("reason") == "compiler-message":
                    print(message["message"].get("rendered", ""), end="", file=sys.stderr)
            if build.wait():
                raise RuntimeError("agent-test Cargo build failed")
        directory = Path(launch["binary"]).parent
        directory.mkdir(parents=True, exist_ok=True)
        for name in [BINARY, "tuic-bridge", "tuic"]:
            source = artifacts.get(name)
            if source is None or not source.is_file():
                raise RuntimeError(f"build did not produce {name}")
            staging = directory / f".{name}.new"
            shutil.copy2(source, staging)
            staging.replace(directory / name)
    else:
        launch['reused_artifacts'] = check_reused_build(launch, reuse_sha256)
    with instance_lock(launch["environment"]["TUIC_APP_INSTANCE"]) as (lock, started), ExitStack() as resources:
        runtime = Path(launch["pid_file"]).parent
        runtime.mkdir(parents=True, exist_ok=True)
        reservation = resources.enter_context(reserve_port(launch))
        if read_health("http://localhost", launch["socket"]).get("ok") is True:
            raise RuntimeError(f"refusing occupied instance socket: {launch['socket']}")
        print(json.dumps({**launch, "status": "starting"}, indent=2), flush=True)
        # Do not inherit client endpoints, dev paths or global MCP ownership overrides.
        for key in ("TUIC_SOCKET", "TUIC_DEV_BIN_DIR", "TUIC_MCP_CONFIG_OWNER", "TUIC_CAPTURE_DIR", "TUIC_SESSION", "TUIC_PARENT"):
            env.pop(key, None)
        env.update(launch["environment"])
        configure_ego(launch)
        fifo = Path(launch["stop_fifo"])
        fifo.unlink(missing_ok=True)
        os.mkfifo(fifo, 0o600)
        link = Path(launch["stop_link"])
        link.parent.mkdir(parents=True, exist_ok=True)
        link.unlink(missing_ok=True)
        link.symlink_to(fifo)
        # The reservation must be released for the app's bind. If another process wins
        # that race, readiness still cannot succeed through its TCP listener.
        reservation.close()
        # The desktop retains the slot if this supervisor is killed. Its entry point
        # marks the descriptor close-on-exec so terminal children cannot retain it.
        env["TUIC_AGENT_TEST_LOCK_FD"] = str(lock.fileno())
        child = subprocess.Popen([launch["binary"]], cwd=ROOT, env=env,
                                 pass_fds=(lock.fileno(),))
        pid_file = Path(launch["pid_file"])
        try:
            write_lock_holder(lock, launch["environment"]["TUIC_APP_INSTANCE"], child.pid, started)
            pid_file.write_text(str(child.pid) + "\n")

            def forward(signum, _frame):
                if child.poll() is None:
                    print(f"agent-test supervisor: forwarding signal {signum} to PID {child.pid}", file=sys.stderr, flush=True)
                    child.send_signal(signum)

            def listen():
                # Read-write keeps a reader for the supervisor's whole life: a writer that
                # closes without "stop" never ends the listener (3610).
                with open(os.open(fifo, os.O_RDWR)) as requests:
                    for request in requests:
                        if request.strip() == "stop" and child.poll() is None:
                            print(f"agent-test supervisor: stop requested; terminating PID {child.pid}", file=sys.stderr, flush=True)
                            child.terminate()

            for signum in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
                signal.signal(signum, forward)
            threading.Thread(target=listen, daemon=True).start()
            health = wait_ready(launch, child)
            print(json.dumps({**launch, "status": "ready", "health": health}, indent=2), flush=True)
            status = child.wait()
            print(f"agent-test supervisor: PID {child.pid} exited with status {status}", file=sys.stderr, flush=True)
            return status if status >= 0 else 128 - status
        finally:
            if child.poll() is None:
                print(f"agent-test supervisor: cleanup; terminating PID {child.pid}", file=sys.stderr, flush=True)
                child.terminate()
                child.wait()
            pid_file.unlink(missing_ok=True)
            if link.is_symlink() and link.readlink() == fifo:
                link.unlink()
            fifo.unlink(missing_ok=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["start", "stop"])
    parser.add_argument("--instance", default="agent-test")
    parser.add_argument("--port", help="explicit free TCP port; otherwise select one at startup")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--speech-output", action="store_true", help="enable TTS only; microphone remains disabled")
    parser.add_argument("--reuse-build-sha256", help="restart the existing isolated binary only at this exact digest")
    parser.add_argument("--ego-executable", help="set the ego launcher in the isolated instance only")
    args = parser.parse_args()
    if args.action != "start" and args.ego_executable is not None:
        parser.error("--ego-executable is only valid for start")
    launch = plan(args.instance, args.port, args.speech_output, args.ego_executable)
    if args.dry_run:
        print(json.dumps(launch, indent=2))
        return 0
    if args.action == "stop":
        stop(launch)
        return 0
    return start(launch, args.reuse_build_sha256)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"agent-test: {error}", file=sys.stderr)
        sys.exit(1)
