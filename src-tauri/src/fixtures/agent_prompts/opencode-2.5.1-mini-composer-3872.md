# Ready composer of the OpenCode 2.5.1 mini interface, 3872-991a

Taken on 2026-12-28 from a byte recording of a live managed spawn, OpenCode 2.5.1 on macOS,
24 rows and 80 columns, with a local test provider (`Fake`) and its model `m1`. The recording
is `opencode-2.5.1-mini-spawn-3872.tcap`. The rows are read from its cursor positions; the project path is
replaced with `~/work/proj`.

The status row differs from 1.18.30 (` BUILD … ctrl+p cmd`). The test cuts its last word, so
that the screen adapter does not read this composer. In the recording the child sent no state report before its first turn and
the queued first prompt was never typed.

The state reports in the test are constructed. A second recording, of the full interface,
holds a native `OSC 7501 state=idle:app=opencode` at the start.

Test: `pty/injection_tests.rs`.

SHA-256: `d34374caa120438ef27ab60d6b4701ef48124235d39ffd9bd7acd0f01d1d70d5`.
