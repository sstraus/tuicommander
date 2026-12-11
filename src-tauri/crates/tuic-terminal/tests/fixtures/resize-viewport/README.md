# Scrolled viewport resize capture

`window.raw` is a sanitized PTY capture. `sanitize.py` preserves byte offsets,
control sequences, spaces and UTF-8 character widths, but replaces other text
with neutral glyphs. It rejects control strings other than the one present in
this capture. The two resizes are at byte offsets 110223 and 153002.

The original and sanitized captures were replayed with the evidence harness in
`stories/artifacts/3459-80e1/backend-replay`. For each of 2758 emitted frames
across 11 chunk, scroll, frame-rate and history-cap variants, the byte offset,
geometry, history base and size, display offset and row count matched. The
original capture and frame archive remain in the ignored local story store.
