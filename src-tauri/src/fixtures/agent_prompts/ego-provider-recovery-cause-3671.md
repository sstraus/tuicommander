# Native provider recovery cause capture (3671-caaa)

- Captured on macOS, December 24, 2026, from the native release-profile ego
  producer at base `092eafdc7b26e5b5034b2b3a207457a6a4b13663` with story
  1539-8097's optional recovery-cause changes applied. This is real producer
  PTY output, not generated OSC or a desktop screenshot.
- Build: `build-slot.sh cargo build --release -p ego-cli --bin ego` through the
  shared native cache; successful build log `ego-1539-capture-build.log`.
- Command: `ego -m ollama/gemma4:12b-mlx --mcp-only --thinking off
  'Return the word ready.'` in an isolated workspace with isolated HOME and
  EGO_HOME, a copied discovery-cache fixture and TERM=xterm-256color.
  TUIC_SOCKET selects the existing OSC profile; no live host is contacted.
- The owned loopback server supplies existing catalogue-fixture metadata for
  `/api/tags` and `/api/ps`, then closes the actual generation connection at
  `/v1/chat/completions`. No completion or terminal frame is fabricated, no
  credentials are read and no paid/provider endpoint is contacted.
- Recorder: `ego-1539-capture.py` in the task's local temporary evidence area.
  Uses `pty.openpty` and `subprocess.Popen`, answers cursor/device queries,
  records real read chunks and monotonic timestamps, and writes Ctrl-C after
  observing the extended recovery frame. Only its owned producer is terminated.
- Geometry: 24 rows, 100 columns. TUICCAP3 with output, input and emulator-reply
  records. 22 records, 2,763 output bytes. The capture contains the producer's
  bounded provider cause: `the provider is temporarily unavailable or the network failed`.
- Capture SHA-256: `48f90953b046b432bdc529806f9a7eb7d9e911ac47a0f2595161e7b0ca8785ff`.
- Scope: native producer framing and replay evidence. Five-minute alarm timing,
  deduplication and recovery-clear re-arming use the deterministic host test;
  this capture does not claim a five-minute live wait or successful recovery.
- Setup failures before this capture: discovery socket closure prevented model
  resolution; the reasoning picker needed explicit selection; a fork-based
  recorder did not settle. None of those attempts was published as a fixture.
- Captured producer changes are now committed locally as
  `c7a170e2d316d08ce8c7de9d88e29987333b0f76` in ego; the binary banner names
  the pre-commit base because the capture build preceded that commit.
