from pathlib import Path
import os
import re
import subprocess
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import change_plan as plan

CI = (plan.ROOT / ".github/workflows/ci.yml").read_text()


class ChangePlan(unittest.TestCase):
    def test_only_known_harmless_paths_skip_the_rust_jobs(self):
        """Catches: an unknown path, or one harmless file beside it, skips the Rust jobs."""
        for paths, needed in [
            (["CHANGELOG.md", "src/components/TabBar/TabViews.tsx"], False),
            (["README.md", "assets/demo.gif", "website/index.html"], False),
            (["CHANGELOG.md", "src/utils/errorCode.ts"], True),
            (["src/__tests__/fixtures/phone-wire.json"], True),
            (["docs/guides/ci.md"], False),
            (["docs/user-guide/issue-to-plan.md"], True),
            (["plugins"], True),
            ([".github/workflows/ci.yml"], True),
            (["scripts/ci/change_plan.py"], True),
            (["new-directory/file.md"], True),
            ([], True),
        ]:
            with self.subTest(paths=paths):
                self.assertEqual(plan.rust_needed(paths), needed)

    def test_no_rule_covers_a_file_that_rust_reads(self):
        """Catches: a new include_str! of a docs page or stylesheet that the rules ignore."""
        tracked = set(plan.git("ls-files").splitlines())
        reads = set()
        for line in plan.git("grep", "-oE", r'"/?(\.\./)+[A-Za-z0-9_./-]+"', "--",
                             "src-tauri/*.rs", "tools/relay/*.rs").splitlines():
            source, literal = line.split(":", 1)
            # include_str! resolves from the source file, CARGO_MANIFEST_DIR from its crate.
            crate = next(d for d in Path(source).parents if f"{d}/Cargo.toml" in tracked)
            for start in (Path(source).parent, crate):
                reads.add(os.path.normpath(f"{start}/{literal.strip(chr(34))}"))
        reads &= tracked
        self.assertIn("src/utils/errorCode.ts", reads)
        self.assertEqual([p for p in sorted(reads) if plan.ignored_by_rust(p)], [])

    def test_gate_accepts_skipped_lanes_only_when_the_plan_says_so(self):
        """Catches: cancelled or skipped lanes turn a required native check green."""
        step = CI.split("- name: Require every lane and partition\n", 1)[1]
        command = re.search(r"(?m)^        run: (.*)$", step).group(1)
        for rust, results, passed in [
            ("true", "success success", True), ("", "success success", True),
            ("false", "skipped skipped", True), ("", "skipped skipped", False),
            ("true", "skipped skipped", False), ("true", "failure success", False),
            ("true", "success cancelled", False), ("false", "failure skipped", False),
        ]:
            with self.subTest(rust=rust, results=results):
                lanes, tests = results.split()
                run = subprocess.run(["bash", "-e", "-c", command], capture_output=True, env={
                    **os.environ, "RUST": rust, "LANES": lanes, "TESTS": tests})
                self.assertEqual(run.returncode == 0, passed)


if __name__ == "__main__":
    unittest.main()
