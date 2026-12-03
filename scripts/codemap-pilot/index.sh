#!/bin/sh
# Initialize one lexical MDKB index from the pinned source. Add the map separately to B.
set -eu
[ "$#" = 3 ] || { echo 'usage: sh index.sh REPO SEED NEW_TRIAL_DIR' >&2; exit 2; }
repo=$(cd "$1" && pwd -P)
seed=$(git -C "$repo" rev-parse --verify "$2^{commit}")
case "$3" in "$HOME/Gits/.tmp/"*) ;; *) echo 'trial directory must be under ~/Gits/.tmp' >&2; exit 2;; esac
mkdir "$3"
trial=$(cd "$3" && pwd -P)
mkdir "$trial/src" "$trial/home" "$trial/cache" "$trial/tmp"
git -C "$repo" archive -o "$trial/seed.tar" "$seed"
tar -xf "$trial/seed.tar" -C "$trial/src"
rm "$trial/seed.tar"
export HOME="$trial/home" XDG_CACHE_HOME="$trial/cache" HF_HOME="$trial/cache" TMPDIR="$trial/tmp" HF_HUB_OFFLINE=1 MDKB_NAMESPACE=pilot MDKB_NO_DAEMON=1 MDKB_IGNORE_DAEMON_TOML=1
cd "$trial/src"
/usr/bin/time -p mdkb init >"$trial/init.log" 2>&1
cat >.mdkb/namespaces/pilot/config.toml <<'EOF'
[search]
auto_embed_docs = false
auto_embed_memory = false
[graph]
enabled = true
relations = "manual"
frontmatter_relations = ["routes-to", "emits-to", "owns-state"]
EOF
/usr/bin/time -p mdkb update >"$trial/update.log" 2>&1
mdkb status --format json >"$trial/status.json"
mdkb collection list --format json >"$trial/collections.json"
mdkb code search sendCommand --limit 3 --format json >"$trial/sample-code.json"
