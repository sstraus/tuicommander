"""Frontend required-gate behavior. Pass a git ref to check the pre-fix workflow.

Text pins of the shard matrix and the check commands were removed (3336-80f9): the
first CI run of a changed workflow shows the same failure.
"""

from itertools import product
from pathlib import Path
import os
import re
import subprocess
import sys
import unittest


ROOT = Path(__file__).resolve().parents[3]
REF = sys.argv.pop(1) if len(sys.argv) > 1 else None
SOURCE = (
    subprocess.check_output(["git", "show", f"{REF}:.github/workflows/ci.yml"], cwd=ROOT, text=True)
    if REF else (ROOT / ".github/workflows/ci.yml").read_text()
)


def job(name):
    match = re.search(rf"^  {name}:\n(.*?)(?=^  [\w-]+:|\Z)", SOURCE, re.M | re.S)
    if not match:
        raise AssertionError(f"Missing CI job: {name}")
    return match.group(1)


class FrontendShardContracts(unittest.TestCase):
    def test_existing_required_check_rejects_every_non_success_dependency(self):
        # Catches: a skipped, cancelled or failed shard/check yields a green gate.
        gate = job("frontend")
        self.assertIn("name: Frontend (typecheck + tests)", gate)
        self.assertIn("needs: [frontend-checks, frontend-tests]", gate)
        self.assertIn("if: always()", gate)
        self.assertIn("CHECKS_RESULT: ${{ needs.frontend-checks.result }}", gate)
        self.assertIn("TESTS_RESULT: ${{ needs.frontend-tests.result }}", gate)
        self.assertNotIn("continue-on-error", gate)
        command = re.search(r"(?m)^        run: (.*)$", gate).group(1)
        for checks, tests in product(["success", "failure", "cancelled", "skipped"], repeat=2):
            with self.subTest(checks=checks, tests=tests):
                result = subprocess.run(
                    ["bash", "-e", "-c", command],
                    env={**os.environ, "CHECKS_RESULT": checks, "TESTS_RESULT": tests},
                    capture_output=True,
                )
                self.assertEqual(result.returncode == 0, checks == tests == "success")


if __name__ == "__main__":
    unittest.main(verbosity=2)
