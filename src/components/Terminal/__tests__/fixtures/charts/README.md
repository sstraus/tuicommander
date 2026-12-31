# Terminal chart captures

Verbatim answer excerpts from signed-in CLI terminal captures made on 2026-12-20,
100 columns by 60 rows, during the chart rendering study. The category names are
replaced by neutral labels (`model-a`, `model-b`, `model-c`, padded to the original
width so every column stays where the CLI printed it); everything else is the
original output, not generated expectations. No credentials were read, copied or
changed.

- `claude-2.1.339.txt`: `claude --safe-mode --model haiku`, Claude Code 2.1.339.
- `codex-0.179.0.txt`: `codex -s read-only -a never --no-alt-screen`, Codex 0.179.0.

Source evidence: `~/Gits/.tmp/research/chart-rendering/scratch/probe/`:
`{claude,codex}.screen.txt`, `.screen.ansi`, `.raw`, `prompt.txt`, and `run.sh`.
The excerpts run from the final PROBE-B heading through PROBE-END, excluding
prompt echo and user/machine details. Fences were erased by both CLIs; only the
first retains a dim `chart` label. The wrapped long row and unrelated table stay
literal. The final two rows have only one space after the bar, also as captured.
