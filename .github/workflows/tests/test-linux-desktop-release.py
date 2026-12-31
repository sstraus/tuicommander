"""Native Linux desktop workflow contracts, independent of a cross-build."""
from pathlib import Path
import unittest
import importlib.util
import json
import tempfile
from contextlib import redirect_stdout
import io
import copy
import os
import subprocess
import textwrap
import ast
import shlex

ROOT = Path(__file__).resolve().parents[3]


class LinuxDesktopRelease(unittest.TestCase):
    def test_arm64_uses_native_runner_and_native_vulkan_tools(self):
        # Catches: Ubuntu 22.04 apt failure or the SDK action's x64 glslc on ARM64.
        for name in ("desktop-packages",):
            with self.subTest(workflow=name):
                source = (ROOT / f".github/workflows/{name}.yml").read_text()
                self.assertIn("platform: ubuntu-22.04-arm\n            args: '--features vulkan'\n            label: Linux-ARM64", source)
                self.assertIn("if: ${{ steps.reuse.outputs.restored != 'true' && (startsWith(matrix.platform, 'ubuntu-')) }}", source)
                dependencies = source.split("- name: Install Linux dependencies", 1)[1].split("\n      - name:", 1)[0]
                self.assertIn("libvulkan-dev rpm", dependencies)
                self.assertNotIn(" glslc ", dependencies)
                native = source.split("- name: Configure native ARM64 Vulkan tools", 1)[1].split("\n      - name:", 1)[0]
                self.assertIn("if: ${{ steps.reuse.outputs.restored != 'true' && (matrix.label == 'Linux-ARM64') }}", native)
                self.assertIn("bash scripts/build-linux-arm64-glslc.sh", native)
                self.assertIn("cmake ninja-build python-is-python3", native)
                self.assertIn('echo "$RUNNER_TEMP/glslc/bin" >> "$GITHUB_PATH"', native)
                self.assertIn("matrix.platform != 'macos-latest' && matrix.label != 'Linux-ARM64'", source)
                self.assertIn('echo "VULKAN_SDK=$RUNNER_TEMP/glslc"', source)
                self.assertIn("matrix.label == 'Linux-ARM64' && '-fPIC -march=armv8-a'", source)

    def test_native_payload_gate_covers_both_linux_architectures(self):
        # Catches: an ARM build reaches publication without ELF/package checks.
        for name in ("desktop-packages",):
            with self.subTest(workflow=name):
                source = (ROOT / f".github/workflows/{name}.yml").read_text()
                gate = source.split("- name: Verify native Linux desktop packages and write checksums", 1)[1].split("\n      - ", 1)[0]
                self.assertIn("if: ${{ steps.reuse.outputs.restored != 'true' && (startsWith(matrix.label, 'Linux-')) }}", gate)
                self.assertIn("bash scripts/check-linux-desktop-packages.sh", gate)
                self.assertIn("SHA256SUMS-${{ matrix.label }}.txt", source)
                self.assertIn("if: ${{ steps.reuse.outputs.restored != 'true' && (matrix.label == 'Linux-x64' || matrix.label == 'Windows-x64') }}", source)
                self.assertIn("label: macOS-ARM", source)
                self.assertIn("label: Windows-x64", source)
                self.assertIn("label: Linux-x64", source)

    def test_linux_dependencies_supply_rpm_extractor(self):
        # Catches: bsdtar works locally but is missing on a release/nightly runner.
        for name in ("desktop-packages",):
            with self.subTest(workflow=name):
                source = (ROOT / f".github/workflows/{name}.yml").read_text()
                dependencies = source.split("- name: Install Linux dependencies", 1)[1].split("\n      - name:", 1)[0]
                apt = next(line for line in dependencies.splitlines() if "apt-get install -y" in line).split()
                self.assertIn("libarchive-tools", apt)
                self.assertIn("rpm", apt)

    def test_rpm_extraction_uses_bsdtar_without_ignoring_failure(self):
        # Catches: rpm2cpio rejects a complete payload with absent optional size fields.
        source = (ROOT / "scripts/check-linux-desktop-packages.sh").read_text()
        self.assertIn('(cd "$work/rpm" && bsdtar -xf "${rpms[0]}")', source.splitlines())

    def test_extractor_change_retains_fail_closed_package_checks(self):
        # Catches: the extractor fix drops or suppresses metadata/ELF/signature/checksum gates.
        source = (ROOT / "scripts/check-linux-desktop-packages.sh").read_text()
        for check in (
            'set -euo pipefail',
            'test "$(dpkg-deb -f "${debs[0]}" Architecture)" = "$deb_arch"',
            'test "$(rpm -qp --queryformat \'%{ARCH}\' "${rpms[0]}")" = "$rpm_arch"',
            'dpkg-deb -f "${debs[0]}" Depends | grep -F libvulkan1 >/dev/null',
            'rpm -qp --requires "${rpms[0]}" | grep -F libvulkan.so.1 >/dev/null',
            '  test -x "$binary"\n  readelf -h "$binary" | grep -F "Machine:" | grep -F "$machine" >/dev/null',
            'for binary in tuicommander tuic tuic-bridge; do\n  check_elf "$release/$binary"',
            'for payload in deb rpm squashfs-root; do\n  for binary in tuicommander tuic tuic-bridge; do',
            '    test -n "$found"\n    check_elf "$found"',
            'test -s "${images[0]}.sig"',
            '(cd "$release/bundle/deb" && sha256sum -- *.deb; cd ../rpm && sha256sum -- *.rpm; cd ../appimage && sha256sum -- *.AppImage) > "$release/bundle/SHA256SUMS-${label}.txt"',
        ):
            with self.subTest(check=check):
                self.assertIn(check, source)
        self.assertNotRegex(source, r'\|\||\bset\s+\+')


