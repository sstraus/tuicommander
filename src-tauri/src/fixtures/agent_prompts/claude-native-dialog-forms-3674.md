# Native dialog forms — 2026-12-25

These six captures were recorded from the real signed-in CLI, version 2.1.358,
in task-owned directories with a standard-library PTY. All retain original
output chunks, monotonic timestamps and terminal geometry in TUICCAP3. The
clipped form uses 12 × 120; the others use 40 × 120. No terminal output was
written by hand. Expected titles, labels and answer keys were written from
production TerminalGrid screen dumps before invoking the readout.

| Form | File | SHA-256 |
|---|---|---|
| multi-question | `claude-2.1.358-native-multi-question-3674.tcap` | `b68d2df7edb2266345377794ff9f874bc59e7d6cd55b39c6f3849c7e905c687e` |
| multi-select | `claude-2.1.358-native-multi-select-3674.tcap` | `ea1dc22e6db10de5ec864ffba59668b57904e1ba7760abdc4f70291831881e83` |
| clipped | `claude-2.1.358-native-clipped-3674.tcap` | `98ebfea38f8e4c4794a1ae65ae739ecd5dbaf8ef063f690aea0c46f68d3c1569` |
| create | `claude-2.1.358-native-create-3674.tcap` | `c33ea7d3a0c18bebafebfdda0dce988438648ba465efbc566ddd8a2a2e640737` |
| fetch | `claude-2.1.358-native-fetch-3674.tcap` | `77c6b96dc79a3782003c68fc3a69420016cddb435761b0f2522cabcaaf6d0bb7` |
| multi-select-checked | `claude-2.1.358-native-multi-select-checked-3674.tcap` | `871ea361ed4a2ae453cb7f32613e5cc0d043e57d49303386e69686820a81d047` |

## Recording scope

Evidence lives under `~/Gits/.tmp/native-dialogs/3674/`: `capture.py`, the
`.raw`, `.chunks.json`, `.meta.json`, `.screen.txt` and `.expected.json` files,
and `capture-manifest.json`. Each capture's companion Markdown file identifies
its source basename. The manifest also records raw-stream hashes and record
counts. A byte-level check compares the container's decoded payload and timing
with the original read chunks and the unchanged raw stream.

Launches used empty setting sources, an empty strict MCP config, default
permission mode, and only the tool needed for that form. Explicit ask rules
kept file and fetch approvals unanswered. The first five launches sent no user
input. The checked multi-select capture records a real digit `2`, after the
toggle footer appeared, checking Banana without submitting the form. Input actions are logged separately. Terminal negotiation replies are not
included in output records. Only the recorder's own recorded PID was stopped after capture.

The initial encoder omitted the newline in the container magic. Before valid
production decoding, the new captures were re-encoded from their unchanged
raw chunks with the correct TUICCAP3 header. No payload, timing, boundary or
geometry changed. The manifest above, not the initial capture log's container
hashes, identifies the final files. No pre-existing fixture was changed.

## Preview is unavailable in this installed CLI

Three real launches attempted a preview. None is claimed as a preview fixture:

1. `preview`: requested the option `preview` field. The CLI rejected parameters;
   the model retried with mockups in prose. The screen has no preview pane.
2. `preview-markdown`: requested option `markdown` fields and a native pane.
   The screen again has only ordinary options, not a preview pane.
3. `preview-exact`: used a second installed model and explicit single-select
   tool arguments with `preview` strings, forbidding a prose fallback. The
   real CLI rejected them: `InputValidationError: Only an option's label and
   description are shown here, not previews.` The model stopped without retry.

All three attempts retain their real output and launch arguments in the
evidence directory. The refusal is outside the shared readout: no preview
frame reached the terminal. Existing preview fixtures and their expectations
remain unchanged; a prose fallback does not satisfy the missing real-preview
capture criterion.

## Keyboard probes

The `multi-select-digit-confirmed` recording logs digit `2` and shows checked
Banana with the cursor still on Apple. The separate
`multi-select-arrows-confirmed` recording logs Down followed by Space and shows
checked Banana with the cursor on Banana. Both keep the dialog open. These
confirm the existing toggle-enter protocol; no client input code changed.

Earlier `multi-select-selected` and `multi-select-toggle` attempts have empty
input-action lists. Their plain-text triggers missed cursor-positioned spaces;
they provide no evidence that any key was ignored. The later probes match the
footer after removing those spacing differences.
