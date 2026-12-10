"""Exercise the CI inventory check at its command-line boundary."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from xml.sax.saxutils import quoteattr


CHECK = Path(__file__).resolve().parents[1] / "check-native-test-inventory.py"


class NativeTestInventory(unittest.TestCase):
    def test_equal_totals_do_not_hide_a_repeated_test_replacing_a_missing_one(self):
        names = ["first", "second", "third", "fourth"]
        selected = {"ignored": False, "filter-match": {"status": "matches"}}
        listing = {"rust-suites": {"crate": {"binary-id": "crate", "testcases": {
            **dict.fromkeys(names, selected),
            "ignored": {"ignored": True, "filter-match": {"status": "mismatch"}},
            "filtered": {"ignored": False, "filter-match": {"status": "mismatch"}},
        }}}}
        with tempfile.TemporaryDirectory() as tmp:
            inventory = Path(tmp)
            (inventory / "expected.json").write_text(json.dumps(listing), encoding="utf-8")

            def write_report(partition, name):
                (inventory / f"{partition}.xml").write_text(
                    '<testsuites><testsuite name="crate">'
                    f'<testcase name={quoteattr(name)} /></testsuite>'
                    '<testsuite name="@setup-script:temp"><testcase name="temp" />'
                    '</testsuite></testsuites>', encoding="utf-8",
                )

            command = [sys.executable, CHECK, inventory]
            for partition, name in enumerate(names, 1):
                write_report(partition, name)
            result = subprocess.run(command, capture_output=True, text=True, check=True)
            self.assertIn("Verified 4 tests across four partitions", result.stdout)

            write_report(4, "first")
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("missing: crate fourth", result.stderr)
            self.assertIn("extra or repeated: crate first", result.stderr)


if __name__ == "__main__":
    unittest.main()
