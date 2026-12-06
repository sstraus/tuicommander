# Recorded replay traces

Capture traces retain the first state and each state change. Parsed events,
metadata, final ring length and original record indices remain unchanged.
Repeated state rows add no decision evidence and are not stored. The replay walk
compares capture and trace path sets directly; there is no separate manifest.

The traces detect drift. They do not define correct behavior. Named capture
tests assert literal public expectations without reading these traces. In
particular, question tests check shared awaiting state, approval tests check
answer and resume, and the Stop-hook test checks busy to idle independently.
Capture provenance describes the external agent and the expected flow.

Scenario assertions consume the original observation stream before compaction.
Their expected sequences can include repeated coarse states. Only the stored
drift trace is compressed; scenario expectations are not changed to fit it.

## Review regeneration

Normal tests never write traces. `scripts/replay-oracle.sh regenerate` sets
`TUIC_REGENERATE_ORACLES` explicitly; prefer its relative-path argument to limit
regeneration to the affected capture.

Before accepting regenerated output:

1. Read the capture provenance and the named behavior test.
2. Review `git diff -- src-tauri/src/fixtures/replay_oracle/` as a diff of state
   changes and parsed events. Check original record indices and question text.
3. Explain every changed transition against the intended behavior. Do not accept
   a generated trace as evidence that the new behavior is correct.
4. Check that the independent question, approval or completion assertion still
   expresses the intended public behavior. Never regenerate those assertions.

The initial compaction removes only consecutive equal state values (ignoring
intervening event rows). It preserves every other row byte for byte.
