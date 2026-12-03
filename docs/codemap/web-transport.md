---
routes-to: [docs/codemap/terminal-input]
---
# Web transport (`web-transport`)

Maps frontend RPC names to registered HTTP routes and converts backend lifecycle events to SSE frames.

- `src/transport/commandTable.ts` — maps `write_pty` to `POST /sessions/{id}/write`, with `{data}` in the body.
- `src-tauri/src/mcp_http/mod.rs` — registers the session route against `session::write_to_session`; `command_table_paths_all_hit_a_registered_route` probes generated command table paths against `build_router` (path registration, not method parity).
- `src-tauri/src/mcp_http/session.rs` — `write_to_session` uses `run_bounded_pty_input` and returns HTTP 200 / `{"ok":true}` on write success.
- `src-tauri/src/mcp_http/sse_routes.rs` — names `AppEvent::RepoChanged` as `repo-changed` and serializes `{repo_path, kind}` for browser SSE.

Search: browser transport write_pty command mapper REST, session write confirmation, command table route parity missing router, repo-changed SSE browser event serialization. Provider gateway is not the command-table router.

`routes-to` [terminal-input](terminal-input.md) to trace the caller: `src/hooks/usePty.ts` implements the matching `write_pty` RPC call.

Behavior references: `src/__tests__/transport.test.ts` snapshots mapper paths for the Rust parity check; `sse_routes.rs` asserts the repo-changed wire frame.
