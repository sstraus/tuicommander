#!/usr/bin/env python3
"""Job evidence contracts; API shapes were recorded from candidate run 48700620087."""
import copy
from contextlib import redirect_stdout
import os
import sys
from unittest.mock import patch
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import zipfile

SPEC = importlib.util.spec_from_file_location("job_evidence", Path(__file__).parents[1] / "job_evidence.py")
evidence = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(evidence)
FIXTURES = Path(__file__).parent / "fixtures"


class ProgressiveEvidence(unittest.TestCase):
    def test_progressive_contract(self):
        """Catch false reuse, selection conflation, lost outputs and invalid evidence."""
        run = json.loads((FIXTURES / "candidate-run.json").read_text())
        artifacts = json.loads((FIXTURES / "candidate-artifacts.json").read_text())
        repo = "sstraus/tuicommander"
        workflow = ".github/workflows/ci.yml"
        with self.subTest("a failed sibling must not discard a passing job's marker"):
            self.assertTrue(evidence.trusted_run(run, repo, [workflow]))
        for field, value in [("event", "pull_request"), ("status", "in_progress"),
                             ("path", ".github/workflows/other.yml"),
                             ("head_repository", {"full_name": "other/repository"})]:
            with self.subTest("foreign or unfinished provenance must not pass", field=field):
                changed = copy.deepcopy(run)
                changed[field] = value
                self.assertFalse(evidence.trusted_run(changed, repo, [workflow]))
        first = artifacts["artifacts"][0]
        with self.subTest("API name/expiry filters must not select unrelated outputs"):
            self.assertEqual(len(evidence.matching_artifacts(artifacts, first["name"])), 1)
            self.assertEqual(evidence.matching_artifacts(artifacts, "absent"), [])
            expired = copy.deepcopy(artifacts)
            expired["artifacts"][0]["expired"] = True
            self.assertEqual(evidence.matching_artifacts(expired, first["name"]), [])

        original_root, original_manifest = evidence.ROOT, evidence.MANIFEST
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            evidence.ROOT = root
            evidence.MANIFEST = root / "scripts/ci/job-inputs.json"
            evidence.MANIFEST.parent.mkdir(parents=True)
            shutil.copyfile(original_manifest, evidence.MANIFEST)
            def write(path, text):
                file = root / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text)
            def commit():
                subprocess.run(["git", "add", "."], cwd=root, check=True, capture_output=True)
                subprocess.run(["git", "-c", "user.name=CI", "-c", "user.email=ci@example.invalid",
                                "commit", "-qm", "fixture"],
                               cwd=root, check=True, capture_output=True)
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            write(workflow, "workflow bytes")
            write("src-tauri/src/lib.rs", "rust bytes")
            write("src-tauri/src/themes/commander.json", "theme bytes")
            write("src/app.ts", "frontend bytes")
            write("src-tauri/tauri.windows.conf.json", "windows config")
            write("src-tauri/tauri.macos.conf.json", "mac config")
            commit()
            key = lambda job="frontend-tests", dim="linux-1", selection="full": evidence.input_key(job, workflow, dim, selection)
            try:
                before = key()
                write("website/index.html", "not read by frontend tests")
                commit()
                with self.subTest("unread website changes must reuse across SHAs"):
                    self.assertEqual(key(), before)
                write("src-tauri/src/lib.rs", "changed rust bytes")
                commit()
                with self.subTest("Rust-only changes must not invalidate frontend test shards"):
                    self.assertEqual(key(), before)
                with self.subTest("partition and release/full selections must not share pass markers"):
                    self.assertNotEqual(key(dim="linux-2"), before)
                    self.assertNotEqual(key(selection="release"), before)
                write("src-tauri/src/themes/commander.json", "changed theme bytes")
                commit()
                with self.subTest("backend assets imported by frontend tests must invalidate the shards"):
                    self.assertNotEqual(key(), before)
                before = key()
                previous = evidence.git("rev-parse", "HEAD").decode().strip()
                write("src/app.ts", "changed frontend bytes")
                commit()
                with self.subTest("consumed source changes must rerun"):
                    self.assertNotEqual(key(), before)
                with self.subTest("prior-run source verification must hash the producer ref, not HEAD"):
                    self.assertEqual(evidence.input_key("frontend-tests", workflow, "linux-1", "full", previous), before)
                before = key()
                write(workflow, "changed workflow bytes")
                commit()
                with self.subTest("workflow-only changes must rerun"):
                    self.assertNotEqual(key(), before)
                mac_before = key("desktop", "macOS-ARM")
                win_before = key("desktop", "Windows-x64")
                write("src-tauri/tauri.windows.conf.json", "changed platform config")
                commit()
                with self.subTest("a Windows packaging correction must not rebuild macOS"):
                    self.assertEqual(key("desktop", "macOS-ARM"), mac_before)
                    self.assertNotEqual(key("desktop", "Windows-x64"), win_before)
                before = key()
                (root / "src/app.ts").unlink()
                commit()
                with self.subTest("deleted consumed files must invalidate evidence"):
                    self.assertNotEqual(key(), before)
                env = {"RUNNER_TEMP": str(root / "runner"), "GITHUB_OUTPUT": str(root / "outputs"),
                       "GITHUB_EVENT_NAME": "push", "GITHUB_REPOSITORY": repo, "GITHUB_RUN_ID": "999"}
                argv = ["job_evidence", "restore", "--job", "gitlink", "--workflow", workflow]
                for event, force in [("pull_request", "false"), ("push", "true")]:
                    with self.subTest("PR and explicit controls must not consume old evidence", event=event):
                        (root / "outputs").write_text("")
                        with patch.dict(os.environ, {**env, "GITHUB_EVENT_NAME": event}), patch.object(sys, "argv", argv + ["--force", force]), patch.object(evidence, "api", side_effect=AssertionError("lookup must be bypassed")):
                            evidence.main()
                        self.assertEqual([line for line in (root / "outputs").read_text().splitlines()
                                          if line.startswith("restored=")], ["restored=false"])
                with self.subTest("API outages must run work instead of claiming reused success"):
                    (root / "outputs").write_text("")
                    output = io.StringIO()
                    with patch.dict(os.environ, env), patch.object(sys, "argv", argv), patch.object(evidence, "api", side_effect=OSError("API unavailable")), redirect_stdout(output):
                        evidence.main()
                    self.assertIn("running job", output.getvalue())
                    self.assertEqual([line for line in (root / "outputs").read_text().splitlines()
                                          if line.startswith("restored=")], ["restored=false"])
            finally:
                evidence.ROOT, evidence.MANIFEST = original_root, original_manifest

            # These bytes belong to our artifact format, not a fabricated API.
            def bundle(marker, payload=True):
                data = io.BytesIO()
                with zipfile.ZipFile(data, "w") as archive:
                    archive.writestr("passed.json", json.dumps(marker))
                    if payload:
                        archive.writestr("payload-0/tests.tar.zst", b"archive bytes")
                data = data.getvalue()
                return data, "sha256:" + hashlib.sha256(data).hexdigest()
            data, digest = bundle({"key": "abc", "payloads": 1})
            with self.subTest("reused archive bytes must reach the downstream output path"):
                evidence.restore_bundle(data, digest, "abc", [root / "output"], root / "stage")
                self.assertEqual((root / "output/tests.tar.zst").read_bytes(), b"archive bytes")
            for label, blob, sha, key in [
                ("wrong key", data, digest, "other"),
                ("digest mismatch", data + b"changed", digest, "abc"),
                ("missing downstream payload", *bundle({"key": "abc", "payloads": 1}, False), "abc"),
            ]:
                with self.subTest(label):
                    with self.assertRaises(ValueError):
                        evidence.restore_bundle(blob, sha, key, [root / "bad-output"], root / "bad-stage")
                    self.assertFalse((root / "bad-output").exists())

    def test_files_read_outside_the_crate_invalidate_their_jobs(self):
        """Catches: a file a job reads outside its manifest keeps the old key, so a
        changed design-mode extension ships in a reused stale desktop/daemon package
        and a changed fixture, relay crate or workflow reuses stale green tests."""
        # Each pair is a read found in the source, not in the manifest:
        # tuic-bridge/build.rs embeds browser-extension/design-mode (desktop bundles
        # tuic-bridge as externalBin, the daemon job builds it, rust runs
        # --workspace); agent_mcp.rs include_str!s remote-daemon.yml; relay_tests.rs
        # builds tools/relay; agent_turns.rs reads reports/agent-hooks/fixtures;
        # picker.test.ts and agentsTabExpert.test.tsx read the extension and docs.
        reads = [
            ("desktop", "macOS-ARM", "browser-extension/design-mode/picker.js"),
            ("daemon", "ubuntu-22.04-x86_64-unknown-linux-gnu", "browser-extension/design-mode/picker.js"),
            ("rust", "ubuntu-22.04", "browser-extension/design-mode/picker.js"),
            ("rust", "ubuntu-22.04", ".github/workflows/remote-daemon.yml"),
            ("rust", "ubuntu-22.04", "tools/relay/src/main.rs"),
            ("rust", "ubuntu-22.04", "reports/agent-hooks/fixtures/windows-conpty-2631/bel-inherit/frames.tsv"),
            ("frontend-tests", "ubuntu-22.04-1", "browser-extension/design-mode/picker.js"),
            ("frontend-tests", "ubuntu-22.04-1", "docs/user-guide/ai-agents.md"),
        ]
        # Both release binaries embed these files through Rust include_str!.
        for job, dimension in [("desktop", "macOS-ARM"),
                               ("daemon", "ubuntu-22.04-x86_64-unknown-linux-gnu")]:
            reads.extend((job, dimension, path) for path in [
                "src/data/github-oauth-scopes.txt",
                "src/data/ai-chat-instructions.txt",
                "src/shared/acp-image-limit.json",
                "docs/user-guide/issue-to-plan.md",
            ])
        workflow = ".github/workflows/ci.yml"
        original_root, original_manifest = evidence.ROOT, evidence.MANIFEST
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            evidence.ROOT = root
            evidence.MANIFEST = root / "scripts/ci/job-inputs.json"
            try:
                evidence.MANIFEST.parent.mkdir(parents=True)
                shutil.copyfile(original_manifest, evidence.MANIFEST)
                subprocess.run(["git", "init", "-q", str(root)], check=True)
                def commit_file(path, text):
                    file = root / path
                    file.parent.mkdir(parents=True, exist_ok=True)
                    file.write_text(text)
                    subprocess.run(["git", "add", "."], cwd=root, check=True, capture_output=True)
                    subprocess.run(["git", "-c", "user.name=CI", "-c", "user.email=ci@example.invalid",
                                    "commit", "-qm", "fixture"], cwd=root, check=True, capture_output=True)
                for _, _, path in reads:
                    (root / path).parent.mkdir(parents=True, exist_ok=True)
                    (root / path).write_text("before")
                commit_file(workflow, "workflow bytes")
                for job, dimension, path in reads:
                    with self.subTest(job=job, read=path):
                        before = evidence.input_key(job, workflow, dimension, "release")
                        commit_file(path, f"changed for {job}")
                        self.assertNotEqual(evidence.input_key(job, workflow, dimension, "release"), before)
            finally:
                evidence.ROOT, evidence.MANIFEST = original_root, original_manifest


if __name__ == "__main__":
    unittest.main()
