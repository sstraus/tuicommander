# Claude 2.1.358 loses its connection in a turn, 3846-633b

Recorded on 2026-12-28 at 00:48:43 from a live managed session, Claude Code 2.1.358 on
macOS, 80 columns. The bytes were read with `session action=output format=raw` from the
retained output of the daily build. That buffer keeps no read boundaries and no times, so
this is not a framed `.tcap` capture, and the replay corpus does not include it.

`claude-2.1.358-lost-connection-3846.json` holds three consecutive pieces:

| Piece | Content |
|---|---|
| `last_working_frame` | the last spinner frame of the turn |
| `report` | `OSC 7501 ; state=error:app=claude-code:msg=<base64>`, ended by BEL |
| `error_row` | the redraw with `∷ API Error: Connection lost mid-response. …` |

`msg` decodes to `API Error: Connection lost mid-response. The response above may be
incomplete.` The report comes before the row.

`error_row` was cut after the error text and closed with `CSI ? 2026 l`: the composer
(`Send a message to try again`), the tab title and the user's status line followed. The
frames move the cursor relative to its position, so a replay first puts it on row 34,
column 3 of a 40-row screen. The row count is constructed, not recorded.

The transcript entry of the same moment has `error: server_error` and `apiError:
connection_failed`. The `StopFailure` hook of that build sent only `state=idle`.

Tests: `pty/program_status_tests.rs`.

SHA-256: `7c40ed80c6c7a4122a1d3ecca2844bbe70f6092d4404b156c56ffeaa49bc70d9`.
