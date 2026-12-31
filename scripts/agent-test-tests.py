"""Focused launcher contracts. No test starts a desktop application."""
import hashlib
import json
import importlib.util
import io
from unittest.mock import patch
import os
import re
import select
import shutil
import socket
from types import SimpleNamespace
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent


class AgentTestPlanTests(unittest.TestCase):
    def test_instance_ownership_contract(self):
        # Catches occupied-port reuse, false TCP readiness, and shared auto ports.
        spec = importlib.util.spec_from_file_location("agent_test_launcher", ROOT / "scripts/agent-test.py")
        launcher = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(launcher)
        first = launcher.plan("agent-test-first", None)
        second = launcher.plan("agent-test-second", None)
        with launcher.reserve_port(first), launcher.reserve_port(second):
            self.assertNotEqual(first["environment"]["TUIC_PORT"], second["environment"]["TUIC_PORT"])
            self.assertEqual(first["listener"], f"127.0.0.1:{first['environment']['TUIC_PORT']} (no port fallback)")
            self.assertNotEqual(first["socket"], second["socket"])
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            port = listener.getsockname()[1]
            occupied = launcher.plan("agent-test-occupied", str(port))
            owner = f"PID {os.getpid()}; instance another-instance; socket /other.sock"
            with patch.object(launcher, "port_owner", return_value=owner):
                with self.assertRaises(RuntimeError) as refused:
                    launcher.reserve_port(occupied)
            self.assertEqual(str(refused.exception).split(" (")[0], f"refusing port {port}: {owner}")
            # Even with a live TCP listener, an absent own socket is never ready.
            with self.assertRaisesRegex(RuntimeError, "did not become ready on its own socket"):
                launcher.wait_ready(occupied, SimpleNamespace(poll=lambda: None), timeout=0)
        child = SimpleNamespace(poll=lambda: None)
        wrong = {"ok": True, "socket_path": "/another-instance.sock"}
        with patch.object(launcher, "read_health", return_value=wrong):
            with self.assertRaisesRegex(RuntimeError, "readiness identity mismatch"):
                launcher.wait_ready(first, child, timeout=0)
        expected = {"ok": True, "socket_path": first["socket"], "instance_id": "own-instance"}
        with patch.object(launcher, "read_health", return_value=expected):
            self.assertEqual(launcher.wait_ready(first, child, timeout=0), expected)
        with self.assertRaisesRegex(RuntimeError, "did not become ready"):
            launcher.wait_ready(first, SimpleNamespace(poll=lambda: 1), timeout=0)

    @unittest.skipUnless(sys.platform == "darwin", "agent-test only starts on macOS")
    def test_building_plan_is_printed_while_build_admission_is_blocked(self):
        # Catches: the readiness socket becoming unavailable until both builds finish.
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            checkout = base / "checkout"
            (checkout / "scripts").mkdir(parents=True)
            (checkout / "src-tauri").mkdir()
            (checkout / ".git").touch()
            for name in ("scripts/agent-test.py", "src-tauri/tauri.conf.json"):
                shutil.copyfile(ROOT / name, checkout / name)
            runner = base / "build-slot"
            runner.write_text(f"#!{sys.executable}\n" + r"""
import os, socket, sys
with socket.create_connection(("127.0.0.1", int(os.environ["TEST_BUILD_PORT"]))) as admission:
    admission.sendall(b"blocked\n")
    admission.recv(1)
sys.exit(23)
""")
            runner.chmod(0o700)
            with socket.socket() as admission:
                admission.bind(("127.0.0.1", 0))
                admission.listen()
                admission.settimeout(60)
                instance = "agent-test-plan"
                runtime = base / "r"
                environment = {**os.environ, "HOME": str(base / "home"),
                               "PATH": "/usr/bin:/bin", "TUIC_BUILD_SLOT": str(runner),
                               "TUIC_AGENT_TEST_ROOT": str(runtime),
                               "TUIC_AGENT_TEST_BUILD_ROOT": str(base / "build"),
                               "TEST_BUILD_PORT": str(admission.getsockname()[1])}
                environment.pop("CARGO_TARGET_DIR", None)
                child = subprocess.Popen([sys.executable, str(checkout / "scripts/agent-test.py"),
                                          "start", "--instance", instance],
                                         cwd=checkout, env=environment,
                                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                waiting = None
                try:
                    waiting, _ = admission.accept()
                    waiting.settimeout(60)
                    self.assertEqual(waiting.recv(64), b"blocked\n")
                    readable, _, _ = select.select([child.stdout], [], [], 60)
                    self.assertEqual(readable, [child.stdout],
                                     "launch plan missing while build is blocked")
                    lines = []
                    for line in child.stdout:
                        lines.append(line)
                        if line == "}\n":
                            break
                    launch = json.loads("".join(lines))
                    digest = hashlib.sha256(instance.encode()).hexdigest()[:16]
                    self.assertEqual(launch["status"], "building")
                    self.assertEqual(launch["socket"], str(runtime / digest[:8] / f"tuic-mcp-{digest}.sock"))
                    self.assertEqual(launch["connect"],
                                     f"curl --unix-socket '{launch['socket']}' http://localhost/health # Agents use this socket; TCP requires Basic auth")
                    self.assertIsNone(child.poll())
                finally:
                    if waiting is not None:
                        waiting.sendall(b"x")
                        waiting.close()
                    try:
                        _, error = child.communicate(timeout=60)
                    except subprocess.TimeoutExpired:
                        child.terminate()
                        _, error = child.communicate(timeout=60)
                self.assertEqual(child.returncode, 1, error)
                self.assertIn("exit status 23", error)

    @unittest.skipUnless(sys.platform == "darwin", "agent-test only starts on macOS")
    def test_waiting_build_does_not_hold_the_instance_lock(self):
        # Catches: frontend or Rust build admission reserving the running-instance slot.
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            checkout = base / "checkout"
            (checkout / "scripts").mkdir(parents=True)
            (checkout / "src-tauri").mkdir()
            (checkout / ".git").touch()
            for name in ("scripts/agent-test.py", "src-tauri/tauri.conf.json"):
                shutil.copyfile(ROOT / name, checkout / name)
            runner = base / "build-slot"
            runner.write_text(f"#!{sys.executable}\n" + r"""
import os, socket, sys
stage = "frontend" if sys.argv[1] == "pnpm" else "cargo"
if stage != os.environ["TEST_BUILD_STAGE"]:
    sys.exit(0)
with socket.create_connection(("127.0.0.1", int(os.environ["TEST_BUILD_PORT"]))) as admission:
    admission.sendall((os.environ["TEST_LAUNCHER"] + "\n").encode())
    if os.environ["TEST_LAUNCHER"] == "first":
        admission.recv(1)
sys.exit(23)
""")
            runner.chmod(0o700)
            for stage in ("frontend", "cargo"):
                with self.subTest(stage=stage), socket.socket() as admission:
                    admission.bind(("127.0.0.1", 0))
                    admission.listen()
                    admission.settimeout(60)  # Outer bound for a missing build-admission event.
                    environment = {**os.environ, "HOME": str(base / stage / "home"),
                                   "PATH": "/usr/bin:/bin", "TUIC_BUILD_SLOT": str(runner),
                                   "TUIC_AGENT_TEST_ROOT": str(base / "r"),
                                   "TUIC_AGENT_TEST_BUILD_ROOT": str(base / stage / "build"),
                                   "TEST_BUILD_STAGE": stage,
                                   "TEST_BUILD_PORT": str(admission.getsockname()[1])}
                    environment.pop("CARGO_TARGET_DIR", None)
                    commands = [sys.executable, str(checkout / "scripts/agent-test.py"), "start"]
                    first = subprocess.Popen([*commands, "--instance", "agent-test-first"],
                                             cwd=checkout, env={**environment, "TEST_LAUNCHER": "first"},
                                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                    second = None
                    waiting = None
                    try:
                        waiting, _ = admission.accept()
                        waiting.settimeout(60)
                        self.assertEqual(waiting.recv(64), b"first\n")
                        second = subprocess.Popen([*commands, "--instance", "agent-test-second"],
                                                  cwd=checkout, env={**environment, "TEST_LAUNCHER": "second"},
                                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                        with admission.accept()[0] as admitted:
                            admitted.settimeout(60)
                            self.assertEqual(admitted.recv(64), b"second\n")
                        _, error = second.communicate(timeout=60)
                        self.assertEqual(second.returncode, 1, error)
                        self.assertNotIn("waiting for machine-wide slot", error)
                        self.assertIn("exit status 23" if stage == "frontend" else "Cargo build failed", error)
                    finally:
                        if waiting is not None:
                            waiting.sendall(b"x")
                            waiting.close()
                        for child in (first, second):
                            if child is None:
                                continue
                            try:
                                output, error = child.communicate(timeout=60)
                            except subprocess.TimeoutExpired:
                                child.terminate()
                                output, error = child.communicate(timeout=60)
                            failure = sys.exc_info()[1]
                            if failure is not None:
                                failure.args = (*failure.args, f"launcher error: {error}")

    @unittest.skipUnless(sys.platform == "darwin", "agent-test only starts on macOS")
    def test_ego_launcher_is_written_only_to_the_isolated_profile(self):
        # Catch a daily-profile write, a lost setting, or a child started with an invalid launcher.
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            checkout = base / "checkout"
            (checkout / "scripts").mkdir(parents=True)
            (checkout / "src-tauri").mkdir()
            (checkout / ".git").touch()  # The supervisor only admits a linked-checkout marker.
            for name in ("Makefile", "scripts/agent-test.py", "src-tauri/tauri.conf.json"):
                shutil.copyfile(ROOT / name, checkout / name)
            home = base / "home"
            daily = home / "Library/Application Support/com.tuic.commander"
            instance = "agent-test-ego"
            config = daily / "instances" / instance / "config.json"
            config.parent.mkdir(parents=True)
            original = b'{"ego_executable":"/daily/ego"}\n'
            (daily / "config.json").write_bytes(original)
            config.write_text('{"unrelated":true}\n')
            launcher = base / "ego with spaces"
            launcher.touch()
            tools = base / "tools"
            tools.mkdir()
            (tools / "python3").symlink_to(sys.executable)
            # This fake HOME has no mbx install. Don't discover the host's shim via PATH.
            env = {**os.environ, "HOME": str(home), "PATH": f"{tools}:/usr/bin:/bin",
                   "AGENT_TEST_EGO_EXECUTABLE": str(launcher),
                   "TUIC_AGENT_TEST_ROOT": "../at", "TUIC_AGENT_TEST_BUILD_ROOT": str(base / "build")}
            # Keep the Unix socket path short even with the per-test TMPDIR wrapper.
            args = ["make", "--no-print-directory", "agent-test", f"AGENT_TEST_INSTANCE={instance}"]
            env.pop("CARGO_TARGET_DIR", None)
            for path in (base / "missing", launcher, base):
                with self.subTest(path=path):
                    result = subprocess.run(args + ["AGENT_TEST_DRY_RUN=1"], cwd=checkout,
                                            env={**env, "AGENT_TEST_EGO_EXECUTABLE": str(path)},
                                            text=True, capture_output=True, timeout=15)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("--ego-executable must name an executable file", result.stderr)
            launcher.chmod(0o700)
            dry = subprocess.run(args + ["AGENT_TEST_DRY_RUN=1"], cwd=checkout, env=env,
                                 text=True, capture_output=True, timeout=15, check=True)
            self.assertEqual(config.read_text(), '{"unrelated":true}\n')
            plan = json.loads(dry.stdout)
            binary = Path(plan["binary"])
            binary.parent.mkdir(parents=True)
            # The production supervisor starts this probe in place of a desktop build.
            binary.write_text(f"#!{sys.executable}\nimport json, os\nfrom pathlib import Path\n"
                              "config = Path.home() / 'Library/Application Support/com.tuic.commander'\n"
                              "config = config / 'instances' / os.environ['TUIC_APP_INSTANCE'] / 'config.json'\n"
                              "print(json.dumps(json.loads(config.read_text())), flush=True)\n"
                              "import hashlib, socket\n"
                              "digest = hashlib.sha256(os.environ['TUIC_APP_INSTANCE'].encode()).hexdigest()[:16]\n"
                              "path = str(Path(os.environ['TMPDIR']) / f'tuic-mcp-{digest}.sock')\n"
                              "server = socket.socket(socket.AF_UNIX)\nserver.bind(path)\nserver.listen()\n"
                              "connection, _ = server.accept()\nconnection.recv(4096)\n"
                              "body = json.dumps({'ok': True, 'socket_path': path}).encode()\n"
                              "connection.sendall(b'HTTP/1.1 200 OK\\r\\nContent-Length: ' + str(len(body)).encode() + b'\\r\\n\\r\\n' + body)\n"
                              "connection.close()\nserver.close()\nPath(path).unlink()\n")
            binary.chmod(0o700)
            for name in ("tuic", "tuic-bridge"):
                binary.with_name(name).touch()
            digest = hashlib.sha256(binary.read_bytes()).hexdigest()
            started = subprocess.run(args + [f"AGENT_TEST_REUSE_BUILD_SHA256={digest}"], cwd=checkout,
                                     env=env, text=True, capture_output=True, timeout=30)
            self.assertEqual(started.returncode, 0, started.stderr)
            expected = {"unrelated": True, "ego_executable": str(launcher.resolve())}
            self.assertIn(expected, [json.loads(line) for line in started.stdout.splitlines()
                                     if line.startswith('{"')])
            self.assertEqual(json.loads(config.read_text()), expected)
            self.assertEqual((daily / "config.json").read_bytes(), original)
            config.unlink()
            config.symlink_to(daily / "config.json")
            redirected = subprocess.run(args + [f"AGENT_TEST_REUSE_BUILD_SHA256={digest}"],
                                        cwd=checkout, env=env, text=True, capture_output=True, timeout=15)
            self.assertNotEqual(redirected.returncode, 0)
            self.assertIn("refusing redirected agent-test config path", redirected.stderr)
            self.assertEqual((daily / "config.json").read_bytes(), original)

    def plan(self, *arguments, **environment):
        env = {**os.environ, **environment}
        env.pop("CARGO_TARGET_DIR", None)
        result = subprocess.run(
            ["make", "--no-print-directory", "agent-test", "AGENT_TEST_DRY_RUN=1", *arguments],
            cwd=ROOT, env=env, text=True, capture_output=True, check=True,
        )
        return json.loads(result.stdout)

    def test_dry_run_uses_plain_cargo_only_when_mbx_is_absent(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            shim_dir = home / "Library/Application Support/mbx/bin"
            tools = home / "tools"
            tools.mkdir()
            env = {**os.environ, "HOME": tmp, "PATH": str(tools)}
            env.pop("CARGO_TARGET_DIR", None)

            def prefix():
                result = subprocess.run(
                    [sys.executable, str(ROOT / "scripts/agent-test.py"), "start", "--dry-run"],
                    cwd=ROOT, env=env, text=True, capture_output=True, check=True,
                )
                return json.loads(result.stdout)["build_environment"]["PATH_prefix"]

            self.assertIsNone(prefix())
            mbx = tools / "mbx"
            mbx.touch(mode=0o700)
            self.assertEqual(prefix(), str(shim_dir))  # Installed but broken still requires the shim.
            mbx.unlink()
            shim_dir.mkdir(parents=True)
            (shim_dir / "cargo").touch(mode=0o700)
            self.assertEqual(prefix(), str(shim_dir))

    def test_profiler_configuration_cannot_abort_the_build_toolchain(self):
        # Catches: rustc's non-profiling jemalloc aborts on inherited prof:true.
        spec = importlib.util.spec_from_file_location("agent_test_launcher", ROOT / "scripts/agent-test.py")
        launcher = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(launcher)
        conf = "abort_conf:true,prof:true,prof_active:false"
        prefix = Path.home() / "Library/Application Support/mbx/bin"
        with patch.dict(os.environ, {"AGENT_TEST_HEAP_PROFILE": "1", "_RJEM_MALLOC_CONF": conf}), \
                patch.object(launcher, "cargo_path_prefix", return_value=str(prefix)):
            launch = launcher.plan("agent-test-2959-env-contract", None)
            self.assertEqual(launch["environment"]["_RJEM_MALLOC_CONF"], conf)
            def doctor(command, **kwargs):
                self.assertEqual(command, ["mbx", "doctor"])
                self.assertNotIn("_RJEM_MALLOC_CONF", kwargs["env"])
                raise RuntimeError("toolchain boundary verified")
            # The macOS host, linked worktree and mbx shim are preconditions of start(), not the
            # boundary under test: provide them so the contract also runs on Linux CI.
            shim = str(prefix / "cargo")
            with tempfile.TemporaryDirectory() as worktree:
                (Path(worktree) / ".git").write_text("gitdir: elsewhere\n")
                with patch.object(launcher.sys, "platform", "darwin"), \
                        patch.object(launcher, "ROOT", Path(worktree)), \
                        patch.object(launcher.shutil, "which", lambda *_a, **_k: shim), \
                        patch.object(launcher.subprocess, "run", doctor), \
                        patch.object(launcher, "read_health", return_value={}), \
                        patch.object(launcher.sys, "stdout", new_callable=io.StringIO) as output:
                    with self.assertRaisesRegex(RuntimeError, "toolchain boundary verified"):
                        launcher.start(launch)
                    self.assertEqual(json.loads(output.getvalue())["status"], "building")

    def test_heap_profile_is_opt_in_for_isolated_whole_backend(self):
        # Catches: diagnostic launcher accepts the flag but builds system allocator.
        normal = self.plan(AGENT_TEST_HEAP_PROFILE="0")
        diagnostic = self.plan(AGENT_TEST_HEAP_PROFILE="1")
        self.assertNotIn("heap-profile", normal["cargo"][normal["cargo"].index("--features") + 1])
        self.assertIn("heap-profile", diagnostic["cargo"][diagnostic["cargo"].index("--features") + 1])

    def test_dry_run_cannot_reuse_daily_config_binary_or_listener(self):
        spec = importlib.util.spec_from_file_location("agent_test_launcher", ROOT / "scripts/agent-test.py")
        launcher = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(launcher)
        binary = launcher.build_root() / "agent-test" / "tuicommander-agent-test"
        before = binary.stat() if binary.exists() else None
        plan = self.plan(TUIC_APP_INSTANCE="", TUIC_PORT="9876", TUIC_DEV_BIN_DIR="/unsafe")
        self.assertEqual(plan["environment"]["TUIC_APP_INSTANCE"], "agent-test")
        self.assertEqual(plan["environment"]["TUIC_PORT"], "auto")
        self.assertTrue(plan["config_dir"].endswith("/com.tuic.commander/instances/agent-test"))
        self.assertEqual(Path(plan["binary"]).name, "tuicommander-agent-test")
        self.assertFalse(Path(plan["binary"]).is_relative_to(ROOT))
        self.assertEqual(Path(plan["binary"]), binary)
        self.assertEqual(plan["listener"], "127.0.0.1:auto (no port fallback)")
        self.assertEqual(plan["disabled"], ["global shortcuts", "dictation/microphone", "Telegram", "updater", "global MCP install", "global CLI mutations", "global agent hooks", "deep links", "sleep inhibition"])
        self.assertIn("tauri/custom-protocol", plan["cargo"])
        self.assertNotIn("dictation", plan["cargo"])
        self.assertNotIn("CARGO_TARGET_DIR", plan["environment"])
        self.assertEqual(binary.stat() if binary.exists() else None, before,
                         "dry run must neither create nor replace an existing warm executable")

    def test_binary_lives_outside_the_checkout_in_a_per_checkout_instance_dir(self):
        # Catches: the isolated binary landing back inside the checkout (.tmp/), or two
        # worktrees/instances sharing one binary directory.
        digest = hashlib.sha256(str(ROOT.resolve()).encode()).hexdigest()[:8]
        plan = self.plan(TUIC_AGENT_TEST_BUILD_ROOT="")
        binary = Path(plan["binary"])
        self.assertFalse(binary.is_relative_to(ROOT))
        self.assertFalse(binary.is_relative_to(ROOT.resolve()))
        self.assertEqual(binary.parts[-3:], (digest, "agent-test", "tuicommander-agent-test"))
        self.assertRegex(digest, r"^[0-9a-f]{8}$")
        with tempfile.TemporaryDirectory() as base:
            plan = self.plan("AGENT_TEST_INSTANCE=agent-test-7", TUIC_AGENT_TEST_BUILD_ROOT=base)
            self.assertEqual(Path(plan["binary"]), Path(base) / digest / "agent-test-7" / "tuicommander-agent-test")
            self.assertFalse(Path(base, digest).exists(), "dry run must not create the build dir")

    def test_runtime_temp_lives_under_the_callers_tmpdir(self):
        # A sandboxed run may only write under its own $TMPDIR, so the socket, pid file and stop
        # FIFO must be derived from it, never from a broader host-wide temp dir.
        # A short fixed-length name: the socket path budget (104 bytes) leaves ~56 for the base.
        # with-test-tmp.sh points TMPDIR at a long per-run root and records the original in
        # TUIC_TEST_HOST_TMPDIR, which is the short base this test needs.
        base = Path(os.environ.get("TUIC_TEST_HOST_TMPDIR") or tempfile.gettempdir())
        scratch = base / f"s{os.getpid() % 10000}"
        scratch.mkdir()
        try:
            self.check_runtime_temp_under(scratch)
        finally:
            shutil.rmtree(scratch, ignore_errors=True)

    def check_runtime_temp_under(self, scratch):
        for instance in ["agent-test", "agent-test-2364", "a" * 63]:
            with self.subTest(instance=instance):
                # with-test-tmp.sh records the caller's original TMPDIR as TUIC_TEST_HOST_TMPDIR
                # (the TMPDIR it then replaces with a long per-run root); without that wrapper the
                # plain TMPDIR is the caller's scratch root.
                for variable in ("TMPDIR", "TUIC_TEST_HOST_TMPDIR"):
                    environment = {"TMPDIR": tempfile.gettempdir(), "TUIC_TEST_HOST_TMPDIR": "", variable: str(scratch)}
                    plan = self.plan(f"AGENT_TEST_INSTANCE={instance}", **environment)
                    self.assertTrue(Path(plan["environment"]["TMPDIR"]).is_relative_to(scratch), variable)
                temporary = Path(plan["environment"]["TMPDIR"])
                self.assertEqual(Path(plan["socket"]).parent, temporary)
                self.assertEqual(Path(plan["pid_file"]).parent, temporary)
                self.assertEqual(Path(plan["stop_fifo"]).parent, temporary)
                self.assertLess(len(os.fsencode(plan["socket"])), 104)

    def test_github_preset_reuses_login_namespace_despite_agent_overrides(self):
        # Bug caught: each GitHub live-check agent selects a fresh credential
        # namespace and asks for login again instead of reusing agent-test-ghlive.
        env = {**os.environ, "TUIC_APP_INSTANCE": "agent-test-2338", "TUIC_PORT": "19838"}
        env.pop("CARGO_TARGET_DIR", None)
        for arguments in [[], ["AGENT_TEST_INSTANCE=agent-test-2338", "AGENT_TEST_PORT=19838"]]:
            with self.subTest(arguments=arguments):
                result = subprocess.run(
                    ["make", "--no-print-directory", "agent-test-github", "AGENT_TEST_DRY_RUN=1", *arguments],
                    cwd=ROOT, env=env, text=True, capture_output=True,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                plan = json.loads(result.stdout)
                self.assertEqual(plan["environment"]["TUIC_APP_INSTANCE"], "agent-test-ghlive")
                self.assertEqual(plan["environment"]["TUIC_PORT"], "19887")
                self.assertTrue(plan["config_dir"].endswith("/instances/agent-test-ghlive"))
                stop = subprocess.run(
                    ["make", "--no-print-directory", "-n", "agent-test-github-stop", *arguments],
                    cwd=ROOT, env=env, text=True, capture_output=True, check=True,
                )
                self.assertIn('stop --instance "agent-test-ghlive" --port "19887"', stop.stdout)

    def test_speech_output_is_explicit_and_keeps_capture_disabled(self):
        # Bug caught: speech reproduction enables the microphone or daily state.
        plan = self.plan("AGENT_TEST_INSTANCE=agent-test-1996", "AGENT_TEST_SPEECH_OUTPUT=1")
        self.assertEqual(plan["environment"]["TUIC_AGENT_TEST_SPEECH_OUTPUT"], "1")
        self.assertIn("tauri/custom-protocol,dictation", plan["cargo"])
        self.assertIn("microphone", plan["disabled"])
        self.assertIn("global shortcuts", plan["disabled"])
        result = subprocess.run(["make", "--no-print-directory", "agent-test",
                                 "AGENT_TEST_DRY_RUN=1", "AGENT_TEST_SPEECH_OUTPUT=1"],
                                cwd=ROOT, text=True, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("agent-test-<name>", result.stderr)

    def test_agent_test_can_resize_to_phone_width_without_granting_daily_resize(self):
        # Bug caught (2359): native setSize is denied, or the minimum width
        # clamps a 390x844 logical-pixel visual check back to desktop width.
        permission = "core:window:allow-set-size"
        for arguments in [[], ["AGENT_TEST_INSTANCE=agent-test-2359"],
                          ["AGENT_TEST_INSTANCE=agent-test-2359", "AGENT_TEST_SPEECH_OUTPUT=1"]]:
            with self.subTest(arguments=arguments):
                override = json.loads(self.plan(*arguments)["build_environment"]["TAURI_CONFIG"])
                capabilities = override["app"]["security"]["capabilities"]
                resize = [capability for capability in capabilities
                          if isinstance(capability, dict) and permission in capability["permissions"]]
                self.assertEqual(len(resize), 1, "agent-test main must be allowed to call setSize")
                self.assertEqual(resize[0]["windows"], ["main"])
                window = override["app"]["windows"][0]
                self.assertLessEqual(window["minWidth"], 390)
                self.assertLessEqual(window["minHeight"], 844)
                self.assertTrue(window["resizable"])
                self.assertIn("core:window:deny-set-focus", resize[0]["permissions"])
                self.assertIn("core:window:deny-show", resize[0]["permissions"])
        # Daily builds auto-load these capability files; keep the grant inline
        # in the launcher overlay, never in an auto-loaded capability file.
        for path in (ROOT / "src-tauri/capabilities").glob("*.json"):
            self.assertNotIn(permission, path.read_text(), str(path))
        daily = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text())
        self.assertNotIn(permission, json.dumps(daily))
        self.assertEqual(daily["app"]["windows"][0]["minWidth"], 800)

    def test_overrides_remain_named_and_use_a_separate_socket(self):
        default = self.plan()
        other = self.plan("AGENT_TEST_INSTANCE=scope-check", "AGENT_TEST_PORT=19877")
        self.assertEqual(other["environment"]["TUIC_APP_INSTANCE"], "scope-check")
        self.assertEqual(other["environment"]["TUIC_PORT"], "19877")
        self.assertNotEqual(default["socket"], other["socket"])
        self.assertLess(len(other["socket"].encode()), 104)
        # Bug caught: agents follow the TCP listener into a 401 instead of
        # connecting to the selected instance's unauthenticated Unix socket.
        for plan in [default, other]:
            self.assertEqual(plan["connect"],
                             f"curl --unix-socket '{plan['socket']}' http://localhost/health # Agents use this socket; TCP requires Basic auth")

    def test_runtime_files_live_under_the_host_temp_dir_never_home(self):
        # Bug caught: the socket dir was hard-coded under the home directory, which is
        # not writable for other users or sandboxes. A test wrapper's long TMPDIR
        # must not leak in either: the host temp dir it recorded wins.
        host = self.plan(TUIC_TEST_HOST_TMPDIR="/var/host-tmp", TMPDIR="/long/per-run/test/root/")
        self.assertEqual(Path(host["pid_file"]).parent.parent, Path("/var/host-tmp/tuic-at"))
        digest = Path(host["socket"]).name.removeprefix("tuic-mcp-").removesuffix(".sock")
        self.assertEqual(Path(host["socket"]).parent.name, digest[:8])
        self.assertEqual(host["environment"]["TMPDIR"], str(Path(host["socket"]).parent) + "/")
        explicit = self.plan(TUIC_AGENT_TEST_ROOT="/short", TUIC_TEST_HOST_TMPDIR="/var/host-tmp")
        self.assertTrue(Path(explicit["socket"]).is_relative_to("/short"))
        self.assertFalse(Path(self.plan(TUIC_TEST_HOST_TMPDIR="/var/host-tmp")["socket"]).is_relative_to(Path.home()))
        # A 49-byte macOS host temp dir (/var/folders/xx/<28>/T) must fit SUN_LEN.
        mac = self.plan(TUIC_TEST_HOST_TMPDIR="/var/folders/rd/" + "b" * 30 + "/T/")
        self.assertLess(len(mac["socket"].encode()), 104)
        result = subprocess.run(
            ["make", "--no-print-directory", "agent-test", "AGENT_TEST_DRY_RUN=1"],
            cwd=ROOT, env={**os.environ, "TUIC_AGENT_TEST_ROOT": "/" + "x" * 80},
            text=True, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("TUIC_AGENT_TEST_ROOT", result.stderr)

    def test_static_wiring_keeps_guards_before_machine_wide_effects(self):
        # Static audit requested by the story: dropping a runtime guard must fail
        # even though this peer cannot start the desktop app to observe OS effects.
        guarded = [
            ("global_hotkey.rs", "pub fn register(", "app.global_shortcut().register"),
            ("dictation/ownership.rs", "pub fn acquire(", "let open ="),
            ("telegram/native.rs", "pub(crate) fn start(", "super::settings::paths()"),
            ("telegram/settings.rs", "pub(crate) async fn change_owner_with_phase(", "ensure_directory(&paths)"),
            ("agent_mcp.rs", "fn launch_owns_agent_configs(", 'std::env::var("TUIC_MCP_CONFIG_OWNER")'),
            ("agent_mcp.rs", "fn install_spec(", "ensure_spec_entry("),
            ("updater.rs", "pub async fn check_update_channel(", "get_channel_config("),
        ]
        for file, signature, effect in guarded:
            with self.subTest(file=file, signature=signature):
                source = (ROOT / "src-tauri/src" / file).read_text().split(signature, 1)[1]
                self.assertLess(source.index("crate::agent_test::active()"), source.index(effect))
        source = (ROOT / "src-tauri/src/lib.rs").read_text()
        updater_setup = source.split('.setup(move |app| {', 1)[1]
        self.assertLess(updater_setup.index('if !agent_test::active()'), updater_setup.index('.plugin(tauri_plugin_updater'))
        listener = (ROOT / "src-tauri/src/mcp_http/mod.rs").read_text()
        self.assertRegex(listener, r'let host = if crate::agent_test::active\(\)\s*\{\s*"127.0.0.1"')
        self.assertRegex(listener, r'let attempts = if base_port == 0 \|\| crate::agent_test::active\(\)\s*\{\s*1')
        policy = (ROOT / "src-tauri/src/agent_test.rs").read_text()
        self.assertIn('cfg!(feature = "dictation")', policy)
        self.assertIn('cfg!(debug_assertions)', policy)

    def test_invalid_overrides_fail_closed_instead_of_using_production(self):
        for argument in ["AGENT_TEST_INSTANCE=", "AGENT_TEST_INSTANCE=default", "AGENT_TEST_INSTANCE=../escape", "AGENT_TEST_PORT=9876", "AGENT_TEST_PORT=0", "AGENT_TEST_PORT=65536"]:
            with self.subTest(argument=argument):
                result = subprocess.run(["make", "--no-print-directory", "agent-test", "AGENT_TEST_DRY_RUN=1", argument], cwd=ROOT, text=True, capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("agent-test:", result.stderr)


if __name__ == "__main__":
    unittest.main()
