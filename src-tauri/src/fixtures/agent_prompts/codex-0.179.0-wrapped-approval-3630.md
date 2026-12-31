# Codex 0.179.0 wrapped command approval

Recorded on 2026-12-21 in the isolated `agent-test-3630` desktop built from the story worktree. Initial terminal geometry: 40 rows by 80 columns. The file is the unchanged TCAP3 tap for the owned throwaway session `7126f1e4-7ac0-432d-a46f-4ee8aa42884e`.

The native command approval has its question, Environment, Reason and command followed by three options. The allow-prefix option wraps over three physical rows, including a split inside the long prefix. The pre-fix parser stopped at that continuation after reading only option 3 and rejected the prompt. This shape never worked: the approval support added in `15657d4784` accepted only contiguous numbered rows. The later continuation support in `36e4547ade` applied only to plan questions.

The capture includes startup trust for the owned empty repository, the real approval, a Down navigation, later browser-driven terminal resizing, and a trusted Chat approve-once click. The latter wrote exactly `y`, without Enter. The native CLI then reported that the command was approved and printed the marker once; the separate final CLI receipt is in the local evidence directory.

The regression checks the first complete approval at the original 40 by 80 geometry, before navigation and browser resizing. It does not derive expected values from the parser. The later resize is not replayed as a new geometry by the capture format and is not an output oracle for this regression. The original tap remains intact.

Managed validation policy waives pre-fix replay. RED evidence comes from Boss's retained native bytes and state (awaiting, empty question text, no choices) plus the parser's single-option rejection. The captured regression runs once after the fix.

Local evidence: `~/Gits/.tmp/3630-evidence/`. The isolated screenshot is `chat-approval-after.png`; it shows Chat selected, the question, reason, command and y/p/esc controls. The owned session and browser were deleted/closed and the isolated supervisor was stopped immediately after capture. No Boss session was typed into or answered.

SHA-256: `9756e59d941920d649f7f939f28e844b3a3708f626508839cec0b9926ca130e9`.
