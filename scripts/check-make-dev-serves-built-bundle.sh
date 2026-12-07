#!/usr/bin/env bash
# Guard: `make dev` must serve the frontend bundle it built beside the backend,
# not a live Vite server. `tauri dev --no-watch` keeps the old Rust backend, so a
# live Vite served the master checkout and a landing changed the UI of a running
# app whose backend predated it (story 3350-428b): the Activity Dashboard showed
# no agents while sixteen worked. The launch line must therefore remove the
# `devUrl` and the `beforeDevCommand` that start Vite.
set -euo pipefail

cd "$(dirname "$0")/.."

out=$(env -u TUIC_APP_INSTANCE MAKEFLAGS= make -n dev 2>&1) || {
	echo "  ✗ make -n dev failed:"
	printf '%s\n' "$out" | sed 's/^/      /'
	exit 1
}

launch=$(printf '%s\n' "$out" | grep -E 'tauri dev' | head -1 || true)
if [ -z "$launch" ]; then
	echo "  ✗ make dev prints no 'tauri dev' launch line"
	exit 1
fi
case "$launch" in
*'"devUrl":null'*'"beforeDevCommand":null'* | *'"beforeDevCommand":null'*'"devUrl":null'*) ;;
*)
	echo "  ✗ make dev launches tauri dev with a live Vite server (devUrl/beforeDevCommand not removed): $launch"
	exit 1
	;;
esac
# Without a devUrl, tauri dev starts its own static server on :1430 unless told not
# to. That origin is in no allow-list (remote repos, the secret form) and it reloads
# the window whenever dist/ changes, which brings back the 3350 skew.
case "$launch" in
*'--no-dev-server'*) ;;
*)
	echo "  ✗ make dev lets tauri dev start its builtin static server (missing --no-dev-server): $launch"
	exit 1
	;;
esac
if ! printf '%s\n' "$out" | grep -qE 'vite build'; then
	echo "  ✗ make dev serves dist/ but does not build it first (no 'vite build')"
	exit 1
fi
