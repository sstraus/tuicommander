# Codex 0.180.0 offers a new model at startup, 3851-e996

Captured on 2026-12-28 from a live managed session, Codex 0.180.0 on macOS, 37 rows and
132 columns. The dialog opens on the first start after a new model is available. It kept the
first prompt queued for 17 minutes, while TUICommander showed the session as idle.

Only the rendered text and a screenshot exist: `session action=output` returned the text, and
no byte recording was running. This is therefore not a framed `.tcap` capture, and the replay
corpus does not include it.

`codex-0.180.0-new-model-dialog-3851.json` holds the rows of the dialog, from its title to its
footer. The text output drops blank rows; the three blank rows come from the screenshot. They
matter: the `›` marks an option here, and its distance to the last row decides whether it can
be read as the composer.

The screen with the second option selected is constructed in the test, not recorded.

Tests: `pty/first_turn_tests.rs`.

SHA-256: `62ac432a9f96bfdc4fcc59030c87df5338b4f3e0267912d008b1c83a07d3502c`.
