---
routes-to: [docs/codemap/web-transport]
---
# Terminal input (`terminal-input`)

Owns frontend command framing and access to a PTY session's raw write operation.

- `src/utils/sendCommand.ts` — `sendCommand` handles agent-aware Enter, multiline framing, input clearing, and timing between writes.
- `src/hooks/usePty.ts` — `usePty` exposes both raw `write` (`write_pty`) and `sendCommand` (resolves the shell family and injects `write` into the helper).

Search: agent command Enter multiline framing, frontend PTY hook raw write send command, terminal command submission.

`routes-to` [web-transport](web-transport.md): `usePty.write` calls `rpc("write_pty", …)`; the browser command table maps the same key to the HTTP endpoint. The terminal input helper waits for each write, not for the shell command to finish.

Behavior reference: `src/__tests__/utils/sendCommand.test.ts` records the writer calls to check framing and Enter ordering.
