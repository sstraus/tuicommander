# Test nucleus

The nucleus is the short list of contracts whose tests stay mandatory. Outside it, tests are
not written by default. A test outside the nucleus that breaks because of an intended change
is deleted, not rewritten. Approved by Boss on 2026-12-11; Boss approves every change to this file.

The evidence comes from the history analysis of 2026-12-11, window from 2026-09-15:
`~/Gits/personal/orchestrator/reports/tuicommander/2026-12-11-test-value.md`.
In short:

- **Failure episodes:** 225 agent test-failure episodes produced 17 real regression catches
  (A), against 61 cases where the test was wrong and 26 flaky runs.
- **Escaped bugs:** of 140 bugs that reached a release, 10 broke existing behaviour.
  Most were cases of new features that nobody asserted.

The skill `test-janitor` maintains this file.

## Entries

Each entry names a contract, the paths that hold its tests, and the evidence that admitted it.

### N1 Guards: cheap repo-wide invariants

| Contract | Tests | Evidence |
|---|---|---|
| UI controls keep shared geometry | `src/__tests__/controlStyles.test.ts` | 3 A catches (WorkItemPreview, BellTimeline, ReviewThreads) |
| Every `t()` key exists in `en.json` | `src/__tests__/i18nKeyCollisions.test.ts` | 1 A catch (5 missing strings) |
| Settings search finds every setting | `src/components/SettingsPanel/__tests__/settingsSearchIndex.test.ts` | 1 A catch (stale label) |
| MCP tool input schemas | `src-tauri/src/mcp_http/mcp_input_contract_snapshot_tests.rs` | 1 A catch (duplicated description) |
| MCP and launch instruction byte budgets | budget tests in `src-tauri/src/mcp_http`, `src-tauri/src/launch_instructions_tests.rs` | 2 A catches |
| Shared client code loads without a page or a component, and transport types need no DOM. A store that reads `window` inside a function is not caught yet | `scripts/check-client-core.mjs` | Approved by Boss on 2026-12-30 with the React Native plan. The first run found 34 modules that did not load |
| No mutating sort on shared arrays | `nativeApis.test.ts` was deleted on 2026-12-05 | 2 A catches before deletion; restoring it is an open decision |

### N2 Seams: producer/consumer contracts

Test the semantics at the seam, not only its wiring. Inputs and failure cases come from the
contract, written before the code.

| Contract | Paths | Evidence |
|---|---|---|
| HTTP/MCP request and response semantics match IPC: every parameter honoured, same refusals | `src-tauri/src/mcp_http`, `src/transport.ts`, `src/__tests__/transport.test.ts` | 8 of 10 escapes detectable. #130: after the transport split, diff routes ignored `scope`, and the route-mapping test did not see it. #94: `PUT /config` skipped owner confirmation |
| ACP turn and pause ordering | `src-tauri/src/acp`, `src-tauri/tests/cases/story1069_acp_pause.rs` | A catch: late pause reply reopened a paused turn |
| Backend data shape consumed by stores | `src/stores`, `src/services` with their Rust producers | #105: usage shape changed, consumer filtered the old shape; #21: stream gap ended ACP subscription |
| Session restore and agent launch | `src-tauri/src/session_resume.rs`, `src-tauri/src/launch_instructions.rs`, `src-tauri/src/pty/injection*` | 2 CONTRACT_BREAK escapes. #138: restored Claude lost hook settings. #6: reconnect attached a second listener |
| Config and settings save semantics | `src-tauri/src/config.rs`, `src-tauri/src/settings`, `src-tauri/src/db` | 2 CONTRACT_BREAK escapes. #127: an inactive engine replaced the chosen voice. #19: moving a control dropped its `data-setting-id` |
| Phone contract: the TypeScript types are generated from Rust, and the shared client code replays messages recorded through the real HTTP route and WebSocket | `src-tauri/src/mcp_http/phone_contract_tests.rs`, `src/__tests__/phoneContract.test.ts` | Approved by Boss on 2026-12-30 with the React Native plan. Class of #105 (shape changed), #130 (parameter ignored) and #21 (stream gap) |
| Persistence round-trip and retention | `src-tauri/src/db`, workflow run ledger | Irreversible (data loss) |

### N3 Irreversible: destructive operations and boundaries

