"""Exercise the delta CLI against a disposable Git index, not mocked Git output."""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

TOOL = Path(__file__).with_name("delta.py").resolve()
A = "docs/codemap/alpha.md"
B = "docs/codemap/beta.md"
C = "docs/codemap/unrelated.md"


def exercise(root, output):
    repo = root / "fixture"
    repo.mkdir()
    env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull,
               GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid",
               GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid")
    state = root / "state.json"
    results = {}

    def git(*args):
        return subprocess.check_output(["git", *args], cwd=repo, env=env, text=True).strip()

    def put(path, text):
        file = repo / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def delta(name, *args, error=None):
        result = subprocess.run([sys.executable, "-B", str(TOOL), *map(str, args)],
                                cwd=repo, env=env, capture_output=True, text=True)
        if error:
            assert result.returncode == 2 and error in result.stderr, result.stderr
            results[name] = dict(error=result.stderr.strip())
        else:
            result.check_returncode()
            results[name] = json.loads(result.stdout)
        return results[name]

    git("init", "-q")
    put("CODEMAP.md", "# Test map\n")
    put(A, "# Alpha\n\n- `src/alpha.ts` — alpha.\n")
    put(B, "---\nroutes-to: [docs/codemap/alpha]\n---\n# Beta\n\n- `src/beta.ts` — beta.\n")
    put(C, "# Unrelated\n\n- `src/unrelated.ts` — unrelated.\n")
    put("src/alpha.ts", "export function alpha() { return 1; }\n")
    put("src/beta.ts", "export function beta() { return 1; }\n")
    put("src/unrelated.ts", "export function unrelated() { return 0; }\n")
    git("add", ".")
    git("commit", "-qm", "fixture seed")
    initial = git("rev-parse", "HEAD")
    delta("missing-base", "refs", "HEAD", error="baseline missing")
    base = delta("bootstrap", "bootstrap", "HEAD", "--state", state)
    assert delta("no-op", "staged")["inspected_blobs"] == []

    # A working-directory leak would report the wrong exported name and lose the
    # staged body. A broad source scan would inspect the unrelated component.
    put("src/alpha.ts", "export function alpha() { return 2; }\n")
    git("add", "src/alpha.ts")
    put("src/alpha.ts", "export function onlyUnstaged() { return 3; }\n")
    put(A, "# Unstaged rewrite\n")
    routine = delta("routine-index-vs-disk", "staged")
    assert routine["candidates"] == [] and routine["proposed_diff"] == ""
    assert routine["affected"] == [A, B] and routine["inspected_blobs"] == [["src/alpha.ts", "src/alpha.ts"]]
    assert routine["fingerprints"][A] != base["fingerprints"][A]
    assert routine["fingerprints"][B] == base["fingerprints"][B] and C not in routine["fingerprints"]
    repeated = delta("repeat", "staged")
    assert {k: v for k, v in repeated.items() if k != "elapsed_ms"} == {
        k: v for k, v in routine.items() if k != "elapsed_ms"}
    git("commit", "-qm", "fixture body only")
    assert git("show", f"HEAD:{A}") == git("show", f"{initial}:{A}")
    assert git("show", "HEAD:src/alpha.ts").endswith("return 2; }")
    put(A, git("show", f"HEAD:{A}") + "\n")
    put("src/alpha.ts", git("show", "HEAD:src/alpha.ts") + "\n")
    by_ref = delta("increment-1", "refs", "HEAD", "--state", state)
    assert by_ref["target"] == routine["target"] and json.loads(state.read_text())["tree"] == base["tree"]
    first = delta("accept-1", "accept", "HEAD", "--state", state, "--reviewed")
    assert first["fingerprints"][C] == base["fingerprints"][C]

    # Route update is focused: a source move gets a mechanical patch; a deleted
    # entry is stale; a new entry/reference is reported rather than guessed.
    git("mv", "src/alpha.ts", "src/moved.ts")
    git("rm", "-q", "src/beta.ts")
    put("src/entry.ts", 'import { alpha } from "./moved";\nexport function entry() { return alpha(); }\n')
    put(A, "# Alpha\n\n- `src/alpha.ts` — alpha.\n- `src/entry.ts` — entry.\n")
    git("add", "src/entry.ts", A)
    change = delta("rename-delete-export-link", "staged")
    assert change["affected"] == [A, B] and C not in change["affected"]
    assert change["stale"] == {A: ["src/alpha.ts"], B: ["src/beta.ts"]}
    assert "- `src/alpha.ts`" in change["proposed_diff"] and "+- `src/moved.ts`" in change["proposed_diff"]
    for kind, added in (("public-name", "entry"), ("reference", 'import { alpha } from "./moved"')):
        assert any(c["kind"] == kind and added in c["added"] for c in change["candidates"])
    # The helper did not silently stage its proposed patch or advance state.
    assert "src/alpha.ts" in git("show", f":{A}")
    git("commit", "-qm", "fixture stale links")
    delta("reject-stale", "accept", "HEAD", "--state", state, "--reviewed", error="stale references")
    assert json.loads(state.read_text())["tree"] == first["tree"]
    put(A, (repo / A).read_text().replace("src/alpha.ts", "src/moved.ts"))
    put(B, (repo / B).read_text().replace("src/beta.ts", "src/entry.ts"))
    git("add", A, B)
    git("commit", "-qm", "fixture repair links")
    second = delta("increment-2", "refs", "HEAD", "--state", state)
    assert second["base"] == first["tree"] and not second["stale"]
    accepted = delta("accept-2", "accept", "HEAD", "--state", state, "--reviewed")
    assert accepted["fingerprints"][C] == base["fingerprints"][C]
    assert git("show", f"HEAD:{C}") == git("show", f"{initial}:{C}")
    assert delta("processed-no-op", "refs", "HEAD", "--state", state)["inspected_pages"] == []
    with output.open("x") as f:
        json.dump(results, f, indent=2)
        f.write("\n")
    print(f"PASS: {len(results)} fixture checks; evidence at {output}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="codemap-fixture-", dir=args.output.resolve().parent) as tmp:
        exercise(Path(tmp), args.output.resolve())
