#!/usr/bin/env bash
# Reuse only from a green CI push of the immediate previous numbered candidate.
set -euo pipefail

case "$PLATFORM" in
  macOS-ARM) ignore=( ':(exclude)src-tauri/tauri.windows.conf.json' ) ;;
  Windows-x64) ignore=( ':(exclude)src-tauri/tauri.macos.conf.json' ) ;;
  Linux-*) ignore=( ':(exclude)src-tauri/tauri.windows.conf.json' ':(exclude)src-tauri/tauri.macos.conf.json' ) ;;
  *) exit 2 ;;
esac

platform_tree() {
  git ls-tree -rz "$1" | python3 -c '
import hashlib, sys
excluded = {p.removeprefix(":(exclude)").encode() for p in sys.argv[1:]}
entries = sys.stdin.buffer.read().split(b"\0")
print(hashlib.sha256(b"\0".join(e for e in entries if e and e.split(b"\t", 1)[1] not in excluded)).hexdigest())
' "${ignore[@]}"
}

hash=$(platform_tree HEAD)
artifact="desktop-$PLATFORM-$hash"
echo "artifact=$artifact" >> "$GITHUB_OUTPUT"
[[ "$GITHUB_REF_NAME" =~ ^(release/[^/]+)-candidate-([0-9]+)$ ]] || exit 0
previous="${BASH_REMATCH[1]}"
number=${BASH_REMATCH[2]}
if (( number > 2 )); then previous+="-candidate-$((number - 1))"; fi
previous_sha=$(git ls-remote --refs origin "refs/heads/$previous" | cut -f1)
[[ -n "$previous_sha" ]] || exit 0
git fetch --no-tags --depth=1 origin "refs/heads/$previous"
[[ $(git rev-parse FETCH_HEAD) == "$previous_sha" && $(platform_tree FETCH_HEAD) == "$hash" ]] || exit 0
repo="repos/$GITHUB_REPOSITORY"
run=$(gh api "$repo/actions/workflows/ci.yml/runs?head_sha=$previous_sha&event=push" |
  jq -r --arg sha "$previous_sha" --arg branch "$previous" '
    [.workflow_runs[] | select(.head_sha == $sha and .head_branch == $branch and .event == "push")] |
    sort_by(.id) | last | select(.status == "completed" and .conclusion == "success") | .id')
[[ -n "$run" ]] || exit 0
entry=$(gh api "$repo/actions/runs/$run/artifacts?per_page=100" |
  jq -r --arg name "$artifact" --arg sha "$previous_sha" --argjson run "$run" '
    [.artifacts[] | select(.name == $name and (.expired | not) and .workflow_run.id == $run and
                           .workflow_run.head_sha == $sha and (.digest | startswith("sha256:")))] |
    select(length == 1) | .[0] | [.id, .digest] | @tsv')
[[ -n "$entry" ]] || exit 0
IFS=$'\t' read -r id digest <<< "$entry"
zip="$RUNNER_TEMP/candidate-assets.zip"
gh api "$repo/actions/artifacts/$id/zip" > "$zip"
actual=$(python3 -c 'import hashlib,sys; print(hashlib.file_digest(open(sys.argv[1], "rb"), "sha256").hexdigest())' "$zip")
[[ "sha256:$actual" == "$digest" ]]
unzip -q "$zip" -d "$RUNNER_TEMP/candidate-assets"
echo "restored=true" >> "$GITHUB_OUTPUT"
