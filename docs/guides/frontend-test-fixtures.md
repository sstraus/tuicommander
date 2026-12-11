# Shared frontend test fixtures

## Backend replies

The default backend fake is the native IPC boundary in
`src/__tests__/mocks/tauri.ts`. Register an intentional reply with
`registerTauriCommand`; register intentional void commands with
`registerVoidTauriCommands`. Unknown commands reject with their command name.
Registrations reset after each test. A void reply is not a default for data reads.

New component tests use this seam instead of replacing `src/invoke` or
`src/transport`. This keeps routing and payload handling in the exercised path.
`pnpm check:source` runs the mock-level guard in both `make check` and frontend
CI. It scans `src` test files and `__tests__` helpers for mocks of `invoke`,
`transport`, or local replacements of `@tauri-apps/api/core`. The checked-in
baseline must match the existing file/module counts. Lower or remove an entry
when migrating a subject; do not extend the baseline to make a new mock pass.
Tests whose subject is the transport itself retain their existing boundary.

`load_config` returns a fresh copy of the recorded app defaults before each test
that uses the native IPC mock. Use `recordedConfig(overrides)` to register a
variant. The helper rejects overrides for fields missing from the capture.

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
