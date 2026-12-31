# Derived refused turn with owned background work

This is a derived fixture, not a raw PTY capture. The visible refusal, stopped
receipt and later background notices come verbatim from the retained screen in
`~/Gits/.tmp/refused-with-background.txt` (2026-12-25 17:30). The companion
`refused-with-background-status.json` reports idle with background_work true.

Only the last failed turn and two background notices are retained. Native
`session_start`, `turn_start`, `turn_end` and coarse/error OSC frames are
constructed using the format of `ego-native-0.4.3-error.pty`,
`ego-provider-failed-idle-2317.tcap` and the ego native event producer. A failed
Policy turn has outcome failed. Coarse busy denotes the still-owned commands;
it must not override that completed turn's outcome. The original screen does
not retain OSC bytes, so their precise original ordering is unknown. This
fixture proves the consumer contract, not the original wire ordering.
