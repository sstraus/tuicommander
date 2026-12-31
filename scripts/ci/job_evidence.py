#!/usr/bin/env python3
"""Content-addressed successful-job evidence; API failures are cache misses."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "scripts/ci/job-inputs.json"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def input_key(job, workflow, dimension, selection, ref="HEAD"):
    paths = json.loads(MANIFEST.read_text())[job]
    common = ["scripts/ci/job_evidence.py", "scripts/ci/job-inputs.json",
              ".github/actions/job-evidence", ".github/actions/compiler-cache", workflow,
              ".gitattributes", ".gitignore", ".gitmodules", ".nvmrc"]
    # The caller affects packaging, version stamping and publication checks.
    if job in {"desktop", "daemon"}:
        common += [".github/workflows/ci.yml", ".github/workflows/release.yml",
                   ".github/workflows/nightly.yml"]
    entries = git("ls-tree", "-rz", ref).split(b"\0")
    selected = []
    for entry in entries:
        if not entry:
            continue
        name = entry.split(b"\t", 1)[1].decode()
        # Platform config overlays are not read by other native targets.
        if job in {"desktop", "daemon", "rust", "check-remote", "rust-cross", "rust-native-tests"}:
            windows = "Windows" in dimension or "windows" in dimension
            mac = "macOS" in dimension or "macos" in dimension
            if not windows and name == "src-tauri/tauri.windows.conf.json":
                continue
            if not mac and name == "src-tauri/tauri.macos.conf.json":
                continue
        if any(name == p or name.startswith(p.rstrip("/") + "/") for p in paths + common):
            selected.append(entry)
    identity = json.dumps([1, job, workflow, dimension, selection], separators=(",", ":")).encode()
    return hashlib.sha256(identity + b"\0" + b"\0".join(selected)).hexdigest()


def api(path, binary=False):
    data = subprocess.check_output(["gh", "api", path], stderr=subprocess.PIPE)
    return data if binary else json.loads(data)


def trusted_run(run, repository, workflow):
    # Do not promote PR/foreign-repository evidence to release evidence. A failed
    # sibling job does not invalidate this job's success-only marker.
    return (run.get("status") == "completed"
            and run.get("event") in {"push", "schedule", "workflow_dispatch"}
            and run.get("path", "").split("@", 1)[0] in workflow
            and run.get("repository", {}).get("full_name") == repository
            and run.get("head_repository", {}).get("full_name") == repository)


def matching_artifacts(page, name):
    return [a for a in page["artifacts"] if a["name"] == name and not a["expired"]
            and a.get("digest", "").startswith("sha256:")]


def restore_bundle(data, digest, key, destinations, stage):
    if "sha256:" + hashlib.sha256(data).hexdigest() != digest:
        raise ValueError("artifact digest mismatch")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for entry in archive.infolist():
            path = Path(entry.filename)
            if path.is_absolute() or ".." in path.parts or "\\" in entry.filename:
                raise ValueError("invalid evidence path")
        marker = json.loads(archive.read("passed.json"))
        if marker != {"key": key, "payloads": len(destinations)}:
            raise ValueError("evidence identity mismatch")
        archive.extractall(stage)
    # Validate every payload before replacing any destination.
    for i in range(len(destinations)):
        if not (stage / f"payload-{i}").is_dir():
            raise ValueError("missing evidence payload")
    for i, destination in enumerate(destinations):
        shutil.copytree(stage / f"payload-{i}", destination, dirs_exist_ok=True)


def restore(name, key, workflows, destinations, stage, args):
    repository = os.environ["GITHUB_REPOSITORY"]
    prefix = f"repos/{repository}/actions"
    # Name-filtered pagination avoids a fixed recent-run horizon. Missing or
    # expired artifacts, incomplete runs and unavailable APIs rebuild normally.
    for page in range(1, 101):
        result = api(f"{prefix}/artifacts?name={name}&per_page=100&page={page}")
        for artifact in matching_artifacts(result, name):
            try:
                run_id = artifact["workflow_run"]["id"]
                run = api(f"{prefix}/runs/{run_id}")
                # During a rerun the run endpoint describes the active attempt,
                # not the completed attempt that produced the passing marker.
                # Keep the same provenance checks, but query that historical
                # attempt for this run instead of treating its outputs as cold.
                if (str(run_id) == os.environ.get("GITHUB_RUN_ID")
                        and run.get("status") != "completed"):
                    attempt = int(os.environ.get("GITHUB_RUN_ATTEMPT", "1"))
                    if attempt > 1:
                        run = api(f"{prefix}/runs/{run_id}/attempts/{attempt - 1}")
                if not trusted_run(run, repository, workflows):
                    continue
                # The artifact name is a lookup hint, not proof of its inputs.
                # Preserve the source-tree comparison used by package reuse.
                sha = run["head_sha"]
                present = subprocess.run(["git", "cat-file", "-e", f"{sha}^{{commit}}"],
                                         cwd=ROOT, capture_output=True).returncode == 0
                if not present:
                    subprocess.run(["git", "fetch", "--no-tags", "--depth=1", "origin", sha],
                                   cwd=ROOT, check=True, capture_output=True)
                if input_key(args.job, args.workflow, args.dimension, args.selection, sha) != key:
                    continue
                data = api(f"{prefix}/artifacts/{artifact['id']}/zip", binary=True)
                with tempfile.TemporaryDirectory(dir=stage.parent) as tmp:
                    restore_bundle(data, artifact["digest"], key, destinations, Path(tmp))
                print(f"Reused successful job evidence from run {run['id']}")
                return True
            except (OSError, ValueError, KeyError, subprocess.CalledProcessError, zipfile.BadZipFile) as error:
                print(f"Evidence unavailable: {error}")
        if len(result["artifacts"]) < 100:
            break
    return False


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["key", "restore", "save"])
    parser.add_argument("--job", required=True)
    parser.add_argument("--workflow", required=True)
    parser.add_argument("--dimension", default="")
    parser.add_argument("--selection", default="full")
    parser.add_argument("--payloads", default="[]")
    parser.add_argument("--force", default="false")
    args = parser.parse_args()
    key = input_key(args.job, args.workflow, args.dimension, args.selection)
    if args.operation == "key":
        print(key)
        return
    name = f"passed-{args.job}-{key}"
    stage = Path(os.environ["RUNNER_TEMP"]) / f"evidence-{key}"
    destinations = [Path(p) for p in json.loads(args.payloads)]
    if args.operation == "save":
        if stage.exists():
            shutil.rmtree(stage)
        stage.mkdir(parents=True)
        for i, path in enumerate(destinations):
            if not path.is_dir() or not any(path.iterdir()):
                raise ValueError(f"missing output payload: {path}")
            shutil.copytree(path, stage / f"payload-{i}")
        (stage / "passed.json").write_text(json.dumps({"key": key, "payloads": len(destinations)}))
        return
    stage.parent.mkdir(parents=True, exist_ok=True)
    restored = False
    if args.force != "true" and os.environ.get("GITHUB_EVENT_NAME") != "pull_request":
        try:
            workflows = [args.workflow]
            if args.job in {"desktop", "daemon"}:
                workflows = [".github/workflows/ci.yml", ".github/workflows/nightly.yml"]
            restored = restore(name, key, workflows, destinations, stage, args)
        except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
            print(f"Evidence lookup unavailable; running job: {error}")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        output.write(f"key={key}\nartifact={name}\npath={stage}\nrestored={str(restored).lower()}\n")


if __name__ == "__main__":
    main()
