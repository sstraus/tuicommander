# CODEMAP pilot: retrieval and incremental maintenance

**Recommendation:** Keep the map as a pilot; prefer ordinary indexing (B) over graph expansion (C). B improved source-file selection for these ten questions; it did not reduce calls. C added work without improving top-three recall. Do not install a hook or change MDKB based on this trial.

## Frozen seed and scope

- Seed commit `1e5292f601f92f577da29fafc107dbb9292a6a8e`, tree `b484e723a7033154ee0ccae1210453af622834fd`.
- The ten [questions, query terms, exact symbol hints, and expected files](../scripts/codemap-pilot/questions.json) were frozen at 08:50:55 local on December 2, 2026 (Git blob `c1d323721f7f213023dfcf8f48b12bd1f606c9a1`); the first map pages were written at 08:55:18–19. The author knew the questions and source; this is not a blind benchmark.
- Native macOS, Ego 0.4.32, MDKB 4.1.0, Git 2.56.1, Python 3.15.2. The tracked-path inventory has 7,418 entries, including 49 root files or manifests selected by the inventory filter. Of 5,112 code files discovered by MDKB, 5,108 were indexed; warnings name generated fixture grids above the 1 MiB cap. Before using the isolated lexical symbol results, init reported 5,108 files / 111,031 symbols and output a sample lookup. Later read-only counts from the actual `code.sqlite` in each copy agreed: 5,108 files, 111,020 stored symbols, 629,021 relationships. The namespaced `mdkb status` counter reports zero code files despite working code lookup: the binary writes the code index to the checkout-local `.mdkb/code.sqlite`, so two distinct tracked-source exports isolate code as well as documentation. The cause of the 11-symbol discrepancy between init output and persisted rows was not investigated.
- Authoring focused on the five mapped components. The source walk examined the ten expected files and these supporting files: `src/transport/http.ts`, `src-tauri/crates/tuic-terminal/src/output_parser.rs`, `src/__tests__/transport.test.ts`, `src/__tests__/utils/sendCommand.test.ts`, `src/__tests__/hooks/useAppInit.test.ts`, and `src/components/GitPanel/HistoryTab.tsx`, plus inline Rust tests. The browser flow in the root map describes the single-part write path; the browser can coalesce concurrent parts into a different route in `src/transport/http.ts`.
- Session-start observation to first map: about seven minutes wall time, including source inspection, authoring, tooling setup and overlapping index work. Per-phase author-model token accounting was not available. The six map documents contain 5,829 UTF-8 bytes (~1,458 tokens by the estimate below), not the author's consumed context.

## Retrieval

| Arm | Expected source in top 3 | Correct first proposal | Mean CLI calls | Median wall time | Median packet tokens (estimated) |
| --- | ---: | ---: | ---: | ---: | ---: |
| A: existing docs and code | 4/10 | 2/10 | 3.8 | 75.19 ms | 339 |
| B: ordinary map indexing | 10/10 | 10/10 | 3.9 | 55.67 ms | 296 |
| C: B + typed graph hop and path-scoped lookup | 10/10 | 9/10 | 5.7 | 78.82 ms | 404.5 |

See the [30 per-question measurements](codemap-pilot-queries.tsv). The exact command arguments, stderr, raw document hits, candidates, proposed file, and packets are in `retrieval-final.jsonl` (SHA-256 `16804f82929838f7925031360df079bafd731b34cd1c5a4578ffff8c40e3997a`). Top-three means the three distinct, ranked **source paths in the assembled packet**, not raw document rank. Each trial starts a fresh lexical CLI process per call, has no cross-question context, and uses the same pinned source and configuration across arms. The selector is a deterministic overlap ranker, not an LLM; this measures retrieval packets, not independent Ego answer quality, total model context, or model cost. Packet estimates use UTF-8 JSON bytes divided by four, rounded up; the largest packet was 678 estimated tokens. The pilot ran no paid retrieval calls.

MDKB indexed one record per map page. The tested typed syntax is a YAML frontmatter array of repository-relative document paths without `.md` (for example `emits-to: [docs/codemap/repo-refresh, docs/codemap/web-transport]`), admitted by the same graph config in A and B. `graph links` returned the typed edge and `graph backlinks` resolved it against the destination document. C traversed seven outgoing edges; it opened the selected indexed document from the pinned B export and issued one path-scoped lookup. Q04 followed `repo-watch` to `repo-refresh` and proposed the receiver instead of the watcher; its expected file stayed in the top three. A separate `code callers write_to_session` probe returned the code symbol and test callers, but did not prove cross-language route traversal. It was not counted as a retrieval call.

Exact symbol lookup was available. Semantic code indexing logged `Failed to generate semantic embeddings: Failed to get embedding service: embedding model not cached; run \`mdkb update\`.` Both isolated stores had no current embedding model. This trial uses lexical retrieval only; do not infer gains against a warm hybrid index. Query order was rotated per question, but runs shared filesystem caches and there was one measurement per arm/question. The set is small and the map was written to cover it; a blind holdout is needed before adoption. No MDKB change was needed for document edges. A future holdout that shows a section-granularity bottleneck could test section anchors in document targets before proposing section indexing.