class CandidatePackageStaging(unittest.TestCase):
    def test_artifact_lines_stage_exact_payloads_and_preserve_missing_file_errors(self):
        # Catches: CRLF paths or a macOS .app directory abort valid file staging; missing files must still fail.
        source = (ROOT / ".github/workflows/desktop-packages.yml").read_text()
        step = source.split("- name: Stage newly built candidate packages", 1)[1].split("\n      - ", 1)[0]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1])
        # Exercise the workflow's shell, real jq parsing and real filesystem copies.
        crlf_jq = "jq() { command jq \"$@\" | awk '{printf \"%s\\r\\n\", $0}'; }\n"
        for platform, crlf, missing in (
            ("Windows-x64", True, False),
            ("macOS-ARM", False, False),
            ("macOS-ARM", False, True),
            ("Linux-x64", False, False),
            ("Windows-x64", True, True),
        ):
            with self.subTest(platform=platform, crlf=crlf, missing=missing), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                package = root / ("TUICommander.app.tar.gz" if platform == "macOS-ARM" else "TUICommander setup.exe")
                package.write_bytes(b"package bytes")
                Path(str(package) + ".sig").write_bytes(b"signature bytes")
                unsigned = root / ("TUICommander_2.1.5_aarch64.dmg" if platform == "macOS-ARM" else "second package.zip")
                unsigned.write_bytes(b"unsigned bytes")
                artifacts = [str(package), str(unsigned)]
                if platform == "macOS-ARM":
                    # Recorded artifactPaths order from hosted run 48700620087, macOS package job.
                    bundle = root / "TUICommander.app"
                    bundle.mkdir()
                    (bundle / "executable").write_bytes(b"bundle-only bytes")
                    artifacts = [str(unsigned), str(bundle), str(package), str(package) + ".sig"]
                if missing:
                    artifacts.append(str(root / "missing.exe"))
                checksum = root / f"src-tauri/target/release/bundle/SHA256SUMS-{platform}.txt"
                if platform.startswith("Linux-"):
                    checksum.parent.mkdir(parents=True)
                    checksum.write_bytes(b"checksum bytes")
                result = subprocess.run(
                    ["bash", "-euo", "pipefail", "-c", (crlf_jq if crlf else "") + script],
                    cwd=root, env={**os.environ, "RUNNER_TEMP": tmp, "PLATFORM": platform,
                                   "ARTIFACT_PATHS": json.dumps(artifacts)},
                    capture_output=True, text=True, timeout=10,
                )
                if missing:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("missing.exe", result.stderr)
                else:
                    self.assertEqual(result.returncode, 0, result.stderr)
                    name = "TUICommander_aarch64.app.tar.gz" if platform == "macOS-ARM" else package.name
                    expected = {name: b"package bytes", name + ".sig": b"signature bytes",
                                unsigned.name: b"unsigned bytes"}
                    if platform.startswith("Linux-"):
                        expected[checksum.name] = b"checksum bytes"
                    staged = {path.name: path.read_bytes() for path in (root / "candidate-assets").iterdir()}
                    self.assertEqual(staged, expected)
                    self.assertEqual(result.stderr, "")

    def test_compile_job_cap_is_local_to_linux_tests(self):
        # Catches: the build cap leaks to packaging or misses either Linux test command.
        source = (ROOT / ".github/workflows/ci.yml").read_text()
        linux = source.split("\n  rust:\n", 1)[1].split("\n  check-remote:\n", 1)[0]
        tests = linux.split("- name: Tests\n", 1)[1].split("\n      - name:", 1)[0]
        remote = source.split("\n  check-remote:\n", 1)[1]
        headless = remote.split("- name: Headless tests\n", 1)[1].split("\n      - name:", 1)[0]
        self.assertIn('CARGO_BUILD_JOBS: "1"', tests)
        self.assertIn('CARGO_BUILD_JOBS: "1"', headless)
        self.assertEqual(source.count("CARGO_BUILD_JOBS:"), 2)


