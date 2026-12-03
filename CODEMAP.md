# TUICommander code map

Pilot routing index, not a complete architecture reference. Start with one component and verify entry points in source.

| Component | Route here for |
| --- | --- |
| [terminal-input](docs/codemap/terminal-input.md) | PTY hook, command submission, Enter, multiline framing |
| [terminal-screen](docs/codemap/terminal-screen.md) | terminal output, parser chrome cutoff, composer/status rows |
| [web-transport](docs/codemap/web-transport.md) | browser command mapping, HTTP session writes, route parity, SSE serialization |
| [repo-watch](docs/codemap/repo-watch.md) | filesystem changes, repo-changed notifications, Git state vs. working tree |
| [repo-refresh](docs/codemap/repo-refresh.md) | repo-changed frontend listener, revision counters, refresh of history panels |

Browser command confirmation crosses terminal input and web transport: `usePty.sendCommand` → `sendCommand` → `write_pty` → `POST /sessions/{id}/write` → `write_to_session` → HTTP `200 {"ok":true}`. This confirms a PTY write, not execution of the command.
