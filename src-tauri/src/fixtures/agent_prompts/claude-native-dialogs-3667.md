# Native answer dialogs — 2026-12-24

The four `claude-2.1.{339,358}-native-{question,permission}-3667.tcap`
fixtures are exact copies of real PTY output recordings. They preserve the
40 × 120 geometry, output chunks and timestamps in TUICCAP3. They contain no
recorded user input or emulator replies. They are not synthetic dialog text.

Source evidence: `~/Gits/.tmp/harness-hints/report.md`, the matching
`{old-question,question,old-permission,permission}.tcap`, `.chunks.json` and
`.raw` files, and `capture-manifest.json`. The old-prefixed recordings use
2.1.339; the others use 2.1.358. The launches disabled hook delivery to isolate
the screen-fallback path. The permission dialogs remained unanswered.

`tuic-terminal/tests/native_dialogs.rs` replays each original output chunk
through the production terminal and checks native events, answer labels/keys,
mobile preservation and the composer boundary. Derived cases explicitly add
transcript prefixes, fences, a live composer, alternate footer ordering or a
wrapped permission label; these are not presented as additional real captures.
