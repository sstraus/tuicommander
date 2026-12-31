# Claude 2.1.358 startup confirmations, 3815-7957

Recorded on 2026-12-27 with Claude Code 2.1.358 on macOS, in a PTY of 40 rows and
120 columns that a small recorder owned. No TUICommander instance took part.
The TUICCAP3 capture keeps the original read chunks and the input bytes.

The CLI ran with an empty `CLAUDE_CONFIG_DIR`, without credentials, and with
`--strict-mcp-config --mcp-config {"mcpServers":{}} --add-dir <outside>`. The
throwaway repository was `~/Gits/.tmp/3815/repo`. Its `CLAUDE.md` imports a file of
the sibling folder `outside`.

The recording holds these dialogs, in this order:

1. Workspace trust, `Trust this folder?`, footer `enter to confirm · esc to cancel`.
2. Added directory trust, footer `enter to confirm · esc to exit`.
3. External imports, footer `enter to confirm · esc to disable`.

Claude 2.1.339 wrote the same footers with capitals and asked the trust question
with another text (`claude-startup-3428.md`). The recorder answered with
Down+Enter, Down+Enter and Enter. These inputs are evidence, not answers that TUIC
generates. No prompt was submitted. The recording ends at the ready composer.

SHA-256: `0ab8a4326bdb47110037e3cb2fc9cb3ca2c29042461a773eb968274adfc53762`.
