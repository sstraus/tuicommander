# Native approval recordings — 0.180.0

Recorded on 2026-12-25 from the installed CLI in standalone standard-library
PTYs, at 37 rows × 132 columns. No application instance was started. Each
process used `--no-daemon --no-alt-screen --sandbox read-only
--ask-for-approval on-request`. Saved settings and credentials were not read or
changed by the recorder. The CLI used its existing authentication. Hook delivery
to TUIC was disabled by removing `TUIC_SESSION` and `TUIC_SOCKET` from the child
environment.

The repository capture driver requires a headless application instance, which
this assignment excluded. These recordings use the same standalone PTY method
as the native answer recordings for 3667, and the repository's TUICCAP3 format.
They preserve original read boundaries, timestamps, user input and terminal
replies within the retained interval. Startup before the native dialog is
omitted. Task titles, scratch paths and quota data are sanitized; path/quota
replacements retain their display width. The original chunks, bytes, process
arguments, actions and SHA-256 manifest remain in the private evidence folder.

The MCP server is a local standard-library fixture. Its only tool returns a
fixed marker, without external calls. Per-process tool policy selects the real
CLI's two-option or four-option approval form. The recorder chooses only Allow,
Cancel or Escape, never session-wide or permanent approval. In the Allow case,
the server waits on a FIFO until the recorder observes ten working title frames;
the capture therefore includes an approved but unfinished tool call.

| Capture suffix | Retained evidence |
|---|---|
| `mcp-live-3723` | Four-option native selector, unanswered; original output reads |
| `mcp-two-options-3723` | Two-option native selector under explicit prompt policy, unanswered |
| `mcp-escape-3723` | Four-option selector and actual Escape cancellation |
| `mcp-cancel-3723` | Four-option selector and actual selection of Cancel |
| `mcp-allow-3723` | Actual Allow, held tool, tool result and ready composer |
| `command-escape-3723` | Native command approval, with `Yes, proceed`, and Escape |

`codex-0.180.0-mcp-incident-3723.tcap` comes from the recovered capture of
the original incident, not an output-ring reconstruction. It retains complete
records 720 through 1180 from the recovered TUICCAP3 file, including the first
approval and its unanswered title animation. Its original geometry is 37 × 132.
The task title, story identifier, repository path and quota are sanitized.
The earlier reconstructed ring repaint is not included now that the original
read boundaries are available. Capture SHA-256:
`9ce2e48915e3b1670c77d1823dcaa71cea1a59d6565497a39e625ae89ee39e1e`.

## Incident cause (corrected 2026-12-26)

The original replay raises awaiting from the title, then replaces its text with
an empty question from the native blocked-status notification. It exports no
choices on the pre-fix code. The earlier statement that the retained interval
contains no idle-hook bytes was incorrect: retained record 16 (original record
736) carries `state=idle` at 5662.553 seconds. The turn's busy frame is original
record 120 at 5652.462 seconds, before the retained interval. The approval opens
at 5664.057 seconds. There is no second idle frame before the answer.

The incident log records the wait at 2026-12-25 21:52:07.915 UTC and the
`hook-idle` Protocol transition at 21:52:09.804 UTC, 1.889 seconds later and
3.39 seconds after that idle frame. `defer_codex_stop` holds an idle received
while native activity is Busy. Neither the later blocked report nor the Action
Required title canceled that held Stop. The silence timer then called
`confirm_codex_stop` after the Working row disappeared. Its explicit idle
transition cleared the unanswered question and caused the false parent stop.
The real capture plus the held-Stop replay exercises that writer; an idle
received after the dialog is a separate case.

The held-Stop mechanism was introduced in `38c1531c24019b8dc3940d4802ee96743d79c748`
(2026-11-23, #3160-8006). It did not cancel its pending Stop on a later human
wait. This sequence was unsupported by that mechanism, and the native Field
selector had never been recognized by the shared dialog readout. No regression
introduced by 3667 is demonstrated. Codex wait receipts now retire the stale
Stop, as a new busy receipt already does. A held Stop without a later wait still
uses the existing confirmation timer.

The delayed-idle regression is explicitly a **derived timeline**: a real MCP
frame followed by the idle receipt recorded in
`codex-enforced-hook-idle-2075.tcap`. It exercises the existing production
idle-versus-open-dialog decision. It does not assert that this receipt occurred
in the original incident.

The shared readout had no Field-selector form before this change. Its history
starts with the native question/permission frames added for 3667, and subsequent
changes cover checkbox controls. The branch base does not support the captured MCP layout. The history checks
do not establish a regression commit.

The direct title-to-question producer is already present in `b74ec6418d`
(2026-10-09). The later `194c800ef4` change adds writer admission to its
condition; it does not introduce that second producer. The captured title-after-
paint failure is therefore a pre-existing ordering defect, not evidence that
3667 introduced a regression. A title now pushes its question in wire order only
when no native choice signature owns the wait. There is no deferred title
fallback or unchanged-screen reparse.

## Digit after a physical cursor move

`codex-0.180.0-mcp-moved-digit-3723.tcap` was recorded on 2026-12-26 with
the same standalone recorder and sanitization described above. It retains 125
records from the first Field paint. Input at 20145231 microseconds is Down:
the next paint highlights `2. Allow for this session`. Input at 22151679
microseconds is the single byte `1`, with no Enter. The approval closes, the
fixture tool completes, and the CLI returns READY. Thus the digit selects and
submits Allow independently of the current cursor. The sender now writes that
digit directly, and input bookkeeping treats it as an answer, not a draft.
No session-wide or permanent approval was sent. The cursor repaint also adds
`(1 required unanswered)` to the Field header. The reader accepts that recorded
numeric validation summary, so moving the physical cursor does not withdraw the
still-open dialog controls before the digit arrives.

SHA-256: `b769bd5621ead80388b17b77d48a0a65a15ed89e695de0cfe8fb925b59e573f7`.
The private evidence retains the original chunks, input timestamps and manifest.
