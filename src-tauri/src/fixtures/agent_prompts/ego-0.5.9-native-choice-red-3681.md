# Recorded ego single-choice input — story 3681-34e9

Recorded on 2026-12-25 from the installed ego 0.5.9 release, revision 5ac3a9801.
The real CLI runs in an owned 40 × 120 PTY with an isolated home and workspace.
A loopback provider fixture emits one `ask_question` call with Red, Green and
Blue, then receives the real tool result. It does not implement dialog input or
answer selection. No real provider, credentials or daily profile is used.

## RED

`ego-0.5.9-native-choice-red-3681.tcap` retains the original ordered output
chunks, geometry and monotonic timestamps in TCAP v3. Its SHA-256 is
`03eb507eda2d58cca446597750ccd1438e6ea699ee265e249c02518737e8cceb`.

The initial question highlights Red (after output record 10). A physical Down
moves to Green (record 12). The unchanged sender from 2f55904830, evaluated with
that initial held prompt and tap key 2, emits Down then Enter. The real CLI
returns tool result `blue` to the loopback provider, not the tapped `green`.
The provider request and timed input action log are retained with the original
capture in `~/Gits/.tmp/native-dialogs/3681/ego-stub-red/`.

## Edge and digit behavior

A separate real recording shows Up at Red wrapping to Blue, then Down at Blue
wrapping to Red. Repeating arrows cannot anchor either edge. A single digit 2,
without Enter, returns `green` to the provider and closes the question.
That recording's SHA-256 is
`bc5e0965c03cd3ed9fa8bd2ad0861d6c6080e87be50615174a4fa72e115b2d65`.
It remains in the external evidence store at
`~/Gits/.tmp/native-dialogs/3681/ego-stub-edges-digit/capture.tcap`.

## GREEN and backend booking

The corrected sender emits only digit 2 from the captured initial held prompt.
The real installed CLI first moves Red to Green with a physical Down. A
native evidence driver then sends that exact production sender output through
HTTP `write_pty_input` into the owned CLI PTY. Its provider receives `green`.
The original output-only capture SHA-256 is
`76b49e403e5b4cd4570a73367c9994385f4f84d45e6b4e16d788c359d9c8a92b`;
it is retained as `~/Gits/.tmp/native-dialogs/3681/green-live.tcap`.

The driver installs the real initial parser payload without updating its held
highlight after the arrow. Immediately after the digit, the tracked draft is
empty, the draft gate is clear, the choice is cleared, the previous agent error
is lifted, the turn epoch is 1, and exactly one empty `UserInput` is emitted.
It uses the actual write-side booking route, not the asynchronous reader or a
desktop instance. The temporary driver is outside the product tree and its
module reference is removed before commit. Both its CLI and local provider
processes are owned, recorded and reaped.

## Limits

The installed agy 1.6.1 reports “You are currently not signed in.” before its
workspace-trust offer. No trust answer, login or native question answer was
sent. Its initial capture SHA-256 is
`3e1fe8660deb26c74ae728cee142470ccf51fe55700dc4f6ad095d7e2a104162`.
Its current edge, digit and stale-highlight behavior are not inferred from old
fixtures. Its sender path remains unchanged.

The older ego 0.1.0 footer described number selection followed by Enter. This
recording establishes only the current 0.5.9 immediate-answer protocol.
