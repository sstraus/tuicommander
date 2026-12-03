---
routes-to: [docs/codemap/web-transport]
---
# Terminal screen (`terminal-screen`)

Owns the boundary between the terminal output text and the agent's composer/status chrome.

- `src-tauri/crates/tuic-terminal/src/chrome.rs` — `find_chrome_cutoff` returns the first chrome row; `find_agent_chrome_cutoff` chooses ego's composer grammar or uses the shared cutoff.

Search: terminal parser chrome cutoff input status rows, prompt anchor, composer trim.

`routes-to` [web-transport](web-transport.md) for a consumer: `src-tauri/src/mcp_http/session.rs` uses the terminal chrome helpers when trimming its REST screen response. The scan is not a universal rule that every parser strips every dialog.

Behavior reference: inline tests in `chrome.rs` check cutoff indices and the no-cutoff case.
