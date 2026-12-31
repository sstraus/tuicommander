#!/usr/bin/env bash
# Run known release regressions without replaying the full green master wave.
set -euo pipefail
cd "$(dirname "$0")/.."
phase=${1:-all}
case "$phase" in
  all|frontend|native) ;;
  *) echo "usage: $0 [all|frontend|native]" >&2; exit 2 ;;
esac

if [[ "$phase" != native ]]; then
  # build includes tsc, the real Vite graph, and both gzip size budgets.
  pnpm build
  # Also catches stale source-policy allowances (2.1.6 preflight, 00:32).
  pnpm check:source
fi

if [[ "$phase" != frontend ]]; then
  filter=$(cat scripts/release-fast-nextest-filter.txt)
  cd src-tauri
  # Use a warm native runner. Cross compilation cannot execute Windows path
  # semantics, and a passing Mac/Linux result is not Windows fixture evidence.
  # The default profile and explicit zero retries make an EOF flake visible.
  bash ../scripts/with-test-tmp.sh cargo nextest run --locked -p tuicommander \
    --lib --profile default --retries 0 --no-tests fail -E "$filter"
fi
