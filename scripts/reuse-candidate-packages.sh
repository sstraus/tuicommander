#!/usr/bin/env bash
# Kept as the desktop workflow entry point; all jobs use the same evidence code.
set -euo pipefail
payloads=$(python3 -c 'import json,os; print(json.dumps([os.path.join(os.environ["RUNNER_TEMP"], "candidate-assets")]))')
python3 scripts/ci/job_evidence.py restore --job desktop \
  --workflow .github/workflows/desktop-packages.yml --dimension "$PLATFORM" \
  --selection "${EVIDENCE_SELECTION:-release}" --payloads "$payloads"