| Contract | Paths | Evidence |
|---|---|---|
| Worktree merge detection, delete, archive, retention | `src-tauri/crates/tuic-git`, `src-tauri/src/worktree*`, `src-tauri/src/archived_worktrees.rs` | A catch (commit lost in a merge); 7 detectable escapes. #58: squash and rebase merges never passed the delete checklist |
| Path validation across platforms | `src-tauri/crates/tuic-core/src/path_spelling.rs` (`is_absolute_on_any_platform`) | Irreversible |
| Outbound requests go through the provider gateway | `src-tauri/src/provider_gateway/bypass_tests.rs` | Repository rule |
| A bot pushes and merges on GitHub without a question only inside the permission of the Owner | `src-tauri/src/workflows/run/bot_permission.rs`, `src-tauri/src/workflows/run/native_github/{approval,origin}.rs`, `src-tauri/src/workflows/run/bot_permission_tests.rs` | Irreversible (a merge on GitHub). Boss approved this one test on 2026-12-28: "unattended push and merge are refused outside their permission" (story 3761-7935). It includes the merge without an approval on GitHub |
| Secrets and relay pairing failure paths | `src-tauri/src/secrets`, `src-tauri/src/relay_tunnel` | 4 of 4 relay escapes detectable. #86: pairing stored before the bundle was written. #88: cancelled attach leaked the connection |

### N4 External input: agent output parsing

| Contract | Paths | Rule |
|---|---|---|
| Agent state and dialog detection | `src-tauri/src/fixtures/agent_prompts/*.tcap`, the `Awaiting-signal fixtures` block in `src-tauri/src/pty` | Only real captures named with the agent and its version. The pre-commit hook requires them |

`src-tauri/src/fixtures/replay_oracle` is not part of the nucleus: its oracles are regenerated by
the code under test (`TUIC_REGENERATE_ORACLES`). External drift in agent output is covered by
new captures and the release smoke check, not by regenerated goldens.

### N5 Mobile agent-layout text reflow

| Contract | Paths | Evidence |
|---|---|---|
| Join wrapped agent prose; keep separate list items and code rows | `src/mobile/utils/logLine.ts` (`reflowDisplayLines`), `src/mobile/utils/logLine.reflow.test.ts` | Boss approved A14 on 2026-12-24: "Mobile text wrap: add one automated test of the reflow function to the test nucleus (it broke on 17 October with no test to notice)". Source: `~/Gits/personal/orchestrator/reports/_all/2026-12-24-open-asks.md`, item A14 |

## Outside the nucleus

Not written by default. They are deleted when they break on an intended change, and reduced
by `test-janitor` area by area.

| Area | Evidence |
|---|---|
| `src/components`, `src/__tests__/components` (render and interaction) | C 33, D 7, A 3; 90.9k lines of churn, 84% followed code |
| `src/hooks`, `src/__tests__/hooks` | C 11; 1.82 test/prod ratio |
| `src/mobile` (except N5 reflow) | A 0, C 8, D 2; 10 of 13 escapes need a real device |
| `src-tauri/src/workflows` (except the run ledger and the bot permission of N3) | A 0, C 5, D 3; 107k lines of churn, 95% followed code |
| `src-tauri/src/pty` (except N4 fixtures) | A 0, B 3, C 2; 112k lines of churn |
| Source-text tests, mock echoes, story/critic/round-named files, `#[ignore]` and env-gated tests | Kill list of `test-janitor` |

## Release smoke check

Run this before publishing a candidate, on the real build: `make agent-test` with agent-browser,
plus a real phone for the mobile flows. Escaped bugs there were UX, platform or external drift,
which unit tests did not catch.

1. Mobile on a real phone: composer focus and dictation, slash menu, choice prompts, key-bar
   arrows keep the draft, jump to bottom, offline then reconnect, queued prompts.
2. Desktop AI Chat: composer, pending bubble Send/Cancel, message actions, picker selection after
   refresh, recovery after a stream gap.
3. Claude terminal chat view: switch between CLI and Chat; search keeps focus while typing.
4. Sidebar: merged rows with and without sessions; Ctrl+P reveals the repository.
5. Stories dialog: create, edit, detach to a panel.
6. Toast over an open dialog: the dialog's controls stay clickable.
7. Installed agent versions (Claude, Codex, ego): startup detection, native questions answered,
   a paste over 500 bytes arrives complete, Steer interrupts a busy agent.
8. Phone-owner flows: secret request via Web Push, relay pairing.
9. Design Mode: start, arm, one command, stop.
10. Windows and Linux: shell at a path with spaces, Windows path handling.