class LinuxTestResources(unittest.TestCase):
    @staticmethod
    def script():
        source = (ROOT / ".github/workflows/ci.yml").read_text()
        linux = source.split("\n  rust:\n", 1)[1].split("\n  check-remote:\n", 1)[0]
        tests = linux.split("- name: Tests\n", 1)[1].split("\n      - name:", 1)[0]
        lines = []
        for line in tests.split("        run: |\n", 1)[1].splitlines():
            if line and not line.startswith(" " * 10):
                break
            lines.append(line)
        return textwrap.dedent("\n".join(lines))

    def test_swap_setup_declares_16_gib_before_starting_tests(self):
        # Catches: a swap file is allocated but never activated, or is activated too late.
        commands = [shlex.split(line) for line in self.script().splitlines()[:4]]
        self.assertEqual(commands, [
            ["sudo", "fallocate", "-l", "16G", "/swapfile-tuic-tests"],
            ["sudo", "chmod", "600", "/swapfile-tuic-tests"],
            ["sudo", "mkswap", "/swapfile-tuic-tests"],
            ["sudo", "swapon", "/swapfile-tuic-tests"],
        ])

    def test_sampler_reports_five_real_processes_by_rss_with_argv(self):
        # Catches: host totals hide the compiler/linker, or the largest process is omitted.
        python = shlex.split(self.script().split("python3 -u -c ", 1)[1])[0]
        tree = ast.parse(python)
        definitions = ast.Module(body=[node for node in tree.body
                                      if isinstance(node, (ast.Import, ast.FunctionDef))],
                                 type_ignores=[])
        namespace = {}
        exec(compile(definitions, "<workflow resource sampler>", "exec"), namespace)
        output = namespace["sample_processes"]().splitlines()
        self.assertEqual(output[0], "runner processes (PID PPID RSS_KiB argv):")
        self.assertEqual(len(output[1:]), 5)
        rows = [line.split(None, 3) for line in output[1:]]
        self.assertEqual([len(row) for row in rows], [4, 4, 4, 4, 4])
        self.assertTrue(all(int(pid) > 0 and int(ppid) >= 0 and argv
                            for pid, ppid, _, argv in rows))
        rss = [int(row[2]) for row in rows]
        self.assertEqual(rss, sorted(rss, reverse=True))


class LinuxUpdaterSelection(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("linux_updater", ROOT / "scripts/check-linux-updater.py")
        cls.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.module)

    def setUp(self):
        self.data = json.loads((ROOT / "src-tauri/test-fixtures/updater/stable-manifest.json").read_text())
        # Extend the recorded manifest with explicit schema-level ARM64 mutations.
        # Copied signatures are opaque test data, NOT native package/signature proof.
        for suffix in ("", "-appimage", "-deb", "-rpm"):
            entry = copy.deepcopy(self.data["platforms"][f"linux-x86_64{suffix}"])
            entry["url"] = entry["url"].replace("amd64.deb", "arm64.deb").replace("amd64.AppImage", "aarch64.AppImage").replace("x86_64.rpm", "aarch64.rpm")
            self.data["platforms"][f"linux-aarch64{suffix}"] = entry

    def verify(self, data):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "latest.json"
            path.write_text(json.dumps(data))
            with redirect_stdout(io.StringIO()):
                self.module.verify(path)

    def test_missing_arm64_feed_never_falls_back_to_x64(self):
        # Catches: a completed desktop matrix publishes an x64-only updater feed.
        data = json.loads((ROOT / "src-tauri/test-fixtures/updater/stable-manifest.json").read_text())
        with self.assertRaises(KeyError):
            self.verify(data)

    def test_arm64_target_cannot_point_to_x64_package(self):
        # Catches: an ARM64 key disguises a signed x64 artifact URL.
        self.data["platforms"]["linux-aarch64"] = self.data["platforms"]["linux-x86_64"]
        with self.assertRaises(ValueError):
            self.verify(self.data)

    def test_dropped_macos_or_windows_entries_block_finalization(self):
        # Catches: parallel latest.json writers lose non-Linux updater entries.
        for target in ("darwin-aarch64", "darwin-aarch64-app", "windows-x86_64", "windows-x86_64-nsis"):
            with self.subTest(target=target):
                data = copy.deepcopy(self.data)
                del data["platforms"][target]
                with self.assertRaises(KeyError):
                    self.verify(data)

    def test_complete_supported_platform_set_is_accepted(self):
        # Catches: completeness validation blocks a correctly shaped full feed.
        self.verify(self.data)

    def test_each_platform_requires_native_url_and_nonblank_signature(self):
        # Catches: preserved platform keys hide unusable signatures or wrong installers.
        for target in self.data["platforms"]:
            for field, value in (("url", "https://example.invalid/wrong-architecture.zip"), ("signature", ""), ("signature", "   ")):
                with self.subTest(target=target, field=field, value=value):
                    data = copy.deepcopy(self.data)
                    data["platforms"][target][field] = value
                    with self.assertRaises(ValueError):
                        self.verify(data)


if __name__ == "__main__":
    unittest.main(verbosity=2)
