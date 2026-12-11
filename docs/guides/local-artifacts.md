# Local development artifacts

Development evidence and manual-check ledgers are not product inputs. They live
in the canonical development checkout’s ignored story store. The local project
instructions name the store; linked worktrees that share its `stories` symlink
use the same files.

## Stored material

| Path within the store | Content |
| --- | --- |
| `manual-checks.md` | Manual-check index, including outstanding checks |
| `manual-checks/` | Area ledgers and archived verdicts |
| `evidence/` | Recorded probes, screenshots and measurement reports |
| `theme-gallery-2026-09-22/` | Historical theme-review snapshot |
| `mocks/` | Design mockups and their verification records |
| `design-evidence/` | Archived design reviews, screenshots and demo receipts; `manifest.json` maps them to their original paths |
| `migration-manifest.json` | Original paths, byte counts and SHA-256 digests |

The relocation preserves the evidence files. Only the manual-check index links
were adjusted for its new directory names. Historical commands and paths inside
the evidence are records of the original run, not current build instructions.
They may need path adjustments before a probe can run again.

The workflow story archive and completed plans are stored separately under
`stories/artifacts/3396-43ad/`, with a byte-verified migration manifest.

## Record a manual check

Add checks to the matching area ledger and keep the index current. Record the
required build, hardware and unverified behavior. Keep hardware-only checks open
until that behavior is observed; automated results do not replace them.

Do not stage this store. It is local material and is not included in public
snapshots or fresh clones. Back it up with the canonical development checkout's
local story data. A public contributor without the store records outstanding
manual checks in the issue or pull request test plan instead. Do not recreate
tracked ledgers to satisfy an unavailable local path.

Product documentation must explain current behavior without depending on the
local evidence. References to this store identify optional historical evidence,
not files required to build, test or use the application.
