"""Run independent lexical retrieval packets. The oracle is used only after ranking."""

import argparse
import json
import os
import re
import subprocess
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
MAP = "docs/codemap/"
ENTRY = re.compile(r"^- `([^`]+\.(?:rs|ts|tsx))` .+$", re.M)
PATH = re.compile(r"(?<![\w/.-])(?:[\w.-]+/)+[\w.-]+\.(?:ts|tsx|rs)\b")


def words(text):
    return set(re.findall(r"[a-z0-9_]+", text.lower()))


def trial(root, arm, q):
    env = dict(os.environ, HOME=str(root / "home"), XDG_CACHE_HOME=str(root / "cache"),
               HF_HOME=str(root / "cache"), TMPDIR=str(root / "tmp"), HF_HUB_OFFLINE="1",
               MDKB_NAMESPACE="pilot", MDKB_NO_DAEMON="1", MDKB_IGNORE_DAEMON_TOML="1")
    calls = []
    start = time.perf_counter()

    def run(*args):
        command = ["mdkb", *args, "--format", "json"]
        begin = time.perf_counter()
        p = subprocess.run(command, cwd=root / "src", env=env, capture_output=True, text=True)
        calls.append(dict(argv=command, elapsed_ms=round((time.perf_counter() - begin) * 1000, 2),
                          stderr=p.stderr, exit=p.returncode))
        p.check_returncode()
        return json.loads(p.stdout)

    def component(hit):
        if hit["collection"] == "docs" and hit["path"].startswith("codemap/"):
            return "docs/" + hit["path"].removesuffix(".md")
        return None

    def lookup(path=None):
        symbol = q["symbol"]
        if symbol in {"write_pty", "repo-changed"}:
            cmd = ("code", "grep", "--regex", r"\b" + re.escape(symbol) + r"\b", "--limit", "3")
            data = run(*cmd, *(('--path', path) if path else ()))
            return [(h["file"], h["content"]) for h in data["hits"] if PATH.fullmatch(h["file"])]
        data = run("code", "search", "--exact", "--limit", "3", symbol,
                   *(('--path', path) if path else ()))
        return [(h["file_path"], h.get("signature") or h["name"]) for h in data]

    hits = run("search", "--docs", "--limit", "3", q["query"])["documents"]
    source = lookup()
    excerpts = []
    if arm == "A" and any(component(hit) or hit["path"] == "CODEMAP.md" for hit in hits):
        raise ValueError("map leaked into A")
    for hit in hits[:2]:
        doc = run("get", str(hit["id"]))["content"]
        if component(hit):
            # Keep all entry bullets; this is document retrieval, not section search.
            doc = "\n".join(line for line in doc.splitlines() if ENTRY.match(line))
        else:
            lines = [line for line in doc.splitlines() if PATH.search(line)]
            lines.sort(key=lambda line: -len(words(line) & words(q["query"])))
            doc = "\n".join(line[:280] for line in lines[:4])
        excerpts.append(dict(path=hit["path"], text=doc))

    def rank(excerpts, code):
        scores = {}
        for i, (path, text) in enumerate(code):
            scores.setdefault(path, (0, 1, -i))
        for i, excerpt in enumerate(excerpts):
            for j, line in enumerate(excerpt["text"].splitlines()):
                for path in PATH.findall(line):
                    if not (root / "src" / path).is_file():
                        continue
                    # Text overlap alone picks the proposed file; code breaks ties.
                    score = (len(words(line) & words(q["query"] + " " + q["symbol"])),
                             int(path in {file for file, _ in code}), -(i * 10 + j))
                    scores[path] = max(score, scores.get(path, (0, 0, 0)))
        return sorted(scores, key=scores.get, reverse=True)

    graph = None
    if arm == "C":
        seed = next((component(hit) for hit in hits if component(hit)), None)
        if seed:
            edges = run("graph", "links", seed)
            edges = [e for e in edges if e["relation"] in {"routes-to", "emits-to", "owns-state"}
                     and e["target_ref"].startswith(MAP)]
            if edges:
                # Choose a single neighbor by heading/slug overlap, then stable path order.
                graph = min(edges, key=lambda e: (-len(words(e["target_ref"][len(MAP):])
                                                        & words(q["query"])), e["target_ref"]))
                target = graph["target_ref"] + ".md"
                doc = (root / "src" / target).read_text()
                excerpts.append(dict(path=target, text="\n".join(line for line in doc.splitlines() if ENTRY.match(line))))
            ranked = rank(excerpts, source)
            if ranked:
                # One path-scoped lookup; do not make a miss disappear from the log.
                scoped = lookup(ranked[0])
                if scoped and scoped[0][0] == ranked[0]:
                    source.insert(0, scoped[0])
    candidates = rank(excerpts, source)[:3]
    packet = dict(question=q["question"], code=[(p, t[:180]) for p, t in source[:4]], excerpts=excerpts)
    packet_bytes = len(json.dumps(packet, ensure_ascii=False).encode())
    if packet_bytes > 4800:
        raise ValueError(f"packet above 1,200 estimated tokens: {packet_bytes} bytes")
    wanted = set(q["expected"])
    return dict(id=q["id"], arm=arm, top3=candidates, proposal=candidates[0] if candidates else None,
                hit3=bool(wanted.intersection(candidates)), correct=bool(candidates and candidates[0] in wanted),
                elapsed_ms=round((time.perf_counter() - start) * 1000, 2),
                estimated_tokens=(packet_bytes + 3) // 4, call_count=len(calls), calls=calls,
                doc_hits=hits, graph=graph, packet=packet)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("trial_root", type=Path)
    ap.add_argument("output", type=Path)
    args = ap.parse_args()
    questions = json.loads((HERE / "questions.json").read_text())["questions"]
    with args.output.open("x") as out:
        for i, q in enumerate(questions):
            # Rotate order to avoid giving the same arm the first cold query every time.
            for arm in "ABC"[i % 3:] + "ABC"[:i % 3]:
                row = trial(args.trial_root.resolve() / ("B" if arm == "C" else arm), arm, q)
                print(json.dumps(row, ensure_ascii=False), file=out, flush=True)


if __name__ == "__main__":
    main()
