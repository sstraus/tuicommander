"""Nightly cleanup runs its real step script against a fake gh.

Pass a git ref to check the pre-fix workflow.
"""

from pathlib import Path
import os
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[3]
REF = sys.argv.pop(1) if len(sys.argv) > 1 else None
STEP = "      - name: Delete old nightly release (keep tag, refresh published_at)\n"
RUN_CREATED = "2026-11-23T08:03:41Z"

# Records every call; answers the run lookup and the release lookup.
FAKE_GH = """#!/usr/bin/env bash
echo "$*" >> "$GH_LOG"
case "$1 $2" in
  "api repos/"*) echo "$RUN_CREATED" ;;
  "release view") [ -n "$PUBLISHED" ] || exit 1; echo "$PUBLISHED" ;;
esac
"""


def workflow():
    path = ".github/workflows/nightly.yml"
    if REF:
        return subprocess.check_output(["git", "show", f"{REF}:{path}"], cwd=ROOT, text=True)
    return (ROOT / path).read_text()


def cleanup_script():
    block = workflow().split(STEP, 1)[1].split("        run: |\n", 1)[1]
    block = block.split("\n\n  ", 1)[0]
    return "\n".join(line[10:] for line in block.splitlines()) + "\n"


def run_cleanup(attempt, published):
    """Return the gh calls the cleanup step makes."""
    test_tmp = ROOT / ".tmp" / "tuic-tests"
    test_tmp.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=test_tmp) as tmp:
        tmp = Path(tmp)
        gh = tmp / "bin" / "gh"
        gh.parent.mkdir()
        gh.write_text(FAKE_GH)
        gh.chmod(0o755)
        log = tmp / "gh.log"
        log.touch()
        env = {
            **os.environ,
            "PATH": f"{gh.parent}{os.pathsep}{os.environ['PATH']}",
            "GH_LOG": str(log),
            "RUN_CREATED": RUN_CREATED,
            "PUBLISHED": published,
            "GITHUB_RUN_ATTEMPT": str(attempt),
            "GITHUB_RUN_ID": "45135610243",
            "GITHUB_REPOSITORY": "sstraus/tuicommander",
        }
        subprocess.run(["bash", "-e", "-c", cleanup_script()], env=env, check=True,
                       capture_output=True, text=True)
        return log.read_text()


class NightlyCleanupRerun(unittest.TestCase):
    def test_rerun_keeps_release_this_run_published(self):
        # Catches: a rerun deletes the assets that jobs which passed already uploaded.
        calls = run_cleanup(2, "2026-11-23T08:03:51Z")
        self.assertNotIn("release delete", calls)
        self.assertNotIn("release create", calls)

    def test_rerun_replaces_release_of_previous_nightly(self):
        # Catches: attempt 1 failed before the delete and the rerun keeps a stale release.
        calls = run_cleanup(2, "2026-11-22T09:48:00Z")
        self.assertIn("release delete nightly", calls)
        self.assertIn("release create nightly", calls)

    def test_rerun_recreates_missing_release(self):
        # Catches: attempt 1 deleted the release, failed to create it, and the rerun skips.
        calls = run_cleanup(2, "")
        self.assertIn("release create nightly", calls)

    def test_first_attempt_refreshes_release(self):
        # Catches: the rerun guard also skips the normal delete that refreshes published_at.
        calls = run_cleanup(1, "2026-11-23T08:03:51Z")
        self.assertIn("release delete nightly", calls)
        self.assertIn("release create nightly", calls)


if __name__ == "__main__":
    unittest.main(verbosity=2)
