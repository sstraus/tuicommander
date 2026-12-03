# Bare filename extension consolidation

Base: `eae631f30e4c1c98da504b34191eb409127b7d1f`. Apply `~/Gits/.tmp/tuic-test-validation-eae631f/bare-extension-candidate.patch` (SHA-256 `3b9f82ac3d2348c06b3beea8494be81d86c2ee3b98cac1f26c75bf3e853ffae2`) to that seed in an isolated candidate checkout. The patch changes only `src/__tests__/components/Terminal-linkProvider.test.ts`. The measured candidate is `c7dea0298a12b9fbc68579d9a858bf502c8e91a2`; the audit branch applies that exact test blob.

## Assertion mapping

The existing `filePathRegex > matches bare filenames with known extensions` case keeps its three exact `[filename]` assertions for `main.rs`, `README.md`, and `package.json`. The removed candidate case, `CODING_EXT > includes common extensions`, currently checks substrings inside regex source. Its proposed replacement is the same retained filename case, with exact public regex output for every extension:

| Before: substring | After: input and only accepted candidate |
| --- | --- |
| `rs` | `main.rs` (unchanged) |
| `ts` | `index.ts` |
| `tsx` | `App.tsx` |
| `js` | `index.js` |
| `py` | `main.py` |
| `go` | `main.go` |
| `md` | `README.md` (unchanged) |
| `json` | `package.json` (unchanged) |
| `yaml` | `config.yaml` |
| `css` | `style.css` |
| `html` | `index.html` |

Each filename is tested alone at start/end of input. The retained case reports the filename on assertion failure. Paren, box-drawing, whitespace, suffix, and nonmatch cases remain unchanged. The proposal removes one runner case, retains one strengthened case, and adds eight exact behavior assertions; no measured runtime or protection claim is made.

## Baseline and acceptance

Clean AWS run `20261202T100933Z-72456` at the seed, root `~/Gits/.tmp/rb/20261202T100933Z-72456/`. Raw report: `artifacts/reports/mutation/mutation.json` (SHA-256 `6df3bd627c63f30e96008143883abfceefb91db2d78f9877d9d86d1a7788cd03`); metadata: `mutation-metadata.json`. Metadata confirms matching seed, no stale result, clean checkout and clean box. Report scope: `src/components/Terminal/linkProvider.ts:2-17`, `Terminal-linkProvider.test.ts` and `Terminal/filePathRegexBareName.test.ts`. Six Killed, one Timeout, one Survived. Attribution is aggregate only; do not treat timeout as an assertion kill or import this Stryker output into the Rust registry. The earlier changed-lockfile run is diagnostic only.

Matched candidate run `20261202T101744Z-94127`, root `~/Gits/.tmp/rb/20261202T101744Z-94127/`. Raw report: `artifacts/reports/mutation/mutation.json` (SHA-256 `f7df4b72cfb45da9fcf05db0b855f6ae170b9c8b519453be900dc193568543e6`); metadata: `mutation-metadata.json`. Both runs were clean and non-stale, used identical recorded argv, and differed in tracked input only in the candidate test file. Both Stryker dry runs passed. The two reports match all eight mutant identities by source path, mutator, location and replacement, with zero status transitions: **6/6 assertion kills retained**, one timeout and one survivor reported separately. Attribution is suite-level, not per assertion.

The applied test blob matches the measured candidate byte for byte. Focused native validation through `scripts/with-test-tmp.sh pnpm exec vitest run` on the two scoped files passed: 40 tests in two files, 830 ms total. Scoped cases are 41 → 40 (one merged, 2.44% fewer); comparable suite runtime savings are unmeasured. Production code, dependency lockfile and mutation config are unchanged. The inactive structural case retains its seed ID and points to its active replacement in batch 005.
