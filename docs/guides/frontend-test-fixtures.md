# Shared frontend test fixtures

## Backend replies

The default backend fake is the native IPC boundary in
`src/__tests__/mocks/tauri.ts`. Register an intentional reply with
`registerTauriCommand`; register intentional void commands with
`registerVoidTauriCommands`. Unknown commands reject with their command name.
Registrations reset after each test. A void reply is not a default for data reads.

New component tests use this seam instead of replacing `src/invoke` or
`src/transport`. This keeps routing and payload handling in the exercised path.
`node scripts/check-test-mock-level.mjs` rejects new higher-level mock sites;
`make check` runs it. The checked-in baseline records existing file/module counts,
not permission to add a different mock in a new file. Remove its entry when a
subject is migrated. Do not regenerate the baseline to make an added mock pass.
Tests whose subject is the transport itself retain their existing boundary.

Recorded real configuration replies are not available in the shared fixture set.
Do not describe hand-written objects as captured replies. Backend capture and the
shape-change contract in story 3307-3a21 remain open.

## Mounted terminal tests

`installCanvasTerminalFixture` provides fonts, visible intersection observation,
no-op size observation, and optional fixed box/cell metrics. A recording paint
context, dynamic box, custom visibility observer or resize callback stays in the
subject's test. Pass `observers: false` when the test owns those observers.
The helper does not own protocol frames, history, paint expectations or mounting
and unmounting. Those assertions stay at their behavioral boundary.

## Logging

The common setup supplies quiet logging methods and keeps the remaining logger
API. A test that asserts log calls keeps an explicit local mock. A test that
observes real log entries uses `vi.unmock` for the logger module. Do not replace
log-entry assertions with a quiet mock or remove error assertions during setup
cleanup.
