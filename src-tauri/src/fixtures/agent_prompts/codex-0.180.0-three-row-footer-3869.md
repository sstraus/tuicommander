# Codex 0.180.0 wraps its status line to a three-row footer, 3869-8477

Captured on 2026-12-28 from a live managed session, Codex 0.180.0 on macOS, build
`aead4124fd`. The status line has seven items and wrapped, so three footer rows stand below
the composer. TUICommander read no composer and never typed the queued first prompt, also not
after the 30-second report wait. A second session with the same command cut the status line
with `…`, had two footer rows, and got its prompt. Codex wraps the line in the alternate
screen and cuts it with `--no-alt-screen`: measured later, see
`codex-0.180.0-four-row-footer-3869.md`, which describes a recording of a four-row footer.

Only the rendered text exists: the session was polled with `GET /sessions/<id>/output`, and no
byte recording was running. This is therefore not a framed `.tcap` capture, and the replay
corpus does not include it.

`codex-0.180.0-three-row-footer-3869.json` holds the screen 4.9 s after the start. The poll
drops blank rows. The blank rows in the file, also the one between the composer and the footer,
are constructed from the layout in `codex-0.169-stop-hook-continuation-3160.tcap`.

From 5.6 s after the start the same session showed an option panel (**Your 2026 Codex Recap**)
above the composer. The fixture does not hold it (3870-f926). One test constructs a four-row
footer from this fixture.

The state reports in the delivery test are constructed: the wrapper of the recorded session
removed them.

Tests: `pty/core_tests.rs`, `pty/injection_tests.rs`.

The start of the folder path is replaced by a generic path of the same length.

SHA-256: `f47fcc4509e29e0abe42a6b425dde0ae2ec46456dcb885af357ad07f9b8bd4a1`.
