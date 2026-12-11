# Ego composer with a foreign hook prompt (3404-5c9e)

Recorded with `/diagnostics/capture` from the isolated macOS instance
`agent-test-inv-stuck` on 2026-12-07. The running capture build included the fix.
The real ego TUI used a disposable home and a local deterministic provider.
It started and ended a turn, then the probe posted the legacy settings-hook
`OSC 7770;state=prompt` to the isolated local hook endpoint. TUIC kept the
composer idle and accepted the next queued input (`typed: true`, `queued: 0`).
The hook frame is in the capture as output because the hook relay uses the
shared capture tap; the regression test replays that record as a hook frame.
This capture tests the affected lifecycle boundary; it does not identify the
sender in the two original incidents.

- Capture SHA-256: `000ac6ef2731f2a996c0cc65e76f639a1f4920fd28ea50520c7d4db4c5599955`.
- TUIC binary SHA-256: `d4a40e5f40ee67f7489318ff069e1f1b0791a646409073d07c36944db672d361`.
- Test PTY: `fa0ceba1-55ef-4f74-892b-2824dd64296b`.
