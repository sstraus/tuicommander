"""Check actual nextest partition runs against the unpartitioned selection."""

from collections import Counter
import json
from pathlib import Path
import sys
import xml.etree.ElementTree as ET


def main(directory):
    listing = json.loads((directory / "expected.json").read_text(encoding="utf-8"))
    expected = Counter(
        (suite["binary-id"], name)
        for suite in listing["rust-suites"].values()
        for name, case in suite.get("testcases", {}).items()
        if not case["ignored"] and case["filter-match"]["status"] == "matches"
    )
    if not expected:
        sys.exit("The unpartitioned nextest selection is empty")

    actual = Counter()
    for partition in range(1, 5):
        report = ET.parse(directory / f"{partition}.xml")
        for suite in report.findall("./testsuite"):
            binary_id = suite.attrib["name"]
            if binary_id.startswith("@setup-script:"):
                continue
            for case in suite.findall("./testcase"):
                if case.find("skipped") is None:
                    actual[binary_id, case.attrib["name"]] += 1

    if actual != expected:
        for label, difference in (("missing", expected - actual), ("extra or repeated", actual - expected)):
            for (binary_id, name), count in sorted(difference.items()):
                print(f"{label}: {binary_id} {name} ({count})", file=sys.stderr)
        sys.exit(1)
    print(f"Verified {sum(actual.values())} tests across four partitions")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
