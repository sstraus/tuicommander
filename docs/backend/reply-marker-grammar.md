# Reply marker grammar

The shared grammar is `src-tauri/crates/tuic-terminal/src/intent_marker.json`.
The shared input/expected-structure corpus is `reply_marker_cases.json` beside it.
The first migration step shares logical-line parsing in TypeScript and the answer
prefix grammar with journal capture. It does not move terminal geometry over IPC.

## Logical-line contract

- Agent bullets are `●`, `⏺`, `•`, and `◦`. The small-circle bullet is accepted in
  every marker consumer, not only the terminal parser. No fifth bullet is added.
- An answer starts with `💬`, optionally after horizontal space, agent bullets,
  or a Markdown list prefix. List prefixes are `-`, `*`, `+`, `N.`, and `N)` with
  horizontal space after the delimiter. A bubble inside prose does not start an
  answer-prefix region.
- `intent: description (Title)` starts a logical line, optionally after one agent
  bullet. The connection acknowledgement may precede it. The description must
  contain at least three characters. The title is optional; a closed title may
  be followed immediately by an answer marker. Markdown list prefixes do not
  turn an ordinary mention of `intent:` into a protocol marker.
- `suggest: [ First | Second ]` is bracketed and has two to four nonempty items.
  An agent bullet may precede it. A trailing suggestion may follow the final
  prose line. Bracketless text and a single item remain ordinary prose.
- The Chat Markdown presentation adapter removes inline sentence bubbles in
  prose without starting an answer-prefix region. Raw terminal and journal
  prefix stripping leave a non-prefix bubble alone. The corpus records this
  existing adapter distinction explicitly as `chatBody`; it is not a second
  bullet/list grammar.
- Fences, Markdown code/quotation context, terminal row wraps, and source offsets
  belong to transport/rendering adapters. They do not add another marker grammar.

## Decisions for the existing consumers

| Consumer | Decision | Current responsibility |
| --- | --- | --- |
| Rust terminal `output_parser.rs` | Keep | Unwrap VT rows and gate detection on an active agent. Use `tuic_terminal::reply_grammar::ReplyGrammar` after row reconstruction. |
| Rust journal `discussion/markers.rs` | Keep prose adapter | Use the same `ReplyGrammar` for intent, suggestions and answer prefixes, outside fenced or indented code. |
| Chat `protocolText.ts` | Replace | Compatibility export of `utils/replyMarkers.ts`, with no independent parser. |
| Terminal `suggestOverlay.ts` | Replace logical-line primitives; keep geometry | Import shared bullets, answer prefixes and intent/answer splitting. Keep cell offsets, row extents and paint decisions local. |
| Clipboard `stripAnswerMarkers.ts` | Keep Markdown adapter; replace grammar | Use the shared answer-prefix matcher while preserving code, quotations and links. |

The TypeScript logical-line implementation remains necessary for browser clients:
terminal rows and already-rendered Markdown are available there without a backend
round trip. This is a bounded first step, not a second backend protocol.

## Row geometry and latency

Geometry stays synchronous in the frontend. `RowSnapshot.endColumn` maps UTF-16
text boundaries to terminal cells, including wide and combining glyphs. The
current overlay uses the local rows in its paint path. Moving that mapping to
Rust would require transmitting row snapshots or waiting for an IPC/HTTP response
for the current grid revision. A response can arrive after a new grid revision;
using it would paint stale geometry, while waiting would delay paint by at least
one transport round trip. Keeping geometry local adds no new round trip and
works identically in browser and desktop transports. No latency measurement is
claimed or needed to reject that new dependency in the paint path.

## Verification

The shared corpus is consumed by the VT parser, journal stripper, Chat projection,
terminal overlay and clipboard adapters. It includes numbered answer lists and
`◦` bullets together, and preserves a one-item suggestion as literal text. Existing context-specific suites still own fences, soft
wraps, source offsets and terminal cell geometry. Full-suite evidence is collected
once by the coordinator on master, not repeated in each implementation branch.
