# Native checked multi-select capture — 2.1.358

Recorded from the real signed-in CLI in a standard-library PTY on 2026-12-25.
Exact copy of `~/Gits/.tmp/native-dialogs/3674/multi-select-digit-confirmed.tcap`.
SHA-256: `871ea361ed4a2ae453cb7f32613e5cc0d043e57d49303386e69686820a81d047`.

Original output bytes, chunks, monotonic timestamps, 40 × 120 geometry, launch
arguments and input actions remain in the companion evidence files. The
recorder wrote digit `2` after the actual toggle footer appeared. The real CLI
checked Banana without moving the cursor from Apple or submitting the form.
The TUICCAP3 file contains only output records, not injected input or replies.
Concatenated record bytes match the source `.raw` exactly.

The expected title, checkbox labels and answer keys were written from the
rendered screen before the shared readout was invoked. This capture proves
that the existing toggle-enter client protocol uses the native digit binding.
A separate real `multi-select-arrows-confirmed` probe also checked Banana with
Down followed by Space. The earlier probes with no input actions prove neither
key behavior; their recorder's plain-text footer trigger had not matched the
CLI's cursor-positioned spaces.
