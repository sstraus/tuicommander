# Native approval digit capture — 0.180.0

Captured on 2026-12-26 from the installed CLI in a standalone standard-library
PTY, at 37 rows × 132 columns. No TUIC application instance was started. The
recorder, launch settings and sanitization are described in
`codex-0.180.0-mcp-incident-3723.md`.

The capture retains 125 original records from the first Field paint. Down at
20145231 microseconds moves the cursor from Allow to Allow for this session.
The next paint also adds `(1 required unanswered)` to the Field header. The
single byte `1` at 22151679 microseconds selects and submits Allow without
Enter. The approval closes, the local fixture tool completes, and the CLI
returns READY. No session-wide or permanent approval was submitted.

Task titles, scratch paths and quota data are sanitized as in the other native
approval captures. Read boundaries, direction, timing and input bytes are
retained. Original chunks and the manifest remain in the private story evidence.
The captured action test asserts that controls survive Down and retract after
the digit. The replay trace records awaiting at record 0, working after the
answer at record 17, and choice-signature retirement at record 20.

SHA-256: `b769bd5621ead80388b17b77d48a0a65a15ed89e695de0cfe8fb925b59e573f7`.
