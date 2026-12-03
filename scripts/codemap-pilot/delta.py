"""Report CODEMAP drift between Git trees; never edit Markdown or stage files."""

import argparse
import difflib
import hashlib
import json
import re
import subprocess
import time
from pathlib import Path

MAP = "docs/codemap/"
SOURCE = re.compile(r"`((?:[\w.-]+/)+[\w.-]+\.(?:rs|tsx?|py))`")
EDGE = re.compile(r"(?m)^(?:routes-to|emits-to|owns-state): \[([^\n]+)\]$")
# A bounded signal for cross-component imports/module links, not a language parser.
REFERENCE = re.compile(rb"(?m)^\s*(?:import\b[^;\n]*|(?:pub\s+)?use\s+[^;\n]+|(?:pub\s+)?mod\s+\w+\s*;)")
PUBLIC = re.compile(rb"(?m)^\s*(?:pub(?:\([^)]*\))?\s+|export\s+)(?:default\s+|async\s+)*(?:fn|function|const|static|type|interface|enum|trait|struct|class|mod)\s+(\w+)")


def git(*args):
    p = subprocess.run(["git", *args], capture_output=True)
    if p.returncode:
        raise ValueError(p.stderr.decode().strip())
    return p.stdout


class Tree:
    def __init__(self, ref):
        self.oid = git("rev-parse", "--verify", "--end-of-options", ref + "^{tree}").decode().strip()

    def entries(self, *paths):
        if not paths:
            return {}
        return {name.decode(): meta.decode().split()[-1]
                for record in git("--literal-pathspecs", "ls-tree", "-r", "-z", self.oid, "--", *paths).split(b"\0") if record
                for meta, name in [record.split(b"\t", 1)]}

    def text(self, path):
        return git("cat-file", "blob", f"{self.oid}:{path}")

    def pages(self):
        return {path: self.text(path).decode() for path in self.entries("CODEMAP.md", MAP.rstrip("/"))
                if path == "CODEMAP.md" or re.fullmatch(r"docs/codemap/[a-z][a-z0-9-]*\.md", path)}


def inputs(page):
    return set(SOURCE.findall(page))


def edges(page):
    # Only the small pilot frontmatter grammar is a dependency declaration.
    header = page.split("---\n", 2)
    if len(header) != 3 or header[0]:
        return set()
    return {link.strip() + ".md" for values in EDGE.findall(header[1]) for link in values.split(",")}


def fingerprints(tree, pages):
    paths = {i for page in pages.values() for i in inputs(page)}
    blobs = tree.entries(*sorted(paths | set(pages)))
    return {key: hashlib.sha256(json.dumps(
                [(path, blobs.get(path)) for path in sorted(inputs(page) | {key})]).encode()).hexdigest()
            for key, page in sorted(pages.items())}


def stale(tree, pages):
    paths = {i for page in pages.values() for i in inputs(page)}
    blobs = tree.entries(*sorted(paths))
    return {key: sorted((inputs(page) - blobs.keys()) | (edges(page) - pages.keys()))
            for key, page in pages.items() if (inputs(page) - blobs.keys()) or (edges(page) - pages.keys())}


def changes(old, new):
    fields = iter(git("diff-tree", "-r", "-M", "--name-status", "--no-commit-id", "-z", old.oid, new.oid).decode().split("\0")[:-1])
    return [(status, next(fields), next(fields) if status.startswith("R") else None) for status in fields]