| Index step | Wall | CPU user + system |
| --- | ---: | ---: |
| A init | 32.53 s | 62.73 s |
| A update | 3.78 s | 2.49 s |
| B init | 32.16 s | 60.62 s |
| B update before map | 7.30 s | 2.93 s |
| B update with six map documents | 4.33 s | 2.38 s |

A and B started with 551 documents each; B ended with 557 and no source symbols reindexed. The code and document SQLite files in each copy total roughly 200 MiB; source exports are additional. These costs exclude author time and are separate from retrieval latency.

## Delta helper

The helper snapshots the Git index with `git write-tree` in staged mode; ref mode compares immutable trees and uses a caller-owned baseline by default. It reads the bounded map manifest from both trees to find direct owners and their immediate inbound references, hashes the declared paths using Git blob IDs, and opens source blobs only for affected changed paths. Reports do not write Markdown or stage files. A recognized source rename gets a proposed unified diff; removal and simple public/import changes get stale/candidate records for human review, never invented Markdown. This is a shallow heuristic: new undeclared files, re-exports, dynamic calls and signature-only changes may require explicit input declarations or review. Baseline acceptance validates references, requires explicit review, and rejects stale paths without advancing state. Bootstrap is explicit; missing baseline does not trigger a repo scan.

The disposable Git fixture ran 12 checks. All non-no-op reports read four small map files (root, alpha, beta, unrelated); no unrelated source blob was opened. Timing below includes Git subprocess and interpreter work for the command, not manual map review.

| Fixture case | Elapsed | Affected sections / source blobs |
| --- | ---: | --- |
| Bootstrap fingerprint | 75.19 ms | All three component fingerprints, source blob IDs only |
| Staged/no-op | 27.04 ms | None |
| Staged body edit vs. contradictory unstaged source and map | 221.26 ms | Alpha and inbound beta; old/new `src/alpha.ts`; no patch or exported-name change |
| Repeated staged check | 253.09 ms | Same output except timing |
| Increment 1, refs | 186.89 ms | Alpha/beta; old/new `src/alpha.ts`; map unchanged |
| Rename, deletion, new public entry and import | 296.64 ms | Alpha/beta; `alpha.ts` → `moved.ts`, removed `beta.ts`, added `entry.ts`; proposed rename patch, stale refs and candidates |
| Increment 2, refs after repair | 220.23 ms | Same source blob pairs; no stale refs after repair |
| Already processed | 23.79 ms | None |

Both accepted increments kept the unrelated component's fingerprint and Markdown identical. A deliberate stale accept failed and left the last-processed tree unchanged. The fixture measures incremental work on a small Git repo, not projected full-repo update time. Raw fixture output `delta.json` SHA-256: `d8771d9cd425fd08df36633a8ea93b893f1fe109a8a69ed59789d63fd7f1b7df`.

## Reproduce from the pilot checkout

```sh
repo=$PWD
seed=1e5292f601f92f577da29fafc107dbb9292a6a8e
run=$(mktemp -d "$HOME/Gits/.tmp/tuic-codemap.XXXXXX")
git ls-tree -r --name-only "$seed" > "$run/seed-paths.txt"
awk -F/ 'NF==1 || $NF=="Cargo.toml" || $NF=="package.json"' \
  "$run/seed-paths.txt" > "$run/package-roots.txt"
sh scripts/codemap-pilot/index.sh "$repo" "$seed" "$run/A"
sh scripts/codemap-pilot/index.sh "$repo" "$seed" "$run/B"
mkdir "$run/B/src/docs/codemap"
cp CODEMAP.md "$run/B/src/"
cp docs/codemap/*.md "$run/B/src/docs/codemap/"
(
  b=$run/B
  cd "$b/src" || exit
  export HOME="$b/home" XDG_CACHE_HOME="$b/cache" HF_HOME="$b/cache" TMPDIR="$b/tmp"
  export HF_HUB_OFFLINE=1 MDKB_NAMESPACE=pilot MDKB_NO_DAEMON=1 MDKB_IGNORE_DAEMON_TOML=1
  /usr/bin/time -p mdkb update > "$b/map.log" 2>&1
  mdkb graph links docs/codemap/repo-watch --format json > "$b/edges.json"
  mdkb graph backlinks docs/codemap/web-transport --format json > "$b/backlinks.json"
  mdkb code callers write_to_session --format json > "$b/callers.json"
)
python3 -B scripts/codemap-pilot/retrieve.py "$run" "$run/retrieval-final.jsonl"
python3 -B scripts/codemap-pilot/test_delta.py "$run/delta.json"
python3 -B scripts/codemap-pilot/delta.py bootstrap HEAD --state "$run/map-state.json"
python3 -B scripts/codemap-pilot/delta.py staged
python3 -B scripts/codemap-pilot/delta.py refs HEAD --state "$run/map-state.json"
```

To compare two explicit refs use `delta.py refs TARGET --base BASE`. After reviewing candidate changes and checking the resulting Markdown, use `delta.py accept TARGET --state FILE --reviewed`. A checkout with no stored baseline needs explicit bootstrap or `--base`; no hook is installed.