def report(old, new):
    if old.oid == new.oid:
        return dict(base=old.oid, target=new.oid, changed=[], affected=[], inspected_pages=[],
                    inspected_blobs=[], old_fingerprints={}, fingerprints={}, stale={}, candidates=[], proposed_diff="")
    delta = changes(old, new)
    touched = {p for _, a, b in delta for p in (a, b) if p is not None}
    old_pages, pages = old.pages(), new.pages()
    affected = {key for all_pages in (old_pages, pages) for key, page in all_pages.items()
                if key in touched or (inputs(page) | edges(page)) & touched}
    direct = set(affected)
    for key in old_pages.keys() | pages.keys():
        if (edges(old_pages.get(key, "")) | edges(pages.get(key, ""))) & direct:
            affected.add(key)
    subset = {key: pages[key] for key in sorted(affected & pages.keys())}
    previous = {key: old_pages[key] for key in sorted(affected & old_pages.keys())}
    relevant = {p for page in (*subset.values(), *previous.values()) for p in inputs(page)}
    scoped = {p for p in touched if p in relevant}
    rename = {a: b for status, a, b in delta if status.startswith("R")}
    # Compare each rename once, including a move into a declared path.
    pairs = [(a, b or a) for _, a, b in delta if a in scoped or b in scoped]
    before = old.entries(*sorted({a for a, _ in pairs}))
    after = new.entries(*sorted({b for _, b in pairs}))
    candidates, inspected = [], []
    for path, destination in pairs:
        old_text = old.text(path) if path in before else b""
        new_text = new.text(destination) if destination in after else b""
        inspected.append([path if path in before else None, destination if destination in after else None])
        for kind, pattern in (("public-name", PUBLIC), ("reference", REFERENCE)):
            left = {x.strip() for x in pattern.findall(old_text)}
            right = {x.strip() for x in pattern.findall(new_text)}
            if left != right:
                candidates.append(dict(path=destination, kind=kind, added=[x.decode() for x in sorted(right - left)],
                                       removed=[x.decode() for x in sorted(left - right)]))
    patches = []
    for key, page in subset.items():
        proposed = SOURCE.sub(lambda m: "`" + (rename.get(m[1]) or m[1]) + "`", page)
        # Never guess what a deleted entry should be replaced with. Report it as stale.
        patches.extend(difflib.unified_diff(page.splitlines(keepends=True), proposed.splitlines(keepends=True),
                                            "a/" + key, "b/" + key))
    return dict(base=old.oid, target=new.oid, changed=delta, affected=sorted(affected), inspected_pages=sorted(old_pages.keys() | pages.keys()),
                inspected_blobs=inspected, old_fingerprints=fingerprints(old, previous),
                fingerprints=fingerprints(new, subset), stale=stale(new, subset), candidates=candidates,
                proposed_diff="".join(patches))


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    modes = ap.add_subparsers(dest="mode", required=True)
    for mode in ("bootstrap", "staged", "refs", "accept"):
        parser = modes.add_parser(mode)
        parser.add_argument("--state", type=Path, help="outside checkout; required for bootstrap, accept or implied base")
        if mode != "staged":
            parser.add_argument("target")
        if mode == "refs":
            parser.add_argument("--base")
        if mode == "accept":
            parser.add_argument("--reviewed", action="store_true", required=True,
                                help="confirm review of public-entry and cross-component changes")
    args = ap.parse_args()
    begin = time.perf_counter()
    try:
        target = Tree(git("write-tree").decode().strip() if args.mode == "staged" else args.target)
        if args.mode in {"bootstrap", "accept"}:
            if not args.state:
                raise ValueError("supply --state")
            pages = target.pages()
            if "CODEMAP.md" not in pages or len(pages) < 2 or stale(target, pages):
                raise ValueError(f"missing map or stale references: {stale(target, pages)}")
            result = dict(tree=target.oid, fingerprints=fingerprints(target, pages))
            if args.mode == "bootstrap":
                with args.state.open("x") as f:
                    json.dump(result, f)
            else:
                base = Tree(json.loads(args.state.read_text())["tree"])
                report(base, target)  # Ensure the recorded tree still exists before advancement.
                pending = args.state.with_name(args.state.name + ".pending")
                with pending.open("x") as f:
                    json.dump(result, f)
                pending.replace(args.state)
        else:
            base = getattr(args, "base", None)
            if args.mode == "staged":
                base = "HEAD"
            elif base is None:
                if not args.state or not args.state.is_file():
                    raise ValueError("baseline missing: run explicit bootstrap or pass --base")
                base = json.loads(args.state.read_text())["tree"]
            result = report(Tree(base), target)
        result["elapsed_ms"] = round((time.perf_counter() - begin) * 1000, 2)
        print(json.dumps(result, indent=2))
    except (OSError, ValueError, KeyError) as error:
        ap.exit(2, f"CODEMAP: {error}\n")


if __name__ == "__main__":
    main()
